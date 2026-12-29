//! Rules, templates and webhooks.

use axum::{
    Json,
    extract::{Path, State},
};
use chrono::Utc;
use futures::TryStreamExt;
use rand::Rng;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, IntoActiveModel, QueryFilter,
    QueryOrder,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::accounts::owned_account;
use crate::{
    auth::AuthUser,
    automation::{self, Actions, Conditions},
    entities::{Identity, Rule, Template, Webhook, identity, rule, template, webhook},
    error::{AppError, AppResult},
    mail::{
        self, imap,
        parse::{self, Flags, SummaryInput},
    },
    state::AppState,
};

// ---------------------------------------------------------------- rules

#[derive(Serialize)]
pub struct RuleOut {
    id: i32,
    name: String,
    enabled: bool,
    position: i32,
    account_id: Option<i32>,
    conditions: Conditions,
    actions: Actions,
}

fn rule_out(r: rule::Model) -> RuleOut {
    RuleOut {
        id: r.id,
        name: r.name,
        enabled: r.enabled,
        position: r.position,
        account_id: r.account_id,
        conditions: serde_json::from_str(&r.conditions).unwrap_or_default(),
        actions: serde_json::from_str(&r.actions).unwrap_or_default(),
    }
}

#[derive(Deserialize)]
pub struct RuleInput {
    name: String,
    #[serde(default = "yes")]
    enabled: bool,
    account_id: Option<i32>,
    conditions: Conditions,
    actions: Actions,
    position: Option<i32>,
}

fn yes() -> bool {
    true
}

async fn check_rule(state: &AppState, user_id: i32, input: &RuleInput) -> AppResult<()> {
    if input.name.trim().is_empty() {
        return Err(AppError::BadRequest("give the rule a name".into()));
    }
    let c = &input.conditions;
    let any_cond = [&c.from, &c.to, &c.subject]
        .iter()
        .any(|v| v.as_deref().is_some_and(|s| !s.trim().is_empty()))
        || c.has_attachment.is_some();
    if !any_cond {
        return Err(AppError::BadRequest("add at least one condition".into()));
    }
    let a = &input.actions;
    if a.move_to.as_deref().is_none_or(|m| m.trim().is_empty())
        && !a.mark_read
        && !a.star
        && a.notify.is_none()
        && a.webhook_id.is_none()
    {
        return Err(AppError::BadRequest("add at least one action".into()));
    }
    if let Some(n) = a.notify.as_deref() {
        if n != "never" && n != "always" {
            return Err(AppError::BadRequest(
                "notify must be \"never\" or \"always\"".into(),
            ));
        }
    }
    if let Some(id) = input.account_id {
        owned_account(state, user_id, id).await?;
    }
    if let Some(w) = a.webhook_id {
        owned_webhook(state, user_id, w).await?;
    }
    Ok(())
}

pub async fn rules(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
) -> AppResult<Json<Vec<RuleOut>>> {
    let rows = Rule::find()
        .filter(rule::Column::UserId.eq(user.id))
        .order_by_asc(rule::Column::Position)
        .order_by_asc(rule::Column::Id)
        .all(&state.db)
        .await?;
    Ok(Json(rows.into_iter().map(rule_out).collect()))
}

