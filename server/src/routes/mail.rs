use axum::{
    Json,
    body::Body,
    extract::{Path, Query, State},
    http::{HeaderValue, header},
    response::Response,
};
use futures::TryStreamExt;
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{accounts::accessible_account, inbox::scan};
use crate::{
    auth::AuthUser,
    entities::{Identity, account, identity},
    error::{AppError, AppResult},
    mail::{
        self,
        category::{self, Senders},
        imap::{self, ImapSession, quote},
        parse::{self, Flags, SummaryInput},
    },
    state::AppState,
};

pub(crate) async fn open(state: &AppState, acc: &account::Model) -> AppResult<imap::Conn> {
    mail::connect_imap(state, acc).await
}

pub(crate) async fn account_identities(
    state: &AppState,
    account_id: i32,
) -> AppResult<Vec<identity::Model>> {
    Ok(Identity::find()
        .filter(identity::Column::AccountId.eq(account_id))
        .all(&state.db)
        .await?)
}

// ------------------------------------------------------------------ folders

pub async fn folders(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    let acc = accessible_account(&state, user.id, id).await?.account;
    if mail::is_ews(&acc) {
        return Ok(Json(json!({ "folders": mail::ews_mail::folders(&state, &acc).await? })));
    }
    if mail::is_jmap(&acc) {
        return Ok(Json(
            json!({ "folders": crate::jmap::folders(&state, &acc).await? }),
        ));
    }
    let mut sess = open(&state, &acc).await?;
    let mut list = imap::list_folders(&mut sess).await?;
    for f in list.iter_mut().filter(|f| f.selectable) {
        if let Ok(st) = sess.status(&f.path, "(MESSAGES UNSEEN)").await {
            f.unread = st.unseen;
            f.total = Some(st.exists);
        }
    }
    imap::logout(sess).await;
    Ok(Json(json!({ "folders": list })))
}

// ----------------------------------------------------------------- messages

#[derive(Deserialize)]
pub struct ListQuery {
    folder: Option<String>,
    page: Option<u32>,
    page_size: Option<u32>,
    q: Option<String>,
    /// Only mail sent to this address / `*@domain` pattern (identity filter).
    to: Option<String>,
    #[serde(default)]
    unread: bool,
    #[serde(default)]
    flagged: bool,
    /// Group messages of the same conversation into one row.
    #[serde(default)]
    threads: bool,
    /// One inbox tab (`mail::category`); ignored while searching.
    category: Option<String>,
}

fn search_criteria(q: &ListQuery) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(text) = q.q.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        let t = quote(text);
        parts.push(format!("OR OR OR FROM {t} SUBJECT {t} TO {t} BODY {t}"));
    }
    if let Some(to) = q.to.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        let needle = to.strip_prefix('*').unwrap_or(to);
        let t = quote(needle);
        parts.push(format!(
            "OR OR OR TO {t} CC {t} HEADER Delivered-To {t} HEADER X-Original-To {t}"
        ));
    }
    if q.unread {
        parts.push("UNSEEN".into());
    }
    if q.flagged {
        parts.push("FLAGGED".into());
    }
    if parts.is_empty() {
        return None;
    }
    let joined = parts.join(" ");
    Some(if joined.is_ascii() {
        joined
    } else {
        format!("CHARSET UTF-8 {joined}")
    })
}

pub(crate) async fn live_list(
    state: &AppState,
    acc: &account::Model,
    folder: &str,
    page: u32,
    size: u32,
    filter: crate::jmap::ListFilter<'_>,
    identities: &[identity::Model],
) -> AppResult<(u32, Vec<parse::Summary>)> {
    if mail::is_ews(acc) {
        mail::ews_mail::list(state, acc, folder, page, size, filter, identities).await
    } else {
        crate::jmap::list(state, acc, folder, page, size, filter, identities).await
    }
}

