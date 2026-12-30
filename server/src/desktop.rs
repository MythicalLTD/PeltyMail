//! Running inside the desktop app: the same server, bound to this computer only, for one
//! local user. The app gives us a [`Shell`] for what needs the operating system.
//!
//! Anything on this computer, and any website open in a browser on it, can reach a local
//! port. So nothing works without the session cookie, the cookie is only handed out for a
//! one-time key the app creates for its own window, and requests for other host names
//! (DNS rebinding) are refused.

use std::{path::PathBuf, sync::Arc, time::Duration};

use anyhow::{Context, Result};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, Query, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware::Next,
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
};
use axum_extra::extract::CookieJar;
use chrono::Utc;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, Condition, DatabaseConnection, EntityTrait, PaginatorTrait,
    QueryFilter, QueryOrder, QuerySelect, TransactionTrait, sea_query::OnConflict,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    auth::{self, AuthUser},
    config::Config,
    entities::{DeviceCache, Session, Setting, User, device_cache, session, user},
    error::{AppError, AppResult},
    notices::Msg,
    routes::mail::{ActionInput, run_action},
    state::{AppState, Ceremony},
};

/// The local user's address. Never used for mail and not shown in the app.
const LOCAL_USER: &str = "me@this-device.localhost";
/// Of this build, see build.rs.
pub use crate::updater::{CHANNEL, VERSION};

pub use crate::notices::MailRef;

/// Present in a fresh copy of another app's data, see `make dev-app COPY=1`.
#[cfg(debug_assertions)]
pub const COPIED: &str = "copied";

const DEFAULT_PORT: u16 = 41735;
const NOTIFY_KEY: &str = "desktop_notifications";

pub struct Notice {
    pub title: String,
    pub body: String,
    /// A newer notification with the same tag replaces the old one.
    pub tag: String,
    /// Page to open when it is clicked.
    pub url: String,
    pub sound: bool,
    /// Set when the notification gets buttons to answer, archive and mark as read.
    pub mail: Option<MailRef>,
    pub place: Place,
}

/// Where the page of a notification is, while the app shows two places.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// Whatever the window shows.
    Any,
    Here,
    Server,
}

/// What someone did with a notification of a mail, without opening the app.
#[derive(Clone, Debug, PartialEq)]
pub enum MailAction {
    Read,
    Archive,
    Reply(String),
}

/// How the app behaves on this computer. Kept by the app, outside of the encrypted data.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// Closing the window leaves the app running, so mail still arrives.
    pub keep_running: bool,
    /// Started by the system at login: stay in the background.
    pub start_hidden: bool,
    /// Sender and subject in notifications.
    pub preview: bool,
    pub sound: bool,
    /// No notifications between these times, in minutes after midnight.
    pub quiet: bool,
    pub quiet_from: u16,
    pub quiet_to: u16,
    pub quiet_weekend: bool,
    /// Important people get through anyway.
    pub quiet_important: bool,
    /// Never about mail from anyone else.
    pub only_important: bool,
    /// Keys that open a new message from any program, like "CmdOrCtrl+Shift+M"; empty is none.
    pub compose_shortcut: String,
    /// Unread count on the icon.
    pub badge: bool,
    /// Look for newer versions and download them.
    pub auto_update: bool,
    /// With a PIN: lock after this many minutes without use, 0 is never.
    pub lock_after: u32,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            keep_running: true,
            start_hidden: true,
            preview: true,
            sound: true,
            quiet: false,
            quiet_from: 22 * 60,
            quiet_to: 7 * 60,
            quiet_weekend: false,
            quiet_important: true,
            only_important: false,
            compose_shortcut: String::new(),
            badge: true,
            auto_update: true,
            lock_after: 0,
        }
    }
}

/// What the desktop app does for us.
pub trait Shell: Send + Sync {
    fn notify(&self, notice: Notice);
    /// Opens a web page in the normal browser.
    fn open_url(&self, url: &str);
    /// Brings the window to the front, optionally on another page.
    fn show(&self, path: Option<&str>);
    /// Loads a page of ours and prints it.
    fn print(&self, path: &str);
    fn badge(&self, count: u32);
    fn autostart(&self) -> bool;
    fn set_autostart(&self, on: bool) -> Result<(), String>;
    /// Notifications were switched in the settings.
    fn notifications_changed(&self, on: bool);
    /// Shows the last downloaded file in its folder.
    fn reveal_download(&self);
    fn prefs(&self) -> Prefs;
    fn save_prefs(&self, prefs: Prefs) -> Result<(), String>;
    fn has_pin(&self) -> bool;
    /// Sets, changes or (with `new: None`) removes the PIN, then opens the window again on
    /// `page`. Slow on purpose, call it from a blocking thread.
    fn set_pin(&self, current: Option<&str>, new: Option<&str>, page: &str) -> Result<(), String>;
    fn lock(&self);
    /// Closes every window and opens the main one again on `page`, at [`Handle::origin`].
    fn reopen(&self, page: &str);
    /// Whether mailto: links open here, if that can be known.
    fn mail_app(&self) -> Option<bool>;
    /// Asks the system to make it so. Most systems ask the person in turn.
    fn make_mail_app(&self) -> Result<(), String>;
    /// Someone is using the window.
    fn active(&self);
    /// Where the app's own update stands, for the page.
    fn updates(&self) -> Value;
    fn check_updates(&self);
    /// Installs the downloaded update and restarts. Blocks.
    fn install_update(&self) -> Result<(), String>;
}

pub type Native = Arc<dyn Shell>;

pub struct Options {
    pub data_dir: PathBuf,
    pub web_dir: PathBuf,
    /// Name the user starts with, usually the one of the computer account.
    pub user_name: String,
    /// Base64 key for the stored passwords; `None` keeps it in a file in `data_dir`.
    pub secret_key: Option<String>,
    pub shell: Native,
}

/// The running server.
#[derive(Clone)]
pub struct Handle {
    state: AppState,
    user_id: i32,
    port: u16,
}

