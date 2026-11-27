//! Personal API keys for /api/v1. The key is shown once; only its SHA-256 is stored.

use axum::{
    Json,
    extract::{Path, State},
};
use chrono::Utc;
use rand::RngCore;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, QueryFilter, QueryOrder,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    auth::AuthUser,
    crypto,
    entities::{ApiKey, api_key},
    error::{AppError, AppResult},
    state::AppState,
};

const SCOPES: &[&str] = &["read", "send", "write"];

#[derive(Serialize)]
pub struct KeyOut {
    id: i32,
    name: String,
    prefix: String,
    scopes: Vec<String>,
    last_used: Option<i64>,
    created_at: i64,
}

fn out(k: api_key::Model) -> KeyOut {
    KeyOut {
        id: k.id,
        name: k.name,
        prefix: k.prefix,
        scopes: k
            .scopes
            .split(',')
            .map(str::to_string)
            .filter(|s| !s.is_empty())
            .collect(),
        last_used: k.last_used,
        created_at: k.created_at.timestamp(),
    }
}

fn no_keys(session_id: i32) -> AppResult<()> {
    if session_id == 0 {
        return Err(AppError::Forbidden("API keys can't manage API keys".into()));
    }
    Ok(())
}

pub async fn list(
    State(state): State<AppState>,
    AuthUser {
        user,
        session_id,
        ..
    }: AuthUser,
) -> AppResult<Json<Vec<KeyOut>>> {
    no_keys(session_id)?;
    let rows = ApiKey::find()
        .filter(api_key::Column::UserId.eq(user.id))
        .order_by_desc(api_key::Column::Id)
        .all(&state.db)
        .await?;
    Ok(Json(rows.into_iter().map(out).collect()))
}

#[derive(Deserialize)]
pub struct KeyInput {
    name: String,
    scopes: Vec<String>,
}

pub async fn create(
    State(state): State<AppState>,
    AuthUser {
        user,
        session_id,
        ..
    }: AuthUser,
    Json(k): Json<KeyInput>,
) -> AppResult<Json<Value>> {
    no_keys(session_id)?;
    let mut scopes: Vec<String> = k
        .scopes
        .into_iter()
        .filter(|s| SCOPES.contains(&s.as_str()))
        .collect();
    scopes.sort();
    scopes.dedup();
    if scopes.is_empty() {
        return Err(AppError::BadRequest("pick at least one permission".into()));
    }
    let mut b = [0u8; 24];
    rand::thread_rng().fill_bytes(&mut b);
    let key = format!("pm_{}", hex::encode(b));
    let row = api_key::ActiveModel {
        user_id: Set(user.id),
        name: Set(if k.name.trim().is_empty() {
            "API key".into()
        } else {
            k.name.trim().chars().take(60).collect()
        }),
        prefix: Set(key[..10].to_string()),
        hash: Set(crypto::sha256_hex(&key)),
        scopes: Set(scopes.join(",")),
        last_used: Set(None),
        created_at: Set(Utc::now()),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;
    Ok(Json(json!({"key": key, "api_key": out(row)})))
}

pub async fn delete(
    State(state): State<AppState>,
    AuthUser {
        user,
        session_id,
        ..
    }: AuthUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    no_keys(session_id)?;
    let r = ApiKey::delete_many()
        .filter(api_key::Column::Id.eq(id))
        .filter(api_key::Column::UserId.eq(user.id))
        .exec(&state.db)
        .await?;
    if r.rows_affected == 0 {
        return Err(AppError::NotFound);
    }
    Ok(Json(json!({"ok": true})))
}
