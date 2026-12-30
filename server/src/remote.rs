//! The desktop app working with a PeltyMail server instead of the mailboxes on this computer.
//!
//! The window still talks to the local port. Everything except `/api/desktop` is passed on to
//! the server, with a session that only this process knows. While connected, the window uses
//! `127.0.0.1` instead of `localhost`: for the web view that is another site, so pages of the
//! server never see the cookies or the storage that belong to the local mailboxes. Those keep
//! working meanwhile, and the window can go back and forth between the two.
//!
//! Signing in happens in the normal browser (RFC 8252 with PKCE), so passkeys, SSO and
//! two-factor codes work and the app never sees a password.

use std::{
    net::IpAddr,
    sync::{
        Arc, Mutex, OnceLock, RwLock,
        atomic::{AtomicBool, AtomicI64, Ordering},
    },
    time::Duration,
};

use anyhow::{Context, Result, anyhow, bail};
use axum::{
    Json,
    body::Body,
    extract::{FromRequestParts, Query, Request, State},
    http::{HeaderMap, HeaderName, Method, StatusCode, header},
    middleware::Next,
    response::{Html, IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::task::AbortHandle;
use url::Url;

use crate::{
    auth::{self, AuthUser},
    crypto,
    error::{AppError, AppResult},
    notices::{self, Check, MailRef, Msg},
    state::{AppState, Ceremony},
};

const SETTING: &str = "desktop_server";
const VIEW_SETTING: &str = "desktop_view";
/// As large as the biggest upload the server takes (mail import).
const MAX_BODY: usize = 256 * 1024 * 1024;

/// The server we are signed in to.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Link {
    /// `https://mail.example.org`, no path.
    pub origin: String,
    token: String,
    pub app_name: String,
    pub email: String,
}

#[derive(Default)]
pub struct Remote {
    link: RwLock<Option<Arc<Link>>>,
    notices: Mutex<Option<AbortHandle>>,
    /// Number of the last notification we got from the server.
    seen: AtomicI64,
    /// The window shows the mailboxes on this computer, although there is a server.
    local_view: AtomicBool,
}

impl Remote {
    pub fn link(&self) -> Option<Arc<Link>> {
        self.link.read().unwrap().clone()
    }

    /// The server, if the window shows it.
    pub fn shown(&self) -> Option<Arc<Link>> {
        self.link().filter(|_| !self.local_view.load(Ordering::SeqCst))
    }

    #[cfg(test)]
    pub(crate) fn stop_watching(&self) -> Option<AbortHandle> {
        self.notices.lock().unwrap().take()
    }

    pub(crate) fn set(&self, link: Option<Link>) {
        *self.link.write().unwrap() = link.map(Arc::new);
    }
}

fn client() -> &'static reqwest::Client {
    static HTTP: OnceLock<reqwest::Client> = OnceLock::new();
    HTTP.get_or_init(|| {
        // unlike `crate::http`, this trusts what the computer trusts: many servers at home or in
        // a company have a certificate from an authority of their own
        reqwest::Client::builder()
            .user_agent("PeltyMail desktop")
            .connect_timeout(Duration::from_secs(8))
            // event streams send something every 25 seconds
            .read_timeout(Duration::from_secs(120))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("http client")
    })
}

impl Link {
    fn request(&self, method: Method, path: &str) -> reqwest::RequestBuilder {
        client()
            .request(method, format!("{}{path}", self.origin))
            .header(header::COOKIE, format!("{}={}", auth::COOKIE, self.token))
    }

    /// Sends JSON, for things we do ourselves and not for the window.
    async fn post(&self, path: &str, body: &impl Serialize) -> Result<Value> {
        let ask = self.request(Method::POST, path).timeout(Duration::from_secs(30)).json(body);
        let res = ask.send().await.map_err(|e| anyhow!(e.without_url()).context("Cannot reach your PeltyMail server"))?;
        let status = res.status();
        let answer: Value = res.json().await.unwrap_or_default();
        if !status.is_success() {
            bail!("{}", answer["error"].as_str().unwrap_or("Your PeltyMail server refused this"));
        }
        Ok(answer)
    }

