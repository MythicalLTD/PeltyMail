//! Suite features: calendar, labels, search, vacation, PGP pubkeys, AI proxy, shared mail.

use axum::{
    Json,
    extract::{Path, Query, State},
};
use chrono::Utc;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, Condition, EntityTrait, IntoActiveModel,
    PaginatorTrait, QueryFilter, QueryOrder,
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::accounts::{accessible_account, owned_account};
use crate::{
    auth::{AdminUser, AuthUser},
    calendar::Invite,
    entities::{
        Account, Calendar, Contact, ContactSource, Event, Label, MessageAssignment,
        MessageLabel, MessageNote, PgpPubkey, SavedSearch, SharedMailbox, User, VacationReply,
        VacationSetting, account, calendar, contact, contact_source, event, label,
        message_assignment, message_label, message_note, pgp_pubkey, saved_search,
        shared_mailbox, vacation_reply, vacation_setting,
    },
    error::{AppError, AppResult},
    state::AppState,
};

pub async fn feature_enabled(state: &AppState, key: &str, default: bool) -> bool {
    match state.get_setting(key).await.as_deref() {
        Some("true") => true,
        Some("false") => false,
        _ => default,
    }
}

pub async fn features(State(state): State<AppState>, AuthUser { .. }: AuthUser) -> AppResult<Json<Value>> {
    Ok(Json(json!({
        "calendar": feature_enabled(&state, "feature_calendar", true).await,
        "ai": feature_enabled(&state, "feature_ai", false).await,
        "pgp": feature_enabled(&state, "feature_pgp", true).await,
        "shared_mail": feature_enabled(&state, "feature_shared_mail", false).await,
    })))
}

// ---------------------------------------------------------------- calendar

fn cal_out(c: &calendar::Model) -> Value {
    json!({
        "id": c.id,
        "name": c.name,
        "color": c.color,
        "source": c.source,
        "external_url": c.external_url,
        "external_id": c.external_id,
        "account_id": c.account_id,
        "has_auth": c.auth_user.as_ref().is_some_and(|u| !u.is_empty()),
    })
}

fn seal_dav_pass(state: &AppState, pass: Option<String>) -> AppResult<Option<String>> {
    match pass.filter(|p| !p.is_empty()) {
        Some(p) => Ok(Some(state.cipher.seal(&p)?)),
        None => Ok(None),
    }
}

fn open_dav_pass(state: &AppState, sealed: Option<&str>) -> Option<String> {
    sealed.and_then(|s| state.cipher.open(s).ok()).filter(|s| !s.is_empty())
}

fn event_out(e: &event::Model) -> Value {
    json!({
        "id": e.id,
        "calendar_id": e.calendar_id,
        "uid": e.uid,
        "summary": e.summary,
        "description": e.description,
        "location": e.location,
        "start_at": e.start_at,
        "end_at": e.end_at,
        "all_day": e.all_day,
        "tzid": e.tzid,
        "rrule": e.rrule,
        "attendees": serde_json::from_str::<Value>(&e.attendees).unwrap_or(json!([])),
        "updated_at": e.updated_at,
    })
}

async fn owned_calendar(state: &AppState, user_id: i32, id: i32) -> AppResult<calendar::Model> {
    Calendar::find_by_id(id)
        .one(&state.db)
        .await?
        .filter(|c| c.user_id == user_id)
        .ok_or(AppError::NotFound)
}

pub async fn ensure_default_calendar(state: &AppState, user_id: i32) -> AppResult<calendar::Model> {
    if let Some(c) = Calendar::find()
        .filter(calendar::Column::UserId.eq(user_id))
        .order_by_asc(calendar::Column::Id)
        .one(&state.db)
        .await?
    {
        return Ok(c);
    }
    Ok(calendar::ActiveModel {
        user_id: Set(user_id),
        name: Set("My calendar".into()),
        color: Set("#0a84ff".into()),
        source: Set("local".into()),
        created_at: Set(Utc::now()),
        ..Default::default()
    }
    .insert(&state.db)
    .await?)
}

pub async fn upsert_invite_event(
    state: &AppState,
    user_id: i32,
    inv: &Invite,
    status: &str,
) -> AppResult<()> {
    if !feature_enabled(state, "feature_calendar", true).await {
        return Ok(());
    }
    let cal = ensure_default_calendar(state, user_id).await?;
    let start = inv.start.unwrap_or_else(|| Utc::now().timestamp());
    let end = inv.end.unwrap_or(start + 3600);
    let attendees = serde_json::to_string(&inv.attendees).unwrap_or_else(|_| "[]".into());
    let now = Utc::now().timestamp();
    if let Some(existing) = Event::find()
        .filter(event::Column::CalendarId.eq(cal.id))
        .filter(event::Column::Uid.eq(&inv.uid))
        .one(&state.db)
        .await?
    {
        let mut am = existing.into_active_model();
        am.summary = Set(inv.summary.clone());
        am.description = Set(inv.description.clone());
        am.location = Set(inv.location.clone());
        am.start_at = Set(start);
        am.end_at = Set(end);
        am.all_day = Set(inv.all_day);
        am.tzid = Set(inv.tzid.clone());
        am.attendees = Set(attendees);
        am.raw_ics = Set(Some(inv.ics()));
        am.updated_at = Set(now);
        am.update(&state.db).await?;
    } else if status != "DECLINED" {
        event::ActiveModel {
            calendar_id: Set(cal.id),
            uid: Set(inv.uid.clone()),
            summary: Set(inv.summary.clone()),
            description: Set(inv.description.clone()),
            location: Set(inv.location.clone()),
            start_at: Set(start),
            end_at: Set(end),
            all_day: Set(inv.all_day),
            tzid: Set(inv.tzid.clone()),
            attendees: Set(attendees),
            raw_ics: Set(Some(inv.ics())),
            updated_at: Set(now),
            ..Default::default()
        }
        .insert(&state.db)
        .await?;
    }
    let _ = status;
    Ok(())
}

pub async fn list_calendars(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
) -> AppResult<Json<Value>> {
    if !feature_enabled(&state, "feature_calendar", true).await {
        return Err(AppError::Forbidden("calendar is disabled on this server".into()));
    }
    ensure_default_calendar(&state, user.id).await?;
    let rows = Calendar::find()
        .filter(calendar::Column::UserId.eq(user.id))
        .order_by_asc(calendar::Column::Name)
        .all(&state.db)
        .await?;
    Ok(Json(json!(rows.iter().map(cal_out).collect::<Vec<_>>())))
}

#[derive(Deserialize)]
pub struct CalendarInput {
    name: String,
    #[serde(default)]
    color: Option<String>,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    external_url: Option<String>,
    #[serde(default)]
    account_id: Option<i32>,
    #[serde(default)]
    auth_user: Option<String>,
    #[serde(default)]
    auth_pass: Option<String>,
}

