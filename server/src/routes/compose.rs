use axum::{
    Json,
    extract::{Path, Query, State},
};
use chrono::Utc;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, IntoActiveModel, QueryFilter,
    QueryOrder, QuerySelect,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::accounts::owned_account;
use crate::{
    auth::AuthUser,
    entities::{Contact, Outbox, Snooze, contact, outbox, snooze},
    error::{AppError, AppResult},
    outbox::{self as ob, SendInput},
    state::AppState,
};

// ------------------------------------------------------------------- prefs

#[derive(Serialize, Deserialize, Clone)]
pub struct Prefs {
    /// Seconds to wait before sending, so "Undo" is possible. 0 = send immediately.
    pub undo_seconds: i64,
    /// "none" | "mesh" | "aurora" | "grain" | "dots" | "custom"
    pub background: String,
    /// frosted-glass surfaces over the background (same as style == "glass")
    pub glass: bool,
    /// "glass" | "solid" | "simple" | "float"
    pub style: String,
    /// how strong the glass frost is, 0 (tint only) … 100 (heavy blur). only used when style == "glass"
    pub glass_amount: i32,
    /// how much the backdrop is dimmed, 0 (vivid) … 100 (quiet). keeps text readable over photos
    pub bg_dim: i32,
    /// look up sender pictures (Gravatar, Libravatar, company icons) through the server
    pub remote_avatars: bool,
    /// ask before deleting mail (can be turned off from the confirm dialog)
    pub confirm_delete: bool,
    /// "dark" | "light" | "auto" (follow the device)
    pub theme: String,
    /// accent color slug: blue | teal | green | orange | pink | purple | red | graphite
    pub accent: String,
    /// desktop sidebar width in px
    pub sidebar_width: i32,
    /// accounts folded shut in the sidebar
    pub collapsed_accounts: Vec<i32>,
    /// mailbox opened last, so a new device starts there too
    pub last_account: Option<i32>,
    /// hints and prompts the user closed ("promo", "push-sidebar", …)
    pub dismissed: Vec<String>,
}

#[derive(Deserialize)]
pub struct PrefsInput {
    undo_seconds: Option<i64>,
    background: Option<String>,
    glass: Option<bool>,
    style: Option<String>,
    glass_amount: Option<i32>,
    bg_dim: Option<i32>,
    remote_avatars: Option<bool>,
    confirm_delete: Option<bool>,
    theme: Option<String>,
    accent: Option<String>,
    sidebar_width: Option<i32>,
    collapsed_accounts: Option<Vec<i32>>,
    last_account: Option<i32>,
    dismissed: Option<Vec<String>>,
}

const THEMES: &[&str] = &["dark", "light", "auto"];
const ACCENTS: &[&str] = &["blue", "teal", "green", "orange", "pink", "purple", "red", "graphite"];
pub const SIDEBAR_MIN: i32 = 200;
pub const SIDEBAR_MAX: i32 = 420;

/// Comma-separated list stored in one settings row.
fn split_list(v: Option<String>) -> Vec<String> {
    v.map(|s| s.split(',').map(str::trim).filter(|x| !x.is_empty()).map(str::to_string).collect())
        .unwrap_or_default()
}

/// Short lowercase slugs only (`promo`, `push-sidebar`), so the list can't grow into junk.
fn valid_slug(s: &str) -> bool {
    !s.is_empty() && s.len() <= 40 && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

const BACKGROUNDS: &[&str] = &["none", "mesh", "aurora", "grain", "dots", "custom"];

fn key(user_id: i32, name: &str) -> String {
    format!("user:{user_id}:{name}")
}

pub async fn user_prefs(state: &AppState, user_id: i32) -> Prefs {
    let mut p = user_prefs_raw(state, user_id).await;
    p.glass = p.style == "glass";
    p
}

async fn user_prefs_raw(state: &AppState, user_id: i32) -> Prefs {
    let get = |n: &'static str| {
        let k = key(user_id, n);
        async move { state.get_setting(&k).await }
    };
    Prefs {
        undo_seconds: get("undo_seconds")
            .await
            .and_then(|v| v.parse().ok())
            .unwrap_or(10),
        background: get("background")
            .await
            .filter(|b| BACKGROUNDS.contains(&b.as_str()))
            .unwrap_or_else(|| "none".into()),
        glass: false,
        style: match get("style").await {
            Some(s) if ["glass", "solid", "simple", "float"].contains(&s.as_str()) => s,
            // older setting / unset — default floating cards, not liquid glass
            _ => if get("glass").await.map(|v| v == "1").unwrap_or(false) {
                "glass".into()
            } else {
                "float".into()
            },
        },
        glass_amount: get("glass_amount")
            .await
            .and_then(|v| v.parse().ok())
            .unwrap_or(0)
            .clamp(0, 100),
        bg_dim: get("bg_dim")
            .await
            .and_then(|v| v.parse().ok())
            .unwrap_or(55)
            .clamp(0, 100),
        remote_avatars: get("remote_avatars")
            .await
            .map(|v| v == "1")
            .unwrap_or(true),
        confirm_delete: get("confirm_delete")
            .await
            .map(|v| v != "0")
            .unwrap_or(true),
        theme: get("theme")
            .await
            .filter(|t| THEMES.contains(&t.as_str()))
            .unwrap_or_else(|| "dark".into()),
        accent: get("accent")
            .await
            .filter(|a| ACCENTS.contains(&a.as_str()))
            .unwrap_or_else(|| "blue".into()),
        sidebar_width: get("sidebar_width")
            .await
            .and_then(|v| v.parse().ok())
            .unwrap_or(248)
            .clamp(SIDEBAR_MIN, SIDEBAR_MAX),
        collapsed_accounts: split_list(get("collapsed_accounts").await)
            .iter()
            .filter_map(|v| v.parse().ok())
            .collect(),
        last_account: get("last_account").await.and_then(|v| v.parse().ok()),
        dismissed: split_list(get("dismissed").await),
    }
}