    pub async fn still_new(&self, list: &[Check]) -> Result<Vec<bool>> {
        Ok(serde_json::from_value(self.post("/api/events/notices/check", &list).await?)?)
    }

    pub async fn mail_action(&self, mail: &MailRef, action: &str) -> Result<()> {
        let body = json!({"folder": mail.folder, "uids": [mail.uid], "action": action});
        self.post(&format!("/api/accounts/{}/actions", mail.account_id), &body).await?;
        Ok(())
    }

    pub async fn quick_reply(&self, mail: &MailRef, text: &str) -> Result<()> {
        let body = json!({"folder": mail.folder, "text": text});
        self.post(&format!("/api/accounts/{}/messages/{}/reply", mail.account_id, mail.uid), &body).await?;
        Ok(())
    }
}

/// Reads the stored server, before anything else starts.
pub async fn load(state: &AppState) {
    let Some(stored) = state.get_setting(SETTING).await else { return };
    match state.cipher.decrypt(&stored).and_then(|t| Ok(serde_json::from_str::<Link>(&t)?)) {
        Ok(link) => {
            let seen = state.get_setting(notices::SEEN_KEY).await.and_then(|s| s.parse().ok());
            state.remote.seen.store(seen.unwrap_or(0), Ordering::SeqCst);
            let local = state.get_setting(VIEW_SETTING).await.as_deref() == Some("local");
            state.remote.local_view.store(local, Ordering::SeqCst);
            state.remote.set(Some(link));
            watch(state);
        }
        Err(e) => tracing::warn!("cannot read the stored server: {e:#}"),
    }
}

// ------------------------------------------------------------------ address

/// Unencrypted only where nobody else can listen in: this computer and the local network.
fn plain_http_ok(url: &Url) -> bool {
    match url.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback() || ip.is_private(),
        Some(url::Host::Ipv6(ip)) => IpAddr::V6(ip).is_loopback() || ip.is_unique_local(),
        Some(url::Host::Domain(d)) => {
            !d.contains('.') || [".local", ".lan", ".localhost", ".home.arpa", ".test"].iter().any(|s| d.ends_with(s))
        }
        None => false,
    }
}

fn parse_address(text: &str) -> AppResult<Url> {
    let text = text.trim();
    let full = if text.contains("://") { text.to_string() } else { format!("https://{text}") };
    let url = Url::parse(&full).map_err(|_| AppError::bad("That is not a web address"))?;
    check_address(&url)?;
    Ok(url)
}

fn check_address(url: &Url) -> AppResult<()> {
    match url.scheme() {
        "https" if url.host().is_some() => Ok(()),
        "http" if plain_http_ok(url) => Ok(()),
        "http" => Err(AppError::bad("This server has no encryption. Use its https:// address")),
        _ => Err(AppError::bad("That is not a web address")),
    }
}

/// Makes sure there is a PeltyMail that can sign apps in, and returns its real origin.
async fn probe(address: &Url) -> AppResult<(String, String)> {
    let http = reqwest::Client::builder()
        .user_agent("PeltyMail desktop")
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| AppError::Internal(e.into()))?;
    let url = address.join("/api/setup/status").map_err(|e| AppError::bad(e.to_string()))?;
    let res = http.get(url).send().await.map_err(|e| {
        tracing::info!("cannot reach the server: {:#}", anyhow!(e));
        AppError::upstream("Cannot reach this server. Check the address and your connection")
    })?;
    // it may have sent us on, for example to www.
    let real = res.url().clone();
    check_address(&real)?;
    let status: Value = res.json().await.unwrap_or_default();
    let Some(name) = status["app_name"].as_str() else {
        return Err(AppError::upstream("There is no PeltyMail at this address"));
    };
    if status["app_sign_in"] != true {
        return Err(AppError::upstream("This server is too old for the desktop app. Update it first"));
    }
    Ok((real.origin().ascii_serialization(), name.to_string()))
}