pub async fn start(opts: Options) -> Result<Handle> {
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    std::fs::create_dir_all(&opts.data_dir)
        .with_context(|| format!("cannot create {}", opts.data_dir.display()))?;

    let listener = bind(&opts.data_dir).await?;
    let port = match dev_port("PELTYMAIL_DEV_WEB_PORT") {
        Some(web) => {
            wait_for_vite(web).await?;
            web
        }
        None => listener.local_addr()?.port(),
    };
    let cfg = Config::desktop(opts.data_dir, opts.web_dir, port, opts.secret_key)?;
    let state = crate::boot(cfg, Some(opts.shell)).await?;
    let user_id = local_user(&state, &opts.user_name).await?;

    let app = crate::routes::router(state.clone());
    tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, app).await {
            tracing::error!("local server stopped: {e}");
        }
    });
    tokio::spawn(watch_sleep(state.clone()));
    Ok(Handle { state, user_id, port })
}

/// `make dev-app`: the window shows Vite's page, and Vite passes `/api` on to us.
fn dev_port(name: &str) -> Option<u16> {
    if !cfg!(debug_assertions) {
        return None;
    }
    std::env::var(name).ok()?.parse().ok()
}

async fn wait_for_vite(port: u16) -> Result<()> {
    for _ in 0..150 {
        if tokio::net::TcpStream::connect(("127.0.0.1", port)).await.is_ok() {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    anyhow::bail!("Vite does not answer on port {port}")
}

/// The port is part of what the web view files its storage under, so keep the same one.
async fn bind(data_dir: &std::path::Path) -> Result<tokio::net::TcpListener> {
    if let Some(port) = dev_port("PELTYMAIL_DEV_API_PORT") {
        // no other one: Vite would not find it
        return tokio::net::TcpListener::bind(("127.0.0.1", port))
            .await
            .with_context(|| format!("port {port} is in use"));
    }
    let file = data_dir.join("port");
    let last = std::fs::read_to_string(&file).ok().and_then(|s| s.trim().parse().ok());
    for port in [last, Some(DEFAULT_PORT), Some(0)].into_iter().flatten() {
        if let Ok(l) = tokio::net::TcpListener::bind(("127.0.0.1", port)).await {
            let _ = std::fs::write(&file, l.local_addr()?.port().to_string());
            return Ok(l);
        }
    }
    anyhow::bail!("cannot open a local port")
}

async fn local_user(state: &AppState, name: &str) -> Result<i32> {
    if let Some(u) = User::find().order_by_asc(user::Column::Id).one(&state.db).await? {
        // windows of earlier runs are gone
        Session::delete_many()
            .filter(session::Column::UserId.eq(u.id))
            .exec(&state.db)
            .await?;
        return Ok(u.id);
    }
    let now = Utc::now();
    let name = name.trim();
    Ok(user::ActiveModel {
        email: Set(LOCAL_USER.into()),
        name: Set(if name.is_empty() { "Me".into() } else { name.into() }),
        password_hash: Set(None),
        is_admin: Set(false),
        webauthn_id: Set(uuid::Uuid::new_v4().to_string()),
        created_at: Set(now),
        email_verified_at: Set(Some(now)),
        ..Default::default()
    }
    .insert(&state.db)
    .await?
    .id)
}

/// After sleep every connection is dead without anyone noticing: reconnect right away.
async fn watch_sleep(state: AppState) {
    const STEP: Duration = Duration::from_secs(10);
    loop {
        let before = std::time::SystemTime::now();
        tokio::time::sleep(STEP).await;
        let slept = before.elapsed().unwrap_or_default();
        if slept > STEP + Duration::from_secs(30) {
            tracing::info!("woke up after {}s, reconnecting", slept.as_secs());
            // give the network a moment to come back
            tokio::time::sleep(Duration::from_secs(4)).await;
            state.push.tell(Msg::CatchUp);
            crate::remote::watch(&state);
            state.idle.start_all(&state).await;
        }
    }
}

impl Handle {
    pub fn origin(&self) -> String {
        // see `crate::remote`: another site for the web view, with its own cookies and storage
        let host = if self.server().is_some() { "127.0.0.1" } else { "localhost" };
        format!("http://{host}:{}", self.port)
    }

    /// Makes the window show `place`, on `page`. False when it already does, then nothing happens.
    pub async fn look_at(&self, place: Place, page: &str) -> bool {
        if place == Place::Any {
            return false;
        }
        crate::remote::look_at(&self.state, place == Place::Here, page).await.unwrap_or_else(|e| {
            tracing::warn!("cannot change what the window shows: {e:#}");
            false
        })
    }

    /// Address of the PeltyMail server, if the window shows that.
    pub fn server(&self) -> Option<String> {
        self.state.remote.shown().map(|l| l.origin.clone())
    }

    /// Address for the app's own window. Signs it in, works once.
    pub fn enter_url(&self, to: &str) -> String {
        let key = self.state.put_ceremony(Ceremony::DesktopEnter {
            user_id: self.user_id,
            to: to.to_string(),
        });
        format!("{}/api/desktop/enter?key={key}", self.origin())
    }

    pub async fn notifications_on(&self) -> bool {
        notifications_on(&self.state.db).await
    }

    pub async fn set_notifications(&self, on: bool) -> Result<()> {
        self.state.set_setting(NOTIFY_KEY, if on { "on" } else { "off" }).await?;
        Ok(())
    }

    /// Does what someone chose in a notification. If that fails, another notification says so.
    pub async fn act(&self, mail: &MailRef, action: MailAction) {
        let Err(e) = self.try_act(mail, &action).await else { return };
        tracing::warn!("cannot do this from the notification: {e:#}");
        let mut url = format!("/mail/{}/{}/{}", mail.account_id, encode(&mail.folder), mail.uid);
        let title = match &action {
            MailAction::Read => "Not marked as read",
            MailAction::Archive => "Not archived",
            MailAction::Reply(text) => {
                // clicking it opens the reply with what was typed
                url.push_str(&format!("#reply={}", encode(text)));
                "Your reply was not sent"
            }
        };
        let place = if mail.server.is_some() { Place::Server } else { Place::Here };
        if let Some(shell) = &self.state.desktop {
            shell.notify(Notice {
                title: title.into(),
                body: format!("{e:#}"),
                tag: format!("pm-failed-{}-{}", mail.account_id, mail.uid),
                url,
                sound: false,
                mail: None,
                place,
            });
        }
    }

    async fn try_act(&self, mail: &MailRef, action: &MailAction) -> Result<()> {
        let link = match &mail.server {
            Some(origin) => match self.state.remote.link().filter(|l| l.origin == *origin) {
                Some(l) => Some(l),
                None => anyhow::bail!("PeltyMail is no longer connected to this server"),
            },
            None => None,
        };
        let name = match action {
            MailAction::Read => "read",
            MailAction::Archive => "archive",
            MailAction::Reply(text) => {
                return match link {
                    Some(l) => l.quick_reply(mail, text).await,
                    None => {
                        let (st, user) = (&self.state, self.user_id);
                        crate::outbox::quick_reply(st, user, mail.account_id, &mail.folder, mail.uid, text)
                            .await
                            .map_err(|e| anyhow::anyhow!("{e}"))
                    }
                };
            }
        };
        if let Some(l) = link {
            return l.mail_action(mail, name).await;
        }
        let input = ActionInput { folder: mail.folder.clone(), uids: vec![mail.uid], action: name.into(), to: None };
        let done = run_action(&self.state, self.user_id, mail.account_id, input).await;
        done.map(|_| ()).map_err(|e| anyhow::anyhow!("{e}"))
    }

    /// Signs every window out. Mail keeps arriving.
    pub async fn sign_out_windows(&self) -> Result<()> {
        end_sessions(&self.state.db).await
    }
}

/// Signs every window out. There is only one user here.
pub(crate) async fn end_sessions(db: &DatabaseConnection) -> Result<()> {
    Session::delete_many().exec(db).await?;
    Ok(())
}

/// SQLCipher key of the database file, made from the app's key. Encrypts a database that
/// an earlier version left unencrypted.
#[cfg(feature = "cipher")]
pub(crate) async fn prepare_db(cfg: &Config) -> Result<String> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use sea_orm::{ConnectOptions, ConnectionTrait, Database};
    use sha2::{Digest, Sha256};
    use std::io::Read;

    let secret = STANDARD.decode(cfg.secret_key.as_deref().context("the database needs a key")?.trim())?;
    let mut h = Sha256::new();
    h.update(b"peltymail database v1");
    h.update(&secret);
    let key = format!("\"x'{}'\"", hex::encode(h.finalize()));

    let file = cfg.data_dir.join("peltymail.db");
    let mut head = [0u8; 16];
    let plain = std::fs::File::open(&file).and_then(|mut f| f.read_exact(&mut head)).is_ok()
        && &head == b"SQLite format 3\0";
    if !plain {
        return Ok(key);
    }
    tracing::info!("encrypting the local database");
    let new = cfg.data_dir.join("peltymail.db.new");
    let _ = std::fs::remove_file(&new);
    let mut opts = ConnectOptions::new(cfg.database_url.clone());
    opts.max_connections(1).sqlx_logging(false);
    let db = Database::connect(opts).await?;
    db.execute_unprepared(&format!(
        "ATTACH DATABASE '{}' AS enc KEY {key}",
        new.display().to_string().replace('\'', "''")
    ))
    .await?;
    db.execute_unprepared("SELECT sqlcipher_export('enc')").await?;
    db.execute_unprepared("DETACH DATABASE enc").await?;
    db.close().await?;
    std::fs::rename(&new, &file)?;
    for ext in ["db-wal", "db-shm"] {
        let _ = std::fs::remove_file(cfg.data_dir.join(format!("peltymail.{ext}")));
    }
    Ok(key)
}

pub(crate) async fn notifications_on(db: &DatabaseConnection) -> bool {
    !matches!(Setting::find_by_id(NOTIFY_KEY.to_string()).one(db).await, Ok(Some(s)) if s.value == "off")
}

fn encode(text: &str) -> String {
    // decodeURIComponent does not know "+"
    url::form_urlencoded::byte_serialize(text.as_bytes()).collect::<String>().replace('+', "%20")
}

impl Notice {
    /// Says that there is something, not what.
    pub fn hide_content(&mut self) {
        self.title = "PeltyMail".into();
        self.body = "You have a new notification".into();
        self.mail = None;
    }
}

pub(crate) fn notice(payload: &Value) -> Notice {
    let text = |k: &str| payload[k].as_str().unwrap_or_default().to_string();
    let mut body = text("body");
    if let Some(to) = payload["to"].as_str() {
        body.push_str(&format!("\n→ {to}"));
    }
    if let Some(n) = payload["more"].as_u64().filter(|n| *n > 0) {
        body.push_str(&format!("\n+{n} more"));
    }
    Notice {
        title: text("title"),
        body,
        tag: text("tag"),
        url: payload["url"].as_str().filter(|u| u.starts_with('/')).unwrap_or("/").to_string(),
        sound: true,
        mail: None,
        place: if payload["server"].is_string() { Place::Server } else { Place::Here },
    }
}

// ------------------------------------------------------------------ routes

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/desktop/enter", get(enter))
        .route("/desktop", get(settings).put(save_settings))
        .route("/desktop/badge", post(badge))
        .route("/desktop/reveal", post(reveal))
        .route("/desktop/pin", post(set_pin))
        .route("/desktop/server", post(crate::remote::connect).delete(crate::remote::disconnect))
        .route("/desktop/view", post(crate::remote::view))
        .route("/desktop/mail-app", post(make_mail_app))
        .route("/desktop/server/done", get(crate::remote::done))
        .route("/desktop/update", get(updates).post(check_updates))
        .route("/desktop/update/install", post(install_update))
        .route("/desktop/lock", post(lock))
        .route(
            "/desktop/unsent-notes",
            get(unsent_notes).put(keep_unsent_notes).layer(DefaultBodyLimit::max(40 * 1024 * 1024)),
        )
        .route("/desktop/cache", post(cache).layer(DefaultBodyLimit::max(64 * 1024 * 1024)))
        .route("/desktop/active", post(active))
        .route("/desktop/print", post(print).layer(DefaultBodyLimit::max(40 * 1024 * 1024)))
        .route("/desktop/print/{id}", get(print_page))
}

