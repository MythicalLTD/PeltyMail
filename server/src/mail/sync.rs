//! Server-side message index (Thunderbird-style sync, headers only).
//!
//! One background task per IMAP account keeps a row per message per folder in
//! `message_index`: the parsed summary (sender, subject, preview, identity…) sealed with
//! the server key, plus plain `seen` / `flagged` columns for filtering. Mailbox lists are
//! then served from the database instead of a live IMAP round trip. Full messages are
//! still fetched from the mail server when opened.
//!
//! Sync pass per folder: new UIDs are fetched newest first in batches, UIDs gone from the
//! server are dropped, and flags are refreshed. A full pass over all folders runs every few
//! minutes; opening a folder or acting on mail queues a quick pass for just that folder.

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use futures::TryStreamExt;
use sea_orm::{
    ActiveValue::{NotSet, Set},
    ColumnTrait, Condition, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder, QuerySelect,
    sea_query::{Expr, OnConflict},
};
use serde::Serialize;
use serde_json::json;
use tokio::{sync::Notify, task::AbortHandle};

use super::{
    category,
    imap::{self, Folder, ImapSession},
    parse::{self, Flags, Summary, SummaryInput},
};
use crate::{
    entities::{Account, FolderSync, Identity, MessageIndex, account, folder_sync, identity, message_index},
    error::AppResult,
    state::AppState,
};

const LIST_FETCH: &str = "(UID FLAGS INTERNALDATE RFC822.SIZE BODY.PEEK[HEADER] BODY.PEEK[TEXT]<0.65536>)";
const SORT_FETCH: &str = "(UID BODY.PEEK[HEADER.FIELDS (FROM SUBJECT LIST-ID LIST-UNSUBSCRIBE LIST-UNSUBSCRIBE-POST LIST-POST PRECEDENCE AUTO-SUBMITTED)])";
/// Messages fetched per IMAP round trip during the initial download.
const BATCH: usize = 100;
/// How often every folder is re-checked even without a trigger.
const FULL_EVERY: Duration = Duration::from_secs(5 * 60);
/// SQL `IN (...)` lists are chunked to stay under SQLite's parameter limit.
const CHUNK: usize = 400;

/// Download progress shown in the client's status bar.
#[derive(Serialize, Clone, Debug)]
pub struct Progress {
    pub account_id: i32,
    pub folder: String,
    pub done: u64,
    pub total: u64,
}

struct Task {
    handle: AbortHandle,
    wake: Arc<Notify>,
    /// Folders queued for a quick pass; `None` inside means "everything".
    pending: Arc<Mutex<Pending>>,
}

#[derive(Default)]
struct Pending {
    full: bool,
    folders: HashSet<String>,
}

#[derive(Default)]
pub struct SyncHub {
    tasks: Mutex<HashMap<i32, Task>>,
    progress: Arc<Mutex<HashMap<i32, Progress>>>,
}

impl SyncHub {
    pub fn start(&self, state: &AppState, account_id: i32) {
        let wake = Arc::new(Notify::new());
        let pending = Arc::new(Mutex::new(Pending { full: true, ..Default::default() }));
        let (st, w, p) = (state.clone(), wake.clone(), pending.clone());
        let handle = tokio::spawn(async move { worker(st, account_id, w, p).await }).abort_handle();
        let old = self.tasks.lock().unwrap().insert(account_id, Task { handle, wake, pending });
        if let Some(old) = old {
            old.handle.abort();
        }
    }

    pub fn stop(&self, account_id: i32) {
        if let Some(t) = self.tasks.lock().unwrap().remove(&account_id) {
            t.handle.abort();
        }
        self.progress.lock().unwrap().remove(&account_id);
    }

    /// Queue a sync pass: one folder, or all of them with `None`.
    pub fn trigger(&self, account_id: i32, folder: Option<&str>) {
        let tasks = self.tasks.lock().unwrap();
        let Some(t) = tasks.get(&account_id) else { return };
        {
            let mut p = t.pending.lock().unwrap();
            match folder {
                Some(f) => {
                    p.folders.insert(f.to_string());
                }
                None => p.full = true,
            }
        }
        t.wake.notify_one();
    }

    pub fn progress_for(&self, account_ids: &[i32]) -> Vec<Progress> {
        let map = self.progress.lock().unwrap();
        account_ids.iter().filter_map(|id| map.get(id).cloned()).collect()
    }
}

