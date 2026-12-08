//! TOTP two-factor auth + backup codes for password logins.

use axum::{
    Json,
    extract::State,
    http::HeaderMap,
};
use axum_extra::extract::CookieJar;
use rand::Rng;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, IntoActiveModel, QueryFilter,
};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use totp_rs::{Algorithm, Builder, Secret, Totp};

use super::auth::{Me, me_of};
use crate::{
    auth::{self, AuthUser},
    crypto,
    entities::{Session, User, user},
    error::{AppError, AppResult},
    state::{AppState, Ceremony},
};

const BACKUP_COUNT: usize = 10;

async fn issuer(state: &AppState) -> String {
    crate::branding::resolve(state).await.app_name
}

fn totp_from_secret(secret_b32: &str, issuer: &str, account: &str) -> AppResult<Totp> {
    let secret = Secret::try_from_base32(secret_b32)
        .map_err(|e| AppError::bad(format!("invalid totp secret: {e}")))?;
    Builder::new()
        .with_algorithm(Algorithm::SHA1)
        .with_digits(6)
        .with_skew(1)
        .with_step_duration(30)
        .with_secret(secret)
        .with_issuer(Some(issuer.to_string()))
        .with_account_name(account.to_string())
        .build()
        .map_err(|e| AppError::Internal(anyhow::anyhow!("totp: {e}")))
}

fn normalize_code(code: &str) -> String {
    code.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_uppercase()
}

fn verify_totp(secret_b32: &str, issuer: &str, account: &str, code: &str) -> AppResult<bool> {
    let totp = totp_from_secret(secret_b32, issuer, account)?;
    let cleaned = normalize_code(code);
    if cleaned.len() != 6 || !cleaned.chars().all(|c| c.is_ascii_digit()) {
        return Ok(false);
    }
    Ok(totp.check_current(&cleaned).is_some())
}

fn generate_backup_codes() -> Vec<String> {
    let mut out = Vec::with_capacity(BACKUP_COUNT);
    let mut rng = rand::rng();
    for _ in 0..BACKUP_COUNT {
        let mut bytes = [0u8; 4];
        rng.fill_bytes(&mut bytes);
        let n = u32::from_be_bytes(bytes) % 100_000_000;
        let s = format!("{n:08}");
        out.push(format!("{}-{}", &s[..4], &s[4..]));
    }
    out
}

fn hash_backup_codes(codes: &[String]) -> AppResult<String> {
    let hashes: Vec<String> = codes
        .iter()
        .map(|c| crypto::hash_password(&normalize_code(c)))
        .collect::<Result<_, _>>()?;
    Ok(serde_json::to_string(&hashes).map_err(|e| AppError::Internal(e.into()))?)
}

fn load_backup_hashes(raw: &Option<String>) -> Vec<String> {
    raw.as_deref()
        .and_then(|s| serde_json::from_str::<Vec<String>>(s).ok())
        .unwrap_or_default()
}

/// Returns true if a backup code matched; updates the hash list (consumed).
async fn consume_backup_code(state: &AppState, user: &user::Model, code: &str) -> AppResult<bool> {
    let cleaned = normalize_code(code);
    if cleaned.len() < 8 {
        return Ok(false);
    }
    let mut hashes = load_backup_hashes(&user.totp_backup_hashes);
    let mut matched = None;
    for (i, h) in hashes.iter().enumerate() {
        if crypto::verify_password(&cleaned, h) {
            matched = Some(i);
            break;
        }
    }
    let Some(i) = matched else {
        return Ok(false);
    };
    hashes.remove(i);
    let mut am = user.clone().into_active_model();
    am.totp_backup_hashes = Set(Some(
        serde_json::to_string(&hashes).map_err(|e| AppError::Internal(e.into()))?,
    ));
    am.update(&state.db).await?;
    Ok(true)
}

#[derive(Serialize)]
pub struct SetupStart {
    ceremony: String,
    secret: String,
    otpauth_url: String,
}

