//! Tasks and memos: lists (local, CalDAV, Google Tasks, Microsoft To Do, Exchange) and their
//! items. Every change is written to the remote first, like calendar events, so a failed
//! push never leaves a local-only edit behind.

use std::collections::HashSet;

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

use super::accounts::owned_account;
use crate::{
    auth::AuthUser,
    entities::{Memo, Task, TaskList, account, memo, task, task_list},
    error::{AppError, AppResult},
    ews,
    state::AppState,
    todo::{self, RemoteMemo, RemoteTask, remote},
};

const TASK_SOURCES: &[&str] = &["local", "caldav", "google", "microsoft", "exchange"];
const MEMO_SOURCES: &[&str] = &["local", "caldav", "exchange"];

fn seal(state: &AppState, pass: Option<String>) -> AppResult<Option<String>> {
    match pass.filter(|p| !p.is_empty()) {
        Some(p) => Ok(Some(state.cipher.seal(&p)?)),
        None => Ok(None),
    }
}

fn open(state: &AppState, sealed: Option<&str>) -> Option<String> {
    sealed.and_then(|s| state.cipher.open(s).ok()).filter(|s| !s.is_empty())
}

fn kind_ok(kind: &str) -> AppResult<&'static str> {
    match kind {
        "tasks" => Ok("tasks"),
        "memos" => Ok("memos"),
        _ => Err(AppError::bad("kind must be tasks or memos")),
    }
}

fn list_out(l: &task_list::Model) -> Value {
    json!({
        "id": l.id,
        "kind": l.kind,
        "name": l.name,
        "color": l.color,
        "source": l.source,
        "external_url": l.external_url,
        "external_id": l.external_id,
        "account_id": l.account_id,
        "has_auth": l.auth_user.as_ref().is_some_and(|u| !u.is_empty()),
    })
}

fn task_out(t: &task::Model) -> Value {
    json!({
        "id": t.id,
        "list_id": t.list_id,
        "title": t.title,
        "notes": t.notes,
        "due_at": t.due_at,
        "completed": t.completed,
        "completed_at": t.completed_at,
        "priority": t.priority,
        "created_at": t.created_at,
        "updated_at": t.updated_at,
    })
}

fn memo_out(m: &memo::Model) -> Value {
    json!({
        "id": m.id,
        "list_id": m.list_id,
        "title": m.title,
        "body": m.body,
        "created_at": m.created_at,
        "updated_at": m.updated_at,
    })
}

async fn owned_list(state: &AppState, user_id: i32, id: i32) -> AppResult<task_list::Model> {
    TaskList::find_by_id(id)
        .one(&state.db)
        .await?
        .filter(|l| l.user_id == user_id)
        .ok_or(AppError::NotFound)
}

async fn ensure_default_list(state: &AppState, user_id: i32, kind: &str) -> AppResult<()> {
    let n = TaskList::find()
        .filter(task_list::Column::UserId.eq(user_id))
        .filter(task_list::Column::Kind.eq(kind))
        .count(&state.db)
        .await?;
    if n == 0 {
        task_list::ActiveModel {
            user_id: Set(user_id),
            kind: Set(kind.into()),
            name: Set(if kind == "tasks" { "Tasks" } else { "Memos" }.into()),
            color: Set(if kind == "tasks" { "#0a84ff" } else { "#ff9f0a" }.into()),
            source: Set("local".into()),
            created_at: Set(Utc::now()),
            ..Default::default()
        }
        .insert(&state.db)
        .await?;
    }
    Ok(())
}

// ------------------------------------------------------------------ backends

#[allow(clippy::large_enum_variant)] // built once per request
enum Backend {
    Local,
    CalDav { url: String, user: Option<String>, pass: Option<String> },
    OAuth { acc: account::Model, list_id: String },
    Exchange(ews::Creds),
}