pub async fn messages(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
    Query(q): Query<ListQuery>,
) -> AppResult<Json<Value>> {
    let acc = accessible_account(&state, user.id, id).await?.account;
    let identities = account_identities(&state, acc.id).await?;
    let folder = q.folder.clone().unwrap_or_else(|| "INBOX".into());
    let page = q.page.unwrap_or(0);
    let size = q.page_size.unwrap_or(50).clamp(10, 100);
    let searching = q.q.as_deref().is_some_and(|t| !t.trim().is_empty())
        || q.to.as_deref().is_some_and(|t| !t.trim().is_empty());
    let category = q.category.as_deref().filter(|_| !searching).map(category::parse).transpose()?;

    if mail::is_jmap(&acc) || mail::is_ews(&acc) {
        let f = crate::jmap::ListFilter {
            text: q.q.as_deref(),
            to: q.to.as_deref(),
            unread: q.unread,
            flagged: q.flagged,
            ..Default::default()
        };
        if let Some(category) = category {
            // not indexed: read on until there is something to show. A page is a block of mail
            // here, and the total is not known.
            let senders = Senders::load(&state, user.id).await?;
            let mut r = scan(&state, &acc, &folder, category, &senders, f, (page, 8, 20), &identities).await?;
            if q.threads {
                r.list = group_threads(r.list);
            }
            return Ok(Json(json!({
                "folder": folder, "total": r.list.len(), "page": page, "page_size": size,
                "has_more": r.next.is_some(), "next": r.next, "partial": true, "messages": r.list,
            })));
        }
        let (total, mut list) =
            live_list(&state, &acc, &folder, page, size, f, &identities).await?;
        if mail::is_jmap(&acc) {
            Senders::load(&state, user.id).await?.label(&mut list);
        }
        if q.threads {
            list = group_threads(list);
        }
        return Ok(Json(
            json!({"folder": folder, "total": total, "page": page, "page_size": size, "has_more": page.saturating_add(1).saturating_mul(size) < total, "messages": list}),
        ));
    }

    // Plain listing (no text / address search): serve from the synced index, and queue a
    // quick background pass so anything new shows up a moment later.
    if !searching {
        if let Some((total, mut list)) =
            mail::sync::list(&state, &acc, &folder, page, size, q.unread, q.flagged, category.map(|c| category::only(user.id, c))).await?
        {
            state.idle.sync.trigger(acc.id, Some(&folder));
            Senders::load(&state, user.id).await?.label(&mut list);
            if q.threads {
                list = group_threads(list);
            }
            return Ok(Json(json!({
                "folder": folder,
                "total": total,
                "page": page,
                "page_size": size,
                "has_more": page.saturating_add(1).saturating_mul(size) < total,
                "messages": list,
                "source": "index",
            })));
        }
    }

    let mut sess = open(&state, &acc).await?;
    let mbox = imap::select(&mut sess, &folder).await?;

    let (total, fetched) = match search_criteria(&q) {
        None => {
            let exists = mbox.exists;
            let end = exists.saturating_sub(page * size);
            if end == 0 {
                (exists, vec![])
            } else {
                let start = end.saturating_sub(size - 1).max(1);
                let f: Vec<_> = sess
                    .fetch(format!("{start}:{end}"), "(UID FLAGS INTERNALDATE RFC822.SIZE BODY.PEEK[HEADER] BODY.PEEK[TEXT]<0.65536>)")
                    .await?
                    .try_collect()
                    .await?;
                (exists, f)
            }
        }
        Some(criteria) => {
            let mut uids: Vec<u32> = sess.uid_search(&criteria).await?.into_iter().collect();
            uids.sort_unstable_by(|a, b| b.cmp(a));
            let total = uids.len() as u32;
            let slice: Vec<String> = uids
                .into_iter()
                .skip(page.saturating_mul(size) as usize)
                .take(size as usize)
                .map(|u| u.to_string())
                .collect();
            if slice.is_empty() {
                (total, vec![])
            } else {
                let f: Vec<_> = sess
                    .uid_fetch(slice.join(","), "(UID FLAGS INTERNALDATE RFC822.SIZE BODY.PEEK[HEADER] BODY.PEEK[TEXT]<0.65536>)")
                    .await?
                    .try_collect()
                    .await?;
                (total, f)
            }
        }
    };
    imap::logout(sess).await;

    let mut list: Vec<parse::Summary> = fetched
        .iter()
        .filter_map(|f| {
            Some(parse::summary(
                SummaryInput {
                    uid: f.uid?,
                    raw_header: f.header().unwrap_or(b""),
                    flags: Flags::from_imap(f.flags()),
                    size: f.size.unwrap_or(0),
                    internal_date: f.internal_date().map(|d| d.timestamp()),
                    text_part: f.text(),
                },
                &identities,
            ))
        })
        .collect();
    list.sort_by(|a, b| b.uid.cmp(&a.uid));
    Senders::load(&state, user.id).await?.label(&mut list);
    if let Some(c) = category {
        // first sync still running: sort what was fetched
        list.retain(|m| m.category.as_deref() == Some(c));
    }
    if q.threads {
        list = group_threads(list);
    }

    Ok(Json(json!({
        "folder": folder,
        "total": total,
        "page": page,
        "page_size": size,
        "has_more": page.saturating_add(1).saturating_mul(size) < total,
        "partial": category.is_some(),
        "messages": list,
    })))
}

#[derive(Deserialize)]
pub struct FolderQuery {
    folder: Option<String>,
    /// `false` keeps the message unread when opening it.
    mark_seen: Option<bool>,
}

/// Raw message for any account type (IMAP folder + uid, or JMAP mapped id).
pub(crate) async fn load_raw(
    state: &AppState,
    acc: &account::Model,
    folder: &str,
    uid: u32,
) -> AppResult<(Vec<u8>, Flags, Option<i64>)> {
    if mail::is_ews(acc) {
        return mail::ews_mail::raw(state, acc, uid).await;
    }
    if mail::is_jmap(acc) {
        return crate::jmap::raw(state, acc, uid).await;
    }
    let mut sess = open(state, acc).await?;
    imap::select(&mut sess, folder).await?;
    let r = fetch_raw(&mut sess, uid).await;
    imap::logout(sess).await;
    r
}