async fn worker(state: AppState, account_id: i32, wake: Arc<Notify>, pending: Arc<Mutex<Pending>>) {
    let mut backoff = 10u64;
    let mut last_full: Option<Instant> = None;
    let mut ews_snapshot = None;
    loop {
        let only = {
            let mut p = pending.lock().unwrap();
            let due = last_full.is_none_or(|t| t.elapsed() >= FULL_EVERY);
            if p.full || due {
                p.full = false;
                p.folders.clear();
                None
            } else {
                Some(std::mem::take(&mut p.folders))
            }
        };
        let full = only.is_none();
        match sync_account(&state, account_id, only, &mut ews_snapshot).await {
            Ok(false) => return, // account gone, or not an IMAP account
            Ok(true) => {
                backoff = 10;
                if full {
                    last_full = Some(Instant::now());
                }
            }
            Err(e) => {
                tracing::warn!("account {account_id}: sync failed: {e}; retrying in {backoff}s");
                clear_progress(&state, account_id, None).await;
                tokio::time::sleep(Duration::from_secs(backoff)).await;
                backoff = (backoff * 2).min(600);
                continue;
            }
        }
        let wait = last_full
            .map(|t| FULL_EVERY.saturating_sub(t.elapsed()))
            .unwrap_or(Duration::ZERO)
            .max(Duration::from_secs(1));
        tokio::select! {
            _ = wake.notified() => {
                // let a burst of triggers (several clicks) coalesce into one pass
                tokio::time::sleep(Duration::from_millis(400)).await;
            }
            _ = tokio::time::sleep(wait) => {}
        }
    }
}

/// Folders worth indexing. Gmail's "All Mail" holds a second copy of everything, so it
/// stays live-only.
fn indexable(f: &Folder) -> bool {
    f.selectable && f.special != Some("all")
}

fn is_inbox(f: &Folder) -> bool {
    f.special == Some("inbox") || f.path.eq_ignore_ascii_case("INBOX")
}

// Exchange lists are live; polling only needs enough state to invalidate an open inbox.
type InboxSnapshot = (u32, Vec<(u32, bool, bool)>);

/// Returns `Ok(false)` when the worker should stop.
async fn sync_account(
    state: &AppState,
    account_id: i32,
    only: Option<HashSet<String>>,
    ews_snapshot: &mut Option<InboxSnapshot>,
) -> AppResult<bool> {
    let Some(acc) = Account::find_by_id(account_id).one(&state.db).await? else {
        return Ok(false);
    };
    if super::is_ews(&acc) {
        let filter = crate::jmap::ListFilter::default();
        let (total, rows) = super::ews_mail::list(state, &acc, "INBOX", 0, 20, filter, &[]).await?;
        let next = (total, rows.into_iter().map(|m| (m.uid, m.seen, m.flagged)).collect());
        if ews_snapshot.as_ref().is_some_and(|prev| prev != &next) {
            state.events.send(acc.user_id, json!({"type":"mailbox_changed", "account_id":acc.id, "folder":"INBOX"}));
        }
        *ews_snapshot = Some(next);
        return Ok(true);
    }
    if super::is_jmap(&acc) {
        return Ok(false);
    }
    if only.as_ref().is_some_and(|o| o.is_empty()) {
        return Ok(true);
    }
    let identities = Identity::find()
        .filter(identity::Column::AccountId.eq(acc.id))
        .all(&state.db)
        .await?;

    let mut sess = super::connect_imap(state, &acc).await?;
    let all = imap::list_folders(&mut sess).await?;
    let mut targets: Vec<&Folder> = all
        .iter()
        .filter(|f| indexable(f))
        .filter(|f| only.as_ref().is_none_or(|o| o.contains(&f.path)))
        .collect();
    targets.sort_by_key(|f| !is_inbox(f));

    let full = only.is_none();
    if full {
        // forget folders that were deleted/renamed on the server (or are no longer indexed)
        let keep: Vec<String> = all.iter().filter(|f| indexable(f)).map(|f| f.path.clone()).collect();
        MessageIndex::delete_many()
            .filter(message_index::Column::AccountId.eq(acc.id))
            .filter(message_index::Column::Folder.is_not_in(keep.clone()))
            .exec(&state.db)
            .await?;
        FolderSync::delete_many()
            .filter(folder_sync::Column::AccountId.eq(acc.id))
            .filter(folder_sync::Column::Folder.is_not_in(keep))
            .exec(&state.db)
            .await?;
    }

    // Progress: everything on the server vs. what's already indexed, across these folders.
    let mut counter = Counter { total: 0, done: 0, shown: false };
    if full {
        for f in &targets {
            if let Ok(st) = sess.status(&f.path, "(MESSAGES)").await {
                counter.total += st.exists as u64;
            }
        }
        counter.done = MessageIndex::find()
            .filter(message_index::Column::AccountId.eq(acc.id))
            .count(&state.db)
            .await?;
    }

    let contacts = category::known(state, acc.user_id).await?;
    for f in targets {
        let sorted = !matches!(f.special, Some("sent" | "junk" | "trash" | "drafts"));
        let known = sorted.then_some(&contacts);
        let changed = sync_folder(state, &acc, &mut sess, &f.path, &identities, known, &mut counter).await?;
        if changed {
            state.events.send(
                acc.user_id,
                json!({"type": "mailbox_changed", "account_id": acc.id, "folder": f.path, "source": "sync"}),
            );
        }
    }
    imap::logout(sess).await;
    if counter.shown {
        clear_progress(state, acc.id, Some(acc.user_id)).await;
    }
    Ok(true)
}