async fn backend(state: &AppState, l: &task_list::Model) -> AppResult<Backend> {
    match l.source.as_str() {
        "local" => Ok(Backend::Local),
        "caldav" => Ok(Backend::CalDav {
            url: l
                .external_url
                .clone()
                .filter(|u| !u.trim().is_empty())
                .ok_or_else(|| AppError::bad("set a CalDAV URL first"))?,
            user: l.auth_user.clone().filter(|u| !u.is_empty()),
            pass: open(state, l.auth_pass.as_deref()),
        }),
        "google" | "microsoft" => {
            let aid = l.account_id.ok_or_else(|| AppError::bad("link an OAuth mailbox to this list"))?;
            let acc = owned_account(state, l.user_id, aid).await?;
            if acc.auth_type != l.source {
                return Err(AppError::bad(format!("link a {} mailbox (this list is source={})", l.source, acc.auth_type)));
            }
            let list_id = l
                .external_id
                .clone()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| AppError::bad("this list has no remote list id"))?;
            Ok(Backend::OAuth { acc, list_id })
        }
        "exchange" => Ok(Backend::Exchange(
            super::exchange::creds(
                state,
                l.user_id,
                l.external_url.as_deref(),
                l.account_id,
                l.auth_user.as_deref(),
                l.auth_pass.as_deref(),
            )
            .await?,
        )),
        _ => Err(AppError::bad("unknown list source")),
    }
}

/// Writes a task to the list's remote. Returns (uid, remote_href) to store, if remote.
async fn push_task(state: &AppState, l: &task_list::Model, t: &task::Model) -> AppResult<Option<(String, String)>> {
    match backend(state, l).await? {
        Backend::Local => Ok(None),
        Backend::CalDav { url, user, pass } => {
            let href = t.remote_href.clone().unwrap_or_else(|| crate::dav::object_url(&url, &t.uid, "ics"));
            crate::dav::put(&href, "text/calendar; charset=utf-8", &todo::build_vtodo(t), user.as_deref(), pass.as_deref())
                .await?;
            Ok(Some((t.uid.clone(), href)))
        }
        Backend::OAuth { acc, list_id } => {
            let id = remote::upsert(state, &acc, &list_id, t).await?;
            Ok(Some((id.clone(), id)))
        }
        Backend::Exchange(c) => {
            let id = ews::upsert_task(&c, t).await?;
            Ok(Some((id.clone(), id)))
        }
    }
}

async fn unpush_task(state: &AppState, l: &task_list::Model, t: &task::Model) -> AppResult<()> {
    let Some(href) = t.remote_href.as_deref() else { return Ok(()) };
    match backend(state, l).await? {
        Backend::Local => Ok(()),
        Backend::CalDav { user, pass, .. } => {
            crate::dav::delete(href, user.as_deref(), pass.as_deref()).await?;
            Ok(())
        }
        Backend::OAuth { acc, list_id } => remote::delete(state, &acc, &list_id, href).await,
        Backend::Exchange(c) => ews::delete_task(&c, href).await,
    }
}

async fn push_memo(state: &AppState, l: &task_list::Model, m: &memo::Model) -> AppResult<Option<(String, String)>> {
    match backend(state, l).await? {
        Backend::Local => Ok(None),
        Backend::CalDav { url, user, pass } => {
            let href = m.remote_href.clone().unwrap_or_else(|| crate::dav::object_url(&url, &m.uid, "ics"));
            crate::dav::put(&href, "text/calendar; charset=utf-8", &todo::build_vjournal(m), user.as_deref(), pass.as_deref())
                .await?;
            Ok(Some((m.uid.clone(), href)))
        }
        Backend::OAuth { .. } => Err(AppError::bad("memos can't sync with this provider")),
        Backend::Exchange(c) => {
            let id = ews::upsert_note(&c, m).await?;
            Ok(Some((id.clone(), id)))
        }
    }
}

async fn unpush_memo(state: &AppState, l: &task_list::Model, m: &memo::Model) -> AppResult<()> {
    let Some(href) = m.remote_href.as_deref() else { return Ok(()) };
    match backend(state, l).await? {
        Backend::Local | Backend::OAuth { .. } => Ok(()),
        Backend::CalDav { user, pass, .. } => {
            crate::dav::delete(href, user.as_deref(), pass.as_deref()).await?;
            Ok(())
        }
        Backend::Exchange(c) => ews::delete_note(&c, href).await,
    }
}

// ------------------------------------------------------------------ lists

#[derive(Deserialize)]
pub struct KindQuery {
    #[serde(default)]
    kind: Option<String>,
}

