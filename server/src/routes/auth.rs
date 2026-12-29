use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, header::USER_AGENT},
};
use axum_extra::extract::CookieJar;
use chrono::Utc;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, IntoActiveModel, PaginatorTrait,
    QueryFilter, QueryOrder,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;

use super::passkeys::guess_device;
use crate::{
    auth::{self, AuthUser},
    crypto,
    entities::{Passkey, Session, User, passkey, session, user},
    error::{AppError, AppResult},
    state::{AppState, Ceremony},
};

#[derive(Serialize)]
pub struct Me {
    pub id: i32,
    pub email: String,
    pub name: String,
    pub is_admin: bool,
    pub admin_role: String,
    pub permissions: Vec<String>,
    pub has_password: bool,
    pub passkeys: u64,
    pub totp_enabled: bool,
    /// Admin turned on require_2fa and this account has neither TOTP nor a passkey.
    pub requires_2fa_setup: bool,
    pub email_verified: bool,
    /// cache-busting version of your picture, if you uploaded one
    pub avatar: Option<i64>,
    pub background: Option<i64>,
}

pub async fn me_of(state: &AppState, u: &user::Model) -> AppResult<Me> {
    let passkeys = Passkey::find()
        .filter(passkey::Column::UserId.eq(u.id))
        .count(&state.db)
        .await?;
    Ok(Me {
        id: u.id,
        email: u.email.clone(),
        name: u.name.clone(),
        is_admin: u.is_admin,
        admin_role: crate::rbac::role(u).to_string(),
        permissions: crate::rbac::permissions(&state.db, u).await?,
        has_password: u.password_hash.is_some(),
        passkeys,
        totp_enabled: u.totp_enabled,
        requires_2fa_setup: auth::user_needs_2fa_setup(state, u).await?,
        email_verified: u.email_verified_at.is_some(),
        avatar: crate::media::version(&crate::media::user_avatar(u.id)),
        background: crate::media::version(&crate::media::background(u.id)),
    })
}

