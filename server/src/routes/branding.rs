//! Public branding asset GETs and admin uploads.

use axum::{
    Json,
    body::Bytes,
    extract::{Path, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};

use crate::{
    auth::AdminUser,
    branding,
    error::{AppError, AppResult},
    media,
    state::AppState,
};

fn image(bytes: Vec<u8>, max_age: u32) -> Response {
    (
        [
            (header::CONTENT_TYPE, "image/png".to_string()),
            (
                header::CACHE_CONTROL,
                format!("public, max-age={max_age}"),
            ),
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

fn none() -> Response {
    (
        StatusCode::NO_CONTENT,
        [(header::CACHE_CONTROL, "public, max-age=60")],
    )
        .into_response()
}

pub async fn get_asset(Path(kind): Path<String>) -> Response {
    let Ok(path) = branding::asset_path(&kind) else {
        return none();
    };
    match tokio::fs::read(&path).await {
        Ok(b) => image(b, 31_536_000),
        Err(_) => none(),
    }
}

pub async fn put_asset(
    _admin: AdminUser,
    Path(kind): Path<String>,
    body: Bytes,
) -> AppResult<Json<Value>> {
    let path = branding::asset_path(&kind)?;
    let png = {
        let kind = kind.clone();
        tokio::task::spawn_blocking(move || branding::encode_asset(&kind, &body))
            .await
            .map_err(|e| AppError::Internal(e.into()))??
    };
    media::save(&path, &png).await?;
    Ok(Json(json!({ "version": media::version(&path) })))
}

pub async fn delete_asset(_admin: AdminUser, Path(kind): Path<String>) -> AppResult<Json<Value>> {
    let path = branding::asset_path(&kind)?;
    media::remove(&path).await;
    Ok(Json(json!({ "version": null })))
}

/// Dynamic PWA manifest from resolved branding (registered ahead of static SPA).
pub async fn manifest(State(state): State<AppState>) -> Response {
    let b = branding::resolve(&state).await;
    let icon = match b.icon {
        Some(v) => format!("/api/branding/icon?v={v}"),
        None => "/icons/icon-512.png".into(),
    };
    let icon_192 = match b.icon {
        Some(v) => format!("/api/branding/icon?v={v}"),
        None => "/icons/icon-192.png".into(),
    };
    let maskable = match b.icon {
        Some(v) => format!("/api/branding/icon?v={v}"),
        None => "/icons/maskable-512.png".into(),
    };
    let body = json!({
        "name": b.app_name,
        "short_name": b.short_name,
        "description": b.description,
        "id": "/",
        "start_url": "/",
        "scope": "/",
        "display": "standalone",
        "display_override": ["window-controls-overlay", "standalone"],
        "orientation": "any",
        "background_color": "#000000",
        "theme_color": b.accent,
        "categories": ["productivity", "business"],
        "icons": [
            { "src": icon_192, "sizes": "192x192", "type": "image/png", "purpose": "any" },
            { "src": icon, "sizes": "512x512", "type": "image/png", "purpose": "any" },
            { "src": maskable, "sizes": "512x512", "type": "image/png", "purpose": "maskable" }
        ],
        "shortcuts": [
            {
                "name": "New message",
                "short_name": "Compose",
                "url": "/?compose=1",
                "icons": [{ "src": icon_192, "sizes": "192x192" }]
            }
        ],
        "share_target": {
            "action": "/share",
            "method": "POST",
            "enctype": "multipart/form-data",
            "params": {
                "title": "title",
                "text": "text",
                "url": "url",
                "files": [{
                    "name": "files",
                    "accept": ["*/*", "image/*", "text/*", "application/pdf"]
                }]
            }
        }
    });
    (
        [
            (header::CONTENT_TYPE, "application/manifest+json; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        body.to_string(),
    )
        .into_response()
}
