//! Passkeys (WebAuthn): sign in with Face ID / Touch ID / Windows Hello / Android,
//! without typing an email (discoverable credentials).

use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, header::USER_AGENT},
};
use axum_extra::extract::CookieJar;
use chrono::Utc;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, IntoActiveModel, QueryFilter,
    QueryOrder,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;
use webauthn_rs::prelude::{
    DiscoverableKey, Passkey as WaPasskey, PublicKeyCredential, RegisterPublicKeyCredential,
};

use super::auth::{Me, me_of};
use crate::{
    auth::{self, AuthUser},
    entities::{Passkey, User, passkey, user},
    error::{AppError, AppResult},
    state::{AppState, Ceremony},
};

#[derive(Serialize)]
pub struct PasskeyOut {
    id: i32,
    name: String,
    created_at: chrono::DateTime<Utc>,
    last_used_at: Option<chrono::DateTime<Utc>>,
}

fn cred_id_string(pk: &WaPasskey) -> String {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    let bytes: &[u8] = pk.cred_id().as_ref();
    URL_SAFE_NO_PAD.encode(bytes)
}

fn wa_err(e: impl std::fmt::Display) -> AppError {
    AppError::bad(format!("passkey verification failed: {e}"))
}

async fn user_passkeys(
    state: &AppState,
    user_id: i32,
) -> AppResult<Vec<(passkey::Model, WaPasskey)>> {
    let rows = Passkey::find()
        .filter(passkey::Column::UserId.eq(user_id))
        .order_by_asc(passkey::Column::Id)
        .all(&state.db)
        .await?;
    Ok(rows
        .into_iter()
        .filter_map(|r| {
            let pk: WaPasskey = serde_json::from_str(&r.data).ok()?;
            Some((r, pk))
        })
        .collect())
}

pub async fn list(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
) -> AppResult<Json<Vec<PasskeyOut>>> {
    Ok(Json(
        user_passkeys(&state, user.id)
            .await?
            .into_iter()
            .map(|(r, _)| PasskeyOut {
                id: r.id,
                name: r.name,
                created_at: r.created_at,
                last_used_at: r.last_used_at,
            })
            .collect(),
    ))
}

pub async fn delete(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    let row = Passkey::find_by_id(id)
        .one(&state.db)
        .await?
        .filter(|p| p.user_id == user.id)
        .ok_or(AppError::NotFound)?;
    let remaining = user_passkeys(&state, user.id).await?.len();
    if user.password_hash.is_none() && remaining <= 1 {
        return Err(AppError::bad(
            "this is your only way to sign in; set a password first",
        ));
    }
    Passkey::delete_by_id(row.id).exec(&state.db).await?;
    Ok(Json(json!({"ok": true})))
}

pub async fn register_start(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
) -> AppResult<Json<Value>> {
    let uuid =
        uuid::Uuid::parse_str(&user.webauthn_id).map_err(|e| AppError::Internal(e.into()))?;
    let exclude: Vec<_> = user_passkeys(&state, user.id)
        .await?
        .iter()
        .map(|(_, pk)| pk.cred_id().clone())
        .collect();
    let (options, reg_state) = state
        .webauthn
        .start_passkey_registration(uuid, &user.email, &user.name, Some(exclude))
        .map_err(wa_err)?;
    let ceremony = state.put_ceremony(Ceremony::Register {
        user_id: user.id,
        state: reg_state,
    });
    // We sign in without asking for the email first, so the credential must be discoverable
    // (a "real" passkey stored in iCloud Keychain / Google Password Manager / Windows Hello).
    let mut options = serde_json::to_value(&options).map_err(|e| AppError::Internal(e.into()))?;
    if let Some(sel) = options
        .pointer_mut("/publicKey/authenticatorSelection")
        .and_then(|v| v.as_object_mut())
    {
        sel.insert("residentKey".into(), json!("required"));
        sel.insert("requireResidentKey".into(), json!(true));
    }
    Ok(Json(json!({ "ceremony": ceremony, "options": options })))
}

#[derive(Deserialize)]
pub struct RegisterFinish {
    ceremony: String,
    name: Option<String>,
    credential: RegisterPublicKeyCredential,
}