pub async fn setup_start(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
) -> AppResult<Json<SetupStart>> {
    if user.totp_enabled {
        return Err(AppError::bad("two-factor authentication is already enabled"));
    }
    let secret = Secret::generate();
    let secret_b32 = secret.to_base32();
    let totp = totp_from_secret(&secret_b32, &issuer(&state).await, &user.email)?;
    let ceremony = state.put_ceremony(Ceremony::TotpSetup {
        user_id: user.id,
        secret: secret_b32.clone(),
    });
    Ok(Json(SetupStart {
        ceremony,
        secret: secret_b32,
        otpauth_url: totp
            .to_url()
            .map_err(|e| AppError::Internal(anyhow::anyhow!("totp url: {e}")))?,
    }))
}

#[derive(Deserialize)]
pub struct SetupConfirm {
    ceremony: String,
    code: String,
}

#[derive(Serialize)]
pub struct SetupDone {
    backup_codes: Vec<String>,
    me: Me,
}

pub async fn setup_confirm(
    State(state): State<AppState>,
    AuthUser {
        user,
        session_id,
        ..
    }: AuthUser,
    Json(input): Json<SetupConfirm>,
) -> AppResult<Json<SetupDone>> {
    let Ceremony::TotpSetup {
        user_id,
        secret,
    } = state
        .take_ceremony(&input.ceremony)
        .ok_or_else(|| AppError::bad("setup expired, please try again"))?
    else {
        return Err(AppError::bad("invalid setup request"));
    };
    if user_id != user.id {
        return Err(AppError::Forbidden("wrong user".into()));
    }
    if !verify_totp(&secret, &issuer(&state).await, &user.email, &input.code)? {
        return Err(AppError::bad("that code is wrong or expired"));
    }
    let backup_codes = generate_backup_codes();
    let encrypted = state
        .cipher
        .encrypt(&secret)
        .map_err(|e| AppError::Internal(e))?;
    let mut am = user.clone().into_active_model();
    am.totp_secret = Set(Some(encrypted));
    am.totp_enabled = Set(true);
    am.totp_backup_hashes = Set(Some(hash_backup_codes(&backup_codes)?));
    let u = am.update(&state.db).await?;
    // sign out other devices after enabling 2FA
    Session::delete_many()
        .filter(crate::entities::session::Column::UserId.eq(user.id))
        .filter(crate::entities::session::Column::Id.ne(session_id))
        .exec(&state.db)
        .await?;
    Ok(Json(SetupDone {
        backup_codes,
        me: me_of(&state, &u).await?,
    }))
}

#[derive(Deserialize)]
pub struct DisableInput {
    password: String,
    code: String,
}

pub async fn disable(
    State(state): State<AppState>,
    AuthUser {
        user,
        session_id,
        ..
    }: AuthUser,
    Json(input): Json<DisableInput>,
) -> AppResult<Json<Me>> {
    if !user.totp_enabled {
        return Err(AppError::bad("two-factor authentication is not enabled"));
    }
    let hash = user
        .password_hash
        .as_deref()
        .ok_or_else(|| AppError::bad("set a password before disabling 2FA"))?;
    if !crypto::verify_password(&input.password, hash) {
        return Err(AppError::bad("current password is wrong"));
    }
    let secret = decrypt_secret(&state, &user)?;
    let totp_ok = verify_totp(&secret, &issuer(&state).await, &user.email, &input.code)?;
    let backup_ok = if totp_ok {
        false
    } else {
        consume_backup_code(&state, &user, &input.code).await?
    };
    if !totp_ok && !backup_ok {
        return Err(AppError::bad("that code is wrong or expired"));
    }
    // reload if backup consumed
    let user = User::find_by_id(user.id)
        .one(&state.db)
        .await?
        .ok_or(AppError::Unauthorized)?;
    let mut am = user.into_active_model();
    am.totp_secret = Set(None);
    am.totp_enabled = Set(false);
    am.totp_backup_hashes = Set(None);
    let u = am.update(&state.db).await?;
    Session::delete_many()
        .filter(crate::entities::session::Column::UserId.eq(u.id))
        .filter(crate::entities::session::Column::Id.ne(session_id))
        .exec(&state.db)
        .await?;
    Ok(Json(me_of(&state, &u).await?))
}