pub(crate) async fn fetch_raw(
    sess: &mut ImapSession,
    uid: u32,
) -> AppResult<(Vec<u8>, Flags, Option<i64>)> {
    let fetched: Vec<_> = sess
        .uid_fetch(uid.to_string(), "(UID FLAGS INTERNALDATE BODY.PEEK[])")
        .await?
        .try_collect()
        .await?;
    let f = fetched
        .into_iter()
        .find(|f| f.uid == Some(uid))
        .ok_or(AppError::NotFound)?;
    let raw = f.body().ok_or(AppError::NotFound)?.to_vec();
    Ok((
        raw,
        Flags::from_imap(f.flags()),
        f.internal_date().map(|d| d.timestamp()),
    ))
}

pub async fn message(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path((id, uid)): Path<(i32, u32)>,
    Query(q): Query<FolderQuery>,
) -> AppResult<Json<parse::Detail>> {
    let access = accessible_account(&state, user.id, id).await?;
    let acc = access.account;
    let identities = account_identities(&state, acc.id).await?;
    let folder = q.folder.unwrap_or_else(|| "INBOX".into());
    let allow_mark = access.can_write && q.mark_seen.unwrap_or(true);
    if mail::is_jmap(&acc) || mail::is_ews(&acc) {
        let (raw, flags, idate) = load_raw(&state, &acc, &folder, uid).await?;
        let (raw, protection) = super::smime::open(&state, user.id, raw, idate).await?;
        let was_seen = flags.seen;
        let mut detail = tokio::task::spawn_blocking(move || {
            parse::detail(uid, &raw, flags, idate, &identities)
        })
        .await
        .map_err(|e| AppError::Internal(e.into()))?
        .ok_or_else(|| AppError::upstream("could not parse this message"))?;
        detail.smime = protection;
        if let Some(inv) = &detail.invite {
            if let Some(s) = state
                .get_setting(&super::transfer::rsvp_key(user.id, &inv.uid))
                .await
            {
                detail.invite_status = Some(s);
            }
        }
        if detail.disposition_notification_to.is_some() {
            detail.mdn_status = state
                .get_setting(&super::transfer::mdn_key(user.id, acc.id, &folder, uid))
                .await;
        }
        if !was_seen && allow_mark {
            if mail::is_ews(&acc) {
                mail::ews_mail::action(&state, &acc, None, &[uid], "read", None).await?;
            } else {
                crate::jmap::mark_seen(&state, &acc, uid).await?;
            }
            detail.summary.seen = true;
            state.events.send(
                user.id,
                json!({"type": "flags_changed", "account_id": acc.id, "folder": folder}),
            );
        }
        return Ok(Json(detail));
    }
    let mut sess = open(&state, &acc).await?;
    imap::select(&mut sess, &folder).await?;
    let (raw, flags, idate) = fetch_raw(&mut sess, uid).await?;
    let (raw, protection) = super::smime::open(&state, user.id, raw, idate).await?;
    let was_seen = flags.seen;
    let mut detail =
        tokio::task::spawn_blocking(move || parse::detail(uid, &raw, flags, idate, &identities))
            .await
            .map_err(|e| AppError::Internal(e.into()))?
            .ok_or_else(|| AppError::upstream("could not parse this message"))?;
    detail.smime = protection;
    if let Some(inv) = &detail.invite {
        if let Some(s) = state
            .get_setting(&super::transfer::rsvp_key(user.id, &inv.uid))
            .await
        {
            detail.invite_status = Some(s);
        }
    }
    if detail.disposition_notification_to.is_some() {
        detail.mdn_status = state
            .get_setting(&super::transfer::mdn_key(user.id, acc.id, &folder, uid))
            .await;
    }
    if !was_seen && allow_mark {
        let s = sess
            .uid_store(uid.to_string(), "+FLAGS.SILENT (\\Seen)")
            .await?;
        let _: Vec<_> = s.try_collect().await?;
        detail.summary.seen = true;
        mail::sync::apply_action(&state, acc.id, &folder, &[uid], "read").await?;
        state.events.send(
            user.id,
            json!({"type": "flags_changed", "account_id": acc.id, "folder": folder}),
        );
    }
    imap::logout(sess).await;
    Ok(Json(detail))
}

#[derive(Deserialize)]
pub struct AttachmentQuery {
    folder: Option<String>,
    #[serde(default)]
    inline: bool,
}

