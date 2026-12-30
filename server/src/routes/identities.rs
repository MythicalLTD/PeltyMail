use axum::{
    Json,
    extract::{Path, State},
};
use chrono::Utc;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, IntoActiveModel, QueryFilter,
    QueryOrder, sea_query::Expr,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::accounts::owned_account;
use crate::{
    auth::AuthUser,
    entities::{Identity, SharedMailbox, identity, shared_mailbox},
    error::{AppError, AppResult},
    mail::identity::is_wildcard,
    state::AppState,
};

#[derive(Serialize)]
pub struct IdentityOut {
    id: i32,
    account_id: i32,
    name: String,
    email: String,
    wildcard: bool,
    reply_to: Option<String>,
    signature: Option<String>,
    color: String,
    is_default: bool,
    notify: bool,
    can_send: bool,
    avatar: Option<i64>,
}

fn identity_out(state: &AppState, i: identity::Model) -> AppResult<IdentityOut> {
    Ok(IdentityOut {
        wildcard: is_wildcard(&i.email),
        id: i.id,
        account_id: i.account_id,
        name: i.name,
        email: i.email,
        reply_to: i.reply_to,
        signature: match i.signature {
            Some(s) => Some(state.cipher.open(&s)?).filter(|s| !s.is_empty()),
            None => None,
        },
        color: i.color,
        is_default: i.is_default,
        notify: i.notify,
        can_send: i.can_send,
        avatar: crate::media::version(&crate::media::identity_avatar(i.id)),
    })
}

fn seal_signature(state: &AppState, signature: Option<String>) -> AppResult<Option<String>> {
    match signature.filter(|s| !s.trim().is_empty()) {
        Some(s) if s.len() > 1_400_000 => Err(AppError::bad("The signature is too big. Use a smaller picture.")),
        Some(s) if crate::outbox::is_rich(&s) => {
            let clean = crate::mail::parse::sanitize_html(&s, Default::default()).0;
            Ok(Some(state.cipher.seal(&clean)?))
        }
        Some(s) => Ok(Some(state.cipher.seal(&s)?)),
        None => Ok(None),
    }
}

#[derive(Deserialize)]
pub struct IdentityInput {
    account_id: i32,
    name: String,
    email: String,
    reply_to: Option<String>,
    signature: Option<String>,
    color: Option<String>,
    #[serde(default)]
    is_default: bool,
    notify: Option<bool>,
    /// Defaults to true when omitted (back-compat for older clients).
    can_send: Option<bool>,
}

fn validate_pattern(email: &str) -> AppResult<String> {
    let e = email.trim().to_lowercase();
    if let Some(domain) = e.strip_prefix("*@") {
        if domain.contains('.') && !domain.contains(['@', ' ', '*']) {
            return Ok(e);
        }
        return Err(AppError::bad("wildcard identities look like *@example.com"));
    }
    super::auth::validate_email(&e)
}

pub async fn list(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
) -> AppResult<Json<Vec<IdentityOut>>> {
    let mut rows = Identity::find()
        .filter(identity::Column::UserId.eq(user.id))
        .order_by_desc(identity::Column::IsDefault)
        .order_by_asc(identity::Column::Id)
        .all(&state.db)
        .await?;
    // Identities on shared mailboxes the caller may send from.
    if state.get_setting("feature_shared_mail").await.as_deref() == Some("true") {
        let shares = SharedMailbox::find()
            .filter(shared_mailbox::Column::UserId.eq(user.id))
            .filter(shared_mailbox::Column::CanSend.eq(true))
            .all(&state.db)
            .await?;
        let mut seen: std::collections::HashSet<i32> = rows.iter().map(|i| i.id).collect();
        for s in shares {
            let extra = Identity::find()
                .filter(identity::Column::AccountId.eq(s.account_id))
                .order_by_desc(identity::Column::IsDefault)
                .order_by_asc(identity::Column::Id)
                .all(&state.db)
                .await?;
            for i in extra {
                if seen.insert(i.id) {
                    rows.push(i);
                }
            }
        }
    }
    Ok(Json(
        rows.into_iter()
            .map(|i| identity_out(&state, i))
            .collect::<AppResult<Vec<_>>>()?,
    ))
}

async fn clear_default(state: &AppState, user_id: i32) -> AppResult<()> {
    Identity::update_many()
        .col_expr(identity::Column::IsDefault, Expr::value(false))
        .filter(identity::Column::UserId.eq(user_id))
        .exec(&state.db)
        .await?;
    Ok(())
}

pub async fn create(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Json(input): Json<IdentityInput>,
) -> AppResult<Json<IdentityOut>> {
    let acc = owned_account(&state, user.id, input.account_id).await?;
    let email = validate_pattern(&input.email)?;
    let can_send = input.can_send.unwrap_or(true);
    let is_default = input.is_default && can_send;
    if is_default {
        clear_default(&state, user.id).await?;
    }
    let row = identity::ActiveModel {
        user_id: Set(user.id),
        account_id: Set(acc.id),
        name: Set(input.name.trim().to_string()),
        email: Set(email),
        reply_to: Set(input.reply_to.filter(|r| !r.trim().is_empty())),
        signature: Set(seal_signature(&state, input.signature)?),
        color: Set(input.color.unwrap_or_else(|| acc.color.clone())),
        is_default: Set(is_default),
        created_at: Set(Utc::now()),
        notify: Set(input.notify.unwrap_or(true)),
        can_send: Set(can_send),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;
    Ok(Json(identity_out(&state, row)?))
}

pub async fn update(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
    Json(input): Json<IdentityInput>,
) -> AppResult<Json<IdentityOut>> {
    let row = Identity::find_by_id(id)
        .one(&state.db)
        .await?
        .filter(|i| i.user_id == user.id)
        .ok_or(AppError::NotFound)?;
    let acc = owned_account(&state, user.id, input.account_id).await?;
    let email = validate_pattern(&input.email)?;
    let can_send = input.can_send.unwrap_or(true);
    let is_default = input.is_default && can_send;
    if is_default {
        clear_default(&state, user.id).await?;
    }
    let mut am = row.into_active_model();
    am.account_id = Set(acc.id);
    am.name = Set(input.name.trim().to_string());
    am.email = Set(email);
    am.reply_to = Set(input.reply_to.filter(|r| !r.trim().is_empty()));
    am.signature = Set(seal_signature(&state, input.signature)?);
    if let Some(c) = input.color {
        am.color = Set(c);
    }
    am.is_default = Set(is_default);
    am.can_send = Set(can_send);
    if let Some(n) = input.notify {
        am.notify = Set(n);
    }
    Ok(Json(identity_out(&state, am.update(&state.db).await?)?))
}

pub async fn delete(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    let row = Identity::find_by_id(id)
        .one(&state.db)
        .await?
        .filter(|i| i.user_id == user.id)
        .ok_or(AppError::NotFound)?;
    Identity::delete_by_id(row.id).exec(&state.db).await?;
    crate::media::remove(&crate::media::identity_avatar(row.id)).await;
    Ok(Json(json!({"ok": true})))
}
