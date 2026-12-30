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
    entities::{Followup, followup, Contact, ContactSource, Outbox, Snooze, account, contact, outbox, snooze},
    error::{AppError, AppResult},
    outbox::{self as ob, SendInput},
    state::AppState,
};

fn open_dav_pass(state: &AppState, sealed: Option<&str>) -> Option<String> {
    sealed
        .and_then(|s| state.cipher.open(s).ok())
        .filter(|s| !s.is_empty())
}

fn contact_dav_uid(c: &contact::Model) -> String {
    c.external_id
        .clone()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("peltymail-{}", c.id))
}

async fn carddav_put_contact(state: &AppState, c: &contact::Model) -> AppResult<()> {
    if c.source != "carddav" {
        return Ok(());
    }
    let Some(sid) = c.source_id else {
        return Ok(());
    };
    let src = ContactSource::find_by_id(sid)
        .one(&state.db)
        .await?
        .filter(|s| s.user_id == c.user_id && s.kind == "carddav")
        .ok_or_else(|| AppError::bad("CardDAV source missing for this contact"))?;
    let collection = src
        .url
        .as_deref()
        .ok_or_else(|| AppError::bad("CardDAV source has no URL"))?;
    let pass = open_dav_pass(state, src.auth_pass.as_deref());
    let vcard = crate::dav::build_vcard(c);
    let url = crate::dav::object_url(collection, &contact_dav_uid(c), "vcf");
    crate::dav::put(
        &url,
        "text/vcard; charset=utf-8",
        &vcard,
        src.auth_user.as_deref(),
        pass.as_deref(),
    )
    .await?;
    Ok(())
}

async fn carddav_delete_contact(state: &AppState, c: &contact::Model) -> AppResult<()> {
    if c.source != "carddav" {
        return Ok(());
    }
    let Some(sid) = c.source_id else {
        return Ok(());
    };
    let Some(src) = ContactSource::find_by_id(sid)
        .one(&state.db)
        .await?
        .filter(|s| s.user_id == c.user_id && s.kind == "carddav")
    else {
        return Ok(());
    };
    let Some(collection) = src.url.as_deref() else {
        return Ok(());
    };
    let pass = open_dav_pass(state, src.auth_pass.as_deref());
    let url = crate::dav::object_url(collection, &contact_dav_uid(c), "vcf");
    crate::dav::delete(&url, src.auth_user.as_deref(), pass.as_deref()).await?;
    Ok(())
}

async fn provider_account_for_contact(
    state: &AppState,
    c: &contact::Model,
) -> AppResult<Option<account::Model>> {
    if !matches!(c.source.as_str(), "google" | "microsoft") {
        return Ok(None);
    }
    let Some(sid) = c.source_id else {
        return Ok(None);
    };
    let Some(src) = ContactSource::find_by_id(sid)
        .one(&state.db)
        .await?
        .filter(|s| s.user_id == c.user_id && s.kind == c.source)
    else {
        return Ok(None);
    };
    let Some(aid) = src.account_id else {
        return Ok(None);
    };
    let acc = owned_account(state, c.user_id, aid).await?;
    if acc.auth_type != c.source {
        return Err(AppError::bad(format!(
            "link a {} mailbox for this contact source",
            c.source
        )));
    }
    Ok(Some(acc))
}

async fn provider_put_contact(state: &AppState, c: &contact::Model) -> AppResult<Option<String>> {
    let Some(acc) = provider_account_for_contact(state, c).await? else {
        return Ok(None);
    };
    let remote_id = crate::provider_sync::upsert_contact(state, &acc, c).await?;
    Ok(Some(remote_id))
}

