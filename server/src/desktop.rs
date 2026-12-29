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
    http::{HeaderValue, StatusCode, header},
    middleware::Next,
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
};
use axum_extra::extract::CookieJar;
use chrono::Utc;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter,
    QueryOrder,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    auth::{self, AuthUser},
    config::Config,
    entities::{Session, Setting, User, session, user},
    error::{AppError, AppResult},
    state::{AppState, Ceremony},
};

/// The local user's address. Never used for mail and not shown in the app.
const LOCAL_USER: &str = "me@this-device.localhost";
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
    /// Unread count on the icon.
    pub badge: bool,
    /// With a PIN: lock after this many minutes without use, 0 is never.
    pub lock_after: u32,
}

impl Default for Prefs {
    fn default() -> Self {
        Self { keep_running: true, start_hidden: true, preview: true, sound: true, badge: true, lock_after: 0 }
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
    /// Someone is using the window.
    fn active(&self);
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
    let port = listener.local_addr()?.port();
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

/// The port is part of what the web view files its storage under, so keep the same one.
async fn bind(data_dir: &std::path::Path) -> Result<tokio::net::TcpListener> {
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
            state.idle.start_all(&state).await;
        }
    }
}

impl Handle {
    pub fn origin(&self) -> String {
        format!("http://localhost:{}", self.port)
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

    /// Signs every window out. Mail keeps arriving.
    pub async fn sign_out_windows(&self) -> Result<()> {
        Session::delete_many()
            .filter(session::Column::UserId.eq(self.user_id))
            .exec(&self.state.db)
            .await?;
        Ok(())
    }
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

async fn notifications_on(db: &DatabaseConnection) -> bool {
    !matches!(Setting::find_by_id(NOTIFY_KEY.to_string()).one(db).await, Ok(Some(s)) if s.value == "off")
}

/// Shows a push payload as a notification of this computer. Returns how many were shown.
pub async fn notify(shell: &dyn Shell, db: &DatabaseConnection, payload: &Value) -> usize {
    if !notifications_on(db).await {
        return 0;
    }
    let prefs = shell.prefs();
    let mut n = notice(payload);
    n.sound = prefs.sound;
    if !prefs.preview {
        n.hide_content();
    }
    shell.notify(n);
    1
}

impl Notice {
    /// Says that there is something, not what.
    pub fn hide_content(&mut self) {
        self.title = "PeltyMail".into();
        self.body = "You have a new notification".into();
    }
}

fn notice(payload: &Value) -> Notice {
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
        .route("/desktop/lock", post(lock))
        .route("/desktop/active", post(active))
        .route("/desktop/print", post(print).layer(DefaultBodyLimit::max(40 * 1024 * 1024)))
        .route("/desktop/print/{id}", get(print_page))
}

/// Refuses requests that were not addressed to this server by its own name.
pub async fn guard(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let port = state.cfg.public_url.port().unwrap_or(80);
    let host = req.headers().get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or("");
    if host == format!("localhost:{port}") || host == format!("127.0.0.1:{port}") {
        next.run(req).await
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
        "version": env!("CARGO_PKG_VERSION"),
    })))
}

#[derive(Deserialize)]
struct SettingsInput {
    notifications: Option<bool>,
    autostart: Option<bool>,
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
    tokio::task::spawn_blocking(move || {
        shell.set_pin(input.current.as_deref(), input.pin.as_deref(), &input.page)
    })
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
        assert_eq!((me["name"].as_str(), me["is_admin"].as_bool()), (Some("Ana"), Some(false)));

        // notifications go to the computer, until they are switched off
        let test = || http.post(format!("{base}/api/push/test")).header("cookie", &cookie).send();
        let r: Value = test().await.unwrap().json().await.unwrap();
        assert_eq!(r["delivered"], 1);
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

    #[test]
    fn notices_carry_address_and_target() {
        let n = notice(&json!({"title": "Ana", "body": "Hi", "to": "shop@example.test", "more": 3, "url": "/mail/1/INBOX/7"}));
        assert_eq!(n.body, "Hi\n→ shop@example.test\n+3 more");
        assert_eq!(n.url, "/mail/1/INBOX/7");
        assert_eq!(notice(&json!({"title": "x", "url": "https://evil.test"})).url, "/");
    }
}
