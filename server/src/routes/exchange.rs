//! Exchange Server (EWS) calendars and contact sources.
//!
//! A calendar with `source = "exchange"` (or a contact source with `kind = "exchange"`) keeps
//! the EWS URL in `external_url` / `url`. Credentials come from either the linked password
//! mailbox (`account_id`, the usual case) or the row's own `auth_user` / `auth_pass`.

use axum::{
    Json,
    extract::{Path, State},
};
use chrono::Utc;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, Condition, EntityTrait, IntoActiveModel,
    QueryFilter,
};
use serde_json::{Value, json};

use super::accounts::owned_account;
use crate::{
    auth::AuthUser,
    entities::{
        Calendar, Contact, ContactSource, Event, TaskList, account, calendar, contact, contact_source, event, task_list,
    },
    error::{AppError, AppResult},
    ews,
    state::AppState,
};

fn open_pass(state: &AppState, sealed: Option<&str>) -> Option<String> {
    sealed.and_then(|s| state.cipher.open(s).ok()).filter(|s| !s.is_empty())
}

/// A mailbox that can lend its login to EWS: Exchange or password-based IMAP accounts.
pub fn usable_mailbox(acc: &account::Model) -> AppResult<()> {
    if !matches!(acc.auth_type.as_str(), "password" | "ews") {
        return Err(AppError::bad(
            "link a mailbox connected with a password (Exchange accounts use their Exchange login)",
        ));
    }
    Ok(())
}

/// Builds EWS credentials for a stored calendar / contact source.
pub async fn creds(
    state: &AppState,
    user_id: i32,
    url: Option<&str>,
    account_id: Option<i32>,
    auth_user: Option<&str>,
    auth_pass: Option<&str>,
) -> AppResult<ews::Creds> {
    let url = url
        .filter(|u| !u.trim().is_empty())
        .ok_or_else(|| AppError::bad("this Exchange source has no EWS URL"))?
        .to_string();
    let own_user = auth_user.map(str::trim).filter(|u| !u.is_empty());
    let own_pass = open_pass(state, auth_pass);
    if let Some(aid) = account_id {
        let acc = owned_account(state, user_id, aid).await?;
        usable_mailbox(&acc)?;
        let password = match own_pass {
            Some(p) => p,
            None => state.cipher.decrypt(&acc.imap_password)?,
        };
        return Ok(ews::Creds {
            url,
            login: own_user.map(str::to_string).unwrap_or(acc.imap_username),
            password,
            accept_invalid_certs: acc.accept_invalid_certs,
        });
    }
    match (own_user, own_pass) {
        (Some(u), Some(p)) => Ok(ews::Creds {
            url,
            login: u.to_string(),
            password: p,
            accept_invalid_certs: false,
        }),
        _ => Err(AppError::bad(
            "link an Exchange mailbox or enter the Exchange username and password",
        )),
    }
}

/// For a new Exchange calendar / contact source: checks the login and finds (or verifies)
/// the EWS URL. Returns the normalised URL to store.
pub async fn resolve_url(
    state: &AppState,
    user_id: i32,
    url: Option<&str>,
    account_id: Option<i32>,
    auth_user: Option<&str>,
    auth_pass: Option<&str>,
) -> AppResult<String> {
    let given = match url.map(str::trim).filter(|u| !u.is_empty()) {
        Some(u) => Some(ews::normalize_url(u).ok_or_else(|| AppError::bad("invalid EWS URL"))?),
        None => None,
    };
    let acc = match account_id {
        Some(aid) => {
            let a = owned_account(state, user_id, aid).await?;
            usable_mailbox(&a)?;
            Some(a)
        }
        None => None,
    };
    // Credentials with a placeholder URL; the URL is filled in below.
    let mut c = creds(state, user_id, Some("-"), account_id, auth_user, auth_pass).await?;
    // An Exchange mailbox already knows its (verified) endpoint.
    let given = given.or_else(|| {
        acc.as_ref()
            .filter(|a| a.auth_type == "ews")
            .map(|a| a.imap_host.clone())
    });
    if let Some(u) = given {
        c.url = u.clone();
        ews::verify(&c).await?;
        return Ok(u);
    }
    let email = acc
        .as_ref()
        .map(|a| a.email.clone())
        .or_else(|| c.login.contains('@').then(|| c.login.clone()))
        .ok_or_else(|| {
            AppError::bad("enter the EWS URL, or sign in with your email address so it can be found")
        })?;
    let mut hints = vec![];
    if let Some(a) = &acc {
        for h in [&a.imap_host, &a.smtp_host] {
            if !h.is_empty() && !hints.contains(h) {
                hints.push(h.clone());
            }
        }
    }
    ews::autodiscover(&email, &c.login, &c.password, c.accept_invalid_certs, &hints).await
}