// ------------------------------------------------------------------ connect

#[derive(Deserialize)]
pub struct ConnectInput {
    url: String,
}

/// Opens the browser to sign in. The browser comes back to [`done`].
pub async fn connect(
    State(state): State<AppState>,
    _: AuthUser,
    Json(input): Json<ConnectInput>,
) -> AppResult<Json<Value>> {
    let shell = state.desktop.as_ref().ok_or(AppError::NotFound)?;
    let (origin, app_name) = probe(&parse_address(&input.url)?).await?;
    let verifier = crypto::random_token();
    let challenge = challenge(&verifier);
    let id = state.put_ceremony(Ceremony::DesktopServer { origin: origin.clone(), app_name, verifier });
    let port = state.cfg.public_url.port().unwrap_or(80).to_string();
    let mut url = Url::parse(&origin).map_err(|e| AppError::Internal(e.into()))?;
    url.set_path("/connect-app");
    url.query_pairs_mut()
        .append_pair("port", &port)
        .append_pair("state", &id)
        .append_pair("challenge", &challenge);
    shell.open_url(url.as_str());
    Ok(Json(json!({"ok": true})))
}

pub fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

#[derive(Deserialize)]
pub struct DoneQuery {
    state: String,
    code: Option<String>,
}

/// The browser, after the user allowed or refused. It has no session here; `state` proves that
/// the app asked for this.
pub async fn done(State(state): State<AppState>, Query(q): Query<DoneQuery>) -> Response {
    let text = match state.take_ceremony(&q.state) {
        Some(Ceremony::DesktopServer { origin, app_name, verifier }) => match q.code {
            None => "Not connected. You can close this tab.".to_string(),
            Some(code) => match finish(&state, origin, app_name, &verifier, &code).await {
                Ok(()) => "Connected. You can close this tab and go back to PeltyMail.".to_string(),
                Err(e) => {
                    tracing::warn!("cannot connect to the server: {e:#}");
                    "Could not connect. Please try again from PeltyMail.".to_string()
                }
            },
        },
        _ => "This link expired. Please try again from PeltyMail.".to_string(),
    };
    Html(crate::desktop::page(&text)).into_response()
}

async fn finish(state: &AppState, origin: String, app_name: String, verifier: &str, code: &str) -> Result<()> {
    let res = client()
        .post(format!("{origin}/api/auth/app/token"))
        .timeout(Duration::from_secs(20))
        .json(&json!({"code": code, "verifier": verifier, "system": std::env::consts::OS}))
        .send()
        .await?;
    if !res.status().is_success() {
        bail!("the server answered {}", res.status());
    }
    let answer: Value = res.json().await?;
    let link = Link {
        origin,
        app_name,
        token: answer["token"].as_str().context("no token")?.to_string(),
        email: answer["email"].as_str().unwrap_or_default().to_string(),
    };
    let sealed = state.cipher.encrypt(&serde_json::to_string(&link)?)?;
    let before = state.remote.link();
    state.set_setting(SETTING, &sealed).await?;
    state.remote.set(Some(link));
    state.remote.seen.store(0, Ordering::SeqCst);
    state.push.tell(Msg::Reset);
    set_view(state, false).await?;
    watch(state);
    if let Some(old) = before {
        sign_out(&old).await;
    }
    switch_windows(state, "/").await
}

async fn set_view(state: &AppState, local: bool) -> Result<()> {
    state.remote.local_view.store(local, Ordering::SeqCst);
    state.set_setting(VIEW_SETTING, if local { "local" } else { "server" }).await?;
    Ok(())
}