#[derive(Deserialize)]
pub struct RegenInput {
    password: String,
    code: String,
}

#[derive(Serialize)]
pub struct RegenOut {
    backup_codes: Vec<String>,
}

pub async fn regen_backup_codes(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Json(input): Json<RegenInput>,
) -> AppResult<Json<RegenOut>> {
    if !user.totp_enabled {
        return Err(AppError::bad("two-factor authentication is not enabled"));
    }
    let hash = user
        .password_hash
        .as_deref()
        .ok_or_else(|| AppError::bad("set a password before regenerating codes"))?;
    if !crypto::verify_password(&input.password, hash) {
        return Err(AppError::bad("current password is wrong"));
    }
    let secret = decrypt_secret(&state, &user)?;
    if !verify_totp(&secret, &issuer(&state).await, &user.email, &input.code)? {
        return Err(AppError::bad("that code is wrong or expired"));
    }
    let backup_codes = generate_backup_codes();
    let mut am = user.into_active_model();
    am.totp_backup_hashes = Set(Some(hash_backup_codes(&backup_codes)?));
    am.update(&state.db).await?;
    Ok(Json(RegenOut { backup_codes }))
}

#[derive(Deserialize)]
pub struct VerifyInput {
    ceremony: String,
    code: String,
}

pub async fn verify_login(
    State(state): State<AppState>,
    headers: HeaderMap,
    jar: CookieJar,
    Json(input): Json<VerifyInput>,
) -> AppResult<(CookieJar, Json<Me>)> {
    if state.rate_limited("2fa-verify", 20, Duration::from_secs(300)) {
        return Err(AppError::TooManyRequests);
    }
    let Ceremony::TotpLogin { user_id } = state
        .take_ceremony(&input.ceremony)
        .ok_or_else(|| AppError::bad("sign-in expired, please try again"))?
    else {
        return Err(AppError::bad("invalid sign-in request"));
    };
    let restore = || state.put_ceremony_id(&input.ceremony, Ceremony::TotpLogin { user_id });
    let user = User::find_by_id(user_id)
        .one(&state.db)
        .await?
        .ok_or_else(|| AppError::bad("sign-in expired, please try again"))?;
    if !user.totp_enabled {
        return Err(AppError::bad("two-factor authentication is not enabled"));
    }
    let secret = decrypt_secret(&state, &user)?;
    let totp_ok = verify_totp(&secret, &issuer(&state).await, &user.email, &input.code)?;
    if !totp_ok {
        let used = consume_backup_code(&state, &user, &input.code).await?;
        if !used {
            restore();
            return Err(AppError::bad("that code is wrong or expired"));
        }
    }
    let ua = headers
        .get(axum::http::header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let cookie = auth::start_session(&state, user.id, ua, auth::client_ip(&headers)).await?;
    let user = User::find_by_id(user.id)
        .one(&state.db)
        .await?
        .ok_or(AppError::Unauthorized)?;
    Ok((jar.add(cookie), Json(me_of(&state, &user).await?)))
}

fn decrypt_secret(state: &AppState, user: &user::Model) -> AppResult<String> {
    let enc = user
        .totp_secret
        .as_deref()
        .ok_or_else(|| AppError::bad("two-factor authentication is not set up"))?;
    state
        .cipher
        .decrypt(enc)
        .map_err(|_| AppError::bad("could not read authenticator secret"))
}

/// Shared helper for password login when TOTP is on.
pub async fn begin_login_challenge(state: &AppState, user_id: i32) -> String {
    state.put_ceremony(Ceremony::TotpLogin { user_id })
}