pub async fn get_prefs(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
) -> Json<Prefs> {
    Json(user_prefs(&state, user.id).await)
}

pub async fn put_prefs(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Json(p): Json<PrefsInput>,
) -> AppResult<Json<Prefs>> {
    let flag = |b: bool| if b { "1" } else { "0" }.to_string();
    if let Some(u) = p.undo_seconds {
        state
            .set_setting(&key(user.id, "undo_seconds"), &u.clamp(0, 60).to_string())
            .await?;
    }
    if let Some(b) = p.background {
        if !BACKGROUNDS.contains(&b.as_str()) {
            return Err(AppError::BadRequest("unknown background".into()));
        }
        if b == "custom" && !crate::media::background(user.id).exists() {
            return Err(AppError::BadRequest("upload a picture first".into()));
        }
        state.set_setting(&key(user.id, "background"), &b).await?;
    }
    if let Some(s) = p.style {
        if !["glass", "solid", "simple", "float"].contains(&s.as_str()) {
            return Err(AppError::BadRequest("unknown style".into()));
        }
        state.set_setting(&key(user.id, "style"), &s).await?;
    } else if let Some(g) = p.glass {
        state.set_setting(&key(user.id, "style"), if g { "glass" } else { "solid" }).await?;
    }
    if let Some(a) = p.glass_amount {
        state
            .set_setting(&key(user.id, "glass_amount"), &a.clamp(0, 100).to_string())
            .await?;
    }
    if let Some(d) = p.bg_dim {
        state
            .set_setting(&key(user.id, "bg_dim"), &d.clamp(0, 100).to_string())
            .await?;
    }
    if let Some(r) = p.remote_avatars {
        state
            .set_setting(&key(user.id, "remote_avatars"), &flag(r))
            .await?;
    }
    if let Some(c) = p.confirm_delete {
        state
            .set_setting(&key(user.id, "confirm_delete"), &flag(c))
            .await?;
    }
    if let Some(t) = p.theme {
        if !THEMES.contains(&t.as_str()) {
            return Err(AppError::BadRequest("unknown theme".into()));
        }
        state.set_setting(&key(user.id, "theme"), &t).await?;
    }
    if let Some(a) = p.accent {
        if !ACCENTS.contains(&a.as_str()) {
            return Err(AppError::BadRequest("unknown accent".into()));
        }
        state.set_setting(&key(user.id, "accent"), &a).await?;
    }
    if let Some(w) = p.sidebar_width {
        state
            .set_setting(&key(user.id, "sidebar_width"), &w.clamp(SIDEBAR_MIN, SIDEBAR_MAX).to_string())
            .await?;
    }
    if let Some(ids) = p.collapsed_accounts {
        // only the user's own accounts
        let own: std::collections::HashSet<i32> = crate::entities::Account::find()
            .filter(crate::entities::account::Column::UserId.eq(user.id))
            .all(&state.db)
            .await?
            .into_iter()
            .map(|a| a.id)
            .collect();
        let mut keep: Vec<i32> = ids.into_iter().filter(|i| own.contains(i)).collect();
        keep.sort_unstable();
        keep.dedup();
        let joined = keep.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",");
        state.set_setting(&key(user.id, "collapsed_accounts"), &joined).await?;
    }
    if let Some(id) = p.last_account {
        let owned = crate::entities::Account::find_by_id(id)
            .one(&state.db)
            .await?
            .is_some_and(|a| a.user_id == user.id);
        if owned {
            state.set_setting(&key(user.id, "last_account"), &id.to_string()).await?;
        }
    }
    if let Some(list) = p.dismissed {
        let mut keep: Vec<String> = list.into_iter().map(|s| s.trim().to_lowercase()).filter(|s| valid_slug(s)).collect();
        keep.sort();
        keep.dedup();
        keep.truncate(50);
        state.set_setting(&key(user.id, "dismissed"), &keep.join(",")).await?;
    }
    Ok(Json(user_prefs(&state, user.id).await))
}