pub async fn list_lists(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Query(q): Query<KindQuery>,
) -> AppResult<Json<Value>> {
    let mut find = TaskList::find().filter(task_list::Column::UserId.eq(user.id));
    if let Some(k) = q.kind.as_deref() {
        let k = kind_ok(k)?;
        ensure_default_list(&state, user.id, k).await?;
        find = find.filter(task_list::Column::Kind.eq(k));
    } else {
        ensure_default_list(&state, user.id, "tasks").await?;
        ensure_default_list(&state, user.id, "memos").await?;
    }
    let rows = find
        .order_by_asc(task_list::Column::Kind)
        .order_by_asc(task_list::Column::Id)
        .all(&state.db)
        .await?;
    Ok(Json(json!(rows.iter().map(list_out).collect::<Vec<_>>())))
}

#[derive(Deserialize)]
pub struct ListInput {
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    color: Option<String>,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    external_url: Option<String>,
    /// Remote list id (Google Tasks / Microsoft To Do); the default list when empty.
    #[serde(default)]
    external_id: Option<String>,
    #[serde(default)]
    account_id: Option<i32>,
    #[serde(default)]
    auth_user: Option<String>,
    #[serde(default)]
    auth_pass: Option<String>,
}

pub async fn create_list(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Json(input): Json<ListInput>,
) -> AppResult<Json<Value>> {
    let kind = kind_ok(input.kind.as_deref().unwrap_or("tasks"))?;
    let source = input.source.clone().unwrap_or_else(|| "local".into());
    let allowed = if kind == "tasks" { TASK_SOURCES } else { MEMO_SOURCES };
    if !allowed.contains(&source.as_str()) {
        return Err(AppError::bad(format!("{kind} can't sync with source '{source}'")));
    }
    let auth_pass = seal(&state, input.auth_pass)?;
    let auth_user = input.auth_user.filter(|u| !u.trim().is_empty());
    let mut name = input.name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
    let mut external_url = input.external_url.map(|u| u.trim().to_string()).filter(|u| !u.is_empty());
    let mut external_id = input.external_id.filter(|s| !s.is_empty());
    let mut account_id = input.account_id;

    match source.as_str() {
        "local" => {
            external_url = None;
            account_id = None;
        }
        "caldav" => {
            let url = external_url.clone().ok_or_else(|| AppError::bad("enter the CalDAV collection URL"))?;
            let comp = if kind == "tasks" { "VTODO" } else { "VJOURNAL" };
            // Proves the URL and login before saving.
            crate::dav::calendar_query(&url, comp, auth_user.as_deref(), open(&state, auth_pass.as_deref()).as_deref())
                .await?;
            account_id = None;
        }
        "google" | "microsoft" => {
            let aid = account_id.ok_or_else(|| AppError::bad("choose the mailbox to sync with"))?;
            let acc = owned_account(&state, user.id, aid).await?;
            if acc.auth_type != source {
                return Err(AppError::bad(format!("mailbox must be a {source} account")));
            }
            let remote_lists = remote::lists(&state, &acc).await?;
            let picked = match &external_id {
                Some(id) => remote_lists.iter().find(|l| &l.id == id).cloned(),
                None => remote_lists.iter().find(|l| l.default).or(remote_lists.first()).cloned(),
            }
            .ok_or_else(|| AppError::bad("that task list wasn't found on the provider"))?;
            name = name.or(Some(picked.name.clone()));
            external_id = Some(picked.id);
            external_url = None;
        }
        "exchange" => {
            external_url = Some(
                super::exchange::resolve_url(
                    &state,
                    user.id,
                    external_url.as_deref(),
                    account_id,
                    auth_user.as_deref(),
                    auth_pass.as_deref(),
                )
                .await?,
            );
        }
        _ => unreachable!(),
    }

    let l = task_list::ActiveModel {
        user_id: Set(user.id),
        kind: Set(kind.into()),
        name: Set(name.unwrap_or_else(|| if kind == "tasks" { "Tasks" } else { "Memos" }.into())),
        color: Set(input.color.unwrap_or_else(|| "#0a84ff".into())),
        source: Set(source),
        external_url: Set(external_url),
        external_id: Set(external_id),
        account_id: Set(account_id),
        auth_user: Set(auth_user),
        auth_pass: Set(auth_pass),
        created_at: Set(Utc::now()),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;
    Ok(Json(list_out(&l)))
}

pub async fn update_list(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
    Json(input): Json<ListInput>,
) -> AppResult<Json<Value>> {
    let l = owned_list(&state, user.id, id).await?;
    let source = l.source.clone();
    let mut am = l.into_active_model();
    if let Some(n) = input.name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty()) {
        am.name = Set(n);
    }
    if let Some(c) = input.color {
        am.color = Set(c);
    }
    if let Some(u) = input.external_url.filter(|u| !u.trim().is_empty()) {
        let u = if source == "exchange" {
            ews::normalize_url(&u).ok_or_else(|| AppError::bad("invalid EWS URL"))?
        } else {
            u.trim().to_string()
        };
        am.external_url = Set(Some(u));
    }
    if let Some(u) = input.auth_user {
        am.auth_user = Set(Some(u).filter(|s| !s.trim().is_empty()));
    }
    if input.auth_pass.as_ref().is_some_and(|p| !p.is_empty()) {
        am.auth_pass = Set(seal(&state, input.auth_pass)?);
    }
    Ok(Json(list_out(&am.update(&state.db).await?)))
}