// ------------------------------------------------------------------ sync

fn attendees_json(ev: &ews::Event) -> String {
    let mut all = vec![];
    if let Some(o) = &ev.organizer {
        all.push(o.clone());
    }
    for a in &ev.attendees {
        if !all.iter().any(|x: &crate::calendar::Attendee| x.email.eq_ignore_ascii_case(&a.email)) {
            all.push(a.clone());
        }
    }
    serde_json::to_string(&all).unwrap_or_else(|_| "[]".into())
}

/// Pulls the mailbox calendar into `cal`. Items deleted in Outlook disappear here too.
pub async fn sync_calendar(state: &AppState, user_id: i32, cal: calendar::Model) -> AppResult<Value> {
    let c = creds(
        state,
        user_id,
        cal.external_url.as_deref(),
        cal.account_id,
        cal.auth_user.as_deref(),
        cal.auth_pass.as_deref(),
    )
    .await?;
    let (remote, from, to) = ews::fetch_events(&c).await?;
    let now = Utc::now().timestamp();
    let mut synced = 0u32;
    let mut seen = std::collections::HashSet::new();
    for ev in remote {
        seen.insert(ev.id.clone());
        let attendees = attendees_json(&ev);
        if let Some(existing) = Event::find()
            .filter(event::Column::CalendarId.eq(cal.id))
            .filter(event::Column::Uid.eq(&ev.id))
            .one(&state.db)
            .await?
        {
            let mut am = existing.into_active_model();
            am.summary = Set(ev.summary);
            am.description = Set(ev.description);
            am.location = Set(ev.location);
            am.start_at = Set(ev.start_at);
            am.end_at = Set(ev.end_at);
            am.all_day = Set(ev.all_day);
            am.tzid = Set(None);
            am.attendees = Set(attendees);
            am.updated_at = Set(now);
            am.update(&state.db).await?;
        } else {
            event::ActiveModel {
                calendar_id: Set(cal.id),
                uid: Set(ev.id),
                summary: Set(ev.summary),
                description: Set(ev.description),
                location: Set(ev.location),
                start_at: Set(ev.start_at),
                end_at: Set(ev.end_at),
                all_day: Set(ev.all_day),
                tzid: Set(None),
                attendees: Set(attendees),
                updated_at: Set(now),
                ..Default::default()
            }
            .insert(&state.db)
            .await?;
        }
        synced += 1;
    }
    // Remove synced items in the fetched window that Exchange no longer has. Rows without an
    // Exchange id (not pushed yet) are left alone.
    let stale = Event::find()
        .filter(event::Column::CalendarId.eq(cal.id))
        .filter(event::Column::StartAt.gte(from))
        .filter(event::Column::StartAt.lt(to))
        .all(&state.db)
        .await?
        .into_iter()
        .filter(|e| ews::is_item_id(&e.uid) && !seen.contains(&e.uid))
        .map(|e| e.id)
        .collect::<Vec<_>>();
    let removed = stale.len();
    if !stale.is_empty() {
        Event::delete_many()
            .filter(event::Column::Id.is_in(stale))
            .exec(&state.db)
            .await?;
    }
    let mut am = cal.into_active_model();
    am.sync_token = Set(Some(format!("ews:{now}")));
    am.update(&state.db).await?;
    Ok(json!({
        "synced": synced,
        "removed": removed,
        "message": format!("Exchange synced {synced} events"),
    }))
}

