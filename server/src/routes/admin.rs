use axum::{
    Json,
    extract::{Path, State},
};
use sea_orm::{EntityTrait, QueryOrder};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    auth::AdminUser,
    entities::{User, user},
    error::{AppError, AppResult},
    state::AppState,
};

pub async fn get_settings(State(state): State<AppState>, _a: AdminUser) -> AppResult<Json<Value>> {
    Ok(Json(json!({
        "allow_registration": state.get_setting("allow_registration").await.as_deref() == Some("true"),
    })))
}

#[derive(Deserialize)]
pub struct SettingsInput {
    allow_registration: bool,
}

pub async fn put_settings(
    State(state): State<AppState>,
    _a: AdminUser,
    Json(input): Json<SettingsInput>,
) -> AppResult<Json<Value>> {
    state
        .set_setting(
            "allow_registration",
            if input.allow_registration {
                "true"
            } else {
                "false"
            },
        )
        .await?;
    Ok(Json(
        json!({"allow_registration": input.allow_registration}),
    ))
}

#[derive(Serialize)]
pub struct UserOut {
    id: i32,
    email: String,
    name: String,
    is_admin: bool,
    created_at: chrono::DateTime<chrono::Utc>,
}

pub async fn users(State(state): State<AppState>, _a: AdminUser) -> AppResult<Json<Vec<UserOut>>> {
    let rows = User::find()
        .order_by_asc(user::Column::Id)
        .all(&state.db)
        .await?;
    Ok(Json(
        rows.into_iter()
            .map(|u| UserOut {
                id: u.id,
                email: u.email,
                name: u.name,
                is_admin: u.is_admin,
                created_at: u.created_at,
            })
            .collect(),
    ))
}

#[derive(Deserialize)]
pub struct NewUser {
    name: String,
    email: String,
    password: String,
    #[serde(default)]
    is_admin: bool,
}

pub async fn create_user(
    State(state): State<AppState>,
    _a: AdminUser,
    Json(input): Json<NewUser>,
) -> AppResult<Json<UserOut>> {
    let u = super::auth::create_user_admin(
        &state,
        &input.name,
        &input.email,
        &input.password,
        input.is_admin,
    )
    .await?;
    Ok(Json(UserOut {
        id: u.id,
        email: u.email,
        name: u.name,
        is_admin: u.is_admin,
        created_at: u.created_at,
    }))
}

pub async fn delete_user(
    State(state): State<AppState>,
    AdminUser(me): AdminUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    if id == me.id {
        return Err(AppError::bad("you cannot delete yourself"));
    }
    // stop IDLE workers of that user's accounts
    use crate::entities::{Account, account};
    use sea_orm::{ColumnTrait, QueryFilter};
    for a in Account::find()
        .filter(account::Column::UserId.eq(id))
        .all(&state.db)
        .await?
    {
        state.idle.stop(a.id);
    }
    User::delete_by_id(id).exec(&state.db).await?;
    Ok(Json(json!({"ok": true})))
}