struct Counter {
    total: u64,
    done: u64,
    /// A progress bar was shown for this pass (so it must be cleared at the end).
    shown: bool,
}

async fn report(state: &AppState, acc: &account::Model, folder: &str, c: &mut Counter) {
    if c.total == 0 {
        return;
    }
    let p = Progress {
        account_id: acc.id,
        folder: folder.to_string(),
        done: c.done.min(c.total),
        total: c.total,
    };
    c.shown = true;
    state.idle.sync.progress.lock().unwrap().insert(acc.id, p.clone());
    state.events.send(
        acc.user_id,
        json!({"type": "sync_progress", "account_id": acc.id, "folder": p.folder, "done": p.done, "total": p.total}),
    );
}

async fn clear_progress(state: &AppState, account_id: i32, user_id: Option<i32>) {
    let had = state.idle.sync.progress.lock().unwrap().remove(&account_id).is_some();
    let user_id = match user_id {
        Some(u) => Some(u),
        None if had => Account::find_by_id(account_id).one(&state.db).await.ok().flatten().map(|a| a.user_id),
        None => None,
    };
    if let Some(u) = user_id {
        state.events.send(u, json!({"type": "sync_progress", "account_id": account_id, "finished": true}));
    }
}

/// Inbox tab and way to unsubscribe, for the index.
fn sort(s: &Summary, known: &HashSet<String>) -> (String, Option<String>) {
    let from = s.from.as_ref().map(|a| a.address.to_lowercase()).unwrap_or_default();
    (
        category::classify(s, known.contains(&from)).to_string(),
        category::Leave::from_headers(&s.headers).way().map(str::to_string),
    )
}

/// Sorts messages that were indexed before there were inbox tabs. Only a few headers are fetched.
async fn sort_older(
    state: &AppState,
    acc: &account::Model,
    sess: &mut ImapSession,
    folder: &str,
    known: &HashSet<String>,
) -> AppResult<bool> {
    let mut uids: Vec<i64> = MessageIndex::find()
        .select_only()
        .column(message_index::Column::Uid)
        .filter(message_index::Column::AccountId.eq(acc.id))
        .filter(message_index::Column::Folder.eq(folder))
        .filter(message_index::Column::Category.is_null())
        .into_tuple()
        .all(&state.db)
        .await?;
    uids.sort_unstable_by(|a, b| b.cmp(a));
    for batch in uids.chunks(CHUNK) {
        let set = batch.iter().map(|u| u.to_string()).collect::<Vec<_>>().join(",");
        let fetched: Vec<_> = sess.uid_fetch(&set, SORT_FETCH).await?.try_collect().await?;
        let mut groups: HashMap<(String, Option<String>), Vec<i64>> = HashMap::new();
        for f in &fetched {
            let (Some(uid), Some(raw_header)) = (f.uid, f.header()) else { continue };
            let s = parse::summary(
                SummaryInput { uid, raw_header, flags: Flags::default(), size: 0, internal_date: None, text_part: None },
                &[],
            );
            groups.entry(sort(&s, known)).or_default().push(uid as i64);
        }
        for ((category, unsubscribe), uids) in groups {
            MessageIndex::update_many()
                .col_expr(message_index::Column::Category, Expr::value(category))
                .col_expr(message_index::Column::Unsubscribe, Expr::value(unsubscribe))
                .filter(message_index::Column::AccountId.eq(acc.id))
                .filter(message_index::Column::Folder.eq(folder))
                .filter(message_index::Column::Uid.is_in(uids))
                .exec(&state.db)
                .await?;
        }
    }
    Ok(!uids.is_empty())
}