/// Notes written while the connected server could not be reached. With a PIN the window forgets
/// everything when it closes, so they wait here.
pub const UNSENT_NOTES: &str = "unsent_notes";

async fn unsent_notes(State(state): State<AppState>, _: AuthUser) -> AppResult<Json<Value>> {
    let kept = state.get_setting(UNSENT_NOTES).await.unwrap_or_default();
    Ok(Json(serde_json::from_str(&state.cipher.open(&kept)?).unwrap_or_else(|_| json!([]))))
}

async fn keep_unsent_notes(State(state): State<AppState>, _: AuthUser, Json(notes): Json<Vec<Value>>) -> AppResult<Json<Value>> {
    if notes.is_empty() {
        state.delete_setting(UNSENT_NOTES).await?;
    } else if state.remote.link().is_some() {
        state.set_setting(UNSENT_NOTES, &state.cipher.seal(&json!(notes).to_string())?).await?;
    }
    Ok(Json(json!({"ok": true})))
}

/// One step on what the page keeps for offline use, like on an IndexedDB store.
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum CacheStep {
    Get { store: String, key: String },
    Put { store: String, key: String, value: Value },
    Delete { store: String, key: String },
    Clear { store: String },
    Count { store: String },
    Values { store: String, from: Option<String>, to: Option<String> },
    Keys { store: String, from: Option<String>, to: Option<String> },
}

