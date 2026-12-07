//! Avatar and background endpoints.

use axum::{
    Json,
    body::Bytes,
    extract::{Path, Query, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    auth::AuthUser,
    entities::{Identity, identity},
    error::{AppError, AppResult},
    mail::identity as ident,
    media,
    state::AppState,
};

fn image(bytes: Vec<u8>, mime: &'static str, max_age: u32) -> Response {
    (
        [
            (header::CONTENT_TYPE, mime.to_string()),
            (header::CACHE_CONTROL, format!("private, max-age={max_age}")),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
            (
                header::CONTENT_SECURITY_POLICY,
                "default-src 'none'".to_string(),
            ),
        ],
        bytes,
    )
        .into_response()
}

async fn file(path: &std::path::Path, mime: &'static str) -> AppResult<Response> {
    match tokio::fs::read(path).await {
        Ok(b) => Ok(image(b, mime, 31_536_000)), // URLs carry ?v=<mtime>
        Err(_) => Err(AppError::NotFound),
    }
}

fn none() -> Response {
    // 204 keeps the browser console quiet; the UI falls back to a monogram
    (
        StatusCode::NO_CONTENT,
        [(header::CACHE_CONTROL, "private, max-age=86400")],
    )
        .into_response()
}

#[derive(Deserialize)]
pub struct AvatarQuery {
    e: String,
}

/// Picture for any address: your own uploads first, then (if enabled) public sources.
pub async fn avatar(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Query(q): Query<AvatarQuery>,
) -> AppResult<Response> {
    let email = ident::normalize(&q.e);
    if email.len() > 320 || !email.contains('@') {
        return Ok(none());
    }
    let ids = Identity::find()
        .filter(identity::Column::UserId.eq(user.id))
        .all(&state.db)
        .await?;
    // exact identities before wildcards
    let mut mine: Vec<_> = ids
        .iter()
        .filter(|i| ident::matches(&i.email, &email))
        .collect();
    mine.sort_by_key(|i| i.email.starts_with('*'));
    for i in mine {
        if let Ok(b) = tokio::fs::read(media::identity_avatar(i.id)).await {
            return Ok(image(b, "image/png", 3600));
        }
    }
    if email == user.email.to_lowercase() {
        if let Ok(b) = tokio::fs::read(media::user_avatar(user.id)).await {
            return Ok(image(b, "image/png", 3600));
        }
    }
    let prefs = super::compose::user_prefs(&state, user.id).await;
    if !prefs.remote_avatars || !state.cfg.remote_avatars {
        return Ok(none());
    }
    Ok(match media::sender_avatar(&email).await {
        Some(b) => image(b, "image/png", 86400),
        None => none(),
    })
}

// ------------------------------------------------------------------- yours

pub async fn my_avatar(AuthUser { user, .. }: AuthUser) -> AppResult<Response> {
    file(&media::user_avatar(user.id), "image/png").await
}
pub async fn admin_user_avatar(_: crate::auth::AdminUser, Path(id): Path<i32>) -> AppResult<Response> {
    file(&media::user_avatar(id), "image/png").await
}

pub async fn put_my_avatar(AuthUser { user, .. }: AuthUser, body: Bytes) -> AppResult<Json<Value>> {
    let png = tokio::task::spawn_blocking(move || media::square_png(&body, 256))
        .await
        .map_err(|e| AppError::Internal(e.into()))??;
    let p = media::user_avatar(user.id);
    media::save(&p, &png).await?;
    Ok(Json(json!({"avatar": media::version(&p)})))
}

pub async fn delete_my_avatar(AuthUser { user, .. }: AuthUser) -> Json<Value> {
    media::remove(&media::user_avatar(user.id)).await;
    Json(json!({"avatar": null}))
}

async fn owned_identity(state: &AppState, user_id: i32, id: i32) -> AppResult<identity::Model> {
    Identity::find_by_id(id)
        .filter(identity::Column::UserId.eq(user_id))
        .one(&state.db)
        .await?
        .ok_or(AppError::NotFound)
}

pub async fn identity_avatar(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
) -> AppResult<Response> {
    let i = owned_identity(&state, user.id, id).await?;
    file(&media::identity_avatar(i.id), "image/png").await
}

pub async fn put_identity_avatar(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
    body: Bytes,
) -> AppResult<Json<Value>> {
    let i = owned_identity(&state, user.id, id).await?;
    let png = tokio::task::spawn_blocking(move || media::square_png(&body, 256))
        .await
        .map_err(|e| AppError::Internal(e.into()))??;
    let p = media::identity_avatar(i.id);
    media::save(&p, &png).await?;
    Ok(Json(json!({"avatar": media::version(&p)})))
}

pub async fn delete_identity_avatar(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    let i = owned_identity(&state, user.id, id).await?;
    media::remove(&media::identity_avatar(i.id)).await;
    Ok(Json(json!({"avatar": null})))
}

// -------------------------------------------------------------- background

pub async fn my_background(AuthUser { user, .. }: AuthUser) -> AppResult<Response> {
    file(&media::background(user.id), "image/jpeg").await
}

pub async fn put_background(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    body: Bytes,
) -> AppResult<Json<Value>> {
    let jpg = tokio::task::spawn_blocking(move || media::background_jpeg(&body))
        .await
        .map_err(|e| AppError::Internal(e.into()))??;
    let p = media::background(user.id);
    media::save(&p, &jpg).await?;
    state
        .set_setting(&format!("user:{}:background", user.id), "custom")
        .await?;
    Ok(Json(json!({"background": media::version(&p)})))
}

pub async fn delete_background(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
) -> AppResult<Json<Value>> {
    media::remove(&media::background(user.id)).await;
    state
        .set_setting(&format!("user:{}:background", user.id), "mesh")
        .await?;
    Ok(Json(json!({"background": null})))
}