// -------------------------------------------------------------------- send

/// Sends a message. With undo enabled (default 10 s) or `send_at` set, the message is queued
/// and can be cancelled from the outbox until it goes out.
pub async fn send(
    State(state): State<AppState>,
    AuthUser {
        user,
        session_id,
        ..
    }: AuthUser,
    Json(input): Json<SendInput>,
) -> AppResult<Json<Value>> {
    let now = Utc::now().timestamp();
    let scheduled = input.send_at.filter(|t| *t > now + 30);
    // API keys (session 0) send right away; the app gets an undo window
    let delay = if session_id == 0 {
        0
    } else {
        user_prefs(&state, user.id).await.undo_seconds
    };
    match (scheduled, delay) {
        (Some(at), _) => {
            let row = ob::enqueue(&state, user.id, &input, at).await?;
            state
                .events
                .send(user.id, json!({"type": "outbox_changed"}));
            Ok(Json(
                json!({"ok": true, "queued": row.id, "send_at": at, "scheduled": true}),
            ))
        }
        (None, d) if d > 0 => {
            let row = ob::enqueue(&state, user.id, &input, now + d).await?;
            Ok(Json(
                json!({"ok": true, "queued": row.id, "send_at": now + d, "undo_seconds": d}),
            ))
        }
        _ => {
            let from = ob::deliver(&state, user.id, &input).await?;
            Ok(Json(json!({"ok": true, "from": from})))
        }
    }
}

// ------------------------------------------------------------------ outbox

#[derive(Serialize)]
pub struct OutboxOut {
    id: i32,
    account_id: i32,
    subject: String,
    recipients: String,
    send_at: i64,
    status: String,
    error: Option<String>,
}

pub async fn list_outbox(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
) -> AppResult<Json<Vec<OutboxOut>>> {
    let rows = Outbox::find()
        .filter(outbox::Column::UserId.eq(user.id))
        .order_by_asc(outbox::Column::SendAt)
        .all(&state.db)
        .await?;
    Ok(Json(
        rows.into_iter()
            .map(|r| {
                Ok(OutboxOut {
                    id: r.id,
                    account_id: r.account_id,
                    subject: state.cipher.open(&r.subject)?,
                    recipients: state.cipher.open(&r.recipients)?,
                    send_at: r.send_at,
                    status: r.status,
                    error: r.error,
                })
            })
            .collect::<AppResult<Vec<_>>>()?,
    ))
}

async fn owned_outbox(state: &AppState, user_id: i32, id: i32) -> AppResult<outbox::Model> {
    Outbox::find_by_id(id)
        .one(&state.db)
        .await?
        .filter(|r| r.user_id == user_id)
        .ok_or(AppError::NotFound)
}

/// Cancels a queued message ("Undo") and returns its content so the composer can reopen it.
pub async fn cancel_outbox(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    let row = owned_outbox(&state, user.id, id).await?;
    if row.status == "sending" {
        return Err(AppError::Conflict(
            "too late, this message is already being sent".into(),
        ));
    }
    let input = ob::payload(&state, &row)?;
    let deleted = Outbox::delete_many()
        .filter(outbox::Column::Id.eq(row.id))
        .filter(outbox::Column::Status.ne("sending"))
        .exec(&state.db)
        .await?;
    if deleted.rows_affected == 0 {
        return Err(AppError::Conflict(
            "too late, this message is already being sent".into(),
        ));
    }
    state
        .events
        .send(user.id, json!({"type": "outbox_changed"}));
    Ok(Json(json!({"ok": true, "message": input})))
}

pub async fn send_now(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    let row = owned_outbox(&state, user.id, id).await?;
    let mut am = row.into_active_model();
    am.send_at = Set(Utc::now().timestamp());
    am.status = Set("pending".into());
    am.error = Set(None);
    am.update(&state.db).await?;
    Ok(Json(json!({"ok": true})))
}

// ------------------------------------------------------------------ drafts

pub async fn save_draft(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Json(input): Json<SendInput>,
) -> AppResult<Json<Value>> {
    let (id, account_id) = ob::save_draft(&state, user.id, &input).await?;
    Ok(Json(json!({"draft_id": id, "account_id": account_id})))
}

#[derive(Deserialize)]
pub struct DraftQuery {
    account_id: i32,
}

pub async fn delete_draft(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<String>,
    Query(q): Query<DraftQuery>,
) -> AppResult<Json<Value>> {
    let acc = owned_account(&state, user.id, q.account_id).await?;
    ob::delete_draft(&state, &acc, &id).await?;
    state.events.send(
        user.id,
        json!({"type": "mailbox_changed", "account_id": acc.id}),
    );
    Ok(Json(json!({"ok": true})))
}

