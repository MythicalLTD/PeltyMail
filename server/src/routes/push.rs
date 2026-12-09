use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, header::USER_AGENT},
};
use chrono::Utc;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, IntoActiveModel, QueryFilter,
    QueryOrder,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::passkeys::guess_device;
use crate::{
    auth::AuthUser,
    crypto::digest_token,
    entities::{PushSubscription, push_subscription},
    error::{AppError, AppResult},
    state::AppState,
};

pub async fn key(State(state): State<AppState>) -> Json<Value> {
    Json(json!({ "public_key": state.push.public_key }))
}

#[derive(Deserialize)]
pub struct Keys {
    p256dh: String,
    auth: String,
}

#[derive(Deserialize)]
pub struct SubscribeInput {
    endpoint: String,
    keys: Keys,
    device_name: Option<String>,
}

#[derive(Serialize)]
pub struct DeviceOut {
    id: i32,
    device_name: String,
    created_at: chrono::DateTime<Utc>,
    current: bool,
}

pub async fn subscribe(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    headers: HeaderMap,
    Json(input): Json<SubscribeInput>,
) -> AppResult<Json<Value>> {
    let ep = input.endpoint.trim();
    if !ep.starts_with("https://") || ep.len() > 2048 {
        return Err(AppError::bad("invalid push endpoint"));
    }
    let hash = digest_token(ep);
    let name = input
        .device_name
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| {
            guess_device(
                headers
                    .get(USER_AGENT)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or(""),
            )
        });
    let existing = PushSubscription::find()
        .filter(push_subscription::Column::EndpointHash.eq(&hash))
        .one(&state.db)
        .await?;
    let row = match existing {
        Some(r) => {
            let mut am = r.into_active_model();
            am.user_id = Set(user.id);
            am.p256dh = Set(input.keys.p256dh);
            am.auth = Set(input.keys.auth);
            am.device_name = Set(name);
            am.update(&state.db).await?
        }
        None => {
            push_subscription::ActiveModel {
                user_id: Set(user.id),
                endpoint: Set(ep.to_string()),
                endpoint_hash: Set(hash),
                p256dh: Set(input.keys.p256dh),
                auth: Set(input.keys.auth),
                device_name: Set(name),
                created_at: Set(Utc::now()),
                ..Default::default()
            }
            .insert(&state.db)
            .await?
        }
    };
    Ok(Json(json!({"ok": true, "id": row.id})))
}

#[derive(Deserialize)]
pub struct UnsubscribeInput {
    endpoint: String,
}

pub async fn unsubscribe(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Json(input): Json<UnsubscribeInput>,
) -> AppResult<Json<Value>> {
    PushSubscription::delete_many()
        .filter(push_subscription::Column::EndpointHash.eq(digest_token(input.endpoint.trim())))
        .filter(push_subscription::Column::UserId.eq(user.id))
        .exec(&state.db)
        .await?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
pub struct DevicesQuery {
    endpoint: Option<String>,
}

pub async fn devices(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    axum::extract::Query(q): axum::extract::Query<DevicesQuery>,
) -> AppResult<Json<Vec<DeviceOut>>> {
    let current = q.endpoint.map(|e| digest_token(e.trim()));
    let rows = PushSubscription::find()
        .filter(push_subscription::Column::UserId.eq(user.id))
        .order_by_asc(push_subscription::Column::Id)
        .all(&state.db)
        .await?;
    Ok(Json(
        rows.into_iter()
            .map(|r| DeviceOut {
                current: current.as_deref() == Some(r.endpoint_hash.as_str()),
                id: r.id,
                device_name: r.device_name,
                created_at: r.created_at,
            })
            .collect(),
    ))
}

pub async fn delete_device(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    PushSubscription::delete_many()
        .filter(push_subscription::Column::Id.eq(id))
        .filter(push_subscription::Column::UserId.eq(user.id))
        .exec(&state.db)
        .await?;
    Ok(Json(json!({"ok": true})))
}

pub async fn test(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
) -> AppResult<Json<Value>> {
    let brand = crate::branding::resolve(&state).await;
    let delivered = state
        .push
        .notify_user(
            &state.db,
            user.id,
            &json!({
                "title": brand.app_name,
                "body": "Notifications work on this device 🎉",
                "tag": "pm-test",
                "url": "/",
            }),
        )
        .await;
    Ok(Json(json!({"delivered": delivered})))
}