/// Syncs one folder. Returns whether anything changed.
async fn sync_folder(
    state: &AppState,
    acc: &account::Model,
    sess: &mut ImapSession,
    folder: &str,
    identities: &[identity::Model],
    // contacts of the user; `None` for folders without inbox tabs
    known_senders: Option<&HashSet<String>>,
    counter: &mut Counter,
) -> AppResult<bool> {
    let mbox = imap::select(sess, folder).await?;
    let validity = mbox.uid_validity.unwrap_or(0) as i64;
    let row = FolderSync::find()
        .filter(folder_sync::Column::AccountId.eq(acc.id))
        .filter(folder_sync::Column::Folder.eq(folder))
        .one(&state.db)
        .await?;
    let mut changed = false;

    // UIDVALIDITY changed: the server renumbered the folder, start it over
    if row.as_ref().is_some_and(|r| r.uid_validity != validity) {
        let gone = MessageIndex::delete_many()
            .filter(message_index::Column::AccountId.eq(acc.id))
            .filter(message_index::Column::Folder.eq(folder))
            .exec(&state.db)
            .await?;
        counter.done = counter.done.saturating_sub(gone.rows_affected);
        changed = true;
    }

    let server: HashSet<u32> = if mbox.exists == 0 {
        HashSet::new()
    } else {
        sess.uid_search("ALL").await?
    };
    // Empty/failed header fetches land as Unknown / (no subject) / date=0 ("January 1970").
    // Drop those stubs so the fetch loop below re-downloads them.
    let stubs: Vec<i64> = MessageIndex::find()
        .select_only()
        .column(message_index::Column::Uid)
        .filter(message_index::Column::AccountId.eq(acc.id))
        .filter(message_index::Column::Folder.eq(folder))
        .filter(message_index::Column::FromAddr.is_null())
        .filter(
            Condition::any()
                .add(message_index::Column::MsgDate.is_null())
                .add(message_index::Column::MsgDate.eq(0)),
        )
        .into_tuple::<i64>()
        .all(&state.db)
        .await?;
    if !stubs.is_empty() {
        for chunk in stubs.chunks(CHUNK) {
            MessageIndex::delete_many()
                .filter(message_index::Column::AccountId.eq(acc.id))
                .filter(message_index::Column::Folder.eq(folder))
                .filter(message_index::Column::Uid.is_in(chunk.to_vec()))
                .exec(&state.db)
                .await?;
        }
        counter.done = counter.done.saturating_sub(stubs.len() as u64);
        changed = true;
    }

    let known: HashMap<u32, (bool, bool)> = MessageIndex::find()
        .select_only()
        .column(message_index::Column::Uid)
        .column(message_index::Column::Seen)
        .column(message_index::Column::Flagged)
        .filter(message_index::Column::AccountId.eq(acc.id))
        .filter(message_index::Column::Folder.eq(folder))
        .into_tuple::<(i64, bool, bool)>()
        .all(&state.db)
        .await?
        .into_iter()
        .map(|(u, s, f)| (u as u32, (s, f)))
        .collect();

    // 1. gone from the server
    let gone: Vec<i64> = known.keys().filter(|u| !server.contains(u)).map(|u| *u as i64).collect();
    for chunk in gone.chunks(CHUNK) {
        MessageIndex::delete_many()
            .filter(message_index::Column::AccountId.eq(acc.id))
            .filter(message_index::Column::Folder.eq(folder))
            .filter(message_index::Column::Uid.is_in(chunk.to_vec()))
            .exec(&state.db)
            .await?;
    }
    if !gone.is_empty() {
        counter.done = counter.done.saturating_sub(gone.len() as u64);
        changed = true;
    }

    // 2. flags of messages we already have
    if !known.is_empty() && !server.is_empty() {
        let fetched: Vec<_> = sess.uid_fetch("1:*", "(UID FLAGS)").await?.try_collect().await?;
        let mut groups: HashMap<(bool, bool), Vec<i64>> = HashMap::new();
        for f in &fetched {
            let Some(uid) = f.uid else { continue };
            let Some(&(seen, flagged)) = known.get(&uid) else { continue };
            let fl = Flags::from_imap(f.flags());
            if fl.seen != seen || fl.flagged != flagged {
                groups.entry((fl.seen, fl.flagged)).or_default().push(uid as i64);
            }
        }
        for ((seen, flagged), uids) in groups {
            changed = true;
            for chunk in uids.chunks(CHUNK) {
                MessageIndex::update_many()
                    .col_expr(message_index::Column::Seen, Expr::value(seen))
                    .col_expr(message_index::Column::Flagged, Expr::value(flagged))
                    .filter(message_index::Column::AccountId.eq(acc.id))
                    .filter(message_index::Column::Folder.eq(folder))
                    .filter(message_index::Column::Uid.is_in(chunk.to_vec()))
                    .exec(&state.db)
                    .await?;
            }
        }
    }

    if let Some(known) = known_senders {
        changed |= sort_older(state, acc, sess, folder, known).await?;
    }

    // 3. new messages, newest first, so the top of the list fills in first
    let mut missing: Vec<u32> = server.iter().filter(|u| !known.contains_key(u)).copied().collect();
    missing.sort_unstable_by(|a, b| b.cmp(a));
    let big = missing.len() > BATCH;
    if big {
        report(state, acc, folder, counter).await;
    }
    for batch in missing.chunks(BATCH) {
        let set = batch.iter().map(|u| u.to_string()).collect::<Vec<_>>().join(",");
        let fetched: Vec<_> = sess.uid_fetch(&set, LIST_FETCH).await?.try_collect().await?;
        let mut rows = Vec::with_capacity(fetched.len());
        for f in &fetched {
            let Some(uid) = f.uid else { continue };
            // Skip empty HEADER bodies: inserting them creates January-1970 stubs.
            let Some(raw_header) = f.header().filter(|h| !h.is_empty()) else { continue };
            let mut s = parse::summary(
                SummaryInput {
                    uid,
                    raw_header,
                    flags: Flags::from_imap(f.flags()),
                    size: f.size.unwrap_or(0),
                    internal_date: f.internal_date().map(|d| d.timestamp()),
                    text_part: f.text(),
                },
                identities,
            );
            s.thread_count = 1;
            let (category, unsubscribe) = known_senders.map(|k| sort(&s, k)).unzip();
            let data = state.cipher.seal(&serde_json::to_string(&s).map_err(anyhow::Error::from)?)?;
            let (search_text, msg_date, has_attachment, from_addr, to_addrs) =
                super::fts::index_fields(&s);
            rows.push(message_index::ActiveModel {
                id: NotSet,
                account_id: Set(acc.id),
                folder: Set(folder.to_string()),
                uid: Set(uid as i64),
                seen: Set(s.seen),
                flagged: Set(s.flagged),
                data: Set(data),
                search_text: Set(Some(search_text)),
                msg_date: Set(Some(msg_date)),
                has_attachment: Set(has_attachment),
                from_addr: Set(Some(from_addr).filter(|s| !s.is_empty())),
                to_addrs: Set(Some(to_addrs).filter(|s| !s.is_empty())),
                category: Set(category),
                unsubscribe: Set(unsubscribe.flatten()),
            });
        }
        let n = rows.len() as u64;
        if !rows.is_empty() {
            MessageIndex::insert_many(rows)
                .on_conflict(
                    OnConflict::columns([
                        message_index::Column::AccountId,
                        message_index::Column::Folder,
                        message_index::Column::Uid,
                    ])
                    .update_columns([
                        message_index::Column::Seen,
                        message_index::Column::Flagged,
                        message_index::Column::Data,
                        message_index::Column::SearchText,
                        message_index::Column::MsgDate,
                        message_index::Column::HasAttachment,
                        message_index::Column::FromAddr,
                        message_index::Column::ToAddrs,
                        message_index::Column::Category,
                        message_index::Column::Unsubscribe,
                    ])
                    .to_owned(),
                )
                .exec(&state.db)
                .await?;
            changed = true;
        }
        counter.done += n;
        if big {
            report(state, acc, folder, counter).await;
        }
    }

    if changed {
        let _ = super::fts::reindex_folder(&state.db, acc.id, folder).await;
    }

    // mark the folder as served-from-index
    let now = chrono::Utc::now().timestamp();
    match row {
        Some(r) => {
            FolderSync::update_many()
                .col_expr(folder_sync::Column::UidValidity, Expr::value(validity))
                .col_expr(folder_sync::Column::Ready, Expr::value(true))
                .col_expr(folder_sync::Column::SyncedAt, Expr::value(now))
                .filter(folder_sync::Column::Id.eq(r.id))
                .exec(&state.db)
                .await?;
        }
        None => {
            FolderSync::insert(folder_sync::ActiveModel {
                id: NotSet,
                account_id: Set(acc.id),
                folder: Set(folder.to_string()),
                uid_validity: Set(validity),
                ready: Set(true),
                synced_at: Set(now),
            })
            .on_conflict(
                OnConflict::columns([folder_sync::Column::AccountId, folder_sync::Column::Folder])
                    .update_columns([
                        folder_sync::Column::UidValidity,
                        folder_sync::Column::Ready,
                        folder_sync::Column::SyncedAt,
                    ])
                    .to_owned(),
            )
            .exec(&state.db)
            .await?;
        }
    }
    Ok(changed)
}