pub async fn attachment(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path((id, uid, index)): Path<(i32, u32, u32)>,
    Query(q): Query<AttachmentQuery>,
) -> AppResult<Response> {
    let acc = accessible_account(&state, user.id, id).await?.account;
    let (raw, _, date) = load_raw(&state, &acc, q.folder.as_deref().unwrap_or("INBOX"), uid).await?;
    let (raw, _) = super::smime::open(&state, user.id, raw, date).await?;
    let (name, ct, bytes) = parse::attachment(&raw, index).ok_or(AppError::NotFound)?;

    // Only render known-safe types inline; never serve HTML/SVG from our origin.
    let safe_inline = matches!(
        ct.as_str(),
        "image/png" | "image/jpeg" | "image/gif" | "image/webp" | "application/pdf"
    );
    let disposition = if q.inline && safe_inline {
        "inline"
    } else {
        "attachment"
    };
    let served_type = if safe_inline {
        ct.clone()
    } else {
        "application/octet-stream".into()
    };
    let ascii: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || ".-_ ".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    let encoded: String = name
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b".-_".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();

    let mut res = Response::new(Body::from(bytes));
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(&served_type)
            .unwrap_or(HeaderValue::from_static("application/octet-stream")),
    );
    h.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!(
            "{disposition}; filename=\"{ascii}\"; filename*=UTF-8''{encoded}"
        ))
        .unwrap_or(HeaderValue::from_static("attachment")),
    );
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("sandbox; default-src 'none'"),
    );
    h.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=3600"),
    );
    Ok(res)
}

// ------------------------------------------------------------------ actions

#[derive(Deserialize)]
pub struct ActionInput {
    pub folder: String,
    pub uids: Vec<u32>,
    /// read | unread | flag | unflag | move | delete | archive | spam
    pub action: String,
    pub to: Option<String>,
}

pub async fn action(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
    Json(input): Json<ActionInput>,
) -> AppResult<Json<Value>> {
    run_action(&state, user.id, id, input).await
}

pub async fn run_action(state: &AppState, user_id: i32, id: i32, input: ActionInput) -> AppResult<Json<Value>> {
    if input.uids.is_empty() {
        return Ok(Json(json!({"ok": true})));
    }
    if input.uids.len() > 1000 {
        return Err(AppError::bad("too many messages at once"));
    }
    let access = accessible_account(state, user_id, id).await?;
    access.require_write()?;
    let acc = access.account;
    if mail::is_jmap(&acc) || mail::is_ews(&acc) {
        if mail::is_ews(&acc) {
            mail::ews_mail::action(state, &acc, Some(&input.folder), &input.uids, &input.action, input.to.as_deref()).await?;
        } else {
            crate::jmap::action(state, &acc, &input.folder, &input.uids, &input.action, input.to.as_deref()).await?;
        }
        state.events.send(
            user_id,
            json!({"type": "mailbox_changed", "account_id": acc.id, "folder": input.folder}),
        );
        return Ok(Json(json!({"ok": true})));
    }
    let mut sess = open(state, &acc).await?;
    imap::select(&mut sess, &input.folder).await?;
    let set = input
        .uids
        .iter()
        .map(|u| u.to_string())
        .collect::<Vec<_>>()
        .join(",");

    let store = |flag: &'static str| flag;
    let flag_cmd = match input.action.as_str() {
        "read" => Some(store("+FLAGS.SILENT (\\Seen)")),
        "unread" => Some(store("-FLAGS.SILENT (\\Seen)")),
        "flag" => Some(store("+FLAGS.SILENT (\\Flagged)")),
        "unflag" => Some(store("-FLAGS.SILENT (\\Flagged)")),
        _ => None,
    };
    if let Some(cmd) = flag_cmd {
        let s = sess.uid_store(&set, cmd).await?;
        let _: Vec<_> = s.try_collect().await?;
    } else {
        let target = match input.action.as_str() {
            "move" => Some(
                input
                    .to
                    .clone()
                    .ok_or_else(|| AppError::bad("missing target folder"))?,
            ),
            "archive" => Some(match imap::find_special(&mut sess, "archive").await? {
                Some(f) => f,
                // Gmail has no Archive folder: archiving = moving to All Mail (drops the Inbox label)
                None => imap::find_special(&mut sess, "all")
                    .await?
                    .ok_or_else(|| AppError::bad("no Archive folder found"))?,
            }),
            "spam" => Some(
                imap::find_special(&mut sess, "junk")
                    .await?
                    .ok_or_else(|| AppError::bad("no Spam/Junk folder found"))?,
            ),
            "delete" => {
                let trash = imap::find_special(&mut sess, "trash").await?;
                match trash {
                    Some(t) if t != input.folder => Some(t),
                    _ => None, // already in trash (or none): delete permanently
                }
            }
            other => return Err(AppError::bad(format!("unknown action '{other}'"))),
        };
        // list_folders re-selected nothing, but be safe: ensure source folder is selected
        imap::select(&mut sess, &input.folder).await?;
        let caps = sess.capabilities().await?;
        match target {
            Some(to) => {
                if caps.has_str("MOVE") {
                    sess.uid_mv(&set, &to).await?;
                } else {
                    sess.uid_copy(&set, &to).await?;
                    let s = sess.uid_store(&set, "+FLAGS.SILENT (\\Deleted)").await?;
                    let _: Vec<_> = s.try_collect().await?;
                    expunge(&mut sess, &set, caps.has_str("UIDPLUS")).await?;
                }
            }
            None => {
                let s = sess.uid_store(&set, "+FLAGS.SILENT (\\Deleted)").await?;
                let _: Vec<_> = s.try_collect().await?;
                expunge(&mut sess, &set, caps.has_str("UIDPLUS")).await?;
            }
        }
    }
    imap::logout(sess).await;
    mail::sync::apply_action(state, acc.id, &input.folder, &input.uids, &input.action).await?;
    // moved mail lands in another folder: let a full pass pick it up there
    let moved = !matches!(input.action.as_str(), "read" | "unread" | "flag" | "unflag");
    state.idle.sync.trigger(acc.id, if moved { None } else { Some(&input.folder) });
    state.events.send(
        user_id,
        json!({"type": "mailbox_changed", "account_id": acc.id, "folder": input.folder}),
    );
    Ok(Json(json!({"ok": true})))
}

