use axum::{
    extract::{FromRequestParts, OptionalFromRequestParts},
    http::{HeaderMap, request::Parts},
};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use chrono::{Duration, Utc};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, IntoActiveModel, PaginatorTrait,
    QueryFilter,
};

use crate::{
    crypto,
    entities::{Passkey, Session, User, passkey, session, user},
    error::{AppError, AppResult},
    state::AppState,
};

pub const COOKIE: &str = "peltymail_session";
const SESSION_DAYS: i64 = 30;
const LAST_SEEN_TOUCH_SECS: i64 = 120;

pub struct AuthUser {
    pub user: user::Model,
    pub session_id: i32,
    /// `None` = browser session (full access). `Some` = API key scopes.
    pub scopes: Option<Vec<String>>,
}

impl AuthUser {
    pub fn has_scope(&self, need: &str) -> bool {
        match &self.scopes {
            None => true,
            Some(s) => s.iter().any(|x| x == need),
        }
    }

    pub fn require_scope(&self, need: &str) -> AppResult<()> {
        if self.has_scope(need) {
            Ok(())
        } else {
            Err(AppError::Forbidden(format!(
                "this API key is missing the \"{need}\" scope"
            )))
        }
    }
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        if let Some(key) = extract_api_key(&parts.headers) {
            let auth = api_key_user(parts, state, key.trim()).await?;
            enforce_2fa_gate(parts, state, &auth).await?;
            return Ok(auth);
        }
        let jar = CookieJar::from_headers(&parts.headers);
        let token = jar
            .get(COOKIE)
            .map(|c| c.value().to_string())
            .ok_or(AppError::Unauthorized)?;
        let hash = crypto::digest_token(&token);
        let sess = Session::find()
            .filter(session::Column::TokenHash.eq(hash))
            .one(&state.db)
            .await?
            .ok_or(AppError::Unauthorized)?;
        if sess.expires_at < Utc::now() {
            let _ = Session::delete_by_id(sess.id).exec(&state.db).await;
            return Err(AppError::Unauthorized);
        }
        touch_session(state, &sess, client_ip(&parts.headers)).await;
        let user = User::find_by_id(sess.user_id)
            .one(&state.db)
            .await?
            .ok_or(AppError::Unauthorized)?;
        let auth = AuthUser {
            user,
            session_id: sess.id,
            scopes: None,
        };
        enforce_2fa_gate(parts, state, &auth).await?;
        Ok(auth)
    }
}

impl OptionalFromRequestParts<AppState> for AuthUser {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Option<Self>, Self::Rejection> {
        match <AuthUser as FromRequestParts<AppState>>::from_request_parts(parts, state).await {
            Ok(u) => Ok(Some(u)),
            Err(AppError::Unauthorized) => Ok(None),
            Err(e) => Err(e),
        }
    }
}

/// Bearer, `X-Api-Key`, or `api-key` — ChatGPT Custom GPT Actions use X-Api-Key.
fn extract_api_key(headers: &HeaderMap) -> Option<&str> {
    if let Some(key) = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
    {
        return Some(key);
    }
    for name in ["x-api-key", "api-key"] {
        if let Some(key) = headers.get(name).and_then(|v| v.to_str().ok()) {
            let key = key.trim();
            if !key.is_empty() {
                return Some(key);
            }
        }
    }
    None
}

/// Scope a request needs when made with an API key (None = not allowed with keys).
/// `"mcp"` means any valid key may hit the endpoint; tools enforce scopes themselves.
pub fn required_scope(method: &axum::http::Method, path: &str) -> Option<&'static str> {
    let p = path.strip_prefix("/api/v1")?;
    if method == axum::http::Method::POST && p == "/mcp" {
        return Some("mcp");
    }
    if method == axum::http::Method::GET {
        return Some("read");
    }
    if method == axum::http::Method::POST && (p == "/send" || p.starts_with("/outbox/")) {
        return Some("send");
    }
    if method == axum::http::Method::POST
        && p.starts_with("/accounts/")
        && (p.ends_with("/actions") || p.ends_with("/snooze"))
    {
        return Some("write");
    }
    None
}