pub async fn create_rule(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Json(input): Json<RuleInput>,
) -> AppResult<Json<RuleOut>> {
    check_rule(&state, user.id, &input).await?;
    let last = Rule::find()
        .filter(rule::Column::UserId.eq(user.id))
        .order_by_desc(rule::Column::Position)
        .one(&state.db)
        .await?;
    let r = rule::ActiveModel {
        user_id: Set(user.id),
        account_id: Set(input.account_id),
        name: Set(input.name.trim().to_string()),
        enabled: Set(input.enabled),
        position: Set(input
            .position
            .unwrap_or_else(|| last.map(|l| l.position + 1).unwrap_or(0))),
        conditions: Set(serde_json::to_string(&input.conditions).unwrap()),
        actions: Set(serde_json::to_string(&input.actions).unwrap()),
        created_at: Set(Utc::now()),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;
    Ok(Json(rule_out(r)))
}

async fn owned_rule(state: &AppState, user_id: i32, id: i32) -> AppResult<rule::Model> {
    Rule::find_by_id(id)
        .filter(rule::Column::UserId.eq(user_id))
        .one(&state.db)
        .await?
        .ok_or(AppError::NotFound)
}

pub async fn update_rule(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
    Json(input): Json<RuleInput>,
) -> AppResult<Json<RuleOut>> {
    let r = owned_rule(&state, user.id, id).await?;
    check_rule(&state, user.id, &input).await?;
    let mut am = r.into_active_model();
    am.name = Set(input.name.trim().to_string());
    am.enabled = Set(input.enabled);
    am.account_id = Set(input.account_id);
    am.conditions = Set(serde_json::to_string(&input.conditions).unwrap());
    am.actions = Set(serde_json::to_string(&input.actions).unwrap());
    if let Some(p) = input.position {
        am.position = Set(p);
    }
    Ok(Json(rule_out(am.update(&state.db).await?)))
}

pub async fn delete_rule(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    let r = owned_rule(&state, user.id, id).await?;
    Rule::delete_by_id(r.id).exec(&state.db).await?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
pub struct Order {
    ids: Vec<i32>,
}

pub async fn reorder_rules(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Json(o): Json<Order>,
) -> AppResult<Json<Value>> {
    for (pos, id) in o.ids.iter().enumerate() {
        if let Ok(r) = owned_rule(&state, user.id, *id).await {
            let mut am = r.into_active_model();
            am.position = Set(pos as i32);
            am.update(&state.db).await?;
        }
    }
    Ok(Json(json!({"ok": true})))
}

/// Runs one rule over the newest INBOX messages of every matching account (no notifications).
pub async fn run_rule(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    let r = owned_rule(&state, user.id, id).await?;
    let accounts = crate::entities::Account::find()
        .filter(crate::entities::account::Column::UserId.eq(user.id))
        .all(&state.db)
        .await?
        .into_iter()
        .filter(|a| r.account_id.is_none_or(|x| x == a.id));
    let mut matched = 0usize;
    for acc in accounts {
        let identities = Identity::find()
            .filter(identity::Column::AccountId.eq(acc.id))
            .all(&state.db)
            .await?;
        if mail::is_jmap(&acc) || mail::is_ews(&acc) {
            let f = crate::jmap::ListFilter {
                text: None,
                to: None,
                unread: false,
                flagged: false,
            };
            let (_, list) = super::mail::live_list(&state, &acc, "INBOX", 0, 500, f, &identities).await?;
            let decisions: Vec<_> = list
                .iter()
                .map(|s| (s.uid, automation::decide(std::slice::from_ref(&r), s)))
                .filter(|(_, d)| {
                    d.move_to.is_some() || d.mark_read || d.star || !d.label_ids.is_empty()
                })
                .collect();
            matched += decisions.len();
            crate::routes::suite::apply_rule_labels(&state, &acc, "INBOX", &decisions).await?;
            if mail::is_ews(&acc) {
                mail::ews_mail::apply(&state, &acc, &decisions).await?;
            } else {
                crate::jmap::apply(&state, &acc, &decisions).await?;
            }
            continue;
        }
        let mut sess = mail::connect_imap(&state, &acc).await?;
        let mb = imap::select(&mut sess, "INBOX").await?;
        if mb.exists == 0 {
            imap::logout(sess).await;
            continue;
        }
        let start = mb.exists.saturating_sub(499).max(1);
        let fetched: Vec<_> = sess
            .fetch(
                format!("{start}:*"),
                "(UID FLAGS RFC822.SIZE BODY.PEEK[HEADER])",
            )
            .await?
            .try_collect()
            .await?;
        let list: Vec<_> = fetched
            .iter()
            .filter_map(|f| {
                Some(parse::summary(
                    SummaryInput {
                        uid: f.uid?,
                        raw_header: f.header()?,
                        flags: Flags::from_imap(f.flags()),
                        size: f.size.unwrap_or(0),
                        internal_date: None,
                        text_part: None,
                    },
                    &identities,
                ))
            })
            .collect();
        let decisions: Vec<_> = list
            .iter()
            .map(|s| (s.uid, automation::decide(std::slice::from_ref(&r), s)))
            .filter(|(_, d)| {
                d.move_to.is_some() || d.mark_read || d.star || !d.label_ids.is_empty()
            })
            .collect();
        matched += decisions.len();
        if !decisions.is_empty() {
            crate::routes::suite::apply_rule_labels(&state, &acc, "INBOX", &decisions).await?;
            automation::apply(&mut sess, &decisions).await?;
        }
        imap::logout(sess).await;
        state.events.send(
            user.id,
            json!({"type": "new_mail", "account_id": acc.id, "folder": "INBOX", "count": 0}),
        );
    }
    Ok(Json(json!({"matched": matched})))
}

// ---------------------------------------------------------------- templates

#[derive(Serialize)]
pub struct TemplateOut {
    id: i32,
    name: String,
    subject: String,
    body: String,
}

#[derive(Deserialize)]
pub struct TemplateInput {
    name: String,
    #[serde(default)]
    subject: String,
    #[serde(default)]
    body: String,
}

fn tpl_out(state: &AppState, t: template::Model) -> AppResult<TemplateOut> {
    Ok(TemplateOut {
        id: t.id,
        name: t.name,
        subject: state.cipher.open(&t.subject)?,
        body: state.cipher.open(&t.body)?,
    })
}

fn check_tpl(t: &TemplateInput) -> AppResult<()> {
    if t.name.trim().is_empty() {
        return Err(AppError::BadRequest("give the template a name".into()));
    }
    if t.body.len() > 512 * 1024 {
        return Err(AppError::BadRequest("template is too large".into()));
    }
    Ok(())
}

pub async fn templates(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
) -> AppResult<Json<Vec<TemplateOut>>> {
    let rows = Template::find()
        .filter(template::Column::UserId.eq(user.id))
        .order_by_asc(template::Column::Name)
        .all(&state.db)
        .await?;
    Ok(Json(
        rows.into_iter()
            .map(|t| tpl_out(&state, t))
            .collect::<AppResult<Vec<_>>>()?,
    ))
}

pub async fn create_template(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Json(t): Json<TemplateInput>,
) -> AppResult<Json<TemplateOut>> {
    check_tpl(&t)?;
    let m = template::ActiveModel {
        user_id: Set(user.id),
        name: Set(t.name.trim().into()),
        subject: Set(state.cipher.seal(&t.subject)?),
        body: Set(state.cipher.seal(&ammonia::clean(&t.body))?),
        created_at: Set(Utc::now()),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;
    Ok(Json(tpl_out(&state, m)?))
}

async fn owned_template(state: &AppState, user_id: i32, id: i32) -> AppResult<template::Model> {
    Template::find_by_id(id)
        .filter(template::Column::UserId.eq(user_id))
        .one(&state.db)
        .await?
        .ok_or(AppError::NotFound)
}

pub async fn update_template(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
    Json(t): Json<TemplateInput>,
) -> AppResult<Json<TemplateOut>> {
    check_tpl(&t)?;
    let mut am = owned_template(&state, user.id, id)
        .await?
        .into_active_model();
    am.name = Set(t.name.trim().into());
    am.subject = Set(state.cipher.seal(&t.subject)?);
    am.body = Set(state.cipher.seal(&ammonia::clean(&t.body))?);
    Ok(Json(tpl_out(&state, am.update(&state.db).await?)?))
}

pub async fn delete_template(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    let t = owned_template(&state, user.id, id).await?;
    Template::delete_by_id(t.id).exec(&state.db).await?;
    Ok(Json(json!({"ok": true})))
}

// ---------------------------------------------------------------- webhooks

#[derive(Serialize)]
pub struct WebhookOut {
    id: i32,
    name: String,
    kind: String,
    /// shown masked: scheme + host only
    url_hint: String,
    has_secret: bool,
    filter_to: Option<String>,
    account_id: Option<i32>,
    enabled: bool,
    last_status: Option<String>,
}

fn url_hint(url: &str) -> String {
    match url::Url::parse(url) {
        Ok(u) => format!("{}://{}/…", u.scheme(), u.host_str().unwrap_or("")),
        Err(_) => "…".into(),
    }
}

fn hook_out(state: &AppState, h: webhook::Model) -> WebhookOut {
    let url = state.cipher.decrypt(&h.url).unwrap_or_default();
    WebhookOut {
        id: h.id,
        name: h.name,
        kind: h.kind,
        url_hint: url_hint(&url),
        has_secret: h.secret.is_some(),
        filter_to: h.filter_to,
        account_id: h.account_id,
        enabled: h.enabled,
        last_status: h.last_status,
    }
}

#[derive(Deserialize)]
pub struct WebhookInput {
    name: String,
    /// "discord" | "json"
    kind: String,
    /// required on create; empty on update keeps the old one
    url: Option<String>,
    filter_to: Option<String>,
    account_id: Option<i32>,
    #[serde(default = "yes")]
    enabled: bool,
    /// true: generate a new signing secret (json webhooks)
    #[serde(default)]
    rotate_secret: bool,
}

fn check_url(url: &str, kind: &str) -> AppResult<()> {
    let u =
        url::Url::parse(url).map_err(|_| AppError::BadRequest("that isn't a valid URL".into()))?;
    if u.scheme() != "https" && u.scheme() != "http" {
        return Err(AppError::BadRequest(
            "the URL must start with https://".into(),
        ));
    }
    if kind == "discord" {
        let host = u.host_str().unwrap_or("");
        let ok = [
            "discord.com",
            "discordapp.com",
            "ptb.discord.com",
            "canary.discord.com",
        ]
        .contains(&host)
            && u.path().starts_with("/api/webhooks/");
        if !ok {
            return Err(AppError::BadRequest(
                "paste a Discord webhook URL (https://discord.com/api/webhooks/…)".into(),
            ));
        }
    }
    Ok(())
}

async fn owned_webhook(state: &AppState, user_id: i32, id: i32) -> AppResult<webhook::Model> {
    Webhook::find_by_id(id)
        .filter(webhook::Column::UserId.eq(user_id))
        .one(&state.db)
        .await?
        .ok_or(AppError::NotFound)
}

fn new_secret() -> String {
    let mut b = [0u8; 24];
    rand::rng().fill_bytes(&mut b);
    format!("whsec_{}", hex::encode(b))
}

fn clean_filter(f: Option<String>) -> Option<String> {
    f.map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty())
}

pub async fn webhooks(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
) -> AppResult<Json<Vec<WebhookOut>>> {
    let rows = Webhook::find()
        .filter(webhook::Column::UserId.eq(user.id))
        .order_by_asc(webhook::Column::Id)
        .all(&state.db)
        .await?;
    Ok(Json(
        rows.into_iter().map(|h| hook_out(&state, h)).collect(),
    ))
}

pub async fn create_webhook(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Json(w): Json<WebhookInput>,
) -> AppResult<Json<Value>> {
    if w.kind != "discord" && w.kind != "json" {
        return Err(AppError::BadRequest("kind must be discord or json".into()));
    }
    let url = w
        .url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .ok_or_else(|| AppError::BadRequest("paste the webhook URL".into()))?;
    check_url(url, &w.kind)?;
    if let Some(id) = w.account_id {
        owned_account(&state, user.id, id).await?;
    }
    let secret = (w.kind == "json").then(new_secret);
    let h = webhook::ActiveModel {
        user_id: Set(user.id),
        name: Set(if w.name.trim().is_empty() {
            "Webhook".into()
        } else {
            w.name.trim().into()
        }),
        kind: Set(w.kind.clone()),
        url: Set(state.cipher.encrypt(url)?),
        secret: Set(secret
            .as_deref()
            .map(|s| state.cipher.encrypt(s))
            .transpose()?),
        filter_to: Set(clean_filter(w.filter_to)),
        account_id: Set(w.account_id),
        enabled: Set(w.enabled),
        last_status: Set(None),
        created_at: Set(Utc::now()),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;
    // the secret is shown exactly once
    Ok(Json(
        json!({"webhook": hook_out(&state, h), "secret": secret}),
    ))
}

pub async fn update_webhook(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
    Json(w): Json<WebhookInput>,
) -> AppResult<Json<Value>> {
    let h = owned_webhook(&state, user.id, id).await?;
    let kind = h.kind.clone();
    let mut am = h.into_active_model();
    if let Some(url) = w.url.as_deref().map(str::trim).filter(|u| !u.is_empty()) {
        check_url(url, &kind)?;
        am.url = Set(state.cipher.encrypt(url)?);
    }
    if let Some(id) = w.account_id {
        owned_account(&state, user.id, id).await?;
    }
    am.name = Set(if w.name.trim().is_empty() {
        "Webhook".into()
    } else {
        w.name.trim().into()
    });
    am.filter_to = Set(clean_filter(w.filter_to));
    am.account_id = Set(w.account_id);
    am.enabled = Set(w.enabled);
    let mut secret = None;
    if w.rotate_secret && kind == "json" {
        let s = new_secret();
        am.secret = Set(Some(state.cipher.encrypt(&s)?));
        secret = Some(s);
    }
    let h = am.update(&state.db).await?;
    Ok(Json(
        json!({"webhook": hook_out(&state, h), "secret": secret}),
    ))
}

pub async fn delete_webhook(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    let h = owned_webhook(&state, user.id, id).await?;
    Webhook::delete_by_id(h.id).exec(&state.db).await?;
    Ok(Json(json!({"ok": true})))
}

pub async fn test_webhook(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    let h = owned_webhook(&state, user.id, id).await?;
    let event = json!({
        "event": "test",
        "account": {"id": 0, "email": user.email, "name": "PeltyMail"},
        "message": {
            "uid": 0, "folder": "INBOX", "subject": "Test from PeltyMail",
            "from": {"name": "PeltyMail", "address": user.email},
            "to": [], "cc": [], "date": Utc::now().timestamp(),
            "preview": "If you can read this, your webhook works.",
            "sent_to": user.email, "has_attachments": false, "message_id": null,
        }
    });
    match automation::deliver_webhook(&state, h, event).await {
        Ok(code) => Ok(Json(json!({"ok": true, "status": code}))),
        Err(e) => Err(AppError::Upstream(format!(
            "the webhook didn't accept it: {e}"
        ))),
    }
}