/// Download progress of the background index sync, for the client's status bar.
pub async fn sync_status(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
) -> AppResult<Json<Value>> {
    let ids: Vec<i32> = crate::entities::Account::find()
        .filter(account::Column::UserId.eq(user.id))
        .all(&state.db)
        .await?
        .into_iter()
        .map(|a| a.id)
        .collect();
    Ok(Json(json!({ "progress": state.idle.sync.progress_for(&ids) })))
}

#[derive(Deserialize)]
pub struct SyncQuery {
    folder: Option<String>,
}

/// Wake the background indexer so new mail shows up sooner (pull-to-refresh / refresh button).
pub async fn trigger_sync(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
    Query(q): Query<SyncQuery>,
) -> AppResult<Json<Value>> {
    let folder = q.folder.filter(|f| !f.is_empty());
    if id < 0 {
        // unified inbox: nudge every mailbox the user can open
        let accounts = crate::entities::Account::find()
            .filter(account::Column::UserId.eq(user.id))
            .all(&state.db)
            .await?;
        for acc in &accounts {
            state
                .idle
                .sync
                .trigger(acc.id, folder.as_deref());
        }
        return Ok(Json(json!({ "ok": true, "accounts": accounts.len() })));
    }
    let acc = accessible_account(&state, user.id, id).await?.account;
    state
        .idle
        .sync
        .trigger(acc.id, folder.as_deref());
    Ok(Json(json!({ "ok": true, "account_id": acc.id })))
}

pub(crate) async fn expunge(sess: &mut ImapSession, set: &str, uidplus: bool) -> AppResult<()> {
    if uidplus {
        let s = sess.uid_expunge(set).await?;
        let _: Vec<_> = s.try_collect().await?;
    } else {
        let s = sess.expunge().await?;
        let _: Vec<_> = s.try_collect().await?;
    }
    Ok(())
}

/// Collapses a newest-first list so each conversation appears once (its newest message),
/// with `thread_count` set to how many of its messages were in the list.
pub fn group_threads(list: Vec<parse::Summary>) -> Vec<parse::Summary> {
    let mut out: Vec<parse::Summary> = Vec::with_capacity(list.len());
    let mut index: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for m in list {
        let key = m
            .thread_root
            .clone()
            .unwrap_or_else(|| format!("uid:{}:{}", m.folder.as_deref().unwrap_or(""), m.uid));
        match index.get(&key) {
            Some(&i) => {
                out[i].thread_count += 1;
                if !m.seen {
                    out[i].seen = false;
                }
            }
            None => {
                index.insert(key, out.len());
                out.push(m);
            }
        }
    }
    out
}

const LIST_FETCH: &str =
    "(UID FLAGS INTERNALDATE RFC822.SIZE BODY.PEEK[HEADER] BODY.PEEK[TEXT]<0.65536>)";

fn summaries(
    fetched: &[async_imap::types::Fetch],
    identities: &[identity::Model],
) -> Vec<parse::Summary> {
    fetched
        .iter()
        .filter_map(|f| {
            Some(parse::summary(
                SummaryInput {
                    uid: f.uid?,
                    raw_header: f.header().unwrap_or(b""),
                    flags: Flags::from_imap(f.flags()),
                    size: f.size.unwrap_or(0),
                    internal_date: f.internal_date().map(|d| d.timestamp()),
                    text_part: f.text(),
                },
                identities,
            ))
        })
        .collect()
}

// ------------------------------------------------------------------- thread