/// Shows the mailboxes on this computer, or the server, on `page`. False if it does already.
pub async fn look_at(state: &AppState, local: bool, page: &str) -> Result<bool> {
    if state.remote.link().is_none() || state.remote.shown().is_none() == local {
        return Ok(false);
    }
    set_view(state, local).await?;
    switch_windows(state, page).await?;
    Ok(true)
}

#[derive(Deserialize)]
pub struct ViewInput {
    local: bool,
}

pub async fn view(State(state): State<AppState>, _: AuthUser, Json(input): Json<ViewInput>) -> AppResult<Json<Value>> {
    look_at(&state, input.local, "/").await?;
    Ok(Json(json!({"ok": true})))
}

/// Ends the old windows' sessions and opens the window for the other place.
async fn switch_windows(state: &AppState, page: &str) -> Result<()> {
    crate::desktop::end_sessions(&state.db).await?;
    if let Some(shell) = &state.desktop {
        shell.reopen(page);
    }
    Ok(())
}

async fn sign_out(link: &Link) {
    let res = link.request(Method::POST, "/api/auth/logout").timeout(Duration::from_secs(5)).send().await;
    if let Err(e) = res {
        tracing::info!("the server was not told about the sign-out: {}", e.without_url());
    }
}

/// Back to the mailboxes on this computer.
pub async fn disconnect(State(state): State<AppState>, _: AuthUser) -> AppResult<Json<Value>> {
    let Some(link) = state.remote.link() else {
        return Err(AppError::bad("Not connected to a server"));
    };
    state.delete_setting(SETTING).await?;
    state.delete_setting(crate::desktop::UNSENT_NOTES).await?;
    if let Some(task) = state.remote.notices.lock().unwrap().take() {
        task.abort();
    }
    let st = state.clone();
    tokio::spawn(async move {
        sign_out(&link).await;
        st.remote.set(None);
        st.push.tell(Msg::Reset);
        if let Err(e) = switch_windows(&st, "/").await {
            tracing::error!("cannot go back to this computer: {e:#}");
        }
    });
    Ok(Json(json!({"ok": true})))
}

// ------------------------------------------------------------------ notifications

/// (Re)starts listening for the server's notifications.
pub fn watch(state: &AppState) {
    let Some(link) = state.remote.link() else { return };
    let st = state.clone();
    let task = tokio::spawn(async move {
        let mut wait = 2;
        loop {
            match listen(&st, &link).await {
                Ok(true) => wait = 2,
                Ok(false) => {
                    tracing::info!("signed out by the server");
                    return;
                }
                Err(e) => {
                    tracing::info!("no notifications from the server, trying again in {wait}s: {e:#}");
                    tokio::time::sleep(Duration::from_secs(wait)).await;
                    wait = (wait * 2).min(60);
                }
            }
        }
    });
    if let Some(old) = state.remote.notices.lock().unwrap().replace(task.abort_handle()) {
        old.abort();
    }
}

/// Until the stream ends. False when our session is no longer valid.
async fn listen(state: &AppState, link: &Link) -> Result<bool> {
    let mut res = link
        .request(Method::GET, &format!("/api/events/notices?after={}", state.remote.seen.load(Ordering::SeqCst)))
        .header(header::ACCEPT, "text/event-stream")
        .send()
        .await
        .map_err(|e| e.without_url())?;
    if res.status() == StatusCode::UNAUTHORIZED {
        return Ok(false);
    }
    if !res.status().is_success() {
        bail!("the server answered {}", res.status());
    }
    let mut buf = Vec::new();
    // a server that ends the stream right away must not make us ask in a tight loop
    let started = std::time::Instant::now();
    while let Some(chunk) = res.chunk().await.map_err(|e| e.without_url())? {
        buf.extend_from_slice(&chunk);
        for line in take_lines(&mut buf) {
            let Some(data) = line.strip_prefix("data:") else { continue };
            let Ok(payload) = serde_json::from_str::<Value>(data.trim()) else { continue };
            // an older server sends no numbers
            if let Some(seq) = payload["seq"].as_i64() {
                let before = state.remote.seen.fetch_max(seq, Ordering::SeqCst);
                if before >= seq {
                    continue;
                }
            }
            let mut payload = payload;
            payload["server"] = link.origin.clone().into();
            state.push.tell(Msg::Show(payload));
        }
        if buf.len() > 1024 * 1024 {
            bail!("endless line");
        }
    }
    if started.elapsed() < Duration::from_secs(10) {
        bail!("the stream ended at once");
    }
    Ok(true)
}