// ---------------------------------------------------------------- contacts

#[derive(Deserialize)]
pub struct ContactQuery {
    q: Option<String>,
}

#[derive(Serialize)]
pub struct ContactOut {
    id: i32,
    email: String,
    name: Option<String>,
    times: i32,
}

pub async fn contacts(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Query(q): Query<ContactQuery>,
) -> AppResult<Json<Vec<ContactOut>>> {
    let mut find = Contact::find().filter(contact::Column::UserId.eq(user.id));
    if let Some(term) = q.q.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        let like = format!("%{}%", term.to_lowercase().replace(['%', '_'], ""));
        find = find.filter(
            sea_orm::Condition::any()
                .add(contact::Column::Email.like(&like))
                .add(
                    sea_orm::sea_query::ExprTrait::like(sea_orm::sea_query::Expr::expr(sea_orm::sea_query::Func::lower(
                        sea_orm::sea_query::Expr::col(contact::Column::Name),
                    )), &like),
                ),
        );
    }
    let rows = find
        .order_by_desc(contact::Column::Times)
        .order_by_desc(contact::Column::LastUsed)
        .limit(if q.q.is_some() { 8 } else { 500 })
        .all(&state.db)
        .await?;
    Ok(Json(
        rows.into_iter()
            .map(|c| ContactOut {
                id: c.id,
                email: c.email,
                name: c.name,
                times: c.times,
            })
            .collect(),
    ))
}

#[derive(Deserialize)]
pub struct ContactInput {
    email: String,
    name: Option<String>,
}

pub async fn create_contact(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Json(input): Json<ContactInput>,
) -> AppResult<Json<ContactOut>> {
    let email = super::auth::validate_email(&input.email)?;
    if Contact::find()
        .filter(contact::Column::UserId.eq(user.id))
        .filter(contact::Column::Email.eq(&email))
        .one(&state.db)
        .await?
        .is_some()
    {
        return Err(AppError::Conflict("this contact already exists".into()));
    }
    let c = contact::ActiveModel {
        user_id: Set(user.id),
        email: Set(email),
        name: Set(input.name.filter(|n| !n.trim().is_empty())),
        times: Set(0),
        last_used: Set(0),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;
    Ok(Json(ContactOut {
        id: c.id,
        email: c.email,
        name: c.name,
        times: c.times,
    }))
}

pub async fn update_contact(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
    Json(input): Json<ContactInput>,
) -> AppResult<Json<ContactOut>> {
    let c = Contact::find_by_id(id)
        .one(&state.db)
        .await?
        .filter(|c| c.user_id == user.id)
        .ok_or(AppError::NotFound)?;
    let mut am = c.into_active_model();
    am.email = Set(super::auth::validate_email(&input.email)?);
    am.name = Set(input.name.filter(|n| !n.trim().is_empty()));
    let c = am.update(&state.db).await?;
    Ok(Json(ContactOut {
        id: c.id,
        email: c.email,
        name: c.name,
        times: c.times,
    }))
}

pub async fn delete_contact(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    Contact::delete_many()
        .filter(contact::Column::Id.eq(id))
        .filter(contact::Column::UserId.eq(user.id))
        .exec(&state.db)
        .await?;
    Ok(Json(json!({"ok": true})))
}

// ----------------------------------------------------------------- snoozed

#[derive(Serialize)]
pub struct SnoozeOut {
    id: i32,
    account_id: i32,
    folder: String,
    subject: String,
    sender: String,
    wake_at: i64,
}

pub async fn list_snoozed(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
) -> AppResult<Json<Vec<SnoozeOut>>> {
    let rows = Snooze::find()
        .filter(snooze::Column::UserId.eq(user.id))
        .order_by_asc(snooze::Column::WakeAt)
        .all(&state.db)
        .await?;
    Ok(Json(
        rows.into_iter()
            .map(|s| {
                Ok(SnoozeOut {
                    id: s.id,
                    account_id: s.account_id,
                    folder: s.folder,
                    subject: state.cipher.open(&s.subject)?,
                    sender: state.cipher.open(&s.sender)?,
                    wake_at: s.wake_at,
                })
            })
            .collect::<AppResult<Vec<_>>>()?,
    ))
}

/// Brings a snoozed message back right now.
pub async fn wake_now(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    let s = Snooze::find_by_id(id)
        .one(&state.db)
        .await?
        .filter(|s| s.user_id == user.id)
        .ok_or(AppError::NotFound)?;
    ob::wake(&state, &s).await?;
    Snooze::delete_by_id(s.id).exec(&state.db).await?;
    Ok(Json(json!({"ok": true})))
}