pub async fn register_finish(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    headers: HeaderMap,
    Json(input): Json<RegisterFinish>,
) -> AppResult<Json<PasskeyOut>> {
    let Some(Ceremony::Register {
        user_id,
        state: reg,
    }) = state.take_ceremony(&input.ceremony)
    else {
        return Err(AppError::bad("passkey request expired, please try again"));
    };
    if user_id != user.id {
        return Err(AppError::Forbidden("wrong user".into()));
    }
    let pk = state
        .webauthn
        .finish_passkey_registration(&input.credential, &reg)
        .map_err(wa_err)?;
    let name = input
        .name
        .map(|n| n.trim().chars().take(60).collect::<String>())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| {
            guess_device(
                headers
                    .get(USER_AGENT)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or(""),
            )
        });
    let row = passkey::ActiveModel {
        user_id: Set(user.id),
        name: Set(name),
        credential_id: Set(cred_id_string(&pk)),
        data: Set(serde_json::to_string(&pk).map_err(|e| AppError::Internal(e.into()))?),
        created_at: Set(Utc::now()),
        last_used_at: Set(None),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;
    Ok(Json(PasskeyOut {
        id: row.id,
        name: row.name,
        created_at: row.created_at,
        last_used_at: None,
    }))
}

pub async fn login_start(State(state): State<AppState>) -> AppResult<Json<Value>> {
    let (options, auth_state) = state
        .webauthn
        .start_discoverable_authentication()
        .map_err(wa_err)?;
    let ceremony = state.put_ceremony(Ceremony::Login(auth_state));
    Ok(Json(json!({ "ceremony": ceremony, "options": options })))
}

#[derive(Deserialize)]
pub struct LoginFinish {
    ceremony: String,
    credential: PublicKeyCredential,
}

pub async fn login_finish(
    State(state): State<AppState>,
    headers: HeaderMap,
    jar: CookieJar,
    Json(input): Json<LoginFinish>,
) -> AppResult<(CookieJar, Json<Me>)> {
    if state.rate_limited("passkey-login", 60, Duration::from_secs(60)) {
        return Err(AppError::TooManyRequests);
    }
    let Some(Ceremony::Login(auth_state)) = state.take_ceremony(&input.ceremony) else {
        return Err(AppError::bad("passkey request expired, please try again"));
    };
    let (user_uuid, _cred) = state
        .webauthn
        .identify_discoverable_authentication(&input.credential)
        .map_err(wa_err)?;
    let u = User::find()
        .filter(user::Column::WebauthnId.eq(user_uuid.to_string()))
        .one(&state.db)
        .await?
        .ok_or_else(|| AppError::bad("this passkey is not registered here"))?;

    let keys = user_passkeys(&state, u.id).await?;
    let discoverable: Vec<DiscoverableKey> = keys
        .iter()
        .map(|(_, pk)| DiscoverableKey::from(pk))
        .collect();
    #[allow(deprecated)]
    let result = state
        .webauthn
        .finish_discoverable_authentication(&input.credential, auth_state, &discoverable)
        .map_err(wa_err)?;

    // bump counters + last used
    for (row, mut pk) in keys {
        if pk.cred_id() == result.cred_id() {
            pk.update_credential(&result);
            let mut am = row.into_active_model();
            am.data = Set(serde_json::to_string(&pk).unwrap_or_default());
            am.last_used_at = Set(Some(Utc::now()));
            am.update(&state.db).await?;
        }
    }

    let cookie = auth::start_session(
        &state,
        u.id,
        headers
            .get(USER_AGENT)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string),
        auth::client_ip(&headers),
    )
    .await?;
    Ok((jar.add(cookie), Json(me_of(&state, &u).await?)))
}

pub fn guess_device(ua: &str) -> String {
    if let Some(system) = ua.strip_prefix("PeltyMail desktop (").and_then(|s| s.strip_suffix(')')) {
        return format!("PeltyMail app on {system}");
    }
    let ua = ua.to_lowercase();
    let os = if ua.contains("iphone") {
        "iPhone"
    } else if ua.contains("ipad") {
        "iPad"
    } else if ua.contains("android") {
        "Android"
    } else if ua.contains("mac os") {
        "Mac"
    } else if ua.contains("windows") {
        "Windows"
    } else if ua.contains("linux") {
        "Linux"
    } else {
        "Device"
    };
    let browser = if ua.contains("edg/") {
        "Edge"
    } else if ua.contains("firefox") {
        "Firefox"
    } else if ua.contains("chrome") || ua.contains("crios") {
        "Chrome"
    } else if ua.contains("safari") {
        "Safari"
    } else {
        ""
    };
    if browser.is_empty() {
        os.to_string()
    } else {
        format!("{os} · {browser}")
    }
}