pub async fn sync_contacts(
    state: &AppState,
    user_id: i32,
    src: contact_source::Model,
) -> AppResult<Value> {
    let c = creds(
        state,
        user_id,
        src.url.as_deref(),
        src.account_id,
        src.auth_user.as_deref(),
        src.auth_pass.as_deref(),
    )
    .await?;
    let remote = ews::fetch_contacts(&c).await?;
    let mut synced = 0u32;
    for r in remote {
        if let Some(existing) = Contact::find()
            .filter(contact::Column::UserId.eq(user_id))
            .filter(
                Condition::any()
                    .add(contact::Column::Email.eq(&r.email))
                    .add(
                        Condition::all()
                            .add(contact::Column::ExternalId.eq(&r.id))
                            .add(contact::Column::SourceId.eq(src.id)),
                    ),
            )
            .one(&state.db)
            .await?
        {
            let mut am = existing.into_active_model();
            am.email = Set(r.email);
            if let Some(n) = r.name {
                am.name = Set(Some(n));
            }
            if let Some(t) = r.phone {
                am.phone = Set(Some(t));
            }
            if let Some(o) = r.org {
                am.org = Set(Some(o));
            }
            if let Some(n) = r.notes {
                am.notes = Set(Some(n));
            }
            am.source = Set("exchange".into());
            am.source_id = Set(Some(src.id));
            am.external_id = Set(Some(r.id));
            am.update(&state.db).await?;
        } else {
            contact::ActiveModel {
                user_id: Set(user_id),
                email: Set(r.email),
                name: Set(r.name),
                phone: Set(r.phone),
                org: Set(r.org),
                notes: Set(r.notes),
                times: Set(0),
                last_used: Set(0),
                source: Set("exchange".into()),
                source_id: Set(Some(src.id)),
                external_id: Set(Some(r.id)),
                ..Default::default()
            }
            .insert(&state.db)
            .await?;
        }
        synced += 1;
    }
    let mut am = src.into_active_model();
    am.sync_token = Set(Some(format!("ews:{}", Utc::now().timestamp())));
    am.update(&state.db).await?;
    Ok(json!({"synced": synced, "message": format!("Exchange synced {synced} contacts")}))
}

// ------------------------------------------------------------------ write-back

pub async fn put_event(
    state: &AppState,
    user_id: i32,
    cal: &calendar::Model,
    e: &event::Model,
) -> AppResult<Option<String>> {
    if cal.source != "exchange" {
        return Ok(None);
    }
    let c = creds(
        state,
        user_id,
        cal.external_url.as_deref(),
        cal.account_id,
        cal.auth_user.as_deref(),
        cal.auth_pass.as_deref(),
    )
    .await?;
    Ok(Some(ews::upsert_event(&c, e).await?))
}

pub async fn delete_event(
    state: &AppState,
    user_id: i32,
    cal: &calendar::Model,
    uid: &str,
) -> AppResult<()> {
    if cal.source != "exchange" || !ews::is_item_id(uid) {
        return Ok(());
    }
    let c = creds(
        state,
        user_id,
        cal.external_url.as_deref(),
        cal.account_id,
        cal.auth_user.as_deref(),
        cal.auth_pass.as_deref(),
    )
    .await?;
    ews::delete_event(&c, uid).await
}

async fn contact_creds(state: &AppState, c: &contact::Model) -> AppResult<Option<ews::Creds>> {
    if c.source != "exchange" {
        return Ok(None);
    }
    let Some(sid) = c.source_id else {
        return Ok(None);
    };
    let Some(src) = ContactSource::find_by_id(sid)
        .one(&state.db)
        .await?
        .filter(|s| s.user_id == c.user_id && s.kind == "exchange")
    else {
        return Ok(None);
    };
    Ok(Some(
        creds(
            state,
            c.user_id,
            src.url.as_deref(),
            src.account_id,
            src.auth_user.as_deref(),
            src.auth_pass.as_deref(),
        )
        .await?,
    ))
}

pub async fn put_contact(state: &AppState, c: &contact::Model) -> AppResult<Option<String>> {
    match contact_creds(state, c).await? {
        Some(cr) => Ok(Some(ews::upsert_contact(&cr, c).await?)),
        None => Ok(None),
    }
}

pub async fn delete_contact(state: &AppState, c: &contact::Model) -> AppResult<()> {
    let Some(id) = c.external_id.as_deref() else {
        return Ok(());
    };
    match contact_creds(state, c).await? {
        Some(cr) => ews::delete_contact(&cr, id).await,
        None => Ok(()),
    }
}

// ------------------------------------------------------------------ one-step setup