fn thread_criteria(ids: &[String]) -> Option<String> {
    let groups: Vec<String> = ids
        .iter()
        .map(|id| {
            let q = quote(id);
            format!("OR OR HEADER Message-ID {q} HEADER References {q} HEADER In-Reply-To {q}")
        })
        .collect();
    fn combine(g: &[String]) -> String {
        if g.len() == 1 {
            g[0].clone()
        } else {
            format!("OR {} {}", g[0], combine(&g[1..]))
        }
    }
    (!groups.is_empty()).then(|| combine(&groups))
}

/// The whole conversation a message belongs to, from its folder and from Sent, oldest first.
pub async fn thread(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path((id, uid)): Path<(i32, u32)>,
    Query(q): Query<FolderQuery>,
) -> AppResult<Json<Vec<parse::Summary>>> {
    let acc = accessible_account(&state, user.id, id).await?.account;
    let identities = account_identities(&state, acc.id).await?;
    let folder = q.folder.unwrap_or_else(|| "INBOX".into());
    if mail::is_jmap(&acc) {
        return Ok(Json(
            crate::jmap::thread(&state, &acc, uid, &identities).await?,
        ));
    }
    if mail::is_ews(&acc) {
        return Ok(Json(mail::ews_mail::thread(&state, &acc, &folder, uid, &identities).await?));
    }
    let mut sess = open(&state, &acc).await?;
    let mut folders = vec![folder.clone()];
    for sp in ["sent", "inbox"] {
        if let Some(f) = imap::find_special(&mut sess, sp).await? {
            if !folders.contains(&f) {
                folders.push(f);
            }
        }
    }
    imap::select(&mut sess, &folder).await?;
    let head: Vec<_> = sess
        .uid_fetch(uid.to_string(), "(UID BODY.PEEK[HEADER])")
        .await?
        .try_collect()
        .await?;
    let raw = head
        .iter()
        .find(|f| f.uid == Some(uid))
        .and_then(|f| f.header())
        .ok_or(AppError::NotFound)?
        .to_vec();
    let mut ids: Vec<String> = Vec::new();
    for h in ["Message-ID", "In-Reply-To", "References"] {
        for v in parse::raw_header_values(&raw, h) {
            for tok in v.split_whitespace() {
                let t = tok.trim().to_string();
                if t.starts_with('<') && t.ends_with('>') && !ids.contains(&t) {
                    ids.push(t);
                }
            }
        }
    }
    ids.truncate(12);
    let Some(criteria) = thread_criteria(&ids) else {
        return Ok(Json(vec![]));
    };

    let mut all: Vec<parse::Summary> = Vec::new();
    for f in &folders {
        if imap::select(&mut sess, f).await.is_err() {
            continue;
        }
        let mut uids: Vec<u32> = sess.uid_search(&criteria).await?.into_iter().collect();
        uids.sort_unstable();
        let set: Vec<String> = uids.iter().rev().take(50).map(|u| u.to_string()).collect();
        if set.is_empty() {
            continue;
        }
        let fetched: Vec<_> = sess
            .uid_fetch(set.join(","), LIST_FETCH)
            .await?
            .try_collect()
            .await?;
        for mut m in summaries(&fetched, &identities) {
            m.folder = Some(f.clone());
            all.push(m);
        }
    }
    imap::logout(sess).await;
    // the same message can be in two folders (e.g. sent to yourself): keep the first copy
    let mut seen = std::collections::HashSet::new();
    all.retain(|m| {
        m.message_id
            .as_ref()
            .map(|id| seen.insert(id.clone()))
            .unwrap_or(true)
    });
    all.sort_by_key(|m| m.date);
    Ok(Json(all))
}

// ------------------------------------------------------------ unified inbox

#[derive(Deserialize)]
pub struct UnifiedQuery {
    page: Option<u32>,
    page_size: Option<u32>,
    q: Option<String>,
    #[serde(default)]
    unread: bool,
    #[serde(default)]
    flagged: bool,
    #[serde(default)]
    threads: bool,
    category: Option<String>,
}