/// Removes the complete lines from `buf`.
fn take_lines(buf: &mut Vec<u8>) -> Vec<String> {
    let Some(end) = buf.iter().rposition(|b| *b == b'\n') else { return vec![] };
    let done: Vec<u8> = buf.drain(..=end).collect();
    String::from_utf8_lossy(&done).lines().map(str::to_string).collect()
}

// ------------------------------------------------------------------ passing on

/// Sends the window's requests to the server while connected.
pub async fn forward(state: AppState, req: Request, next: Next) -> Response {
    let path = req.uri().path();
    let Some(link) = state.remote.link() else { return next.run(req).await };
    if path == "/api/desktop" || path.starts_with("/api/desktop/") {
        return next.run(req).await;
    }
    let host = req.headers().get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or("");
    if !host.starts_with("127.0.0.1:") {
        // the mailboxes on this computer
        return next.run(req).await;
    }
    if path.starts_with("/api/") {
        return api(&state, &link, req).await.unwrap_or_else(IntoResponse::into_response);
    }

    // The page itself. Files with a hash in their name are the same everywhere, and when the
    // server cannot be reached our own copy of the page shows the mail kept for offline use.
    let ours = path.starts_with("/assets/")
        && !path.contains("..")
        && state.cfg.web_dir.join(path.trim_start_matches('/')).is_file();
    if ours || !matches!(*req.method(), Method::GET | Method::HEAD) {
        return next.run(req).await;
    }
    let target = req.uri().path_and_query().map_or("/", |p| p.as_str());
    // no session here: nothing of this is secret, and nobody proved to be our window
    let ask = client()
        .request(req.method().clone(), format!("{}{target}", link.origin))
        .headers(pick(req.headers(), REQUEST_HEADERS))
        .send();
    match tokio::time::timeout(Duration::from_secs(10), ask).await {
        Ok(Ok(res)) if !res.status().is_server_error() => answer(&link, res, false),
        _ => next.run(req).await,
    }
}

const REQUEST_HEADERS: &[HeaderName] = &[
    header::ACCEPT,
    header::ACCEPT_ENCODING,
    header::ACCEPT_LANGUAGE,
    header::CONTENT_TYPE,
    header::IF_MODIFIED_SINCE,
    header::IF_NONE_MATCH,
    header::RANGE,
];

/// No cookies: the session stays in here.
const RESPONSE_HEADERS: &[HeaderName] = &[
    header::ACCEPT_RANGES,
    header::CACHE_CONTROL,
    header::CONTENT_DISPOSITION,
    header::CONTENT_ENCODING,
    header::CONTENT_LENGTH,
    header::CONTENT_RANGE,
    header::CONTENT_TYPE,
    header::ETAG,
    header::LAST_MODIFIED,
    header::REFERRER_POLICY,
    header::VARY,
    header::X_CONTENT_TYPE_OPTIONS,
    header::X_FRAME_OPTIONS,
];

fn pick(from: &HeaderMap, names: &[HeaderName]) -> HeaderMap {
    let mut out = HeaderMap::new();
    for name in names {
        for v in from.get_all(name) {
            out.append(name.clone(), v.clone());
        }
    }
    out
}