async fn api_key_user(parts: &Parts, state: &AppState, key: &str) -> Result<AuthUser, AppError> {
    use crate::entities::{ApiKey, api_key};
    if !key.starts_with("pm_") {
        return Err(AppError::Unauthorized);
    }
    let path = parts
        .extensions
        .get::<axum::extract::OriginalUri>()
        .map(|u| u.0.path().to_string())
        .unwrap_or_else(|| parts.uri.path().to_string());
    let row = ApiKey::find()
        .filter(api_key::Column::Hash.eq(crypto::digest_token(key)))
        .one(&state.db)
        .await?
        .ok_or(AppError::Unauthorized)?;
    let need = required_scope(&parts.method, &path).ok_or_else(|| {
        AppError::Forbidden(
            "API keys only work on /api/v1 (see the API docs in Settings → API keys)".into(),
        )
    })?;
    let scopes: Vec<String> = row
        .scopes
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    if need != "mcp" && !scopes.iter().any(|s| s == need) {
        return Err(AppError::Forbidden(format!(
            "this API key is missing the \"{need}\" scope"
        )));
    }
    let user = User::find_by_id(row.user_id)
        .one(&state.db)
        .await?
        .ok_or(AppError::Unauthorized)?;
    let now = Utc::now().timestamp();
    if row.last_used.is_none_or(|t| now - t > 60) {
        let mut am = sea_orm::IntoActiveModel::into_active_model(row);
        am.last_used = sea_orm::ActiveValue::Set(Some(now));
        let _ = sea_orm::ActiveModelTrait::update(am, &state.db).await;
    }
    Ok(AuthUser {
        user,
        session_id: 0,
        scopes: Some(scopes),
    })
}

pub struct AdminUser(pub user::Model);

impl FromRequestParts<AppState> for AdminUser {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let u = <AuthUser as FromRequestParts<AppState>>::from_request_parts(parts, state).await?;
        let path = parts.extensions.get::<axum::extract::OriginalUri>()
            .map(|uri| uri.0.path()).unwrap_or(parts.uri.path());
        let read = matches!(parts.method.as_str(), "GET" | "HEAD");
        let is_settings = path.strip_prefix("/api").unwrap_or(path).trim_end_matches('/') == "/admin/settings";
        if is_settings && crate::rbac::permissions(&state.db, &u.user).await?.iter().any(|p| p == "branding.manage") {
            // Shared settings payloads are checked field-by-field by the update handler.
        } else {
            crate::rbac::require(&state.db, &u.user, crate::rbac::required(path, read)).await?;
        }
        // Delegated administrators cannot change credentials, sessions or profiles of privileged users.
        if !read && !u.user.is_admin {
            let path = path.strip_prefix("/api").unwrap_or(path);
            if let Some(id) = path.strip_prefix("/admin/invites/").and_then(|p| p.split('/').next()).and_then(|s| s.parse::<i32>().ok()) {
                let invitation = crate::entities::Invite::find_by_id(id).one(&state.db).await?.ok_or(AppError::NotFound)?;
                if invitation.is_admin {
                    return Err(AppError::Forbidden("only administrators can manage administrator invitations".into()));
                }
            }
            if let Some(id) = path.strip_prefix("/admin/users/").and_then(|p| p.split('/').next()).and_then(|s| s.parse::<i32>().ok()) {
                let target = User::find_by_id(id).one(&state.db).await?.ok_or(AppError::NotFound)?;
                if target.is_admin || target.admin_role != "member" {
                    return Err(AppError::Forbidden("only an administrator can modify privileged accounts".into()));
                }
            }
        }
        Ok(AdminUser(u.user))
    }
}

pub fn client_ip(headers: &HeaderMap) -> Option<String> {
    headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(',').next())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            headers
                .get("x-real-ip")
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
}

async fn touch_session(state: &AppState, sess: &session::Model, ip: Option<String>) {
    let now = Utc::now();
    let stale = sess
        .last_seen_at
        .is_none_or(|t| (now - t).num_seconds() >= LAST_SEEN_TOUCH_SECS);
    let ip_changed = ip
        .as_ref()
        .is_some_and(|new| sess.ip.as_ref() != Some(new));
    if !stale && !ip_changed {
        return;
    }
    let mut am = sess.clone().into_active_model();
    am.last_seen_at = Set(Some(now));
    if let Some(ip) = ip {
        am.ip = Set(Some(ip.chars().take(64).collect()));
    }
    let _ = am.update(&state.db).await;
}