/// Newest INBOX mail of every account, merged by date.
pub async fn unified(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Query(q): Query<UnifiedQuery>,
) -> AppResult<Json<Value>> {
    let page = q.page.unwrap_or(0);
    let size = q.page_size.unwrap_or(40).clamp(10, 100);
    let window = page.saturating_add(1).saturating_mul(size) as usize;
    let accounts = crate::entities::Account::find()
        .filter(account::Column::UserId.eq(user.id))
        .all(&state.db)
        .await?;
    let lq = ListQuery {
        folder: None,
        page: None,
        page_size: None,
        q: q.q.clone(),
        to: None,
        unread: q.unread,
        flagged: q.flagged,
        threads: false,
        category: None,
    };
    let category = q.category.as_deref().filter(|_| q.q.as_deref().is_none_or(|t| t.trim().is_empty())).map(category::parse).transpose()?;
    let senders = match category {
        Some(c) => Some((c, Senders::load(&state, user.id).await?)),
        None => None,
    };
    let senders = senders.as_ref();
    // totals of accounts that are read live are not known
    let partial = category.is_some() && accounts.iter().any(|a| mail::is_ews(a) || mail::is_jmap(a));
    let criteria = search_criteria(&lq).unwrap_or_else(|| "ALL".into());

    let jobs = accounts.into_iter().map(|acc| {
        let state = state.clone();
        let criteria = criteria.clone();
        let lq = &lq;
        async move {
            let r: AppResult<(usize, Vec<parse::Summary>)> = async {
                let identities = account_identities(&state, acc.id).await?;
                if mail::is_jmap(&acc) || mail::is_ews(&acc) {
                    let f = crate::jmap::ListFilter {
                        text: lq.q.as_deref(),
                        to: None,
                        unread: lq.unread,
                        flagged: lq.flagged,
                        ..Default::default()
                    };
                    if let Some((c, senders)) = senders {
                        // further down the list, look further back
                        let r = scan(&state, &acc, "INBOX", c, senders, f, (0, 8 + page, window), &identities).await?;
                        let mut list = r.list;
                        for m in list.iter_mut() {
                            m.account_id = Some(acc.id);
                        }
                        // the real total is not known, only that there is more
                        let total = if r.next.is_some() { list.len().max(window) + 1 } else { list.len() };
                        return Ok((total, list));
                    }
                    let (total, mut list) = live_list(
                        &state,
                        &acc,
                        "INBOX",
                        0,
                        window.min(200) as u32,
                        f,
                        &identities,
                    )
                    .await?;
                    for m in list.iter_mut() {
                        m.account_id = Some(acc.id);
                    }
                    return Ok((total as usize, list));
                }
                if let Some((c, _)) = senders {
                    let only = Some(category::only(acc.user_id, c));
                    if let Some((total, mut list)) =
                        mail::sync::list(&state, &acc, "INBOX", 0, window as u32, lq.unread, lq.flagged, only).await?
                    {
                        state.idle.sync.trigger(acc.id, Some("INBOX"));
                        for m in list.iter_mut() {
                            m.account_id = Some(acc.id);
                            m.folder = Some("INBOX".into());
                        }
                        return Ok((total as usize, list));
                    }
                }
                let mut sess = open(&state, &acc).await?;
                imap::select(&mut sess, "INBOX").await?;
                let mut uids: Vec<u32> = sess.uid_search(&criteria).await?.into_iter().collect();
                uids.sort_unstable_by(|a, b| b.cmp(a));
                let total = uids.len();
                let set: Vec<String> = uids
                    .into_iter()
                    .take(window)
                    .map(|u| u.to_string())
                    .collect();
                let mut list = vec![];
                if !set.is_empty() {
                    let fetched: Vec<_> = sess
                        .uid_fetch(set.join(","), LIST_FETCH)
                        .await?
                        .try_collect()
                        .await?;
                    list = summaries(&fetched, &identities);
                }
                imap::logout(sess).await;
                if let Some((c, senders)) = senders {
                    list.retain(|m| senders.category(m) == *c);
                }
                for m in list.iter_mut() {
                    m.account_id = Some(acc.id);
                    m.folder = Some("INBOX".into());
                }
                Ok((total, list))
            }
            .await;
            r.unwrap_or_else(|e| {
                tracing::warn!("unified inbox: account {} failed: {e}", acc.id);
                (0, vec![])
            })
        }
    });
    let results = futures::future::join_all(jobs).await;
    let total: usize = results.iter().map(|r| r.0).sum();
    let mut all: Vec<parse::Summary> = results.into_iter().flat_map(|r| r.1).collect();
    all.sort_by(|a, b| b.date.cmp(&a.date));
    let mut list: Vec<parse::Summary> = all
        .into_iter()
        .skip(page.saturating_mul(size) as usize)
        .take(size as usize)
        .collect();
    if q.threads {
        list = group_threads(list);
    }
    Ok(Json(json!({
        "folder": "INBOX",
        "total": total,
        "page": page,
        "page_size": size,
        "has_more": page.saturating_add(1).saturating_mul(size) < total as u32,
        "partial": partial,
        "messages": list,
    })))
}

// ------------------------------------------------------------------- snooze

#[derive(Deserialize)]
pub struct SnoozeInput {
    folder: String,
    uids: Vec<u32>,
    /// unix seconds
    until: i64,
}