async fn api(state: &AppState, link: &Link, req: Request) -> AppResult<Response> {
    let (mut parts, body) = req.into_parts();
    // only our own window, never another page that found the port
    let user = <AuthUser as FromRequestParts<AppState>>::from_request_parts(&mut parts, state).await?;
    if user.scopes.is_some() {
        return Err(AppError::Unauthorized);
    }
    let own = format!("http://127.0.0.1:{}", state.cfg.public_url.port().unwrap_or(80));
    let from = parts.headers.get(header::ORIGIN).and_then(|o| o.to_str().ok());
    if !matches!(parts.method, Method::GET | Method::HEAD) && from.is_some_and(|o| o != own) {
        return Err(AppError::Forbidden("wrong origin".into()));
    }

    let body = axum::body::to_bytes(body, MAX_BODY).await.map_err(|_| AppError::bad("too large"))?;
    let target = parts.uri.path_and_query().map_or("/", |p| p.as_str());
    let res = link
        .request(parts.method.clone(), target)
        .headers(pick(&parts.headers, REQUEST_HEADERS))
        .body(body)
        .send()
        .await
        .map_err(|e| {
            tracing::info!("the server did not answer: {}", e.without_url());
            AppError::upstream("Cannot reach your PeltyMail server")
        })?;

    // connecting a mailbox: Google and Microsoft refuse to sign in inside an app window
    let path = parts.uri.path();
    if path.starts_with("/api/oauth/") && path.ends_with("/start") && res.status().is_redirection() {
        let to = res.headers().get(header::LOCATION).and_then(|l| l.to_str().ok()).and_then(|l| Url::parse(l).ok());
        if let (Some(to), Some(shell)) = (to.filter(|u| u.scheme() == "https"), &state.desktop) {
            shell.open_url(to.as_str());
        }
        return Ok(StatusCode::NO_CONTENT.into_response());
    }
    Ok(answer(link, res, true))
}

fn answer(link: &Link, res: reqwest::Response, api: bool) -> Response {
    let mut headers = pick(res.headers(), RESPONSE_HEADERS);
    if api && let Some(csp) = res.headers().get(header::CONTENT_SECURITY_POLICY) {
        // on the page itself it would be about the server's own address
        headers.insert(header::CONTENT_SECURITY_POLICY, csp.clone());
    }
    if let Some(to) = res.headers().get(header::LOCATION).and_then(|l| l.to_str().ok()) {
        let to = match to.strip_prefix(&link.origin) {
            Some("") => "/",
            Some(rest) if rest.starts_with('/') => rest,
            _ => to,
        };
        if let Ok(v) = to.parse() {
            headers.insert(header::LOCATION, v);
        }
    }
    let status = res.status();
    let body = futures::stream::try_unfold(res, |mut res| async move {
        Ok::<_, reqwest::Error>(res.chunk().await?.map(|chunk| (chunk, res)))
    });
    let mut out = Response::new(Body::from_stream(body));
    *out.status_mut() = status;
    *out.headers_mut() = headers;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        let origin = |t: &str| parse_address(t).map(|u| u.origin().ascii_serialization()).ok();
        assert_eq!(origin(" mail.example.org/inbox ").as_deref(), Some("https://mail.example.org"));
        assert_eq!(origin("http://192.168.1.5:8080").as_deref(), Some("http://192.168.1.5:8080"));
        assert_eq!(origin("http://localhost:8080").as_deref(), Some("http://localhost:8080"));
        assert_eq!(origin("http://mail.example.org"), None);
        assert_eq!(origin("http://8.8.8.8"), None);
        assert_eq!(origin("file:///etc/passwd"), None);
        assert_eq!(origin(""), None);
    }

    #[test]
    fn lines_across_chunks() {
        let mut buf = b"data: {\"a\"".to_vec();
        assert!(take_lines(&mut buf).is_empty());
        buf.extend_from_slice(b":1}\n\ndata: x");
        assert_eq!(take_lines(&mut buf), ["data: {\"a\":1}", ""]);
        assert_eq!(buf, b"data: x");
    }
}