// ------------------------------------------------------------- reading the index

/// A page of a folder from the index, newest first. `None` when the folder hasn't finished
/// its first sync yet (callers then fall back to a live IMAP fetch).
pub async fn list(
    state: &AppState,
    acc: &account::Model,
    folder: &str,
    page: u32,
    size: u32,
    unread: bool,
    flagged: bool,
    only: Option<Condition>,
) -> AppResult<Option<(u32, Vec<Summary>)>> {
    let ready = FolderSync::find()
        .filter(folder_sync::Column::AccountId.eq(acc.id))
        .filter(folder_sync::Column::Folder.eq(folder))
        .one(&state.db)
        .await?
        .is_some_and(|r| r.ready);
    if !ready {
        return Ok(None);
    }
    let mut q = MessageIndex::find()
        .filter(message_index::Column::AccountId.eq(acc.id))
        .filter(message_index::Column::Folder.eq(folder));
    if unread {
        q = q.filter(message_index::Column::Seen.eq(false));
    }
    if flagged {
        q = q.filter(message_index::Column::Flagged.eq(true));
    }
    if let Some(only) = only {
        q = q.filter(only);
    }
    let total = q.clone().count(&state.db).await? as u32;
    let rows = q
        .order_by_desc(message_index::Column::Uid)
        .offset((page * size) as u64)
        .limit(size as u64)
        .all(&state.db)
        .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let Ok(plain) = state.cipher.open(&r.data) else { continue };
        let Ok(mut s) = serde_json::from_str::<Summary>(&plain) else { continue };
        s.seen = r.seen;
        s.flagged = r.flagged;
        s.category = r.category;
        s.thread_count = 1;
        out.push(s);
    }
    Ok(Some((total, out)))
}