/// All steps or none. With a PIN the window keeps nothing on disk, so its copy of the mail is here.
async fn cache(State(state): State<AppState>, _: AuthUser, headers: HeaderMap, Json(steps): Json<Vec<CacheStep>>) -> AppResult<Json<Vec<Value>>> {
    use device_cache::Column::{Key, Place as At, Store, Value as Kept};
    // the pages of a server must not see the mailboxes on this computer, see `remote::forward`
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or("");
    let place = if host.starts_with("127.0.0.1:") {
        state.remote.link().ok_or(AppError::NotFound)?.origin.clone()
    } else {
        String::new()
    };
    let of = |store: &str| Condition::all().add(At.eq(&place)).add(Store.eq(store));
    let range = |store: &str, from: Option<String>, to: Option<String>| {
        of(store).add_option(from.map(|k| Key.gte(k))).add_option(to.map(|k| Key.lte(k)))
    };
    let parse = |v: String| serde_json::from_str(&v).unwrap_or(Value::Null);
    let tx = state.db.begin().await?;
    let mut out = Vec::with_capacity(steps.len());
    for step in steps {
        out.push(match step {
            CacheStep::Get { store, key } => {
                DeviceCache::find_by_id((place.clone(), store, key)).one(&tx).await?.map_or(Value::Null, |r| parse(r.value))
            }
            CacheStep::Put { store, key, value } => {
                let row = device_cache::ActiveModel { place: Set(place.clone()), store: Set(store), key: Set(key), value: Set(value.to_string()) };
                let again = OnConflict::columns([At, Store, Key]).update_column(Kept).to_owned();
                DeviceCache::insert(row).on_conflict(again).exec_without_returning(&tx).await?;
                Value::Null
            }
            CacheStep::Delete { store, key } => {
                DeviceCache::delete_by_id((place.clone(), store, key)).exec(&tx).await?;
                Value::Null
            }
            CacheStep::Clear { store } => {
                DeviceCache::delete_many().filter(of(&store)).exec(&tx).await?;
                Value::Null
            }
            CacheStep::Count { store } => json!(DeviceCache::find().filter(of(&store)).count(&tx).await?),
            CacheStep::Values { store, from, to } => {
                let rows = DeviceCache::find().filter(range(&store, from, to)).order_by_asc(Key).all(&tx).await?;
                rows.into_iter().map(|r| parse(r.value)).collect()
            }
            CacheStep::Keys { store, from, to } => {
                let keys = DeviceCache::find().select_only().column(Key).filter(range(&store, from, to)).order_by_asc(Key);
                json!(keys.into_tuple::<String>().all(&tx).await?)
            }
        });
    }
    tx.commit().await?;
    Ok(Json(out))
}

/// Refuses requests that were not addressed to this server by its own name.
pub async fn guard(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let port = state.cfg.public_url.port().unwrap_or(80);
    let host = req.headers().get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or("");
    if host == format!("localhost:{port}") || host == format!("127.0.0.1:{port}") {
        crate::remote::forward(state, req, next).await
    } else {
        StatusCode::FORBIDDEN.into_response()
    }
}

#[derive(Deserialize)]
struct EnterQuery {
    key: String,
}

async fn enter(
    State(state): State<AppState>,
    Query(q): Query<EnterQuery>,
    jar: CookieJar,
) -> AppResult<(CookieJar, Redirect)> {
    let Some(Ceremony::DesktopEnter { user_id, to }) = state.take_ceremony(&q.key) else {
        return Err(AppError::Unauthorized);
    };
    let cookie = auth::start_session(&state, user_id, Some("PeltyMail desktop".into()), None).await?;
    // the app may stay open for months
    Session::update_many()
        .col_expr(
            session::Column::ExpiresAt,
            sea_orm::sea_query::Expr::value(Utc::now() + chrono::Duration::days(3650)),
        )
        .filter(session::Column::UserId.eq(user_id))
        .exec(&state.db)
        .await?;
    let mut cookie = cookie;
    cookie.set_max_age(time::Duration::days(3650));
    Ok((jar.add(cookie), Redirect::to(&to)))
}

fn shell(state: &AppState) -> AppResult<&Native> {
    state.desktop.as_ref().ok_or(AppError::NotFound)
}