fn ua(h: &HeaderMap) -> Option<String> {
    h.get(USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
}

pub fn validate_email(email: &str) -> AppResult<String> {
    let e = email.trim().to_lowercase();
    match e.split_once('@') {
        Some((l, d)) if !l.is_empty() && d.contains('.') && !e.contains(' ') => Ok(e),
        _ => Err(AppError::bad("please enter a valid email address")),
    }
}

pub fn validate_password(p: &str) -> AppResult<()> {
    if p.chars().count() < 8 {
        return Err(AppError::bad("password must be at least 8 characters"));
    }
    Ok(())
}

pub async fn status(State(state): State<AppState>) -> AppResult<Json<Value>> {
    let users = User::find().count(&state.db).await?;
    let allow = state.get_setting("allow_registration").await.as_deref() == Some("true");
    let invite_only = state.get_setting("invite_only").await.as_deref() == Some("true");
    let brand = crate::branding::resolve(&state).await;
    Ok(Json(json!({
        "needs_setup": users == 0,
        "allow_registration": allow && !invite_only,
        "invite_only": invite_only,
        "require_2fa": auth::require_2fa_enabled(&state).await,
        "app_name": brand.app_name,
        "short_name": brand.short_name,
        "description": brand.description,
        "accent": brand.accent,
        "assets": {
            "logo_light": brand.logo_light,
            "logo_dark": brand.logo_dark,
            "favicon": brand.favicon,
            "icon": brand.icon,
        },
        "secure_context": state.cfg.secure_cookies() || state.cfg.rp_id() == "localhost",
        "version": env!("CARGO_PKG_VERSION"),
        // the desktop app can connect to this server
        "app_sign_in": true,
    })))
}

#[derive(Deserialize)]
pub struct RegisterInput {
    name: String,
    email: String,
    password: String,
}

async fn create_user(
    state: &AppState,
    input: &RegisterInput,
    admin: bool,
    verified: bool,
) -> AppResult<user::Model> {
    let email = validate_email(&input.email)?;
    validate_password(&input.password)?;
    let name = input.name.trim();
    if name.is_empty() {
        return Err(AppError::bad("name is required"));
    }
    if User::find()
        .filter(user::Column::Email.eq(&email))
        .one(&state.db)
        .await?
        .is_some()
    {
        return Err(AppError::Conflict(
            "an account with this email already exists".into(),
        ));
    }
    let now = Utc::now();
    Ok(user::ActiveModel {
        email: Set(email),
        name: Set(name.to_string()),
        password_hash: Set(Some(crypto::hash_password(&input.password)?)),
        is_admin: Set(admin),
        webauthn_id: Set(uuid::Uuid::new_v4().to_string()),
        created_at: Set(now),
        totp_enabled: Set(false),
        email_verified_at: Set(if verified { Some(now) } else { None }),
        ..Default::default()
    }
    .insert(&state.db)
    .await?)
}

pub async fn create_user_admin(
    state: &AppState,
    name: &str,
    email: &str,
    password: &str,
    admin: bool,
    verified: bool,
) -> AppResult<user::Model> {
    create_user(
        state,
        &RegisterInput {
            name: name.into(),
            email: email.into(),
            password: password.into(),
        },
        admin,
        verified,
    )
    .await
}

/// First-run setup: creates the admin account. Only works while there are no users.
pub async fn setup(
    State(state): State<AppState>,
    headers: HeaderMap,
    jar: CookieJar,
    Json(input): Json<RegisterInput>,
) -> AppResult<(CookieJar, Json<Me>)> {
    if User::find().count(&state.db).await? > 0 {
        return Err(AppError::Forbidden("setup was already completed".into()));
    }
    let u = create_user(&state, &input, true, true).await?;
    let cookie =
        auth::start_session(&state, u.id, ua(&headers), auth::client_ip(&headers)).await?;
    Ok((jar.add(cookie), Json(me_of(&state, &u).await?)))
}

pub async fn register(
    State(state): State<AppState>,
    headers: HeaderMap,
    jar: CookieJar,
    Json(input): Json<RegisterInput>,
) -> AppResult<(CookieJar, Json<Me>)> {
    if state.rate_limited("register", 20, Duration::from_secs(300)) {
        return Err(AppError::TooManyRequests);
    }
    if state.get_setting("allow_registration").await.as_deref() != Some("true") {
        return Err(AppError::Forbidden(
            "registration is disabled on this server".into(),
        ));
    }
    if state.get_setting("invite_only").await.as_deref() == Some("true") {
        return Err(AppError::Forbidden(
            "this server is invite-only, use your invite link".into(),
        ));
    }
    let u = create_user(&state, &input, false, false).await?;
    // best-effort verification email via system mailbox (any admin owner)
    if let Some(admin) = User::find()
        .filter(user::Column::IsAdmin.eq(true))
        .order_by_asc(user::Column::Id)
        .one(&state.db)
        .await?
    {
        let token = crypto::random_token();
        let _ = crate::system_mail::create_invite_row(
            &state,
            &u.email,
            &u.name,
            crate::system_mail::KIND_VERIFY,
            false,
            Some(admin.id),
            &token,
        )
        .await;
        let _ = crate::system_mail::send_token_mail(
            &state,
            admin.id,
            &u.email,
            &u.name,
            crate::system_mail::KIND_VERIFY,
            &token,
        )
        .await;
    }
    let cookie =
        auth::start_session(&state, u.id, ua(&headers), auth::client_ip(&headers)).await?;
    Ok((jar.add(cookie), Json(me_of(&state, &u).await?)))
}

#[derive(Deserialize)]
pub struct LoginInput {
    email: String,
    password: String,
}

pub async fn login(
    State(state): State<AppState>,
    headers: HeaderMap,
    jar: CookieJar,
    Json(input): Json<LoginInput>,
) -> AppResult<(CookieJar, Json<Value>)> {
    let email = input.email.trim().to_lowercase();
    if state.rate_limited(&format!("login:{email}"), 8, Duration::from_secs(300)) {
        return Err(AppError::TooManyRequests);
    }
    let user = User::find()
        .filter(user::Column::Email.eq(&email))
        .one(&state.db)
        .await?;
    let ok = match &user {
        Some(u) => u
            .password_hash
            .as_deref()
            .map(|h| crypto::verify_password(&input.password, h))
            .unwrap_or(false),
        None => {
            // spend similar time to avoid user enumeration
            let _ = crypto::hash_password(&input.password);
            false
        }
    };
    let Some(u) = user.filter(|_| ok) else {
        return Err(AppError::BadRequest("wrong email or password".into()));
    };
    if u.totp_enabled {
        let ceremony = super::twofa::begin_login_challenge(&state, u.id).await;
        return Ok((
            jar,
            Json(json!({
                "needs_2fa": true,
                "ceremony": ceremony,
            })),
        ));
    }
    let cookie =
        auth::start_session(&state, u.id, ua(&headers), auth::client_ip(&headers)).await?;
    Ok((
        jar.add(cookie),
        Json(serde_json::to_value(me_of(&state, &u).await?).map_err(|e| AppError::Internal(e.into()))?),
    ))
}

pub async fn logout(
    State(state): State<AppState>,
    jar: CookieJar,
) -> AppResult<(CookieJar, Json<Value>)> {
    if let Some(c) = jar.get(auth::COOKIE) {
        Session::delete_many()
            .filter(session::Column::TokenHash.eq(crypto::digest_token(c.value())))
            .exec(&state.db)
            .await?;
    }
    Ok((
        jar.add(auth::clear_cookie(&state)),
        Json(json!({"ok": true})),
    ))
}

#[derive(Deserialize)]
pub struct AppAllowInput {
    challenge: String,
}

/// The user allowed the desktop app, in the browser: a code for it, good for one use.
pub async fn app_allow(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Json(input): Json<AppAllowInput>,
) -> AppResult<Json<Value>> {
    // base64url of a SHA-256
    if input.challenge.len() != 43 {
        return Err(AppError::bad("bad challenge"));
    }
    let code = state.put_ceremony(Ceremony::AppCode { user_id: user.id, challenge: input.challenge });
    Ok(Json(json!({ "code": code })))
}

#[derive(Deserialize)]
pub struct AppTokenInput {
    code: String,
    verifier: String,
    #[serde(default)]
    system: String,
}

/// The desktop app trades the code for a session of its own.
pub async fn app_token(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<AppTokenInput>,
) -> AppResult<Json<Value>> {
    if state.rate_limited("app-token", 60, Duration::from_secs(60)) {
        return Err(AppError::TooManyRequests);
    }
    let Some(Ceremony::AppCode { user_id, challenge }) = state.take_ceremony(&input.code) else {
        return Err(AppError::Unauthorized);
    };
    if crate::remote::challenge(&input.verifier) != challenge {
        return Err(AppError::Unauthorized);
    }
    let user = User::find_by_id(user_id).one(&state.db).await?.ok_or(AppError::Unauthorized)?;
    let system = match input.system.as_str() {
        "macos" => "Mac",
        "windows" => "Windows",
        _ => "Linux",
    };
    let ua = format!("PeltyMail desktop ({system})");
    let cookie = auth::start_session(&state, user.id, Some(ua), auth::client_ip(&headers)).await?;
    // it stays signed in until someone signs it out, here or in Settings
    Session::update_many()
        .col_expr(
            session::Column::ExpiresAt,
            sea_orm::sea_query::Expr::value(chrono::Utc::now() + chrono::Duration::days(3650)),
        )
        .filter(session::Column::TokenHash.eq(crypto::digest_token(cookie.value())))
        .exec(&state.db)
        .await?;
    Ok(Json(json!({ "token": cookie.value(), "email": user.email })))
}

pub async fn me(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
) -> AppResult<Json<Me>> {
    Ok(Json(me_of(&state, &user).await?))
}

#[derive(Deserialize)]
pub struct ProfileInput {
    name: Option<String>,
    current_password: Option<String>,
    new_password: Option<String>,
}

pub async fn update_profile(
    State(state): State<AppState>,
    AuthUser {
        user,
        session_id,
        ..
    }: AuthUser,
    Json(input): Json<ProfileInput>,
) -> AppResult<Json<Me>> {
    let mut am = user.clone().into_active_model();
    if let Some(name) = input
        .name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
    {
        am.name = Set(name.to_string());
    }
    if let Some(new) = &input.new_password {
        validate_password(new)?;
        if let Some(hash) = &user.password_hash {
            let Some(cur) = input.current_password.as_deref() else {
                return Err(AppError::bad("enter your current password"));
            };
            if !crypto::verify_password(cur, hash) {
                return Err(AppError::bad("current password is wrong"));
            }
        }
        am.password_hash = Set(Some(crypto::hash_password(new)?));
        // sign out other devices
        Session::delete_many()
            .filter(session::Column::UserId.eq(user.id))
            .filter(session::Column::Id.ne(session_id))
            .exec(&state.db)
            .await?;
    }
    let u = am.update(&state.db).await?;
    Ok(Json(me_of(&state, &u).await?))
}

// ------------------------------------------------------------------- sessions

#[derive(Serialize)]
pub struct SessionOut {
    id: i32,
    device: String,
    ip: Option<String>,
    created_at: chrono::DateTime<Utc>,
    last_seen_at: Option<chrono::DateTime<Utc>>,
    current: bool,
}

pub async fn list_sessions(
    State(state): State<AppState>,
    AuthUser {
        user,
        session_id,
        ..
    }: AuthUser,
) -> AppResult<Json<Vec<SessionOut>>> {
    let rows = Session::find()
        .filter(session::Column::UserId.eq(user.id))
        .order_by_desc(session::Column::LastSeenAt)
        .order_by_desc(session::Column::CreatedAt)
        .all(&state.db)
        .await?;
    Ok(Json(
        rows.into_iter()
            .map(|s| SessionOut {
                id: s.id,
                device: s
                    .user_agent
                    .as_deref()
                    .map(guess_device)
                    .unwrap_or_else(|| "Device".into()),
                ip: s.ip,
                created_at: s.created_at,
                last_seen_at: s.last_seen_at,
                current: s.id == session_id,
            })
            .collect(),
    ))
}

pub async fn revoke_session(
    State(state): State<AppState>,
    AuthUser {
        user,
        session_id,
        ..
    }: AuthUser,
    Path(id): Path<i32>,
    jar: CookieJar,
) -> AppResult<(CookieJar, Json<Value>)> {
    let row = Session::find_by_id(id)
        .one(&state.db)
        .await?
        .ok_or(AppError::NotFound)?;
    if row.user_id != user.id {
        return Err(AppError::NotFound);
    }
    Session::delete_by_id(id).exec(&state.db).await?;
    let jar = if id == session_id {
        jar.add(auth::clear_cookie(&state))
    } else {
        jar
    };
    Ok((jar, Json(json!({ "ok": true, "current": id == session_id }))))
}

pub async fn revoke_others(
    State(state): State<AppState>,
    AuthUser {
        user,
        session_id,
        ..
    }: AuthUser,
) -> AppResult<Json<Value>> {
    let res = Session::delete_many()
        .filter(session::Column::UserId.eq(user.id))
        .filter(session::Column::Id.ne(session_id))
        .exec(&state.db)
        .await?;
    Ok(Json(json!({ "ok": true, "revoked": res.rows_affected })))
}

pub async fn revoke_all(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    jar: CookieJar,
) -> AppResult<(CookieJar, Json<Value>)> {
    Session::delete_many()
        .filter(session::Column::UserId.eq(user.id))
        .exec(&state.db)
        .await?;
    Ok((
        jar.add(auth::clear_cookie(&state)),
        Json(json!({ "ok": true })),
    ))
}

// ---------------------------------------------------------------- invite / verify

pub async fn invite_preview(
    State(state): State<AppState>,
    Path(token): Path<String>,
) -> AppResult<Json<Value>> {
    let row = crate::system_mail::find_valid_token(&state, &token, Some(crate::system_mail::KIND_INVITE))
        .await?;
    let brand = crate::branding::resolve(&state).await;
    Ok(Json(json!({
        "email": row.email,
        "name": row.name,
        "open": row.email.is_empty(),
        "app_name": brand.app_name,
        "expires_at": row.expires_at,
    })))
}

#[derive(Deserialize)]
pub struct AcceptInvite {
    name: String,
    password: String,
    /// Required when the invite was an open link (no email locked in).
    #[serde(default)]
    email: Option<String>,
}

pub async fn invite_accept(
    State(state): State<AppState>,
    headers: HeaderMap,
    jar: CookieJar,
    Path(token): Path<String>,
    Json(input): Json<AcceptInvite>,
) -> AppResult<(CookieJar, Json<Me>)> {
    if state.rate_limited("invite-accept", 30, Duration::from_secs(300)) {
        return Err(AppError::TooManyRequests);
    }
    let row = crate::system_mail::find_valid_token(&state, &token, Some(crate::system_mail::KIND_INVITE))
        .await?;
    let email = if row.email.is_empty() {
        validate_email(input.email.as_deref().unwrap_or(""))?
    } else {
        row.email.clone()
    };
    let name = {
        let n = if input.name.trim().is_empty() {
            row.name.trim()
        } else {
            input.name.trim()
        };
        if n.is_empty() {
            email
                .split('@')
                .next()
                .unwrap_or("User")
                .to_string()
        } else {
            n.to_string()
        }
    };
    let u = create_user(
        &state,
        &RegisterInput {
            name,
            email,
            password: input.password,
        },
        row.is_admin,
        true,
    )
    .await?;
    let mut am = row.into_active_model();
    am.accepted_at = Set(Some(Utc::now()));
    am.update(&state.db).await?;
    let cookie =
        auth::start_session(&state, u.id, ua(&headers), auth::client_ip(&headers)).await?;
    Ok((jar.add(cookie), Json(me_of(&state, &u).await?)))
}

pub async fn verify_email(
    State(state): State<AppState>,
    headers: HeaderMap,
    jar: CookieJar,
    Path(token): Path<String>,
) -> AppResult<(CookieJar, Json<Me>)> {
    let row = crate::system_mail::find_valid_token(&state, &token, Some(crate::system_mail::KIND_VERIFY))
        .await?;
    let u = User::find()
        .filter(user::Column::Email.eq(&row.email))
        .one(&state.db)
        .await?
        .ok_or_else(|| AppError::bad("no account for this verification link"))?;
    let mut am = u.clone().into_active_model();
    am.email_verified_at = Set(Some(Utc::now()));
    let u = am.update(&state.db).await?;
    let mut inv = row.into_active_model();
    inv.accepted_at = Set(Some(Utc::now()));
    inv.update(&state.db).await?;
    let cookie =
        auth::start_session(&state, u.id, ua(&headers), auth::client_ip(&headers)).await?;
    Ok((jar.add(cookie), Json(me_of(&state, &u).await?)))
}

pub async fn resend_verification(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
) -> AppResult<Json<Value>> {
    if user.email_verified_at.is_some() {
        return Ok(Json(json!({ "ok": true, "already": true })));
    }
    let Some(admin) = User::find()
        .filter(user::Column::IsAdmin.eq(true))
        .order_by_asc(user::Column::Id)
        .one(&state.db)
        .await?
    else {
        return Err(AppError::bad("no admin available to send mail"));
    };
    crate::entities::Invite::delete_many()
        .filter(crate::entities::invite::Column::Email.eq(&user.email))
        .filter(crate::entities::invite::Column::Kind.eq(crate::system_mail::KIND_VERIFY))
        .filter(crate::entities::invite::Column::AcceptedAt.is_null())
        .exec(&state.db)
        .await?;
    let token = crypto::random_token();
    crate::system_mail::create_invite_row(
        &state,
        &user.email,
        &user.name,
        crate::system_mail::KIND_VERIFY,
        false,
        Some(admin.id),
        &token,
    )
    .await?;
    crate::system_mail::send_token_mail(
        &state,
        admin.id,
        &user.email,
        &user.name,
        crate::system_mail::KIND_VERIFY,
        &token,
    )
    .await?;
    Ok(Json(json!({ "ok": true })))
}