async fn provider_delete_contact(state: &AppState, c: &contact::Model) -> AppResult<()> {
    let Some(acc) = provider_account_for_contact(state, c).await? else {
        return Ok(());
    };
    let Some(ext) = c.external_id.as_deref() else {
        return Ok(());
    };
    crate::provider_sync::delete_contact(state, &acc, ext).await
}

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
    /// ask recipients for a read receipt when sending (Disposition-Notification-To)
    pub request_read_receipt: bool,
    /// take hidden images that report an opened mail out of mails
    pub block_trackers: bool,
    /// take tracking labels out of links
    pub clean_links: bool,
    /// sort the inbox into tabs
    pub inbox_tabs: bool,
    /// how notes look: theme, letters and width, such as "paper-serif-wide"
    pub notes_look: String,
    /// languages of the spelling checker, such as "en,de"; "" = those of the browser, "off" = none
    pub spell_langs: String,
    /// words it should accept
    pub spell_words: Vec<String>,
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
    request_read_receipt: Option<bool>,
    block_trackers: Option<bool>,
    clean_links: Option<bool>,
    inbox_tabs: Option<bool>,
    notes_look: Option<String>,
    spell_langs: Option<String>,
    spell_words: Option<Vec<String>>,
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
            // older setting / unset: default floating cards, not liquid glass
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
        request_read_receipt: get("request_read_receipt")
            .await
            .map(|v| v == "1")
            .unwrap_or(false),
        block_trackers: get("block_trackers").await.is_none_or(|v| v == "1"),
        clean_links: get("clean_links").await.is_none_or(|v| v == "1"),
        inbox_tabs: get("inbox_tabs").await.is_none_or(|v| v == "1"),
        notes_look: get("notes_look").await.unwrap_or_default(),
        spell_langs: get("spell_langs").await.unwrap_or_default(),
        spell_words: split_list(get("spell_words").await.and_then(|w| state.cipher.open(&w).ok())),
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
    if let Some(r) = p.request_read_receipt {
        state
            .set_setting(&key(user.id, "request_read_receipt"), &flag(r))
            .await?;
    }
    for (name, on) in [("block_trackers", p.block_trackers), ("clean_links", p.clean_links), ("inbox_tabs", p.inbox_tabs)] {
        if let Some(on) = on {
            state.set_setting(&key(user.id, name), &flag(on)).await?;
        }
    }
    if let Some(l) = p.notes_look {
        if !valid_slug(&l) {
            return Err(AppError::BadRequest("unknown look".into()));
        }
        state.set_setting(&key(user.id, "notes_look"), &l).await?;
    }
    if let Some(l) = p.spell_langs {
        if l.len() > 400 || !l.chars().all(|c| c.is_ascii_lowercase() || c == ',' || c == '-') {
            return Err(AppError::BadRequest("unknown language".into()));
        }
        state.set_setting(&key(user.id, "spell_langs"), &l).await?;
    }
    if let Some(mut words) = p.spell_words {
        words.retain(|w| !w.is_empty() && w.chars().count() <= 64 && !w.contains(|c: char| c == ',' || c.is_whitespace()));
        words.sort();
        words.dedup();
        if words.len() > 5000 {
            return Err(AppError::BadRequest("the dictionary is full".into()));
        }
        // names of people, for example
        state.set_setting(&key(user.id, "spell_words"), &state.cipher.seal(&words.join(","))?).await?;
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

#[derive(Deserialize)]
pub struct QuickReply {
    folder: String,
    text: String,
}

/// Answers the sender with plain words, as typed into a notification.
pub async fn quick_reply(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path((id, uid)): Path<(i32, u32)>,
    Json(input): Json<QuickReply>,
) -> AppResult<Json<Value>> {
    ob::quick_reply(&state, user.id, id, &input.folder, uid, &input.text).await?;
    Ok(Json(json!({"ok": true})))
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
    phone: Option<String>,
    org: Option<String>,
    notes: Option<String>,
    avatar_url: Option<String>,
    source: String,
}

fn contact_out(c: contact::Model) -> ContactOut {
    ContactOut {
        id: c.id,
        email: c.email,
        name: c.name,
        times: c.times,
        phone: c.phone,
        org: c.org,
        notes: c.notes,
        avatar_url: c.avatar_url,
        source: c.source,
    }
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
    Ok(Json(rows.into_iter().map(contact_out).collect()))
}

#[derive(Deserialize)]
pub struct ContactInput {
    email: String,
    name: Option<String>,
    #[serde(default)]
    phone: Option<String>,
    #[serde(default)]
    org: Option<String>,
    #[serde(default)]
    notes: Option<String>,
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
        phone: Set(input.phone.filter(|n| !n.trim().is_empty())),
        org: Set(input.org.filter(|n| !n.trim().is_empty())),
        notes: Set(input.notes.filter(|n| !n.trim().is_empty())),
        source: Set("local".into()),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;
    Ok(Json(contact_out(c)))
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
    am.phone = Set(input.phone.filter(|n| !n.trim().is_empty()));
    am.org = Set(input.org.filter(|n| !n.trim().is_empty()));
    am.notes = Set(input.notes.filter(|n| !n.trim().is_empty()));
    let mut c = am.update(&state.db).await?;
    carddav_put_contact(&state, &c).await?;
    if let Some(remote_id) = provider_put_contact(&state, &c).await? {
        if c.external_id.as_deref() != Some(remote_id.as_str()) {
            let mut am = c.into_active_model();
            am.external_id = Set(Some(remote_id));
            c = am.update(&state.db).await?;
        }
    }
    if let Some(remote_id) = super::exchange::put_contact(&state, &c).await? {
        if c.external_id.as_deref() != Some(remote_id.as_str()) {
            let mut am = c.into_active_model();
            am.external_id = Set(Some(remote_id));
            c = am.update(&state.db).await?;
        }
    }
    Ok(Json(contact_out(c)))
}

pub async fn delete_contact(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    let c = Contact::find_by_id(id)
        .one(&state.db)
        .await?
        .filter(|c| c.user_id == user.id)
        .ok_or(AppError::NotFound)?;
    carddav_delete_contact(&state, &c).await?;
    provider_delete_contact(&state, &c).await?;
    super::exchange::delete_contact(&state, &c).await?;
    Contact::delete_by_id(c.id).exec(&state.db).await?;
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

#[derive(Serialize)]
pub struct FollowupOut {
    id: i32,
    account_id: i32,
    message_id: String,
    subject: String,
    recipients: String,
    sent_at: i64,
    due_at: i64,
    reminded: bool,
}

/// Sent messages still waiting for an answer.
pub async fn list_followups(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
) -> AppResult<Json<Vec<FollowupOut>>> {
    let rows = Followup::find()
        .filter(followup::Column::UserId.eq(user.id))
        .order_by_asc(followup::Column::DueAt)
        .all(&state.db)
        .await?;
    let out = rows.into_iter().map(|f| {
        Ok(FollowupOut {
            id: f.id,
            account_id: f.account_id,
            message_id: format!("<{}>", f.message_id),
            subject: state.cipher.open(&f.subject)?,
            recipients: state.cipher.open(&f.recipients)?,
            sent_at: f.sent_at,
            due_at: f.due_at,
            reminded: f.reminded,
        })
    });
    Ok(Json(out.collect::<AppResult<Vec<_>>>()?))
}

pub async fn delete_followup(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    Followup::delete_many()
        .filter(followup::Column::Id.eq(id))
        .filter(followup::Column::UserId.eq(user.id))
        .exec(&state.db)
        .await?;
    Ok(Json(json!({"ok": true})))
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
