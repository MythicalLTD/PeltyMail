use axum::{
    Json,
    extract::State,
    http::{HeaderMap, header::USER_AGENT},
};
use axum_extra::extract::CookieJar;
use chrono::Utc;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, IntoActiveModel, PaginatorTrait,
    QueryFilter,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;

use crate::{
    auth::{self, AuthUser},
    crypto,
    entities::{Passkey, Session, User, passkey, user},
    error::{AppError, AppResult},
    state::AppState,
};

#[derive(Serialize)]
pub struct Me {
    pub id: i32,
    pub email: String,
    pub name: String,
    pub is_admin: bool,
    pub has_password: bool,
    pub passkeys: u64,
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
        has_password: u.password_hash.is_some(),
        passkeys,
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
    Ok(Json(json!({
        "needs_setup": users == 0,
        "allow_registration": allow,
        "app_name": state.cfg.app_name,
        "secure_context": state.cfg.secure_cookies() || state.cfg.rp_id() == "localhost",
        "version": env!("CARGO_PKG_VERSION"),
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
    Ok(user::ActiveModel {
        email: Set(email),
        name: Set(name.to_string()),
        password_hash: Set(Some(crypto::hash_password(&input.password)?)),
        is_admin: Set(admin),
        webauthn_id: Set(uuid::Uuid::new_v4().to_string()),
        created_at: Set(Utc::now()),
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
) -> AppResult<user::Model> {
    create_user(
        state,
        &RegisterInput {
            name: name.into(),
            email: email.into(),
            password: password.into(),
        },
        admin,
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
    let u = create_user(&state, &input, true).await?;
    let cookie = auth::start_session(&state, u.id, ua(&headers)).await?;
    Ok((jar.add(cookie), Json(me_of(&state, &u).await?)))
}

pub async fn register(
    State(state): State<AppState>,
    headers: HeaderMap,
    jar: CookieJar,
    Json(input): Json<RegisterInput>,
) -> AppResult<(CookieJar, Json<Me>)> {
    if state.get_setting("allow_registration").await.as_deref() != Some("true") {
        return Err(AppError::Forbidden(
            "registration is disabled on this server".into(),
        ));
    }
    let u = create_user(&state, &input, false).await?;
    let cookie = auth::start_session(&state, u.id, ua(&headers)).await?;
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
) -> AppResult<(CookieJar, Json<Me>)> {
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
    let cookie = auth::start_session(&state, u.id, ua(&headers)).await?;
    Ok((jar.add(cookie), Json(me_of(&state, &u).await?)))
}

pub async fn logout(
    State(state): State<AppState>,
    jar: CookieJar,
) -> AppResult<(CookieJar, Json<Value>)> {
    if let Some(c) = jar.get(auth::COOKIE) {
        Session::delete_many()
            .filter(crate::entities::session::Column::TokenHash.eq(crypto::sha256_hex(c.value())))
            .exec(&state.db)
            .await?;
    }
    Ok((
        jar.add(auth::clear_cookie(&state)),
        Json(json!({"ok": true})),
    ))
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
            .filter(crate::entities::session::Column::UserId.eq(user.id))
            .filter(crate::entities::session::Column::Id.ne(session_id))
            .exec(&state.db)
            .await?;
    }
    let u = am.update(&state.db).await?;
    Ok(Json(me_of(&state, &u).await?))
}