pub async fn create_calendar(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Json(input): Json<CalendarInput>,
) -> AppResult<Json<Value>> {
    if !feature_enabled(&state, "feature_calendar", true).await {
        return Err(AppError::Forbidden("calendar is disabled on this server".into()));
    }
    let name = input.name.trim();
    if name.is_empty() {
        return Err(AppError::bad("name required"));
    }
    let source = input.source.unwrap_or_else(|| "local".into());
    if !matches!(source.as_str(), "local" | "caldav" | "google" | "microsoft" | "exchange") {
        return Err(AppError::bad("invalid source"));
    }
    if matches!(source.as_str(), "google" | "microsoft") && input.account_id.is_none() {
        return Err(AppError::bad("link an OAuth mailbox to this calendar"));
    }
    if let Some(aid) = input.account_id {
        let acc = owned_account(&state, user.id, aid).await?;
        if matches!(source.as_str(), "google" | "microsoft") && acc.auth_type != source {
            return Err(AppError::bad(format!(
                "mailbox must be a {source} OAuth account"
            )));
        }
    }
    let auth_pass = seal_dav_pass(&state, input.auth_pass)?;
    // Exchange: check the login and find the EWS endpoint before saving.
    let external_url = if source == "exchange" {
        Some(
            super::exchange::resolve_url(
                &state,
                user.id,
                input.external_url.as_deref(),
                input.account_id,
                input.auth_user.as_deref(),
                auth_pass.as_deref(),
            )
            .await?,
        )
    } else {
        input.external_url
    };
    let c = calendar::ActiveModel {
        user_id: Set(user.id),
        name: Set(name.to_string()),
        color: Set(input.color.unwrap_or_else(|| "#0a84ff".into())),
        source: Set(source),
        external_url: Set(external_url),
        account_id: Set(input.account_id),
        auth_user: Set(input.auth_user.filter(|s| !s.trim().is_empty())),
        auth_pass: Set(auth_pass),
        created_at: Set(Utc::now()),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;
    Ok(Json(cal_out(&c)))
}

pub async fn update_calendar(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
    Json(input): Json<CalendarInput>,
) -> AppResult<Json<Value>> {
    let c = owned_calendar(&state, user.id, id).await?;
    let is_exchange = c.source == "exchange";
    let mut am = c.into_active_model();
    let name = input.name.trim();
    if name.is_empty() {
        return Err(AppError::bad("name required"));
    }
    am.name = Set(name.to_string());
    if let Some(color) = input.color {
        am.color = Set(color);
    }
    if let Some(url) = input.external_url {
        let url = if is_exchange {
            crate::ews::normalize_url(&url).ok_or_else(|| AppError::bad("invalid EWS URL"))?
        } else {
            url
        };
        am.external_url = Set(Some(url));
    }
    if let Some(u) = input.auth_user {
        am.auth_user = Set(Some(u).filter(|s| !s.trim().is_empty()));
    }
    if input.auth_pass.as_ref().is_some_and(|p| !p.is_empty()) {
        am.auth_pass = Set(seal_dav_pass(&state, input.auth_pass)?);
    }
    Ok(Json(cal_out(&am.update(&state.db).await?)))
}

pub async fn delete_calendar(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    let c = owned_calendar(&state, user.id, id).await?;
    let count = Calendar::find()
        .filter(calendar::Column::UserId.eq(user.id))
        .count(&state.db)
        .await?;
    if count <= 1 {
        return Err(AppError::bad("keep at least one calendar"));
    }
    Calendar::delete_by_id(c.id).exec(&state.db).await?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
pub struct EventRange {
    from: Option<i64>,
    to: Option<i64>,
}

pub async fn list_events(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
    Query(q): Query<EventRange>,
) -> AppResult<Json<Value>> {
    let _ = owned_calendar(&state, user.id, id).await?;
    let mut find = Event::find().filter(event::Column::CalendarId.eq(id));
    if let Some(from) = q.from {
        find = find.filter(event::Column::EndAt.gte(from));
    }
    if let Some(to) = q.to {
        find = find.filter(event::Column::StartAt.lte(to));
    }
    let rows = find.order_by_asc(event::Column::StartAt).all(&state.db).await?;
    Ok(Json(json!(rows.iter().map(event_out).collect::<Vec<_>>())))
}

#[derive(Deserialize)]
pub struct EventInput {
    summary: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    location: Option<String>,
    start_at: i64,
    end_at: i64,
    #[serde(default)]
    all_day: bool,
    #[serde(default)]
    tzid: Option<String>,
    #[serde(default)]
    rrule: Option<String>,
    #[serde(default)]
    attendees: Option<Value>,
    #[serde(default)]
    uid: Option<String>,
}

async fn caldav_put_event(
    state: &AppState,
    cal: &calendar::Model,
    e: &event::Model,
) -> AppResult<()> {
    if cal.source != "caldav" {
        return Ok(());
    }
    let collection = cal
        .external_url
        .as_deref()
        .ok_or_else(|| AppError::bad("CalDAV calendar has no URL"))?;
    let pass = open_dav_pass(state, cal.auth_pass.as_deref());
    let ics = crate::dav::build_event_ics(e);
    let url = crate::dav::object_url(collection, &e.uid, "ics");
    crate::dav::put(
        &url,
        "text/calendar; charset=utf-8",
        &ics,
        cal.auth_user.as_deref(),
        pass.as_deref(),
    )
    .await?;
    Ok(())
}

async fn caldav_delete_event(
    state: &AppState,
    cal: &calendar::Model,
    uid: &str,
) -> AppResult<()> {
    if cal.source != "caldav" {
        return Ok(());
    }
    let collection = cal
        .external_url
        .as_deref()
        .ok_or_else(|| AppError::bad("CalDAV calendar has no URL"))?;
    let pass = open_dav_pass(state, cal.auth_pass.as_deref());
    let url = crate::dav::object_url(collection, uid, "ics");
    crate::dav::delete(&url, cal.auth_user.as_deref(), pass.as_deref()).await?;
    Ok(())
}

/// Push create/update to Google or Microsoft; returns the provider object id when pushed.
async fn provider_put_event(
    state: &AppState,
    user_id: i32,
    cal: &calendar::Model,
    e: &event::Model,
) -> AppResult<Option<String>> {
    if !matches!(cal.source.as_str(), "google" | "microsoft") {
        return Ok(None);
    }
    let aid = cal
        .account_id
        .ok_or_else(|| AppError::bad("link an OAuth mailbox to this calendar"))?;
    let acc = owned_account(state, user_id, aid).await?;
    if acc.auth_type != cal.source {
        return Err(AppError::bad(format!(
            "link a {} mailbox (this calendar is source={})",
            cal.source, acc.auth_type
        )));
    }
    let remote_id = crate::provider_sync::upsert_event(state, &acc, e).await?;
    Ok(Some(remote_id))
}

async fn provider_delete_event(
    state: &AppState,
    user_id: i32,
    cal: &calendar::Model,
    uid: &str,
) -> AppResult<()> {
    if !matches!(cal.source.as_str(), "google" | "microsoft") {
        return Ok(());
    }
    let Some(aid) = cal.account_id else {
        return Ok(());
    };
    let acc = owned_account(state, user_id, aid).await?;
    if acc.auth_type != cal.source {
        return Ok(());
    }
    crate::provider_sync::delete_event(state, &acc, uid).await
}

pub async fn create_event(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
    Json(input): Json<EventInput>,
) -> AppResult<Json<Value>> {
    let cal = owned_calendar(&state, user.id, id).await?;
    let summary = input.summary.trim();
    if summary.is_empty() {
        return Err(AppError::bad("summary required"));
    }
    if input.end_at < input.start_at {
        return Err(AppError::bad("end before start"));
    }
    let uid = input
        .uid
        .clone()
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let mut e = event::ActiveModel {
        calendar_id: Set(id),
        uid: Set(uid),
        summary: Set(summary.to_string()),
        description: Set(input.description),
        location: Set(input.location),
        start_at: Set(input.start_at),
        end_at: Set(input.end_at),
        all_day: Set(input.all_day),
        tzid: Set(input.tzid),
        rrule: Set(input.rrule),
        attendees: Set(input
            .attendees
            .map(|v| v.to_string())
            .unwrap_or_else(|| "[]".into())),
        updated_at: Set(Utc::now().timestamp()),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;
    if let Err(err) = caldav_put_event(&state, &cal, &e).await {
        let _ = Event::delete_by_id(e.id).exec(&state.db).await;
        return Err(err);
    }
    match provider_put_event(&state, user.id, &cal, &e).await {
        Ok(Some(remote_id)) if remote_id != e.uid => {
            let mut am = e.into_active_model();
            am.uid = Set(remote_id);
            e = am.update(&state.db).await?;
        }
        Ok(_) => {}
        Err(err) => {
            let _ = Event::delete_by_id(e.id).exec(&state.db).await;
            return Err(err);
        }
    }
    match super::exchange::put_event(&state, user.id, &cal, &e).await {
        Ok(Some(remote_id)) if remote_id != e.uid => {
            let mut am = e.into_active_model();
            am.uid = Set(remote_id);
            e = am.update(&state.db).await?;
        }
        Ok(_) => {}
        Err(err) => {
            let _ = Event::delete_by_id(e.id).exec(&state.db).await;
            return Err(err);
        }
    }
    if cal.source == "caldav" {
        let ics = crate::dav::build_event_ics(&e);
        let mut am = e.into_active_model();
        am.raw_ics = Set(Some(ics));
        e = am.update(&state.db).await?;
    }
    Ok(Json(event_out(&e)))
}

pub async fn update_event(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
    Json(input): Json<EventInput>,
) -> AppResult<Json<Value>> {
    let e = Event::find_by_id(id).one(&state.db).await?.ok_or(AppError::NotFound)?;
    let cal = owned_calendar(&state, user.id, e.calendar_id).await?;
    let mut am = e.into_active_model();
    am.summary = Set(input.summary.trim().to_string());
    am.description = Set(input.description);
    am.location = Set(input.location);
    am.start_at = Set(input.start_at);
    am.end_at = Set(input.end_at);
    am.all_day = Set(input.all_day);
    am.tzid = Set(input.tzid);
    am.rrule = Set(input.rrule);
    if let Some(a) = input.attendees {
        am.attendees = Set(a.to_string());
    }
    am.updated_at = Set(Utc::now().timestamp());
    let mut updated = am.update(&state.db).await?;
    caldav_put_event(&state, &cal, &updated).await?;
    if let Some(remote_id) = provider_put_event(&state, user.id, &cal, &updated).await? {
        if remote_id != updated.uid {
            let mut am = updated.into_active_model();
            am.uid = Set(remote_id);
            updated = am.update(&state.db).await?;
        }
    }
    if let Some(remote_id) = super::exchange::put_event(&state, user.id, &cal, &updated).await? {
        if remote_id != updated.uid {
            let mut am = updated.into_active_model();
            am.uid = Set(remote_id);
            updated = am.update(&state.db).await?;
        }
    }
    if cal.source == "caldav" {
        let ics = crate::dav::build_event_ics(&updated);
        let mut am = updated.into_active_model();
        am.raw_ics = Set(Some(ics));
        let updated = am.update(&state.db).await?;
        return Ok(Json(event_out(&updated)));
    }
    Ok(Json(event_out(&updated)))
}

pub async fn delete_event(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    let e = Event::find_by_id(id).one(&state.db).await?.ok_or(AppError::NotFound)?;
    let cal = owned_calendar(&state, user.id, e.calendar_id).await?;
    // Remote first so a provider/DAV failure does not orphan the local row.
    caldav_delete_event(&state, &cal, &e.uid).await?;
    provider_delete_event(&state, user.id, &cal, &e.uid).await?;
    super::exchange::delete_event(&state, user.id, &cal, &e.uid).await?;
    Event::delete_by_id(id).exec(&state.db).await?;
    Ok(Json(json!({"ok": true})))
}

/// Pull remote calendars. Local is a no-op; CalDAV uses authenticated PROPFIND + iCal parse.
pub async fn sync_calendar(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    let cal = owned_calendar(&state, user.id, id).await?;
    match cal.source.as_str() {
        "local" => Ok(Json(json!({"synced": 0, "message": "local calendar"}))),
        "caldav" => {
            let url = cal
                .external_url
                .as_deref()
                .ok_or_else(|| AppError::bad("set a CalDAV URL first"))?;
            let user_n = cal.auth_user.as_deref();
            let pass = open_dav_pass(&state, cal.auth_pass.as_deref());
            let (status, body) = crate::dav::propfind(
                url,
                "1",
                crate::dav::CALDAV_PROPFIND,
                user_n,
                pass.as_deref(),
            )
            .await?;
            let mut synced = 0u32;
            let now = Utc::now().timestamp();
            for ics in crate::dav::vevent_blocks(&body) {
                let wrapped = format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n{ics}\r\nEND:VCALENDAR\r\n");
                let Some(inv) = crate::calendar::parse(&wrapped) else {
                    continue;
                };
                if inv.uid.is_empty() {
                    continue;
                }
                let start = inv.start.unwrap_or(now);
                let end = inv.end.unwrap_or(start + 3600);
                let attendees = serde_json::to_string(&inv.attendees).unwrap_or_else(|_| "[]".into());
                if let Some(existing) = Event::find()
                    .filter(event::Column::CalendarId.eq(cal.id))
                    .filter(event::Column::Uid.eq(&inv.uid))
                    .one(&state.db)
                    .await?
                {
                    let mut am = existing.into_active_model();
                    am.summary = Set(inv.summary.clone());
                    am.description = Set(inv.description.clone());
                    am.location = Set(inv.location.clone());
                    am.start_at = Set(start);
                    am.end_at = Set(end);
                    am.all_day = Set(inv.all_day);
                    am.tzid = Set(inv.tzid.clone());
                    am.attendees = Set(attendees);
                    am.raw_ics = Set(Some(ics));
                    am.updated_at = Set(now);
                    am.update(&state.db).await?;
                } else {
                    event::ActiveModel {
                        calendar_id: Set(cal.id),
                        uid: Set(inv.uid),
                        summary: Set(inv.summary),
                        description: Set(inv.description),
                        location: Set(inv.location),
                        start_at: Set(start),
                        end_at: Set(end),
                        all_day: Set(inv.all_day),
                        tzid: Set(inv.tzid),
                        attendees: Set(attendees),
                        raw_ics: Set(Some(ics)),
                        updated_at: Set(now),
                        ..Default::default()
                    }
                    .insert(&state.db)
                    .await?;
                }
                synced += 1;
            }
            let token = crate::dav::extract_ctag(&body).unwrap_or_else(|| format!("http-{status}"));
            let mut am = cal.into_active_model();
            am.sync_token = Set(Some(token));
            am.update(&state.db).await?;
            Ok(Json(json!({"synced": synced, "message": format!("CalDAV synced {synced} events")})))
        }
        "google" | "microsoft" => {
            let Some(aid) = cal.account_id else {
                return Err(AppError::bad("link an OAuth mailbox to this calendar"));
            };
            let acc = owned_account(&state, user.id, aid).await?;
            if acc.oauth_refresh.is_none() {
                return Err(AppError::bad(
                    "mailbox has no OAuth refresh token, reconnect it in Settings → Accounts",
                ));
            }
            if acc.auth_type != cal.source {
                return Err(AppError::bad(format!(
                    "link a {} mailbox (this calendar is source={})",
                    cal.source, acc.auth_type
                )));
            }
            let (remote, token) = crate::provider_sync::fetch_events(&state, &acc).await?;
            let mut synced = 0u32;
            let now = Utc::now().timestamp();
            for ev in remote {
                if let Some(existing) = Event::find()
                    .filter(event::Column::CalendarId.eq(cal.id))
                    .filter(event::Column::Uid.eq(&ev.uid))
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
                    am.tzid = Set(ev.tzid);
                    am.updated_at = Set(now);
                    am.update(&state.db).await?;
                } else {
                    event::ActiveModel {
                        calendar_id: Set(cal.id),
                        uid: Set(ev.uid),
                        summary: Set(ev.summary),
                        description: Set(ev.description),
                        location: Set(ev.location),
                        start_at: Set(ev.start_at),
                        end_at: Set(ev.end_at),
                        all_day: Set(ev.all_day),
                        tzid: Set(ev.tzid),
                        attendees: Set("[]".into()),
                        updated_at: Set(now),
                        ..Default::default()
                    }
                    .insert(&state.db)
                    .await?;
                }
                synced += 1;
            }
            let source = cal.source.clone();
            let mut am = cal.into_active_model();
            am.sync_token = Set(Some(token));
            am.update(&state.db).await?;
            Ok(Json(json!({
                "synced": synced,
                "message": format!("{source} synced {synced} events"),
            })))
        }
        "exchange" => Ok(Json(super::exchange::sync_calendar(&state, user.id, cal).await?)),
        _ => Err(AppError::bad("unknown calendar source")),
    }
}

// ---------------------------------------------------------------- contacts sync sources

#[derive(Deserialize)]
pub struct ContactSourceInput {
    kind: String,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    account_id: Option<i32>,
    #[serde(default)]
    auth_user: Option<String>,
    #[serde(default)]
    auth_pass: Option<String>,
}

pub async fn list_contact_sources(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
) -> AppResult<Json<Value>> {
    let rows = ContactSource::find()
        .filter(contact_source::Column::UserId.eq(user.id))
        .all(&state.db)
        .await?;
    Ok(Json(json!(rows
        .into_iter()
        .map(|s| json!({
            "id": s.id,
            "kind": s.kind,
            "url": s.url,
            "account_id": s.account_id,
            "has_auth": s.auth_user.as_ref().is_some_and(|u| !u.is_empty()),
        }))
        .collect::<Vec<_>>())))
}

pub async fn create_contact_source(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Json(input): Json<ContactSourceInput>,
) -> AppResult<Json<Value>> {
    if !matches!(input.kind.as_str(), "carddav" | "google" | "microsoft" | "exchange") {
        return Err(AppError::bad("kind must be carddav, google, microsoft or exchange"));
    }
    if matches!(input.kind.as_str(), "google" | "microsoft") && input.account_id.is_none() {
        return Err(AppError::bad("link an OAuth mailbox to this contact source"));
    }
    if let Some(aid) = input.account_id {
        let acc = owned_account(&state, user.id, aid).await?;
        if matches!(input.kind.as_str(), "google" | "microsoft") && acc.auth_type != input.kind {
            return Err(AppError::bad(format!(
                "mailbox must be a {} OAuth account",
                input.kind
            )));
        }
    }
    let auth_pass = seal_dav_pass(&state, input.auth_pass)?;
    let url = if input.kind == "exchange" {
        Some(
            super::exchange::resolve_url(
                &state,
                user.id,
                input.url.as_deref(),
                input.account_id,
                input.auth_user.as_deref(),
                auth_pass.as_deref(),
            )
            .await?,
        )
    } else {
        input.url
    };
    let s = contact_source::ActiveModel {
        user_id: Set(user.id),
        kind: Set(input.kind),
        url: Set(url),
        account_id: Set(input.account_id),
        auth_user: Set(input.auth_user.filter(|s| !s.trim().is_empty())),
        auth_pass: Set(auth_pass),
        created_at: Set(Utc::now()),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;
    Ok(Json(json!({
        "id": s.id,
        "kind": s.kind,
        "url": s.url,
        "account_id": s.account_id,
        "has_auth": s.auth_user.as_ref().is_some_and(|u| !u.is_empty()),
    })))
}

pub async fn sync_contact_source(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    let src = ContactSource::find_by_id(id)
        .one(&state.db)
        .await?
        .filter(|s| s.user_id == user.id)
        .ok_or(AppError::NotFound)?;
    match src.kind.as_str() {
        "carddav" => {
            let url = src
                .url
                .as_deref()
                .ok_or_else(|| AppError::bad("set a CardDAV URL first"))?;
            let pass = open_dav_pass(&state, src.auth_pass.as_deref());
            let (_status, body) = crate::dav::propfind(
                url,
                "1",
                crate::dav::CARDDAV_PROPFIND,
                src.auth_user.as_deref(),
                pass.as_deref(),
            )
            .await?;
            let mut synced = 0u32;
            for card_raw in crate::dav::vcard_blocks(&body) {
                let Some(card) = crate::dav::parse_vcard(&card_raw) else {
                    continue;
                };
                let Some(email) = card.email.clone() else {
                    continue;
                };
                let external_id = card.uid.clone();
                if let Some(existing) = Contact::find()
                    .filter(contact::Column::UserId.eq(user.id))
                    .filter(contact::Column::Email.eq(&email))
                    .one(&state.db)
                    .await?
                {
                    let mut am = existing.into_active_model();
                    if let Some(n) = card.fn_name.clone() {
                        am.name = Set(Some(n));
                    }
                    if let Some(t) = card.tel.clone() {
                        am.phone = Set(Some(t));
                    }
                    if let Some(o) = card.org.clone() {
                        am.org = Set(Some(o));
                    }
                    if let Some(n) = card.note.clone() {
                        am.notes = Set(Some(n));
                    }
                    am.source = Set("carddav".into());
                    am.source_id = Set(Some(src.id));
                    am.external_id = Set(external_id);
                    am.update(&state.db).await?;
                } else {
                    contact::ActiveModel {
                        user_id: Set(user.id),
                        email: Set(email),
                        name: Set(card.fn_name),
                        phone: Set(card.tel),
                        org: Set(card.org),
                        notes: Set(card.note),
                        times: Set(0),
                        last_used: Set(0),
                        source: Set("carddav".into()),
                        source_id: Set(Some(src.id)),
                        external_id: Set(external_id),
                        ..Default::default()
                    }
                    .insert(&state.db)
                    .await?;
                }
                synced += 1;
            }
            let mut am = src.into_active_model();
            am.sync_token = Set(crate::dav::extract_ctag(&body));
            am.update(&state.db).await?;
            Ok(Json(json!({"synced": synced, "message": format!("CardDAV synced {synced} contacts")})))
        }
        "google" | "microsoft" => {
            let Some(aid) = src.account_id else {
                return Err(AppError::bad("link an OAuth mailbox to this contact source"));
            };
            let acc = owned_account(&state, user.id, aid).await?;
            if acc.oauth_refresh.is_none() {
                return Err(AppError::bad(
                    "mailbox has no OAuth refresh token, reconnect it in Settings → Accounts",
                ));
            }
            if acc.auth_type != src.kind {
                return Err(AppError::bad(format!(
                    "link a {} mailbox (this source is kind={})",
                    src.kind, acc.auth_type
                )));
            }
            let (remote, token) = crate::provider_sync::fetch_contacts(&state, &acc).await?;
            let mut synced = 0u32;
            let kind = src.kind.clone();
            for c in remote {
                if let Some(existing) = Contact::find()
                    .filter(contact::Column::UserId.eq(user.id))
                    .filter(
                        Condition::any()
                            .add(contact::Column::Email.eq(&c.email))
                            .add(
                                Condition::all()
                                    .add(contact::Column::ExternalId.eq(&c.external_id))
                                    .add(contact::Column::SourceId.eq(src.id)),
                            ),
                    )
                    .one(&state.db)
                    .await?
                {
                    let mut am = existing.into_active_model();
                    am.email = Set(c.email);
                    if let Some(n) = c.name {
                        am.name = Set(Some(n));
                    }
                    if let Some(t) = c.phone {
                        am.phone = Set(Some(t));
                    }
                    if let Some(o) = c.org {
                        am.org = Set(Some(o));
                    }
                    if let Some(n) = c.notes {
                        am.notes = Set(Some(n));
                    }
                    am.source = Set(kind.clone());
                    am.source_id = Set(Some(src.id));
                    am.external_id = Set(Some(c.external_id));
                    am.update(&state.db).await?;
                } else {
                    contact::ActiveModel {
                        user_id: Set(user.id),
                        email: Set(c.email),
                        name: Set(c.name),
                        phone: Set(c.phone),
                        org: Set(c.org),
                        notes: Set(c.notes),
                        times: Set(0),
                        last_used: Set(0),
                        source: Set(kind.clone()),
                        source_id: Set(Some(src.id)),
                        external_id: Set(Some(c.external_id)),
                        ..Default::default()
                    }
                    .insert(&state.db)
                    .await?;
                }
                synced += 1;
            }
            let mut am = src.into_active_model();
            am.sync_token = Set(Some(token));
            am.update(&state.db).await?;
            Ok(Json(json!({
                "synced": synced,
                "message": format!("{kind} synced {synced} contacts"),
            })))
        }
        "exchange" => Ok(Json(super::exchange::sync_contacts(&state, user.id, src).await?)),
        _ => Err(AppError::bad("unknown source")),
    }
}

// ---------------------------------------------------------------- saved searches + FTS

#[derive(Deserialize)]
pub struct SearchQ {
    q: String,
    #[serde(default)]
    limit: Option<u64>,
}

fn parse_search(q: &str) -> (Vec<String>, bool, bool, Option<String>, Option<String>, Option<i64>, Option<i64>) {
    let mut free = Vec::new();
    let mut has_attachment = false;
    let mut unread = false;
    let mut from = None;
    let mut to = None;
    let mut before = None;
    let mut after = None;
    for part in q.split_whitespace() {
        if let Some(v) = part.strip_prefix("from:") {
            from = Some(v.to_lowercase());
        } else if let Some(v) = part.strip_prefix("to:") {
            to = Some(v.to_lowercase());
        } else if part == "has:attachment" {
            has_attachment = true;
        } else if part == "is:unread" {
            unread = true;
        } else if let Some(v) = part.strip_prefix("before:") {
            before = chrono::NaiveDate::parse_from_str(v, "%Y-%m-%d")
                .ok()
                .map(|d| d.and_hms_opt(0, 0, 0).unwrap().and_utc().timestamp());
        } else if let Some(v) = part.strip_prefix("after:") {
            after = chrono::NaiveDate::parse_from_str(v, "%Y-%m-%d")
                .ok()
                .map(|d| d.and_hms_opt(0, 0, 0).unwrap().and_utc().timestamp());
        } else {
            free.push(part.to_lowercase());
        }
    }
    (free, has_attachment, unread, from, to, before, after)
}

pub async fn search_mail(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Query(q): Query<SearchQ>,
) -> AppResult<Json<Value>> {
    let limit = q.limit.unwrap_or(50).min(200);
    let mut accounts: Vec<i32> = Account::find()
        .filter(account::Column::UserId.eq(user.id))
        .all(&state.db)
        .await?
        .into_iter()
        .map(|a| a.id)
        .collect();
    // Include shared mailboxes the user can read.
    if feature_enabled(&state, "feature_shared_mail", false).await {
        let shares = SharedMailbox::find()
            .filter(shared_mailbox::Column::UserId.eq(user.id))
            .all(&state.db)
            .await?;
        for s in shares {
            if !accounts.contains(&s.account_id) {
                accounts.push(s.account_id);
            }
        }
    }
    if accounts.is_empty() {
        return Ok(Json(json!([])));
    }
    let (free, has_att, unread, from, to, before, after) = parse_search(&q.q);
    // Exchange mail isn't indexed here; its own server searches it.
    let exchange = Account::find()
        .filter(account::Column::Id.is_in(accounts.clone()))
        .filter(account::Column::AuthType.eq("ews"))
        .all(&state.db)
        .await?;
    let remote = crate::ews::mail::Search {
        free: free.clone(),
        has_attachment: has_att,
        unread,
        from: from.clone(),
        to: to.clone(),
        before,
        after,
    };
    let live = futures::future::join_all(exchange.iter().map(|acc| {
        let search = crate::mail::ews_mail::search(&state, acc, &remote, limit as u32);
        async move {
        // one slow or unreachable server must not hold back the other mailboxes
        let r = tokio::time::timeout(std::time::Duration::from_secs(25), search).await;
        (acc, r.unwrap_or_else(|_| Err(AppError::upstream("the search took too long"))))
        }
    }))
    .await;
    let cipher = state.cipher.clone();
    let hits = crate::mail::fts::search(
        &state.db,
        |sealed| cipher.open(sealed),
        crate::mail::fts::SearchFilters {
            free,
            has_attachment: has_att,
            unread,
            from,
            to,
            before,
            after,
            account_ids: accounts,
            limit,
        },
    )
    .await?;
    let mut out: Vec<Value> = hits
        .into_iter()
        .map(|(row, data)| {
            let summary: Value = serde_json::from_str(&data).unwrap_or(json!({}));
            json!({
                "account_id": row.account_id,
                "folder": row.folder,
                "uid": row.uid,
                "summary": summary,
            })
        })
        .collect();
    let mut any_live = false;
    for (acc, found) in live {
        match found {
            Ok(list) => {
                any_live = true;
                out.extend(list.into_iter().map(|s| {
                    json!({"account_id": acc.id, "folder": s.folder, "uid": s.uid, "summary": s})
                }));
            }
            Err(e) => tracing::warn!("account {}: Exchange search failed: {e}", acc.id),
        }
    }
    if any_live {
        out.sort_by_key(|h| std::cmp::Reverse(h["summary"]["date"].as_i64().unwrap_or(0)));
        out.truncate(limit as usize);
    }
    Ok(Json(json!(out)))
}

#[derive(Deserialize)]
pub struct SavedSearchInput {
    name: String,
    query: String,
}

pub async fn list_saved_searches(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
) -> AppResult<Json<Value>> {
    let rows = SavedSearch::find()
        .filter(saved_search::Column::UserId.eq(user.id))
        .order_by_asc(saved_search::Column::Name)
        .all(&state.db)
        .await?;
    Ok(Json(json!(rows
        .into_iter()
        .map(|s| json!({"id": s.id, "name": s.name, "query": s.query}))
        .collect::<Vec<_>>())))
}

pub async fn create_saved_search(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Json(input): Json<SavedSearchInput>,
) -> AppResult<Json<Value>> {
    let name = input.name.trim();
    if name.is_empty() || input.query.trim().is_empty() {
        return Err(AppError::bad("name and query required"));
    }
    let s = saved_search::ActiveModel {
        user_id: Set(user.id),
        name: Set(name.to_string()),
        query: Set(input.query),
        created_at: Set(Utc::now()),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;
    Ok(Json(json!({"id": s.id, "name": s.name, "query": s.query})))
}

pub async fn delete_saved_search(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    SavedSearch::delete_many()
        .filter(saved_search::Column::Id.eq(id))
        .filter(saved_search::Column::UserId.eq(user.id))
        .exec(&state.db)
        .await?;
    Ok(Json(json!({"ok": true})))
}

// ---------------------------------------------------------------- labels

#[derive(Deserialize)]
pub struct LabelInput {
    name: String,
    #[serde(default)]
    color: Option<String>,
    #[serde(default)]
    keyword: Option<String>,
    #[serde(default)]
    account_id: Option<i32>,
}

pub async fn list_labels(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
) -> AppResult<Json<Value>> {
    let rows = Label::find()
        .filter(label::Column::UserId.eq(user.id))
        .order_by_asc(label::Column::Name)
        .all(&state.db)
        .await?;
    Ok(Json(json!(rows
        .into_iter()
        .map(|l| json!({
            "id": l.id,
            "name": l.name,
            "color": l.color,
            "keyword": l.keyword,
            "account_id": l.account_id,
        }))
        .collect::<Vec<_>>())))
}

pub async fn create_label(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Json(input): Json<LabelInput>,
) -> AppResult<Json<Value>> {
    let name = input.name.trim();
    if name.is_empty() {
        return Err(AppError::bad("name required"));
    }
    let keyword = input
        .keyword
        .unwrap_or_else(|| format!("$Label_{}", name.replace(' ', "_")));
    if let Some(aid) = input.account_id {
        owned_account(&state, user.id, aid).await?;
    }
    let l = label::ActiveModel {
        user_id: Set(user.id),
        account_id: Set(input.account_id),
        name: Set(name.to_string()),
        color: Set(input.color.unwrap_or_else(|| "#8e8e93".into())),
        keyword: Set(keyword),
        created_at: Set(Utc::now()),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;
    Ok(Json(json!({"id": l.id, "name": l.name, "color": l.color, "keyword": l.keyword})))
}

pub async fn delete_label(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    Label::delete_many()
        .filter(label::Column::Id.eq(id))
        .filter(label::Column::UserId.eq(user.id))
        .exec(&state.db)
        .await?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
pub struct LabelApply {
    folder: String,
    uids: Vec<i64>,
    label_id: i32,
    op: String,
}

/// Inserts `message_labels` for the given uids/labels owned by `user_id`. Returns keywords to STORE.
pub async fn apply_labels_to_uids(
    state: &AppState,
    user_id: i32,
    account_id: i32,
    folder: &str,
    uids: &[i64],
    label_ids: &[i32],
) -> AppResult<Vec<label::Model>> {
    if uids.is_empty() || label_ids.is_empty() {
        return Ok(vec![]);
    }
    let mut applied = Vec::new();
    for &lid in label_ids {
        let Some(label) = Label::find_by_id(lid)
            .one(&state.db)
            .await?
            .filter(|l| l.user_id == user_id)
        else {
            continue;
        };
        if let Some(aid) = label.account_id {
            if aid != account_id {
                continue;
            }
        }
        for &uid in uids {
            let exists = MessageLabel::find()
                .filter(message_label::Column::AccountId.eq(account_id))
                .filter(message_label::Column::Folder.eq(folder))
                .filter(message_label::Column::Uid.eq(uid))
                .filter(message_label::Column::LabelId.eq(label.id))
                .one(&state.db)
                .await?
                .is_some();
            if !exists {
                message_label::ActiveModel {
                    account_id: Set(account_id),
                    folder: Set(folder.to_string()),
                    uid: Set(uid),
                    label_id: Set(label.id),
                    ..Default::default()
                }
                .insert(&state.db)
                .await?;
            }
        }
        applied.push(label);
    }
    Ok(applied)
}

async fn remove_label_from_uids(
    state: &AppState,
    account_id: i32,
    folder: &str,
    uids: &[i64],
    label_id: i32,
) -> AppResult<()> {
    MessageLabel::delete_many()
        .filter(message_label::Column::AccountId.eq(account_id))
        .filter(message_label::Column::Folder.eq(folder))
        .filter(message_label::Column::Uid.is_in(uids.iter().copied()))
        .filter(message_label::Column::LabelId.eq(label_id))
        .exec(&state.db)
        .await?;
    Ok(())
}

/// Apply rule decisions' labels to INBOX (DB + best-effort IMAP/JMAP keywords).
pub async fn apply_rule_labels(
    state: &AppState,
    acc: &account::Model,
    folder: &str,
    decisions: &[(u32, crate::automation::Decision)],
) -> AppResult<()> {
    let mut by_labels: std::collections::BTreeMap<Vec<i32>, Vec<i64>> =
        std::collections::BTreeMap::new();
    for (uid, d) in decisions {
        if d.label_ids.is_empty() {
            continue;
        }
        let mut ids = d.label_ids.clone();
        ids.sort_unstable();
        ids.dedup();
        by_labels.entry(ids).or_default().push(*uid as i64);
    }
    if by_labels.is_empty() {
        return Ok(());
    }
    let mut keyword_by_uid: std::collections::BTreeMap<u32, Vec<String>> =
        std::collections::BTreeMap::new();
    for (label_ids, uids) in &by_labels {
        let applied =
            apply_labels_to_uids(state, acc.user_id, acc.id, folder, uids, label_ids).await?;
        for &uid in uids {
            let entry = keyword_by_uid.entry(uid as u32).or_default();
            for l in &applied {
                if !entry.contains(&l.keyword) {
                    entry.push(l.keyword.clone());
                }
            }
        }
    }
    if keyword_by_uid.is_empty() {
        return Ok(());
    }
    if crate::mail::is_jmap(acc) {
        let mut patch = serde_json::Map::new();
        for (uid, kws) in keyword_by_uid {
            let Some(id) = crate::jmap::ids_for(state, acc.id, &[uid])
                .await?
                .into_iter()
                .next()
            else {
                continue;
            };
            let mut p = serde_json::Map::new();
            for kw in kws {
                p.insert(format!("keywords/{kw}"), json!(true));
            }
            if !p.is_empty() {
                patch.insert(id, Value::Object(p));
            }
        }
        if !patch.is_empty() {
            let _ = crate::jmap::set_keywords(state, acc, patch).await;
        }
        return Ok(());
    }
    // Best-effort IMAP STORE on a short-lived session. The rule engine may already hold
    // one of this account's connection slots, so don't queue for another (it could wait
    // on itself); one extra brief connection stays within typical per-user limits.
    if let Ok(mut sess) = crate::mail::connect_imap_unlimited(state, acc).await {
        let _ = crate::mail::imap::select(&mut sess, folder).await;
        for (uid, kws) in keyword_by_uid {
            for kw in kws {
                let _ = sess
                    .uid_store(uid.to_string(), format!("+FLAGS.SILENT ({kw})"))
                    .await;
            }
        }
        crate::mail::imap::logout(sess).await;
    }
    Ok(())
}

pub async fn apply_label(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
    Json(input): Json<LabelApply>,
) -> AppResult<Json<Value>> {
    let access = accessible_account(&state, user.id, id).await?;
    access.require_write()?;
    let label = Label::find_by_id(input.label_id)
        .one(&state.db)
        .await?
        .filter(|l| l.user_id == user.id)
        .ok_or(AppError::NotFound)?;
    if input.op == "remove" {
        remove_label_from_uids(&state, id, &input.folder, &input.uids, label.id).await?;
    } else {
        apply_labels_to_uids(&state, user.id, id, &input.folder, &input.uids, &[label.id]).await?;
    }
    // Best-effort IMAP keyword STORE
    if let Ok(acc) = owned_account(&state, user.id, id).await {
        if crate::mail::is_jmap(&acc) {
            let mut patch = serde_json::Map::new();
            for uid in &input.uids {
                let Some(jid) = crate::jmap::ids_for(&state, id, &[*uid as u32])
                    .await?
                    .into_iter()
                    .next()
                else {
                    continue;
                };
                let mut p = serde_json::Map::new();
                p.insert(
                    format!("keywords/{}", label.keyword),
                    if input.op == "remove" {
                        Value::Null
                    } else {
                        json!(true)
                    },
                );
                patch.insert(jid, Value::Object(p));
            }
            if !patch.is_empty() {
                let _ = crate::jmap::set_keywords(&state, &acc, patch).await;
            }
        } else if let Ok(mut sess) = super::mail::open(&state, &acc).await {
            let _ = crate::mail::imap::select(&mut sess, &input.folder).await;
            let set = input
                .uids
                .iter()
                .map(|u| u.to_string())
                .collect::<Vec<_>>()
                .join(",");
            let flag = format!("({})", label.keyword);
            let cmd = if input.op == "remove" {
                format!("-FLAGS.SILENT {flag}")
            } else {
                format!("+FLAGS.SILENT {flag}")
            };
            let _ = sess.uid_store(set, cmd).await;
            crate::mail::imap::logout(sess).await;
        }
    }
    Ok(Json(json!({"ok": true})))
}

// ---------------------------------------------------------------- vacation

#[derive(Deserialize)]
pub struct VacationInput {
    enabled: bool,
    #[serde(default)]
    subject: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    start_at: Option<i64>,
    #[serde(default)]
    end_at: Option<i64>,
    #[serde(default)]
    reply_interval_hours: Option<i32>,
    /// Exchange only: the reply for people outside the organisation, and who gets it.
    #[serde(default)]
    external_body: Option<String>,
    #[serde(default)]
    audience: Option<String>,
}

/// Outlook stores whole pages, styles included.
fn oof_text(html: &str) -> String {
    let mut s = html.to_string();
    for tag in ["head", "style"] {
        // ASCII lowercasing keeps byte positions
        while let Some(a) = s.to_ascii_lowercase().find(&format!("<{tag}")) {
            let close = format!("</{tag}>");
            let Some(b) = s[a..].to_ascii_lowercase().find(&close) else { break };
            s.replace_range(a..a + b + close.len(), "");
        }
    }
    crate::todo::remote::html_to_text(&s)
}

fn oof_json(o: &crate::ews::oof::Oof) -> Value {
    let text = oof_text;
    json!({
        "exchange": true,
        "enabled": o.state != "Disabled",
        "subject": "",
        "body": text(&o.internal),
        "external_body": text(&o.external),
        "audience": o.audience.to_lowercase(),
        "start_at": o.start.filter(|_| o.state == "Scheduled"),
        "end_at": o.end.filter(|_| o.state == "Scheduled"),
        "reply_interval_hours": 24,
    })
}

/// Turns the form into Exchange settings. Text that wasn't edited keeps its original HTML.
fn oof_from(input: &VacationInput, now: &crate::ews::oof::Oof) -> AppResult<crate::ews::oof::Oof> {
    let html = |text: &str, old: &str| {
        if text.trim() == oof_text(old).trim() {
            return old.to_string();
        }
        let safe = text.trim().replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        safe.replace("\r\n", "\n").replace('\n', "<br>")
    };
    let state = match (input.enabled, input.start_at, input.end_at) {
        (false, ..) => "Disabled",
        (true, None, None) => "Enabled",
        (true, Some(a), Some(b)) if a < b => "Scheduled",
        (true, Some(_), Some(_)) => return Err(AppError::bad("the end must be after the start")),
        _ => return Err(AppError::bad("Exchange needs both a start and an end date")),
    };
    if input.enabled && input.body.trim().is_empty() {
        return Err(AppError::bad("write the reply first"));
    }
    let internal = html(&input.body, &now.internal);
    let external = match input.external_body.as_deref().map(str::trim) {
        Some(t) if !t.is_empty() => html(t, &now.external),
        _ => internal.clone(),
    };
    Ok(crate::ews::oof::Oof {
        state: state.into(),
        audience: match input.audience.as_deref() {
            Some("all") => "All".into(),
            Some("known") => "Known".into(),
            Some("none") => "None".into(),
            _ => now.audience.clone(),
        },
        start: input.start_at,
        end: input.end_at,
        internal,
        external,
    })
}

pub async fn get_vacation(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    let acc = owned_account(&state, user.id, id).await?;
    if crate::mail::is_ews(&acc) {
        let c = crate::mail::ews_mail::creds(&state, &acc)?;
        return Ok(Json(oof_json(&crate::ews::oof::get(&c, &acc.email).await?)));
    }
    let v = VacationSetting::find()
        .filter(vacation_setting::Column::AccountId.eq(id))
        .one(&state.db)
        .await?;
    Ok(Json(match v {
        Some(v) => json!({
            "enabled": v.enabled,
            "subject": v.subject,
            "body": v.body,
            "start_at": v.start_at,
            "end_at": v.end_at,
            "reply_interval_hours": v.reply_interval_hours,
        }),
        None => json!({
            "enabled": false,
            "subject": "",
            "body": "",
            "start_at": null,
            "end_at": null,
            "reply_interval_hours": 24,
        }),
    }))
}

pub async fn put_vacation(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
    Json(input): Json<VacationInput>,
) -> AppResult<Json<Value>> {
    let acc = owned_account(&state, user.id, id).await?;
    if crate::mail::is_ews(&acc) {
        let c = crate::mail::ews_mail::creds(&state, &acc)?;
        let current = crate::ews::oof::get(&c, &acc.email).await?;
        let next = oof_from(&input, &current)?;
        crate::ews::oof::set(&c, &acc.email, &next).await?;
        return Ok(Json(oof_json(&next)));
    }
    let now = Utc::now().timestamp();
    let interval = input.reply_interval_hours.unwrap_or(24).clamp(1, 24 * 30);
    let out = json!({
        "enabled": input.enabled,
        "subject": input.subject,
        "body": input.body,
        "start_at": input.start_at,
        "end_at": input.end_at,
        "reply_interval_hours": interval,
    });
    if let Some(v) = VacationSetting::find()
        .filter(vacation_setting::Column::AccountId.eq(id))
        .one(&state.db)
        .await?
    {
        let mut am = v.into_active_model();
        am.enabled = Set(input.enabled);
        am.subject = Set(input.subject);
        am.body = Set(input.body);
        am.start_at = Set(input.start_at);
        am.end_at = Set(input.end_at);
        am.reply_interval_hours = Set(interval);
        am.updated_at = Set(now);
        am.update(&state.db).await?;
    } else {
        vacation_setting::ActiveModel {
            account_id: Set(id),
            enabled: Set(input.enabled),
            subject: Set(input.subject),
            body: Set(input.body),
            start_at: Set(input.start_at),
            end_at: Set(input.end_at),
            reply_interval_hours: Set(interval),
            updated_at: Set(now),
            ..Default::default()
        }
        .insert(&state.db)
        .await?;
    }
    Ok(Json(out))
}

pub async fn maybe_vacation_reply(
    state: &AppState,
    acc: &account::Model,
    from_email: &str,
) -> AppResult<()> {
    let Some(v) = VacationSetting::find()
        .filter(vacation_setting::Column::AccountId.eq(acc.id))
        .one(&state.db)
        .await?
    else {
        return Ok(());
    };
    if !v.enabled || v.body.trim().is_empty() {
        return Ok(());
    }
    let now = Utc::now().timestamp();
    if let Some(s) = v.start_at {
        if now < s {
            return Ok(());
        }
    }
    if let Some(e) = v.end_at {
        if now > e {
            return Ok(());
        }
    }
    let email = from_email.trim().to_lowercase();
    if email.is_empty() || email.contains(&acc.email.to_lowercase()) {
        return Ok(());
    }
    if let Some(prev) = VacationReply::find()
        .filter(vacation_reply::Column::AccountId.eq(acc.id))
        .filter(vacation_reply::Column::SenderEmail.eq(&email))
        .one(&state.db)
        .await?
    {
        if now - prev.last_at < (v.reply_interval_hours as i64) * 3600 {
            return Ok(());
        }
        let mut am = prev.into_active_model();
        am.last_at = Set(now);
        am.update(&state.db).await?;
    } else {
        vacation_reply::ActiveModel {
            account_id: Set(acc.id),
            sender_email: Set(email.clone()),
            last_at: Set(now),
            ..Default::default()
        }
        .insert(&state.db)
        .await?;
    }
    let identities = crate::entities::Identity::find()
        .filter(crate::entities::identity::Column::AccountId.eq(acc.id))
        .all(&state.db)
        .await?;
    let Some(identity) = identities.iter().find(|i| i.is_default).or(identities.first()) else {
        return Ok(());
    };
    let subject = if v.subject.trim().is_empty() {
        "Out of office".into()
    } else {
        v.subject.clone()
    };
    let input = crate::outbox::SendInput {
        identity_id: identity.id,
        from_address: None,
        to: vec![email],
        cc: vec![],
        bcc: vec![],
        subject,
        text: v.body.clone(),
        html: None,
        in_reply_to: None,
        references: vec![],
        reply: None,
        attachments: vec![],
        send_at: None,
        draft_id: None,
        mime_content_type: None,
        mime_body: None,
        remind_days: None,
        smime_sign: false,
        smime_encrypt: false,
    };
    let _ = crate::outbox::deliver(state, acc.user_id, &input).await;
    Ok(())
}

// ---------------------------------------------------------------- PGP

#[derive(Deserialize)]
pub struct PgpInput {
    email: String,
    fingerprint: String,
    armored: String,
}

pub async fn list_pgp_keys(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
) -> AppResult<Json<Value>> {
    if !feature_enabled(&state, "feature_pgp", true).await {
        return Err(AppError::Forbidden("PGP is disabled".into()));
    }
    let rows = PgpPubkey::find()
        .filter(pgp_pubkey::Column::UserId.eq(user.id))
        .all(&state.db)
        .await?;
    Ok(Json(json!(rows
        .into_iter()
        .map(|k| json!({
            "id": k.id,
            "email": k.email,
            "fingerprint": k.fingerprint,
            "armored": k.armored,
        }))
        .collect::<Vec<_>>())))
}

pub async fn put_pgp_key(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Json(input): Json<PgpInput>,
) -> AppResult<Json<Value>> {
    if !feature_enabled(&state, "feature_pgp", true).await {
        return Err(AppError::Forbidden("PGP is disabled".into()));
    }
    let email = crate::routes::auth::validate_email(&input.email)?;
    if !input.armored.contains("BEGIN PGP PUBLIC KEY") {
        return Err(AppError::bad("expected an armored public key"));
    }
    if let Some(existing) = PgpPubkey::find()
        .filter(pgp_pubkey::Column::UserId.eq(user.id))
        .filter(pgp_pubkey::Column::Email.eq(&email))
        .one(&state.db)
        .await?
    {
        let mut am = existing.into_active_model();
        am.fingerprint = Set(input.fingerprint.clone());
        am.armored = Set(input.armored.clone());
        let k = am.update(&state.db).await?;
        return Ok(Json(json!({"id": k.id, "email": k.email, "fingerprint": k.fingerprint})));
    }
    let k = pgp_pubkey::ActiveModel {
        user_id: Set(user.id),
        email: Set(email),
        fingerprint: Set(input.fingerprint),
        armored: Set(input.armored),
        created_at: Set(Utc::now()),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;
    Ok(Json(json!({"id": k.id, "email": k.email, "fingerprint": k.fingerprint})))
}

pub async fn delete_pgp_key(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    PgpPubkey::delete_many()
        .filter(pgp_pubkey::Column::Id.eq(id))
        .filter(pgp_pubkey::Column::UserId.eq(user.id))
        .exec(&state.db)
        .await?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
pub struct PgpLookup {
    email: String,
}

pub async fn lookup_pgp_key(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Query(q): Query<PgpLookup>,
) -> AppResult<Json<Value>> {
    let email = q.email.trim().to_lowercase();
    let k = PgpPubkey::find()
        .filter(pgp_pubkey::Column::UserId.eq(user.id))
        .filter(pgp_pubkey::Column::Email.eq(&email))
        .one(&state.db)
        .await?;
    Ok(Json(match k {
        Some(k) => json!({"email": k.email, "fingerprint": k.fingerprint, "armored": k.armored}),
        None => json!(null),
    }))
}

// ---------------------------------------------------------------- AI

#[derive(Deserialize)]
pub struct AiAdminInput {
    enabled: bool,
    #[serde(default)]
    provider: Option<String>,
    #[serde(default)]
    base_url: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    api_key: Option<String>,
}

pub async fn get_ai_settings(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
) -> AppResult<Json<Value>> {
    let admin = user.is_admin || crate::rbac::permissions(&state.db, &user).await?.iter().any(|p| p == "server.manage");
    let has_key = state.get_setting("ai_api_key").await.is_some_and(|v| !v.is_empty());
    Ok(Json(json!({
        "enabled": feature_enabled(&state, "feature_ai", false).await,
        "provider": state.get_setting("ai_provider").await.unwrap_or_else(|| "openai".into()),
        "base_url": state.get_setting("ai_base_url").await,
        "model": state.get_setting("ai_model").await.unwrap_or_else(|| "gpt-4o-mini".into()),
        "has_key": has_key,
        "user_opt_in": state.get_setting(&format!("user:{}:ai_opt_in", user.id)).await.as_deref() == Some("true"),
        "can_admin": admin,
    })))
}

pub async fn put_ai_settings(
    State(state): State<AppState>,
    AdminUser(me): AdminUser,
    Json(input): Json<AiAdminInput>,
) -> AppResult<Json<Value>> {
    crate::rbac::require(&state.db, &me, "server.manage").await?;
    state
        .set_setting("feature_ai", if input.enabled { "true" } else { "false" })
        .await?;
    if let Some(p) = input.provider {
        state.set_setting("ai_provider", &p).await?;
    }
    if let Some(u) = input.base_url {
        state.set_setting("ai_base_url", u.trim()).await?;
    }
    if let Some(m) = input.model {
        state.set_setting("ai_model", m.trim()).await?;
    }
    if let Some(k) = input.api_key {
        if k.trim().is_empty() {
            state.set_setting("ai_api_key", "").await?;
        } else {
            let sealed = state.cipher.seal(k.trim())?;
            state.set_setting("ai_api_key", &sealed).await?;
        }
    }
    get_ai_settings(
        State(state),
        AuthUser {
            user: me,
            session_id: 0,
            scopes: None,
        },
    )
    .await
}

#[derive(Deserialize)]
pub struct AiOptIn {
    enabled: bool,
}

pub async fn put_ai_opt_in(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Json(input): Json<AiOptIn>,
) -> AppResult<Json<Value>> {
    state
        .set_setting(
            &format!("user:{}:ai_opt_in", user.id),
            if input.enabled { "true" } else { "false" },
        )
        .await?;
    Ok(Json(json!({"ok": true, "enabled": input.enabled})))
}

#[derive(Deserialize)]
pub struct AiComplete {
    action: String,
    text: String,
    #[serde(default)]
    tone: Option<String>,
}

pub async fn ai_complete(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Json(input): Json<AiComplete>,
) -> AppResult<Json<Value>> {
    if !feature_enabled(&state, "feature_ai", false).await {
        return Err(AppError::Forbidden("AI is disabled on this server".into()));
    }
    if state.get_setting(&format!("user:{}:ai_opt_in", user.id)).await.as_deref() != Some("true") {
        return Err(AppError::Forbidden("turn on AI assist in Settings first".into()));
    }
    let key_enc = state
        .get_setting("ai_api_key")
        .await
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::bad("admin has not configured an AI API key"))?;
    let api_key = state.cipher.open(&key_enc).map_err(|_| AppError::bad("AI key unreadable"))?;
    let provider = state.get_setting("ai_provider").await.unwrap_or_else(|| "openai".into());
    let model = state.get_setting("ai_model").await.unwrap_or_else(|| "gpt-4o-mini".into());
    let base = state
        .get_setting("ai_base_url")
        .await
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            if provider == "anthropic" {
                "https://api.anthropic.com".into()
            } else {
                "https://api.openai.com/v1".into()
            }
        });
    let instruction = match input.action.as_str() {
        "summarize" => "Summarize this email thread briefly for the recipient. Use plain text.",
        "reply" => "Draft a concise reply to this email. Use plain text only.",
        "rewrite" => {
            let tone = input.tone.as_deref().unwrap_or("clear");
            return ai_chat(
                &base,
                &provider,
                &model,
                &api_key,
                &format!("Rewrite the following to be more {tone}. Keep meaning. Plain text only."),
                &input.text,
            )
            .await
            .map(Json);
        }
        "actions" => "Extract action items as a plain bullet list.",
        _ => return Err(AppError::bad("action must be summarize, reply, rewrite or actions")),
    };
    Ok(Json(
        ai_chat(&base, &provider, &model, &api_key, instruction, &input.text).await?,
    ))
}

async fn ai_chat(
    base: &str,
    provider: &str,
    model: &str,
    api_key: &str,
    system: &str,
    user_text: &str,
) -> AppResult<Value> {
    let client = crate::http::client();
    if provider == "anthropic" {
        let url = format!("{}/v1/messages", base.trim_end_matches('/'));
        let res = client
            .post(url)
            .header("x-api-key", api_key)
            .header("anthropic-version", "2023-06-01")
            .json(&json!({
                "model": model,
                "max_tokens": 1024,
                "system": system,
                "messages": [{"role": "user", "content": user_text.chars().take(12000).collect::<String>()}],
            }))
            .send()
            .await
            .map_err(|e| AppError::bad(format!("AI request failed: {e}")))?;
        let status = res.status();
        let body: Value = res.json().await.unwrap_or(json!({}));
        if !status.is_success() {
            return Err(AppError::bad(format!(
                "AI error: {}",
                body.get("error").cloned().unwrap_or(body)
            )));
        }
        let text = body["content"]
            .as_array()
            .and_then(|a| a.first())
            .and_then(|c| c.get("text"))
            .and_then(|t| t.as_str())
            .unwrap_or("")
            .to_string();
        return Ok(json!({"text": text}));
    }
    let url = format!("{}/chat/completions", base.trim_end_matches('/'));
    let res = client
        .post(url)
        .bearer_auth(api_key)
        .json(&json!({
            "model": model,
            "messages": [
                {"role": "system", "content": system},
                {"role": "user", "content": user_text.chars().take(12000).collect::<String>()},
            ],
        }))
        .send()
        .await
        .map_err(|e| AppError::bad(format!("AI request failed: {e}")))?;
    let status = res.status();
    let body: Value = res.json().await.unwrap_or(json!({}));
    if !status.is_success() {
        return Err(AppError::bad(format!(
            "AI error: {}",
            body.get("error").cloned().unwrap_or(body)
        )));
    }
    let text = body["choices"]
        .as_array()
        .and_then(|a| a.first())
        .and_then(|c| c.pointer("/message/content"))
        .and_then(|t| t.as_str())
        .unwrap_or("")
        .to_string();
    Ok(json!({"text": text}))
}

// ---------------------------------------------------------------- shared mail / team

#[derive(Deserialize)]
pub struct SharedInput {
    account_id: i32,
    user_id: i32,
    #[serde(default = "yes")]
    can_write: bool,
    #[serde(default = "yes")]
    can_send: bool,
}
fn yes() -> bool {
    true
}

pub async fn list_my_shared(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
) -> AppResult<Json<Value>> {
    if !feature_enabled(&state, "feature_shared_mail", false).await {
        return Ok(Json(json!([])));
    }
    let rows = SharedMailbox::find()
        .filter(shared_mailbox::Column::UserId.eq(user.id))
        .all(&state.db)
        .await?;
    let mut out = Vec::new();
    for s in rows {
        let acc = Account::find_by_id(s.account_id).one(&state.db).await?;
        out.push(json!({
            "id": s.id,
            "account_id": s.account_id,
            "can_write": s.can_write,
            "can_send": s.can_send,
            "email": acc.as_ref().map(|a| &a.email),
            "name": acc.as_ref().map(|a| &a.name),
        }));
    }
    Ok(Json(json!(out)))
}

pub async fn list_shared_admin(
    State(state): State<AppState>,
    AdminUser(me): AdminUser,
) -> AppResult<Json<Value>> {
    crate::rbac::require(&state.db, &me, "shared_mail.manage").await?;
    let rows = SharedMailbox::find().all(&state.db).await?;
    let mut out = Vec::new();
    for s in rows {
        let acc = Account::find_by_id(s.account_id).one(&state.db).await?;
        let u = User::find_by_id(s.user_id).one(&state.db).await?;
        out.push(json!({
            "id": s.id,
            "account_id": s.account_id,
            "user_id": s.user_id,
            "can_write": s.can_write,
            "can_send": s.can_send,
            "account_email": acc.as_ref().map(|a| &a.email),
            "account_name": acc.as_ref().map(|a| &a.name),
            "user_email": u.as_ref().map(|x| &x.email),
            "user_name": u.as_ref().map(|x| &x.name),
        }));
    }
    Ok(Json(json!(out)))
}

pub async fn create_shared(
    State(state): State<AppState>,
    AdminUser(me): AdminUser,
    Json(input): Json<SharedInput>,
) -> AppResult<Json<Value>> {
    crate::rbac::require(&state.db, &me, "shared_mail.manage").await?;
    state.set_setting("feature_shared_mail", "true").await?;
    let _ = Account::find_by_id(input.account_id)
        .one(&state.db)
        .await?
        .ok_or_else(|| AppError::bad("account not found"))?;
    let _ = User::find_by_id(input.user_id)
        .one(&state.db)
        .await?
        .ok_or_else(|| AppError::bad("user not found"))?;
    let s = shared_mailbox::ActiveModel {
        account_id: Set(input.account_id),
        user_id: Set(input.user_id),
        can_write: Set(input.can_write),
        can_send: Set(input.can_send),
        created_at: Set(Utc::now()),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;
    Ok(Json(json!({"id": s.id})))
}

pub async fn delete_shared(
    State(state): State<AppState>,
    AdminUser(me): AdminUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    crate::rbac::require(&state.db, &me, "shared_mail.manage").await?;
    SharedMailbox::delete_by_id(id).exec(&state.db).await?;
    Ok(Json(json!({"ok": true})))
}

async fn can_access_account(state: &AppState, user_id: i32, account_id: i32) -> AppResult<account::Model> {
    Ok(accessible_account(state, user_id, account_id).await?.account)
}

#[derive(Deserialize)]
pub struct AssignmentInput {
    folder: String,
    #[serde(default)]
    assignee_id: Option<i32>,
    #[serde(default)]
    status: Option<String>,
}

pub async fn get_assignment(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path((id, uid)): Path<(i32, i64)>,
    Query(q): Query<FolderQ>,
) -> AppResult<Json<Value>> {
    let _ = can_access_account(&state, user.id, id).await?;
    let folder = q.folder.unwrap_or_else(|| "INBOX".into());
    let a = MessageAssignment::find()
        .filter(message_assignment::Column::AccountId.eq(id))
        .filter(message_assignment::Column::Folder.eq(&folder))
        .filter(message_assignment::Column::Uid.eq(uid))
        .one(&state.db)
        .await?;
    Ok(Json(match a {
        Some(a) => json!({"assignee_id": a.assignee_id, "status": a.status, "updated_at": a.updated_at}),
        None => json!(null),
    }))
}

#[derive(Deserialize)]
pub struct FolderQ {
    folder: Option<String>,
}

pub async fn put_assignment(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path((id, uid)): Path<(i32, i64)>,
    Json(input): Json<AssignmentInput>,
) -> AppResult<Json<Value>> {
    let _ = can_access_account(&state, user.id, id).await?;
    let status = input.status.unwrap_or_else(|| "open".into());
    if !matches!(status.as_str(), "open" | "waiting" | "done") {
        return Err(AppError::bad("status must be open, waiting or done"));
    }
    let assignee = input.assignee_id.unwrap_or(user.id);
    let now = Utc::now().timestamp();
    if let Some(a) = MessageAssignment::find()
        .filter(message_assignment::Column::AccountId.eq(id))
        .filter(message_assignment::Column::Folder.eq(&input.folder))
        .filter(message_assignment::Column::Uid.eq(uid))
        .one(&state.db)
        .await?
    {
        let mut am = a.into_active_model();
        am.assignee_id = Set(assignee);
        am.status = Set(status.clone());
        am.updated_at = Set(now);
        am.update(&state.db).await?;
    } else {
        message_assignment::ActiveModel {
            account_id: Set(id),
            folder: Set(input.folder),
            uid: Set(uid),
            assignee_id: Set(assignee),
            status: Set(status),
            updated_at: Set(now),
            ..Default::default()
        }
        .insert(&state.db)
        .await?;
    }
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
pub struct NoteInput {
    folder: String,
    body: String,
}

pub async fn list_notes(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path((id, uid)): Path<(i32, i64)>,
    Query(q): Query<FolderQ>,
) -> AppResult<Json<Value>> {
    let _ = can_access_account(&state, user.id, id).await?;
    let folder = q.folder.unwrap_or_else(|| "INBOX".into());
    let rows = MessageNote::find()
        .filter(message_note::Column::AccountId.eq(id))
        .filter(message_note::Column::Folder.eq(folder))
        .filter(message_note::Column::Uid.eq(uid))
        .order_by_asc(message_note::Column::CreatedAt)
        .all(&state.db)
        .await?;
    Ok(Json(json!(rows
        .into_iter()
        .map(|n| json!({
            "id": n.id,
            "author_id": n.author_id,
            "body": n.body,
            "created_at": n.created_at,
        }))
        .collect::<Vec<_>>())))
}

pub async fn create_note(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path((id, uid)): Path<(i32, i64)>,
    Json(input): Json<NoteInput>,
) -> AppResult<Json<Value>> {
    let _ = can_access_account(&state, user.id, id).await?;
    let body = input.body.trim();
    if body.is_empty() {
        return Err(AppError::bad("body required"));
    }
    let n = message_note::ActiveModel {
        account_id: Set(id),
        folder: Set(input.folder),
        uid: Set(uid),
        author_id: Set(user.id),
        body: Set(body.to_string()),
        created_at: Set(Utc::now()),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;
    Ok(Json(json!({"id": n.id, "body": n.body})))
}

pub fn search_text_for(summary: &crate::mail::parse::Summary) -> String {
    let from = summary
        .from
        .as_ref()
        .map(|a| format!("{} {}", a.name.as_deref().unwrap_or(""), a.address))
        .unwrap_or_default();
    let to = summary
        .to
        .iter()
        .map(|a| a.address.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let body = if !summary.body_excerpt.is_empty() {
        summary.body_excerpt.as_str()
    } else {
        summary.preview.as_str()
    };
    format!("{} {} {} {}", summary.subject, from, to, body).to_lowercase()
}