/// `POST /accounts/{id}/exchange` (`{"url": null}`): finds the mailbox's EWS endpoint once and adds (or reuses)
/// an Exchange calendar and contact source linked to it. The client then calls the usual
/// `/calendars/{id}/sync` and `/contact-sources/{id}/sync`.
#[derive(serde::Deserialize, Default)]
pub struct SetupInput {
    /// EWS URL when autodiscover isn't published; found automatically when empty.
    #[serde(default)]
    url: Option<String>,
}

pub async fn setup_for_account(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
    Json(input): Json<SetupInput>,
) -> AppResult<Json<Value>> {
    let acc = owned_account(&state, user.id, id).await?;
    usable_mailbox(&acc)?;

    let existing_cal = Calendar::find()
        .filter(calendar::Column::UserId.eq(user.id))
        .filter(calendar::Column::Source.eq("exchange"))
        .filter(calendar::Column::AccountId.eq(acc.id))
        .one(&state.db)
        .await?;
    let existing_src = ContactSource::find()
        .filter(contact_source::Column::UserId.eq(user.id))
        .filter(contact_source::Column::Kind.eq("exchange"))
        .filter(contact_source::Column::AccountId.eq(acc.id))
        .one(&state.db)
        .await?;

    let known = input
        .url
        .filter(|u| !u.trim().is_empty())
        .or_else(|| existing_cal.as_ref().and_then(|c| c.external_url.clone()))
        .or_else(|| existing_src.as_ref().and_then(|s| s.url.clone()));
    let url = resolve_url(&state, user.id, known.as_deref(), Some(acc.id), None, None).await?;

    let cal = match existing_cal {
        Some(c) => {
            let mut am = c.into_active_model();
            am.external_url = Set(Some(url.clone()));
            am.update(&state.db).await?
        }
        None => {
            calendar::ActiveModel {
                user_id: Set(user.id),
                name: Set(acc.name.clone()),
                color: Set("#0078d4".into()),
                source: Set("exchange".into()),
                external_url: Set(Some(url.clone())),
                account_id: Set(Some(acc.id)),
                created_at: Set(Utc::now()),
                ..Default::default()
            }
            .insert(&state.db)
            .await?
        }
    };
    let src = match existing_src {
        Some(s) => {
            let mut am = s.into_active_model();
            am.url = Set(Some(url.clone()));
            am.update(&state.db).await?
        }
        None => {
            contact_source::ActiveModel {
                user_id: Set(user.id),
                kind: Set("exchange".into()),
                url: Set(Some(url.clone())),
                account_id: Set(Some(acc.id)),
                created_at: Set(Utc::now()),
                ..Default::default()
            }
            .insert(&state.db)
            .await?
        }
    };
    let task_list_id = ensure_list(&state, user.id, &acc, "tasks", &url).await?;
    let memo_list_id = ensure_list(&state, user.id, &acc, "memos", &url).await?;
    Ok(Json(json!({
        "ews_url": url,
        "calendar_id": cal.id,
        "contact_source_id": src.id,
        "task_list_id": task_list_id,
        "memo_list_id": memo_list_id,
    })))
}

/// The mailbox's Exchange task or memo list, created on first setup.
async fn ensure_list(state: &AppState, user_id: i32, acc: &account::Model, kind: &str, url: &str) -> AppResult<i32> {
    let existing = TaskList::find()
        .filter(task_list::Column::UserId.eq(user_id))
        .filter(task_list::Column::Kind.eq(kind))
        .filter(task_list::Column::Source.eq("exchange"))
        .filter(task_list::Column::AccountId.eq(acc.id))
        .one(&state.db)
        .await?;
    let l = match existing {
        Some(l) => {
            let mut am = l.into_active_model();
            am.external_url = Set(Some(url.to_string()));
            am.update(&state.db).await?
        }
        None => {
            task_list::ActiveModel {
                user_id: Set(user_id),
                kind: Set(kind.into()),
                name: Set(acc.name.clone()),
                color: Set(if kind == "tasks" { "#0078d4" } else { "#ffb900" }.into()),
                source: Set("exchange".into()),
                external_url: Set(Some(url.to_string())),
                account_id: Set(Some(acc.id)),
                created_at: Set(Utc::now()),
                ..Default::default()
            }
            .insert(&state.db)
            .await?
        }
    };
    Ok(l.id)
}