pub async fn snooze(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
    Json(input): Json<SnoozeInput>,
) -> AppResult<Json<Value>> {
    if input.until <= chrono::Utc::now().timestamp() + 30 {
        return Err(AppError::bad("pick a time in the future"));
    }
    if input.uids.is_empty() || input.uids.len() > 200 {
        return Err(AppError::bad("select between 1 and 200 messages"));
    }
    let access = accessible_account(&state, user.id, id).await?;
    access.require_write()?;
    let acc = access.account;
    if mail::is_jmap(&acc) {
        let mut moved = vec![];
        for uid in &input.uids {
            let (raw, flags, _) = crate::jmap::raw(&state, &acc, *uid).await?;
            let Some(mid) = parse::raw_header_values(&raw, "Message-ID")
                .into_iter()
                .next()
            else {
                continue;
            };
            let s = parse::summary(
                SummaryInput {
                    uid: *uid,
                    raw_header: &raw,
                    flags,
                    size: 0,
                    internal_date: None,
                    text_part: None,
                },
                &[],
            );
            crate::entities::snooze::ActiveModel {
                user_id: sea_orm::ActiveValue::Set(user.id),
                account_id: sea_orm::ActiveValue::Set(acc.id),
                message_id: sea_orm::ActiveValue::Set(mid.trim().to_string()),
                folder: sea_orm::ActiveValue::Set(input.folder.clone()),
                wake_at: sea_orm::ActiveValue::Set(input.until),
                subject: sea_orm::ActiveValue::Set(
                    state
                        .cipher
                        .seal(&s.subject.chars().take(250).collect::<String>())?,
                ),
                sender: sea_orm::ActiveValue::Set(state.cipher.seal(
                    &s.from
                        .map(|a| a.name.unwrap_or(a.address))
                        .unwrap_or_default(),
                )?),
                created_at: sea_orm::ActiveValue::Set(chrono::Utc::now()),
                ..Default::default()
            }
            .insert(&state.db)
            .await?;
            moved.push(*uid);
        }
        crate::jmap::snooze(&state, &acc, &moved).await?;
        state.events.send(
            user.id,
            json!({"type": "mailbox_changed", "account_id": acc.id, "folder": input.folder}),
        );
        return Ok(Json(json!({"snoozed": moved.len()})));
    }
    let mut sess = open(&state, &acc).await?;
    let folders = imap::list_folders(&mut sess).await?;
    if !folders
        .iter()
        .any(|f| f.path == crate::outbox::SNOOZE_FOLDER)
    {
        let _ = sess.create(crate::outbox::SNOOZE_FOLDER).await;
        let _ = sess.subscribe(crate::outbox::SNOOZE_FOLDER).await;
    }
    imap::select(&mut sess, &input.folder).await?;
    let set = input
        .uids
        .iter()
        .map(|u| u.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let fetched: Vec<_> = sess
        .uid_fetch(&set, "(UID BODY.PEEK[HEADER])")
        .await?
        .try_collect()
        .await?;
    let mut moved = vec![];
    for f in &fetched {
        let (Some(uid), Some(h)) = (f.uid, f.header()) else {
            continue;
        };
        let Some(mid) = parse::raw_header_values(h, "Message-ID").into_iter().next() else {
            continue;
        };
        let s = parse::summary(
            SummaryInput {
                uid,
                raw_header: h,
                flags: Flags::from_imap(f.flags()),
                size: 0,
                internal_date: None,
                text_part: None,
            },
            &[],
        );
        crate::entities::snooze::ActiveModel {
            user_id: sea_orm::ActiveValue::Set(user.id),
            account_id: sea_orm::ActiveValue::Set(acc.id),
            message_id: sea_orm::ActiveValue::Set(mid.trim().to_string()),
            folder: sea_orm::ActiveValue::Set(input.folder.clone()),
            wake_at: sea_orm::ActiveValue::Set(input.until),
            subject: sea_orm::ActiveValue::Set(
                state
                    .cipher
                    .seal(&s.subject.chars().take(250).collect::<String>())?,
            ),
            sender: sea_orm::ActiveValue::Set(state.cipher.seal(
                &s.from
                    .map(|a| a.name.unwrap_or(a.address))
                    .unwrap_or_default(),
            )?),
            created_at: sea_orm::ActiveValue::Set(chrono::Utc::now()),
            ..Default::default()
        }
        .insert(&state.db)
        .await?;
        moved.push(uid.to_string());
    }
    if moved.is_empty() {
        return Err(AppError::bad(
            "these messages have no Message-ID and cannot be snoozed",
        ));
    }
    let set = moved.join(",");
    let caps = sess.capabilities().await?;
    if caps.has_str("MOVE") {
        sess.uid_mv(&set, crate::outbox::SNOOZE_FOLDER).await?;
    } else {
        sess.uid_copy(&set, crate::outbox::SNOOZE_FOLDER).await?;
        let st = sess.uid_store(&set, "+FLAGS.SILENT (\\Deleted)").await?;
        let _: Vec<_> = st.try_collect().await?;
        expunge(&mut sess, &set, caps.has_str("UIDPLUS")).await?;
    }
    imap::logout(sess).await;
    state.events.send(
        user.id,
        json!({"type": "mailbox_changed", "account_id": acc.id, "folder": input.folder}),
    );
    Ok(Json(json!({"snoozed": moved.len()})))
}