/// Removes the list from PeltyMail only; nothing is deleted on the remote.
pub async fn delete_list(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    let l = owned_list(&state, user.id, id).await?;
    let same_kind = TaskList::find()
        .filter(task_list::Column::UserId.eq(user.id))
        .filter(task_list::Column::Kind.eq(&l.kind))
        .count(&state.db)
        .await?;
    if same_kind <= 1 {
        return Err(AppError::bad(format!("keep at least one {} list", if l.kind == "tasks" { "task" } else { "memo" })));
    }
    TaskList::delete_by_id(l.id).exec(&state.db).await?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
pub struct RemoteListsQuery {
    account_id: i32,
}

/// Task lists on a Google / Microsoft mailbox, for the "which list?" picker.
pub async fn remote_lists(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Query(q): Query<RemoteListsQuery>,
) -> AppResult<Json<Value>> {
    let acc = owned_account(&state, user.id, q.account_id).await?;
    Ok(Json(json!(remote::lists(&state, &acc).await?)))
}

// ------------------------------------------------------------------ sync

async fn fetch_tasks(state: &AppState, l: &task_list::Model) -> AppResult<Option<Vec<RemoteTask>>> {
    Ok(match backend(state, l).await? {
        Backend::Local => None,
        Backend::CalDav { url, user, pass } => {
            let body = crate::dav::calendar_query(&url, "VTODO", user.as_deref(), pass.as_deref()).await?;
            Some(
                todo::multistatus_objects(&url, &body)
                    .into_iter()
                    .filter_map(|(href, data)| {
                        let mut t = todo::parse_vtodo(&data)?;
                        t.href = Some(href);
                        Some(t)
                    })
                    .collect(),
            )
        }
        Backend::OAuth { acc, list_id } => Some(remote::fetch(state, &acc, &list_id).await?),
        Backend::Exchange(c) => Some(ews::fetch_tasks(&c).await?),
    })
}

async fn fetch_memos(state: &AppState, l: &task_list::Model) -> AppResult<Option<Vec<RemoteMemo>>> {
    Ok(match backend(state, l).await? {
        Backend::Local => None,
        Backend::CalDav { url, user, pass } => {
            let body = crate::dav::calendar_query(&url, "VJOURNAL", user.as_deref(), pass.as_deref()).await?;
            Some(
                todo::multistatus_objects(&url, &body)
                    .into_iter()
                    .filter_map(|(href, data)| {
                        let mut m = todo::parse_vjournal(&data)?;
                        m.href = Some(href);
                        Some(m)
                    })
                    .collect(),
            )
        }
        Backend::OAuth { .. } => return Err(AppError::bad("memos can't sync with this provider")),
        Backend::Exchange(c) => Some(ews::fetch_notes(&c).await?),
    })
}

/// Pulls the remote list. Items removed remotely are removed here too; items that were never
/// pushed (no `remote_href`) are kept.
pub async fn sync_list(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    let l = owned_list(&state, user.id, id).await?;
    let result = sync_list_inner(&state, &l).await?;
    Ok(Json(result))
}

pub async fn sync_list_inner(state: &AppState, l: &task_list::Model) -> AppResult<Value> {
    let now = Utc::now().timestamp();
    let (synced, removed) = if l.kind == "tasks" {
        let Some(remote) = fetch_tasks(state, l).await? else {
            return Ok(json!({"synced": 0, "message": "local list"}));
        };
        let mut seen = HashSet::new();
        for r in &remote {
            seen.insert(r.uid.clone());
            let existing = Task::find()
                .filter(task::Column::ListId.eq(l.id))
                .filter(
                    Condition::any()
                        .add(task::Column::Uid.eq(&r.uid))
                        .add(task::Column::RemoteHref.eq(r.href.clone().unwrap_or_default())),
                )
                .one(&state.db)
                .await?;
            match existing {
                Some(e) => {
                    let mut am = e.into_active_model();
                    am.uid = Set(r.uid.clone());
                    am.title = Set(r.title.clone());
                    am.notes = Set(r.notes.clone());
                    am.due_at = Set(r.due_at);
                    am.completed = Set(r.completed);
                    am.completed_at = Set(if r.completed { r.completed_at.or(Some(now)) } else { None });
                    am.priority = Set(r.priority);
                    am.raw_ics = Set(r.raw.clone());
                    am.remote_href = Set(r.href.clone());
                    am.updated_at = Set(now);
                    am.update(&state.db).await?;
                }
                None => {
                    task::ActiveModel {
                        list_id: Set(l.id),
                        uid: Set(r.uid.clone()),
                        title: Set(r.title.clone()),
                        notes: Set(r.notes.clone()),
                        due_at: Set(r.due_at),
                        completed: Set(r.completed),
                        completed_at: Set(if r.completed { r.completed_at.or(Some(now)) } else { None }),
                        priority: Set(r.priority),
                        raw_ics: Set(r.raw.clone()),
                        remote_href: Set(r.href.clone()),
                        created_at: Set(now),
                        updated_at: Set(now),
                        ..Default::default()
                    }
                    .insert(&state.db)
                    .await?;
                }
            }
        }
        let stale: Vec<i32> = Task::find()
            .filter(task::Column::ListId.eq(l.id))
            .filter(task::Column::RemoteHref.is_not_null())
            .all(&state.db)
            .await?
            .into_iter()
            .filter(|t| !seen.contains(&t.uid))
            .map(|t| t.id)
            .collect();
        let removed = stale.len();
        if !stale.is_empty() {
            Task::delete_many().filter(task::Column::Id.is_in(stale)).exec(&state.db).await?;
        }
        (remote.len(), removed)
    } else {
        let Some(remote) = fetch_memos(state, l).await? else {
            return Ok(json!({"synced": 0, "message": "local list"}));
        };
        let mut seen = HashSet::new();
        for r in &remote {
            seen.insert(r.uid.clone());
            let existing = Memo::find()
                .filter(memo::Column::ListId.eq(l.id))
                .filter(
                    Condition::any()
                        .add(memo::Column::Uid.eq(&r.uid))
                        .add(memo::Column::RemoteHref.eq(r.href.clone().unwrap_or_default())),
                )
                .one(&state.db)
                .await?;
            match existing {
                Some(e) => {
                    let mut am = e.into_active_model();
                    am.uid = Set(r.uid.clone());
                    am.title = Set(r.title.clone());
                    am.body = Set(r.body.clone());
                    am.raw_ics = Set(r.raw.clone());
                    am.remote_href = Set(r.href.clone());
                    am.updated_at = Set(now);
                    am.update(&state.db).await?;
                }
                None => {
                    memo::ActiveModel {
                        list_id: Set(l.id),
                        uid: Set(r.uid.clone()),
                        title: Set(r.title.clone()),
                        body: Set(r.body.clone()),
                        raw_ics: Set(r.raw.clone()),
                        remote_href: Set(r.href.clone()),
                        created_at: Set(now),
                        updated_at: Set(now),
                        ..Default::default()
                    }
                    .insert(&state.db)
                    .await?;
                }
            }
        }
        let stale: Vec<i32> = Memo::find()
            .filter(memo::Column::ListId.eq(l.id))
            .filter(memo::Column::RemoteHref.is_not_null())
            .all(&state.db)
            .await?
            .into_iter()
            .filter(|m| !seen.contains(&m.uid))
            .map(|m| m.id)
            .collect();
        let removed = stale.len();
        if !stale.is_empty() {
            Memo::delete_many().filter(memo::Column::Id.is_in(stale)).exec(&state.db).await?;
        }
        (remote.len(), removed)
    };
    let mut am = l.clone().into_active_model();
    am.sync_token = Set(Some(format!("{}:{now}", l.source)));
    am.update(&state.db).await?;
    let noun = if l.kind == "tasks" { "tasks" } else { "memos" };
    Ok(json!({
        "synced": synced,
        "removed": removed,
        "message": format!("Synced {synced} {noun}"),
    }))
}

// ------------------------------------------------------------------ tasks

pub async fn list_tasks(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    let l = owned_list(&state, user.id, id).await?;
    let rows = Task::find()
        .filter(task::Column::ListId.eq(l.id))
        .order_by_asc(task::Column::Completed)
        .order_by_asc(task::Column::DueAt)
        .order_by_desc(task::Column::UpdatedAt)
        .all(&state.db)
        .await?;
    Ok(Json(json!(rows.iter().map(task_out).collect::<Vec<_>>())))
}

#[derive(Deserialize)]
pub struct TaskInput {
    title: String,
    #[serde(default)]
    notes: Option<String>,
    #[serde(default)]
    due_at: Option<i64>,
    #[serde(default)]
    completed: bool,
    #[serde(default)]
    priority: i32,
}

pub async fn create_task(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
    Json(input): Json<TaskInput>,
) -> AppResult<Json<Value>> {
    let l = owned_list(&state, user.id, id).await?;
    if l.kind != "tasks" {
        return Err(AppError::bad("this is a memo list"));
    }
    let title = input.title.trim();
    if title.is_empty() {
        return Err(AppError::bad("title required"));
    }
    let now = Utc::now().timestamp();
    let t = task::ActiveModel {
        list_id: Set(l.id),
        uid: Set(uuid::Uuid::new_v4().to_string()),
        title: Set(title.to_string()),
        notes: Set(input.notes.filter(|n| !n.trim().is_empty())),
        due_at: Set(input.due_at),
        completed: Set(input.completed),
        completed_at: Set(input.completed.then_some(now)),
        priority: Set(input.priority.clamp(0, 9)),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;
    match push_task(&state, &l, &t).await {
        Ok(Some((uid, href))) => {
            let mut am = t.into_active_model();
            am.uid = Set(uid);
            am.remote_href = Set(Some(href));
            Ok(Json(task_out(&am.update(&state.db).await?)))
        }
        Ok(None) => Ok(Json(task_out(&t))),
        Err(e) => {
            let _ = Task::delete_by_id(t.id).exec(&state.db).await;
            Err(e)
        }
    }
}

async fn owned_task(state: &AppState, user_id: i32, id: i32) -> AppResult<(task::Model, task_list::Model)> {
    let t = Task::find_by_id(id).one(&state.db).await?.ok_or(AppError::NotFound)?;
    let l = owned_list(state, user_id, t.list_id).await?;
    Ok((t, l))
}

pub async fn update_task(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
    Json(input): Json<TaskInput>,
) -> AppResult<Json<Value>> {
    let (t, l) = owned_task(&state, user.id, id).await?;
    let title = input.title.trim();
    if title.is_empty() {
        return Err(AppError::bad("title required"));
    }
    let now = Utc::now().timestamp();
    let mut next = t.clone();
    next.title = title.to_string();
    next.notes = input.notes.filter(|n| !n.trim().is_empty());
    next.due_at = input.due_at;
    next.completed_at = match (t.completed, input.completed) {
        (false, true) => Some(now),
        (_, false) => None,
        (true, true) => t.completed_at.or(Some(now)),
    };
    next.completed = input.completed;
    next.priority = input.priority.clamp(0, 9);
    next.updated_at = now;
    let pushed = push_task(&state, &l, &next).await?;
    let mut am = t.into_active_model();
    am.title = Set(next.title);
    am.notes = Set(next.notes);
    am.due_at = Set(next.due_at);
    am.completed = Set(next.completed);
    am.completed_at = Set(next.completed_at);
    am.priority = Set(next.priority);
    am.updated_at = Set(now);
    if let Some((uid, href)) = pushed {
        am.uid = Set(uid);
        am.remote_href = Set(Some(href));
    }
    Ok(Json(task_out(&am.update(&state.db).await?)))
}

pub async fn delete_task(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    let (t, l) = owned_task(&state, user.id, id).await?;
    unpush_task(&state, &l, &t).await?;
    Task::delete_by_id(t.id).exec(&state.db).await?;
    Ok(Json(json!({"ok": true})))
}

// ------------------------------------------------------------------ memos

pub async fn list_memos(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    let l = owned_list(&state, user.id, id).await?;
    let rows = Memo::find()
        .filter(memo::Column::ListId.eq(l.id))
        .order_by_desc(memo::Column::UpdatedAt)
        .all(&state.db)
        .await?;
    Ok(Json(json!(rows.iter().map(memo_out).collect::<Vec<_>>())))
}

#[derive(Deserialize)]
pub struct MemoInput {
    #[serde(default)]
    title: String,
    #[serde(default)]
    body: Option<String>,
}

fn memo_title(input: &MemoInput) -> AppResult<String> {
    let t = input.title.trim();
    if !t.is_empty() {
        return Ok(t.to_string());
    }
    match input.body.as_deref().filter(|b| !b.trim().is_empty()) {
        Some(b) => Ok(todo::first_line(b)),
        None => Err(AppError::bad("write something first")),
    }
}

pub async fn create_memo(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
    Json(input): Json<MemoInput>,
) -> AppResult<Json<Value>> {
    let l = owned_list(&state, user.id, id).await?;
    if l.kind != "memos" {
        return Err(AppError::bad("this is a task list"));
    }
    let now = Utc::now().timestamp();
    let m = memo::ActiveModel {
        list_id: Set(l.id),
        uid: Set(uuid::Uuid::new_v4().to_string()),
        title: Set(memo_title(&input)?),
        body: Set(input.body.filter(|b| !b.trim().is_empty())),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;
    match push_memo(&state, &l, &m).await {
        Ok(Some((uid, href))) => {
            let mut am = m.into_active_model();
            am.uid = Set(uid);
            am.remote_href = Set(Some(href));
            Ok(Json(memo_out(&am.update(&state.db).await?)))
        }
        Ok(None) => Ok(Json(memo_out(&m))),
        Err(e) => {
            let _ = Memo::delete_by_id(m.id).exec(&state.db).await;
            Err(e)
        }
    }
}

async fn owned_memo(state: &AppState, user_id: i32, id: i32) -> AppResult<(memo::Model, task_list::Model)> {
    let m = Memo::find_by_id(id).one(&state.db).await?.ok_or(AppError::NotFound)?;
    let l = owned_list(state, user_id, m.list_id).await?;
    Ok((m, l))
}

pub async fn update_memo(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
    Json(input): Json<MemoInput>,
) -> AppResult<Json<Value>> {
    let (m, l) = owned_memo(&state, user.id, id).await?;
    let now = Utc::now().timestamp();
    let mut next = m.clone();
    next.title = memo_title(&input)?;
    next.body = input.body.filter(|b| !b.trim().is_empty());
    next.updated_at = now;
    let pushed = push_memo(&state, &l, &next).await?;
    let mut am = m.into_active_model();
    am.title = Set(next.title);
    am.body = Set(next.body);
    am.updated_at = Set(now);
    if let Some((uid, href)) = pushed {
        am.uid = Set(uid);
        am.remote_href = Set(Some(href));
    }
    Ok(Json(memo_out(&am.update(&state.db).await?)))
}

pub async fn delete_memo(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    let (m, l) = owned_memo(&state, user.id, id).await?;
    unpush_memo(&state, &l, &m).await?;
    Memo::delete_by_id(m.id).exec(&state.db).await?;
    Ok(Json(json!({"ok": true})))
}