/// Creates a session row and returns the cookie to set.
pub async fn start_session(
    state: &AppState,
    user_id: i32,
    user_agent: Option<String>,
    ip: Option<String>,
) -> AppResult<Cookie<'static>> {
    let token = crypto::random_token();
    let now = Utc::now();
    session::ActiveModel {
        user_id: Set(user_id),
        token_hash: Set(crypto::digest_token(&token)),
        user_agent: Set(user_agent.map(|u| u.chars().take(250).collect())),
        created_at: Set(now),
        expires_at: Set(now + Duration::days(SESSION_DAYS)),
        last_seen_at: Set(Some(now)),
        ip: Set(ip.map(|i| i.chars().take(64).collect())),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;

    Ok(Cookie::build((COOKIE, token))
        .path("/")
        .http_only(true)
        .secure(state.cfg.secure_cookies())
        .same_site(SameSite::Lax)
        .max_age(time_days(SESSION_DAYS))
        .build())
}

pub fn clear_cookie(state: &AppState) -> Cookie<'static> {
    Cookie::build((COOKIE, ""))
        .path("/")
        .http_only(true)
        .secure(state.cfg.secure_cookies())
        .same_site(SameSite::Lax)
        .max_age(time_days(0))
        .build()
}

fn time_days(d: i64) -> time::Duration {
    time::Duration::days(d)
}

pub async fn user_has_passkey(state: &AppState, user_id: i32) -> AppResult<bool> {
    Ok(Passkey::find()
        .filter(passkey::Column::UserId.eq(user_id))
        .count(&state.db)
        .await?
        > 0)
}

pub async fn require_2fa_enabled(state: &AppState) -> bool {
    state.get_setting("require_2fa").await.as_deref() == Some("true")
}

pub async fn user_needs_2fa_setup(state: &AppState, user: &user::Model) -> AppResult<bool> {
    if !require_2fa_enabled(state).await {
        return Ok(false);
    }
    if user.totp_enabled {
        return Ok(false);
    }
    Ok(!user_has_passkey(state, user.id).await?)
}

fn path_allowed_during_2fa_setup(path: &str) -> bool {
    let p = path
        .strip_prefix("/api")
        .unwrap_or(path)
        .trim_end_matches('/');
    matches!(
        p,
        "/auth/me"
            | "/auth/logout"
            | "/auth/sessions"
            | "/auth/sessions/revoke-others"
            | "/auth/sessions/revoke-all"
            | "/auth/2fa/setup/start"
            | "/auth/2fa/setup/confirm"
            | "/auth/2fa/disable"
            | "/auth/2fa/backup-codes"
            | "/auth/logins"
            | "/passkeys"
            | "/passkeys/register/start"
            | "/passkeys/register/finish"
            | "/prefs"
            | "/me/avatar"
            | "/me/background"
            | "/avatar"
            | "/admin/settings"
            | "/admin/users"
            | "/admin/overview"
            | "/admin/sync"
            | "/admin/invites"
            | "/push/key"
            | "/events"
    ) || p.starts_with("/auth/sessions/")
        || p.starts_with("/auth/logins/")
        || p.starts_with("/passkeys/")
        || p.starts_with("/admin/")
}

async fn enforce_2fa_gate(
    parts: &Parts,
    state: &AppState,
    auth: &AuthUser,
) -> AppResult<()> {
    if !user_needs_2fa_setup(state, &auth.user).await? {
        return Ok(());
    }
    let path = parts
        .extensions
        .get::<axum::extract::OriginalUri>()
        .map(|u| u.0.path().to_string())
        .unwrap_or_else(|| parts.uri.path().to_string());
    if path_allowed_during_2fa_setup(&path) {
        return Ok(());
    }
    Err(AppError::Forbidden(
        "set up two-factor authentication in Settings → Security".into(),
    ))
}