async fn settings(State(state): State<AppState>, _: AuthUser) -> AppResult<Json<Value>> {
    let shell = shell(&state)?;
    Ok(Json(json!({
        "notifications": notifications_on(&state.db).await,
        "autostart": shell.autostart(),
        "pin": shell.has_pin(),
        "prefs": shell.prefs(),
        "important": crate::notices::important(&state).await,
        "server": state.remote.link().map(|l| json!({"url": l.origin, "name": l.app_name, "email": l.email})),
        "mail_app": shell.mail_app(),
        "version": VERSION,
    })))
}

#[derive(Deserialize)]
struct SettingsInput {
    notifications: Option<bool>,
    autostart: Option<bool>,
    /// Addresses of important people.
    important: Option<Vec<String>>,
    /// Only the ones that change.
    #[serde(default)]
    prefs: serde_json::Map<String, Value>,
}

async fn save_settings(
    State(state): State<AppState>,
    user: AuthUser,
    Json(input): Json<SettingsInput>,
) -> AppResult<Json<Value>> {
    if let Some(on) = input.notifications {
        state.set_setting(NOTIFY_KEY, if on { "on" } else { "off" }).await?;
        shell(&state)?.notifications_changed(on);
    }
    if let Some(on) = input.autostart {
        shell(&state)?.set_autostart(on).map_err(AppError::upstream)?;
    }
    if let Some(list) = &input.important {
        crate::notices::set_important(&state, list).await.map_err(AppError::BadRequest)?;
    }
    if !input.prefs.is_empty() {
        let shell = shell(&state)?;
        let mut all = json!(shell.prefs());
        for (k, v) in input.prefs {
            all[k] = v;
        }
        let prefs = serde_json::from_value(all).map_err(|e| AppError::BadRequest(e.to_string()))?;
        shell.save_prefs(prefs).map_err(AppError::upstream)?;
    }
    settings(State(state), user).await
}

#[derive(Deserialize)]
struct PinInput {
    current: Option<String>,
    /// Missing removes the PIN.
    pin: Option<String>,
    page: String,
}

async fn set_pin(
    State(state): State<AppState>,
    _: AuthUser,
    Json(input): Json<PinInput>,
) -> AppResult<Json<Value>> {
    if input.pin.as_ref().is_some_and(|p| p.chars().count() < crate::vault::MIN_LENGTH) {
        return Err(AppError::BadRequest(format!("Use at least {} characters", crate::vault::MIN_LENGTH)));
    }
    if !input.page.starts_with('/') {
        return Err(AppError::BadRequest("bad page".into()));
    }
    let shell = shell(&state)?.clone();
    let removes = input.pin.is_none();
    if removes && DeviceCache::find().filter(device_cache::Column::Store.eq("outbox")).count(&state.db).await? > 0 {
        return Err(AppError::BadRequest("A mail is still waiting to be sent. Go online first.".into()));
    }
    tokio::task::spawn_blocking(move || {
        shell.set_pin(input.current.as_deref(), input.pin.as_deref(), &input.page)
    })
    .await
    .map_err(|e| AppError::Internal(e.into()))?
    .map_err(AppError::BadRequest)?;
    if removes {
        // from now on the window keeps its own
        DeviceCache::delete_many().exec(&state.db).await?;
    }
    Ok(Json(json!({"ok": true})))
}

async fn make_mail_app(State(state): State<AppState>, _: AuthUser) -> AppResult<Json<Value>> {
    let shell = shell(&state)?.clone();
    tokio::task::spawn_blocking(move || shell.make_mail_app())
        .await
        .map_err(|e| AppError::Internal(e.into()))?
        .map_err(AppError::upstream)?;
    Ok(Json(json!({"ok": true})))
}

async fn updates(State(state): State<AppState>, _: AuthUser) -> AppResult<Json<Value>> {
    Ok(Json(shell(&state)?.updates()))
}

async fn check_updates(State(state): State<AppState>, _: AuthUser) -> AppResult<Json<Value>> {
    let shell = shell(&state)?;
    shell.check_updates();
    Ok(Json(shell.updates()))
}

async fn install_update(State(state): State<AppState>, _: AuthUser) -> AppResult<Json<Value>> {
    let shell = shell(&state)?.clone();
    tokio::task::spawn_blocking(move || shell.install_update())
        .await
        .map_err(|e| AppError::Internal(e.into()))?
        .map_err(AppError::BadRequest)?;
    Ok(Json(json!({"ok": true})))
}

async fn lock(State(state): State<AppState>, _: AuthUser) -> AppResult<Json<Value>> {
    let shell = shell(&state)?;
    if !shell.has_pin() {
        return Err(AppError::BadRequest("Set a PIN first".into()));
    }
    shell.lock();
    Ok(Json(json!({"ok": true})))
}