/// Keeps the index in step with an action the user just took (before the next sync).
pub async fn apply_action(state: &AppState, account_id: i32, folder: &str, uids: &[u32], action: &str) -> AppResult<()> {
    let col = match action {
        "read" | "unread" => Some((message_index::Column::Seen, action == "read")),
        "flag" | "unflag" => Some((message_index::Column::Flagged, action == "flag")),
        _ => None,
    };
    let ids: Vec<i64> = uids.iter().map(|u| *u as i64).collect();
    for chunk in ids.chunks(CHUNK) {
        match col {
            Some((c, v)) => {
                MessageIndex::update_many()
                    .col_expr(c, Expr::value(v))
                    .filter(message_index::Column::AccountId.eq(account_id))
                    .filter(message_index::Column::Folder.eq(folder))
                    .filter(message_index::Column::Uid.is_in(chunk.to_vec()))
                    .exec(&state.db)
                    .await?;
            }
            // move / archive / spam / delete: it left this folder
            None => {
                MessageIndex::delete_many()
                    .filter(message_index::Column::AccountId.eq(account_id))
                    .filter(message_index::Column::Folder.eq(folder))
                    .filter(message_index::Column::Uid.is_in(chunk.to_vec()))
                    .exec(&state.db)
                    .await?;
            }
        }
    }
    Ok(())
}