async fn active(State(state): State<AppState>, _: AuthUser) -> AppResult<Json<Value>> {
    shell(&state)?.active();
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct BadgeInput {
    count: u32,
}

async fn badge(
    State(state): State<AppState>,
    _: AuthUser,
    Json(input): Json<BadgeInput>,
) -> AppResult<Json<Value>> {
    shell(&state)?.badge(input.count);
    Ok(Json(json!({"ok": true})))
}

async fn reveal(State(state): State<AppState>, _: AuthUser) -> AppResult<Json<Value>> {
    shell(&state)?.reveal_download();
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct PrintInput {
    html: String,
}

async fn print(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Json(input): Json<PrintInput>,
) -> AppResult<Json<Value>> {
    let id = state.put_ceremony(Ceremony::DesktopPrint { user_id: user.id, html: input.html });
    shell(&state)?.print(&format!("/api/desktop/print/{id}"));
    Ok(Json(json!({"ok": true})))
}

async fn print_page(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<String>,
) -> AppResult<Response> {
    let Some(Ceremony::DesktopPrint { user_id, html }) = state.take_ceremony(&id) else {
        return Err(AppError::NotFound);
    };
    if user_id != user.id {
        return Err(AppError::NotFound);
    }
    let mut res = Html(html).into_response();
    // a mail is on this page: whatever it contains, no script runs with our cookie
    res.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("script-src 'none'; object-src 'none'; frame-src 'none'; form-action 'none'"),
    );
    Ok(res)
}

/// A small page for the browser tab that is left over after signing in.
pub fn page(text: &str) -> String {
    format!(
        r#"<!doctype html><html><head><meta charset="utf-8"><title>PeltyMail</title><meta name="color-scheme" content="light dark"><style>body{{display:grid;place-items:center;height:100vh;margin:0;font:17px -apple-system,"Segoe UI",system-ui,sans-serif}}</style></head><body><p>{text}</p></body></html>"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Fake {
        shown: Mutex<Vec<String>>,
        opened: Mutex<Vec<String>>,
    }
    impl Shell for Fake {
        fn notify(&self, n: Notice) {
            self.shown.lock().unwrap().push(format!("{}|{}|{}", n.title, n.body, n.url));
        }
        fn open_url(&self, url: &str) {
            self.opened.lock().unwrap().push(url.into());
        }
        fn show(&self, _: Option<&str>) {}
        fn print(&self, _: &str) {}
        fn badge(&self, _: u32) {}
        fn autostart(&self) -> bool {
            false
        }
        fn set_autostart(&self, _: bool) -> Result<(), String> {
            Ok(())
        }
        fn notifications_changed(&self, _: bool) {}
        fn reveal_download(&self) {}
        fn prefs(&self) -> Prefs {
            Prefs::default()
        }
        fn save_prefs(&self, _: Prefs) -> Result<(), String> {
            Ok(())
        }
        fn has_pin(&self) -> bool {
            false
        }
        fn set_pin(&self, _: Option<&str>, _: Option<&str>, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn lock(&self) {}
        fn active(&self) {}
        fn mail_app(&self) -> Option<bool> {
            None
        }
        fn make_mail_app(&self) -> Result<(), String> {
            Ok(())
        }
        fn reopen(&self, _: &str) {}
        fn updates(&self) -> Value {
            Value::Null
        }
        fn check_updates(&self) {}
        fn install_update(&self) -> Result<(), String> {
            Ok(())
        }
    }

    #[cfg(feature = "cipher")]
    #[tokio::test]
    async fn the_database_file_is_encrypted_also_an_old_one() {
        use base64::{Engine, engine::general_purpose::STANDARD};
        use sea_orm::{ConnectionTrait, Database};
        use sea_orm_migration::MigratorTrait;
        let dir = std::env::temp_dir().join(format!("pelty o'cipher {}", uuid::Uuid::new_v4()));
        let cfg = |key: [u8; 32]| {
            Config::desktop(dir.clone(), dir.join("web"), 1, Some(STANDARD.encode(key))).unwrap()
        };
        // what an earlier version left behind, with the full text index
        let db = Database::connect(cfg([1; 32]).database_url).await.unwrap();
        crate::migration::Migrator::up(&db, None).await.unwrap();
        db.execute_unprepared("INSERT INTO settings (key, value) VALUES ('k', 'findable words')").await.unwrap();
        db.close().await.unwrap();
        let file = dir.join("peltymail.db");
        assert!(std::fs::read(&file).unwrap().starts_with(b"SQLite format 3"));

        for _ in 0..2 {
            let state = crate::boot(cfg([1; 32]), Some(Arc::new(Fake::default()))).await.unwrap();
            let kept = Setting::find_by_id("k".to_string()).one(&state.db).await.unwrap().unwrap();
            assert_eq!(kept.value, "findable words");
            state.db.execute_unprepared("SELECT count(*) FROM message_fts").await.unwrap();
            state.db.close_by_ref().await.unwrap();
        }
        for f in std::fs::read_dir(&dir).unwrap().flatten().filter(|f| f.path().is_file()) {
            let raw = std::fs::read(f.path()).unwrap();
            assert!(!raw.starts_with(b"SQLite format 3"));
            assert!(!raw.windows(14).any(|w| w == b"findable words"), "{:?}", f.path());
        }
        // another key does not open it
        assert!(crate::boot(cfg([2; 32]), Some(Arc::new(Fake::default()))).await.is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn only_the_apps_own_window_gets_in() {
        // a space and a % in the path, like "Application Support"
        let dir = std::env::temp_dir().join(format!("pelty desk 100% {}", uuid::Uuid::new_v4()));
        let fake = Arc::new(Fake::default());
        let opts = || Options {
            data_dir: dir.clone(),
            web_dir: dir.join("web"),
            user_name: "Ana".into(),
            secret_key: Some(base64::Engine::encode(&base64::engine::general_purpose::STANDARD, [7u8; 32])),
            shell: fake.clone(),
        };
        let h = start(opts()).await.unwrap();
        assert!(dir.join("peltymail.db").exists());
        let http = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();
        let base = format!("http://127.0.0.1:{}", h.port);

        // nobody gets in without the key, not even through setup or registration
        let code = |r: reqwest::Response| r.status().as_u16();
        assert_eq!(code(http.get(format!("{base}/api/auth/me")).send().await.unwrap()), 401);
        assert_eq!(code(http.get(format!("{base}/api/desktop")).send().await.unwrap()), 401);
        for path in ["setup", "auth/register"] {
            let r = http
                .post(format!("{base}/api/{path}"))
                .json(&json!({"name": "X", "email": "x@example.test", "password": "long enough 123"}))
                .send()
                .await
                .unwrap();
            assert_eq!(code(r), 403, "{path}");
        }
        // another host name that points here (DNS rebinding)
        let r = http.get(format!("{base}/api/setup/status")).header("host", "evil.test").send().await.unwrap();
        assert_eq!(code(r), 403);

        // the key works once
        let url = h.enter_url("/settings").replace("localhost", "127.0.0.1");
        let r = http.get(&url).send().await.unwrap();
        assert_eq!(r.status().as_u16(), 303);
        assert_eq!(r.headers()["location"], "/settings");
        let cookie = r.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_string();
        assert_eq!(code(http.get(&url).send().await.unwrap()), 401);

        let get = |p: &str| http.get(format!("{base}/api/{p}")).header("cookie", &cookie).send();
        let me: Value = get("auth/me").await.unwrap().json().await.unwrap();

        // the page's own copy of the mail
        let cache = async |host: &str, steps: Value| {
            let host = format!("{host}:{}", h.port);
            http.post(format!("{base}/api/desktop/cache")).header("cookie", &cookie).header("host", host).json(&steps).send().await.unwrap()
        };
        let put = |k: &str, v: i32| json!({"op": "put", "store": "details", "key": k, "value": {"n": v}});
        let r = cache("localhost", json!([put("1|A|1", 1), put("1|A|2", 2), put("1|A|2", 3), put("1|B|1", 4)])).await;
        assert_eq!(code(r), 200);
        let r: Value = cache("localhost", json!([
            {"op": "get", "store": "details", "key": "1|A|2"},
            {"op": "get", "store": "meta", "key": "1|A|2"},
            {"op": "keys", "store": "details", "from": "1|A|", "to": "1|A|\u{ffff}"},
            {"op": "delete", "store": "details", "key": "1|A|1"},
            {"op": "values", "store": "details", "from": null, "to": null},
            {"op": "clear", "store": "details"},
            {"op": "count", "store": "details"},
        ])).await.json().await.unwrap();
        assert_eq!(r, json!([{"n": 3}, null, ["1|A|1", "1|A|2"], null, [{"n": 3}, {"n": 4}], null, 0]));
        // where a server's pages would be
        assert_eq!(code(cache("127.0.0.1", json!([])).await), 404);
        assert_eq!(code(http.post(format!("{base}/api/desktop/cache")).json(&json!([])).send().await.unwrap()), 401);
        assert_eq!((me["name"].as_str(), me["is_admin"].as_bool()), (Some("Ana"), Some(false)));

        // notifications go to the computer, until they are switched off
        let test = || http.post(format!("{base}/api/push/test")).header("cookie", &cookie).send();
        let r: Value = test().await.unwrap().json().await.unwrap();
        assert_eq!(r["delivered"], 1);
        for _ in 0..50 {
            if !fake.shown.lock().unwrap().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(fake.shown.lock().unwrap().len(), 1);
        h.set_notifications(false).await.unwrap();
        let r: Value = test().await.unwrap().json().await.unwrap();
        assert_eq!((r["delivered"].as_u64(), fake.shown.lock().unwrap().len()), (Some(0), 1));

        // a second start keeps the user and drops the old windows' sessions
        let again = start(opts()).await.unwrap();
        assert_eq!(again.user_id, h.user_id);
        assert_eq!(code(get("auth/me").await.unwrap()), 401);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Connects to a real server in the same process, the way the browser would do it.
    #[tokio::test]
    async fn works_with_a_server_and_comes_back() {
        let dir = std::env::temp_dir().join(format!("pelty-remote-{}", uuid::Uuid::new_v4()));
        let page = |name: &str| {
            let web = dir.join(name).join("web");
            std::fs::create_dir_all(&web).unwrap();
            std::fs::write(web.join("index.html"), format!("page of {name}")).unwrap();
            web
        };
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let key = || Some("AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=".to_string());

        // the server
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let sport = listener.local_addr().unwrap().port();
        let mut cfg = Config::desktop(dir.join("server"), page("server"), sport, key()).unwrap();
        cfg.desktop = false;
        let remote = crate::boot(cfg, None).await.unwrap();
        let app = crate::routes::router(remote.clone());
        let serving = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let sbase = format!("http://localhost:{sport}");
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(20))
            .build()
            .unwrap();
        let cookie_of = |r: &reqwest::Response| {
            r.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_string()
        };
        let r = http
            .post(format!("{sbase}/api/setup"))
            .json(&json!({"name": "Bo", "email": "bo@example.test", "password": "long enough 123"}))
            .send()
            .await
            .unwrap();
        assert!(r.status().is_success(), "{}", r.text().await.unwrap());
        let browser = cookie_of(&r);

        // the app
        let fake = Arc::new(Fake::default());
        let h = start(Options {
            data_dir: dir.join("app"),
            web_dir: page("app"),
            user_name: "Ana".into(),
            secret_key: key(),
            shell: fake.clone(),
        })
        .await
        .unwrap();
        let enter = async || {
            let r = http.get(h.enter_url("/")).send().await.unwrap();
            cookie_of(&r)
        };
        let window = enter().await;
        let old_origin = h.origin();
        let r = http
            .post(format!("{old_origin}/api/desktop/server"))
            .header("cookie", &window)
            .json(&json!({"url": sbase}))
            .send()
            .await
            .unwrap();
        assert!(r.status().is_success(), "{}", r.text().await.unwrap());

        // the browser
        let opened = url::Url::parse(fake.opened.lock().unwrap().last().unwrap()).unwrap();
        assert_eq!(opened.path(), "/connect-app");
        let q: std::collections::HashMap<_, _> = opened.query_pairs().into_owned().collect();
        let allow = || http.post(format!("{sbase}/api/auth/app")).json(&json!({"challenge": q["challenge"]}));
        assert_eq!(allow().send().await.unwrap().status(), 401);
        let r: Value = allow().header("cookie", &browser).send().await.unwrap().json().await.unwrap();
        // a stolen code is worth nothing without the verifier
        let other: Value = allow().header("cookie", &browser).send().await.unwrap().json().await.unwrap();
        let r2 = http
            .post(format!("{sbase}/api/auth/app/token"))
            .json(&json!({"code": other["code"], "verifier": "guess"}))
            .send()
            .await
            .unwrap();
        assert_eq!(r2.status(), 401);
        let done = format!(
            "http://127.0.0.1:{}/api/desktop/server/done?state={}&code={}",
            q["port"], q["state"], r["code"].as_str().unwrap()
        );
        let text = http.get(&done).send().await.unwrap().text().await.unwrap();
        assert!(text.contains("Connected."), "{text}");
        assert!(!http.get(&done).send().await.unwrap().text().await.unwrap().contains("Connected."));

        // now the window shows the server, on another origin; the old window is signed out
        let base = h.origin();
        assert_ne!(base, old_origin);
        let me = async |base: &str, cookie: &str| {
            let r = http.get(format!("{base}/api/auth/me")).header("cookie", cookie).send().await.unwrap();
            (r.status().as_u16(), r.headers().contains_key("set-cookie"), r.json::<Value>().await.unwrap_or_default())
        };
        assert_eq!(me(&base, &window).await.0, 401);
        assert_eq!(me(&old_origin, &window).await.0, 401);
        let window = enter().await;
        let (status, leaks, who) = me(&base, &window).await;
        assert_eq!((status, leaks, who["name"].as_str()), (200, false, Some("Bo")));
        assert_eq!(http.get(format!("{base}/settings")).send().await.unwrap().text().await.unwrap(), "page of server");
        let desk = async |base: &str, cookie: &str| -> Value {
            http.get(format!("{base}/api/desktop")).header("cookie", cookie).send().await.unwrap().json().await.unwrap()
        };
        assert_eq!(desk(&base, &window).await["server"]["email"], "bo@example.test");
        // another page on this computer cannot change anything
        let r = http
            .put(format!("{base}/api/prefs"))
            .header("cookie", &window)
            .header("origin", "http://127.0.0.1:3000")
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 403);

        // the server's notifications show up here
        let mut shown = 0;
        for _ in 0..50 {
            let r = http.post(format!("{base}/api/push/test")).header("cookie", &window).send().await.unwrap();
            assert!(r.status().is_success());
            tokio::time::sleep(Duration::from_millis(100)).await;
            shown = fake.shown.lock().unwrap().len();
            if shown > 0 {
                break;
            }
        }
        assert!(shown > 0);

        // what arrives while we are not listening comes later, all of it as one
        if let Some(task) = h.state.remote.stop_watching() {
            task.abort();
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        fake.shown.lock().unwrap().clear();
        for i in 0..5 {
            let notice = json!({"title": format!("P{i}"), "from": "p@example.test", "body": "x", "to": "bo@example.test"});
            remote.push.notify_apps(1, &notice);
        }
        crate::remote::watch(&h.state);
        for _ in 0..50 {
            if !fake.shown.lock().unwrap().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        assert_eq!(*fake.shown.lock().unwrap(), ["5 new messages|From P0, P1, P2 and 2 others|/mail/all/INBOX"]);
        // a mailbox that is not ours, or not there, is never new
        let check = [crate::notices::Check { account_id: 99, folder: "INBOX".into(), uid: 1, at: None }];
        assert_eq!(h.state.remote.link().unwrap().still_new(&check).await.unwrap(), [false]);
        // a button that fails says so, and keeps what was typed
        fake.shown.lock().unwrap().clear();
        let mail = MailRef { account_id: 99, folder: "INBOX".into(), uid: 7, server: h.server() };
        h.act(&mail, MailAction::Reply("Da, vin & eu".into())).await;
        let said = fake.shown.lock().unwrap().pop().unwrap();
        assert!(said.starts_with("Your reply was not sent|") && said.ends_with("|/mail/99/INBOX/7#reply=Da%2C%20vin%20%26%20eu"), "{said}");
        // from another server: must not touch a mail of the same number on this one
        h.act(&MailRef { server: Some("https://other.test".into()), ..mail }, MailAction::Archive).await;
        assert!(fake.shown.lock().unwrap().pop().unwrap().contains("no longer connected"));

        // both at once: the window goes to this computer's mailboxes and back
        assert!(h.look_at(Place::Here, "/").await && !h.look_at(Place::Here, "/").await);
        assert_eq!(h.origin(), old_origin);
        assert_eq!(me(&base, &window).await.0, 401);
        let local = enter().await;
        assert_eq!(me(&old_origin, &local).await.2["name"], "Ana");
        assert_eq!(desk(&old_origin, &local).await["server"]["email"], "bo@example.test");
        assert!(h.look_at(Place::Server, "/").await);
        assert_eq!(me(&old_origin, &local).await.0, 401);
        let window = enter().await;
        assert_eq!(me(&base, &window).await.2["name"], "Bo");

        // server gone: our own page, and an error the page understands
        serving.abort();
        let _ = serving.await;
        // open connections outlive the listener, so point at a port nobody has
        let link = h.state.remote.link().unwrap();
        let mut dead = serde_json::to_value(&*link).unwrap();
        dead["origin"] = json!("http://127.0.0.1:1");
        h.state.remote.set(Some(serde_json::from_value(dead).unwrap()));
        assert_eq!(http.get(&base).send().await.unwrap().text().await.unwrap(), "page of app");
        assert_eq!(me(&base, &window).await.0, 502);

        // notes written now are kept, sealed, also for the next window
        let url = |b: &str| format!("{b}/api/desktop/unsent-notes");
        let r = http.put(url(&base)).header("cookie", &window).json(&json!([{"title": "Later"}])).send().await.unwrap();
        assert!(r.status().is_success());
        let window = enter().await;
        let kept = http.get(url(&base)).header("cookie", &window).send().await.unwrap().json::<Value>().await.unwrap();
        assert_eq!(kept[0]["title"], "Later");
        assert_eq!(http.get(url(&base)).send().await.unwrap().status(), 401);
        assert!(h.state.get_setting(UNSENT_NOTES).await.unwrap().starts_with("v1:"));

        // back to this computer
        let r = http.delete(format!("{base}/api/desktop/server")).header("cookie", &window).send().await.unwrap();
        assert!(r.status().is_success());
        for _ in 0..50 {
            if h.server().is_none() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(h.origin(), old_origin);
        let window = enter().await;
        assert_eq!(me(&old_origin, &window).await.2["name"], "Ana");
        assert!(desk(&old_origin, &window).await["server"].is_null());
        assert!(h.state.get_setting(UNSENT_NOTES).await.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn notices_carry_address_and_target() {
        let n = notice(&json!({"title": "Ana", "body": "Hi", "to": "shop@example.test", "more": 3, "url": "/mail/1/INBOX/7"}));
        assert_eq!(n.body, "Hi\n→ shop@example.test\n+3 more");
        assert_eq!(n.url, "/mail/1/INBOX/7");
        assert_eq!(notice(&json!({"title": "x", "url": "https://evil.test"})).url, "/");
    }
}
