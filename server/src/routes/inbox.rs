//! Inbox tabs, what the user decided about senders, newsletters and cleaning up after them.
//!
//! IMAP mail comes from the index, which covers every folder except Sent, Drafts, Junk and
//! Trash. Exchange and JMAP mail is not indexed, so there the inbox is read live, newest first.

use std::collections::{BTreeMap, HashMap};

use axum::{Json, extract::{Query, State}};
use chrono::Utc;
use futures::{StreamExt, TryStreamExt, stream};
use sea_orm::{ActiveValue::Set, ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter, QuerySelect, sea_query::OnConflict};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    accounts::accessible_account,
    mail::{ActionInput, account_identities, live_list, load_raw, run_action},
};
use crate::{
    auth::AuthUser,
    entities::{Account, MailSender, MessageIndex, account, identity, mail_sender, message_index},
    error::{AppError, AppResult},
    jmap::ListFilter,
    mail::{self, category::{self, Leave, Senders}, imap, parse::{self, Summary, SummaryInput}},
    state::AppState,
};

const INBOX: &str = "INBOX";
/// Messages per request when reading live.
const BLOCK: u32 = 100;
/// The same for the message list, where the first answer should come fast.
const LIST_BLOCK: u32 = 50;
/// Newest inbox messages looked at for the newsletters of an Exchange or JMAP account.
const LIVE_DEPTH: u32 = 1000;
/// Most messages one clean-up touches.
const CLEAN_MAX: usize = 20_000;
/// Messages per action; servers limit the length of a command.
const ACTION_CHUNK: usize = 200;

fn is_live(acc: &account::Model) -> bool {
    mail::is_ews(acc) || mail::is_jmap(acc)
}

/// The accounts asked for: one, or everything the user owns.
async fn accounts(state: &AppState, user_id: i32, one: Option<i32>) -> AppResult<Vec<account::Model>> {
    match one {
        Some(id) => Ok(vec![accessible_account(state, user_id, id).await?.account]),
        None => Ok(Account::find().filter(account::Column::UserId.eq(user_id)).all(&state.db).await?),
    }
}

// ------------------------------------------------------------- reading live accounts

pub struct Scan {
    pub list: Vec<Summary>,
    /// Block to go on with, when there is older mail.
    pub next: Option<u32>,
}

/// One tab of a live account: reads blocks of mail until there are `want` messages for it.
#[allow(clippy::too_many_arguments)]
pub async fn scan(
    state: &AppState,
    acc: &account::Model,
    folder: &str,
    category: &str,
    senders: &Senders,
    filter: ListFilter<'_>,
    (mut block, blocks, want): (u32, u32, usize),
    identities: &[identity::Model],
) -> AppResult<Scan> {
    let filter = ListFilter { headers: true, ..filter };
    let end = block.saturating_add(blocks);
    let mut list = vec![];
    loop {
        let (total, rows) = live_list(state, acc, folder, block, LIST_BLOCK, filter, identities).await?;
        let empty = rows.is_empty();
        list.extend(rows.into_iter().filter(|m| senders.category(m) == category).map(|mut m| {
            m.category = Some(category.into());
            m
        }));
        block += 1;
        if empty || block.saturating_mul(LIST_BLOCK) >= total {
            return Ok(Scan { list, next: None });
        }
        if list.len() >= want || block >= end {
            return Ok(Scan { list, next: Some(block) });
        }
    }
}

// ------------------------------------------------------------------------- tabs

#[derive(Deserialize)]
pub struct AccountQuery {
    account_id: Option<i32>,
}

/// Unread mail per tab. `more`: an Exchange or JMAP account has more unread mail than was counted.
pub async fn tabs(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Query(q): Query<AccountQuery>,
) -> AppResult<Json<Value>> {
    let mut counts: BTreeMap<&str, u64> = category::ALL.iter().map(|c| (*c, 0)).collect();
    let (live, indexed): (Vec<_>, Vec<_>) = accounts(&state, user.id, q.account_id).await?.into_iter().partition(is_live);
    if !indexed.is_empty() {
        let ids: Vec<i32> = indexed.iter().map(|a| a.id).collect();
        for (name, n) in counts.iter_mut() {
            *n = MessageIndex::find()
                .filter(message_index::Column::AccountId.is_in(ids.clone()))
                .filter(message_index::Column::Folder.eq(INBOX))
                .filter(message_index::Column::Seen.eq(false))
                .filter(category::only(user.id, name))
                .count(&state.db)
                .await?;
        }
    }
    let mut more = false;
    if !live.is_empty() {
        let senders = Senders::load(&state, user.id).await?;
        let filter = ListFilter { unread: true, headers: true, ..Default::default() };
        let lists = futures::future::join_all(live.iter().map(|a| live_list(&state, a, INBOX, 0, BLOCK, filter, &[]))).await;
        for r in lists {
            // one server that is down must not hide the counts of the others
            let Ok((total, list)) = r else { more = true; continue };
            more |= total as usize > list.len();
            for m in &list {
                if let Some(n) = counts.get_mut(senders.category(m)) {
                    *n += 1;
                }
            }
        }
    }
    Ok(Json(json!({"unread": counts, "more": more})))
}

#[derive(Deserialize)]
pub struct ReadInput {
    account_id: Option<i32>,
    category: String,
}

/// Marks one tab as read.
pub async fn read(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Json(input): Json<ReadInput>,
) -> AppResult<Json<Value>> {
    let category = category::parse(&input.category)?;
    let senders = Senders::load(&state, user.id).await?;
    let mut failed = None;
    for acc in accounts(&state, user.id, input.account_id).await? {
        let done: AppResult<()> = async {
            let uids: Vec<u32> = if is_live(&acc) {
                let filter = ListFilter { unread: true, ..Default::default() };
                let all = scan(&state, &acc, INBOX, category, &senders, filter, (0, LIVE_DEPTH / LIST_BLOCK, usize::MAX), &[]).await?;
                all.list.into_iter().map(|m| m.uid).collect()
            } else {
                MessageIndex::find()
                    .select_only()
                    .column(message_index::Column::Uid)
                    .filter(message_index::Column::AccountId.eq(acc.id))
                    .filter(message_index::Column::Folder.eq(INBOX))
                    .filter(message_index::Column::Seen.eq(false))
                    .filter(category::only(user.id, category))
                    .into_tuple::<i64>()
                    .all(&state.db)
                    .await?
                    .into_iter()
                    .map(|u| u as u32)
                    .collect()
            };
            act(&state, user.id, acc.id, &uids, "read").await
        }
        .await;
        if let Err(e) = done {
            failed = Some(e);
        }
    }
    match failed {
        Some(e) => Err(e),
        None => Ok(Json(json!({"ok": true}))),
    }
}

async fn act(state: &AppState, user_id: i32, account_id: i32, uids: &[u32], action: &str) -> AppResult<()> {
    for part in uids.chunks(ACTION_CHUNK) {
        let input = ActionInput { folder: INBOX.into(), uids: part.to_vec(), action: action.into(), to: None };
        _ = run_action(state, user_id, account_id, input).await?;
    }
    Ok(())
}

// ---------------------------------------------------------------------- senders

fn address(raw: &str) -> AppResult<String> {
    let a = raw.trim().to_lowercase();
    if !a.contains('@') || a.len() > 320 || a.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(AppError::bad("not an email address"));
    }
    Ok(a)
}

/// Senders the user moved to another tab.
pub async fn senders(State(state): State<AppState>, AuthUser { user, .. }: AuthUser) -> AppResult<Json<Value>> {
    let mut rows = MailSender::find()
        .filter(mail_sender::Column::UserId.eq(user.id))
        .filter(mail_sender::Column::Category.is_not_null())
        .all(&state.db)
        .await?;
    rows.sort_by(|a, b| a.address.cmp(&b.address));
    let list: Vec<Value> = rows.into_iter().map(|r| json!({"address": r.address, "category": r.category})).collect();
    Ok(Json(json!(list)))
}

#[derive(Deserialize)]
pub struct SenderInput {
    address: String,
    /// Empty: sort this sender automatically again.
    category: Option<String>,
}

pub async fn put_sender(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Json(input): Json<SenderInput>,
) -> AppResult<Json<Value>> {
    let category = input.category.as_deref().map(category::parse).transpose()?;
    remember(&state, user.id, address(&input.address)?, mail_sender::Column::Category, |r| {
        r.category = Set(category.map(str::to_string));
    })
    .await?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
pub struct LeftInput {
    address: String,
}

/// The user opened the page where this list can be left.
pub async fn left(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Json(input): Json<LeftInput>,
) -> AppResult<Json<Value>> {
    mark_left(&state, user.id, address(&input.address)?).await?;
    Ok(Json(json!({"ok": true})))
}

async fn mark_left(state: &AppState, user_id: i32, address: String) -> AppResult<()> {
    remember(state, user_id, address, mail_sender::Column::UnsubscribedAt, |r| {
        r.unsubscribed_at = Set(Some(Utc::now().timestamp()));
    })
    .await
}

async fn remember(
    state: &AppState,
    user_id: i32,
    address: String,
    column: mail_sender::Column,
    set: impl FnOnce(&mut mail_sender::ActiveModel),
) -> AppResult<()> {
    let mut row = mail_sender::ActiveModel { user_id: Set(user_id), address: Set(address), ..Default::default() };
    set(&mut row);
    MailSender::insert(row)
        .on_conflict(
            OnConflict::columns([mail_sender::Column::UserId, mail_sender::Column::Address])
                .update_column(column)
                .to_owned(),
        )
        .exec(&state.db)
        .await?;
    Ok(())
}

// ------------------------------------------------------------------ newsletters

#[derive(Serialize)]
pub struct Newsletter {
    account_id: i32,
    address: String,
    name: Option<String>,
    /// Mails kept, how many of them were read, and how many are in the inbox.
    count: u32,
    read: u32,
    inbox: u32,
    /// Mails of the last 90 days.
    recent: u32,
    last: i64,
    /// "one_click" | "mail" | "page"; missing when the sender offers nothing.
    way: Option<String>,
    /// Newest message that says how to unsubscribe.
    folder: String,
    uid: u32,
    unsubscribed_at: Option<i64>,
}

struct Mail {
    account_id: i32,
    folder: String,
    uid: u32,
    address: String,
    name: Option<String>,
    date: i64,
    seen: bool,
    way: Option<String>,
}

pub async fn newsletters(State(state): State<AppState>, AuthUser { user, .. }: AuthUser) -> AppResult<Json<Value>> {
    let (live, indexed): (Vec<_>, Vec<_>) = accounts(&state, user.id, None).await?.into_iter().partition(is_live);
    let mut mails: Vec<Mail> = MessageIndex::find()
        .select_only()
        .columns([
            message_index::Column::AccountId,
            message_index::Column::Folder,
            message_index::Column::Uid,
            message_index::Column::FromAddr,
            message_index::Column::MsgDate,
            message_index::Column::Seen,
            message_index::Column::Unsubscribe,
        ])
        .filter(message_index::Column::AccountId.is_in(indexed.iter().map(|a| a.id)))
        .filter(message_index::Column::Category.is_not_null())
        .filter(message_index::Column::FromAddr.is_not_null())
        .filter(category::only(user.id, category::NEWSLETTERS))
        .into_tuple::<(i32, String, i64, String, Option<i64>, bool, Option<String>)>()
        .all(&state.db)
        .await?
        .into_iter()
        .map(|(account_id, folder, uid, address, date, seen, way)| Mail {
            account_id, folder, uid: uid as u32, address, name: None, date: date.unwrap_or(0), seen, way,
        })
        .collect();

    // accounts of which only the newest mail was looked at, or none
    let (mut partial, mut failed) = (vec![], vec![]);
    let senders = Senders::load(&state, user.id).await?;
    for acc in &live {
        match live_newsletters(&state, acc, &senders).await {
            Ok((all, list)) => {
                if !all {
                    partial.push(acc.id);
                }
                mails.extend(list);
            }
            Err(e) => {
                tracing::warn!("newsletters: account {} failed: {e}", acc.id);
                failed.push(acc.id);
            }
        }
    }

    let since = Utc::now().timestamp() - 90 * 86400;
    let mut found: HashMap<(i32, String), Newsletter> = HashMap::new();
    mails.sort_by_key(|m| std::cmp::Reverse(m.date));
    for m in mails {
        let n = found.entry((m.account_id, m.address.clone())).or_insert_with(|| Newsletter {
            account_id: m.account_id,
            address: m.address,
            name: m.name,
            count: 0,
            read: 0,
            inbox: 0,
            recent: 0,
            last: m.date,
            way: None,
            folder: m.folder.clone(),
            uid: m.uid,
            unsubscribed_at: None,
        });
        n.count += 1;
        n.read += m.seen as u32;
        n.inbox += (m.folder == INBOX) as u32;
        n.recent += (m.date > since) as u32;
        if n.way.is_none() && m.way.is_some() {
            (n.way, n.folder, n.uid) = (m.way, m.folder, m.uid);
        }
    }
    let mut list: Vec<Newsletter> = found.into_values().collect();
    list.sort_by(|a, b| (b.recent, b.count, &a.address).cmp(&(a.recent, a.count, &b.address)));
    list.truncate(1000);

    let left: HashMap<String, i64> = MailSender::find()
        .filter(mail_sender::Column::UserId.eq(user.id))
        .all(&state.db)
        .await?
        .into_iter()
        .filter_map(|r| Some((r.address, r.unsubscribed_at?)))
        .collect();
    let names = names(&state, &indexed, &list).await?;
    for n in list.iter_mut() {
        n.unsubscribed_at = left.get(&n.address).copied();
        if n.name.is_none() {
            n.name = names.get(&(n.account_id, n.folder.clone(), n.uid)).cloned();
        }
    }
    Ok(Json(json!({"senders": list, "partial": partial, "failed": failed})))
}

/// Sender names are only in the sealed summaries: opened for one message per sender.
async fn names(state: &AppState, indexed: &[account::Model], list: &[Newsletter]) -> AppResult<HashMap<(i32, String, u32), String>> {
    let mut out = HashMap::new();
    for acc in indexed {
        let mut folders: HashMap<&str, Vec<i64>> = HashMap::new();
        for n in list.iter().filter(|n| n.account_id == acc.id) {
            folders.entry(&n.folder).or_default().push(n.uid as i64);
        }
        for (folder, uids) in folders {
            let rows = MessageIndex::find()
                .filter(message_index::Column::AccountId.eq(acc.id))
                .filter(message_index::Column::Folder.eq(folder))
                .filter(message_index::Column::Uid.is_in(uids))
                .all(&state.db)
                .await?;
            for r in rows {
                let name = state.cipher.open(&r.data).ok().and_then(|d| serde_json::from_str::<Summary>(&d).ok()).and_then(|s| s.from?.name);
                if let Some(name) = name {
                    out.insert((acc.id, r.folder, r.uid as u32), name);
                }
            }
        }
    }
    Ok(out)
}

/// Newsletters among the newest mail of an account that is not indexed, and whether that was all of it.
async fn live_newsletters(state: &AppState, acc: &account::Model, senders: &Senders) -> AppResult<(bool, Vec<Mail>)> {
    let filter = ListFilter { headers: true, ..Default::default() };
    let (total, first) = live_list(state, acc, INBOX, 0, BLOCK, filter, &[]).await?;
    let blocks = total.min(LIVE_DEPTH).div_ceil(BLOCK).max(1);
    let rest: Vec<Vec<Summary>> = stream::iter(1..blocks)
        .map(|b| async move { live_list(state, acc, INBOX, b, BLOCK, filter, &[]).await.map(|r| r.1) })
        .buffered(3)
        .try_collect()
        .await?;
    let list = first
        .into_iter()
        .chain(rest.into_iter().flatten())
        .filter(|m| senders.category(m) == category::NEWSLETTERS)
        .filter_map(|m| {
            let from = m.from?;
            Some(Mail {
                account_id: acc.id,
                folder: INBOX.into(),
                uid: m.uid,
                address: from.address.to_lowercase(),
                name: from.name,
                date: m.date,
                seen: m.seen,
                way: Leave::from_headers(&m.headers).way().map(str::to_string),
            })
        })
        .collect();
    Ok((total <= LIVE_DEPTH, list))
}

// ---------------------------------------------------------------- unsubscribing

#[derive(Deserialize)]
pub struct LeaveInput {
    account_id: i32,
    folder: String,
    uid: u32,
}

/// Leaves the mailing list a message came from. What to do is read from the message itself,
/// never taken from the page, so this can't be used to call other addresses.
pub async fn unsubscribe(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Json(input): Json<LeaveInput>,
) -> AppResult<Json<Value>> {
    let access = accessible_account(&state, user.id, input.account_id).await?;
    access.require_write()?;
    let acc = access.account.clone();
    let (raw, flags, date) = load_raw(&state, &acc, &input.folder, input.uid).await?;
    let identities = account_identities(&state, acc.id).await?;
    let m = parse::summary(
        SummaryInput { uid: input.uid, raw_header: &raw, flags, size: 0, internal_date: date, text_part: None },
        &identities,
    );
    let leave = Leave::from_headers(&m.headers);
    let sender = m.from.as_ref().and_then(|a| address(&a.address).ok());
    let mut done = None;
    if let Some(url) = &leave.one_click {
        match one_click(url, state.cfg.webhook_allow_private).await {
            Ok(()) => done = Some("one_click"),
            Err(e) => tracing::info!("one-click unsubscribe failed: {e}"),
        }
    }
    if done.is_none() && let Some(mailto) = &leave.mail && access.can_send {
        let me = m
            .identity
            .as_ref()
            .and_then(|i| identities.iter().find(|x| x.id == i.identity_id).map(|x| (x, i.address.clone())))
            .or_else(|| identities.iter().find(|i| !i.email.contains('*')).map(|i| (i, i.email.clone())));
        if let Some((who, from)) = me {
            let mail = leave_mail(mailto, who.id, &from)?;
            crate::outbox::enqueue(&state, user.id, &mail, Utc::now().timestamp()).await?;
            done = Some("mail");
        }
    }
    match (done, leave.page) {
        (Some(way), _) => {
            if let Some(a) = sender {
                mark_left(&state, user.id, a).await?;
            }
            Ok(Json(json!({"done": way})))
        }
        (None, Some(url)) => Ok(Json(json!({"open": url}))),
        (None, None) => Err(AppError::bad("this sender does not say how to unsubscribe")),
    }
}

/// RFC 8058. Goes only to public addresses and follows no redirects.
async fn one_click(url: &str, allow_private: bool) -> Result<(), String> {
    let res = crate::automation::safe_client(url, allow_private)
        .await?
        .post(url)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .header("User-Agent", "Mozilla/5.0 (compatible; one-click unsubscribe)")
        .body("List-Unsubscribe=One-Click")
        .send()
        .await
        .map_err(|e| e.without_url().to_string())?;
    if res.status().is_success() { Ok(()) } else { Err(format!("HTTP {}", res.status().as_u16())) }
}

/// The mail a `mailto:` link asks for. Only recipient, subject and text are taken from it.
fn leave_mail(mailto: &str, identity_id: i32, from: &str) -> AppResult<crate::outbox::SendInput> {
    let u = url::Url::parse(mailto).map_err(|_| AppError::bad("bad unsubscribe address"))?;
    let path = u.path().replace('+', "%2B");
    let to: String = url::form_urlencoded::parse(format!("a={path}").as_bytes()).next().map(|(_, v)| v.into_owned()).unwrap_or_default();
    let to = address(to.split(',').next().unwrap_or_default())?;
    // "+" is a plain character in mailto links
    let query = u.query().unwrap_or_default().replace('+', "%2B");
    let get = |name: &str| {
        url::form_urlencoded::parse(query.as_bytes())
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.into_owned())
            .filter(|v| !v.trim().is_empty())
    };
    let subject = get("subject").unwrap_or_else(|| "unsubscribe".into()).replace(['\r', '\n'], " ");
    serde_json::from_value(json!({
        "identity_id": identity_id, "from_address": from, "to": [to], "subject": subject, "text": get("body").unwrap_or_else(|| "unsubscribe".into()),
    }))
    .map_err(|e| AppError::Internal(e.into()))
}

// ------------------------------------------------------------------- cleaning up

#[derive(Deserialize)]
pub struct CleanInput {
    account_id: i32,
    address: String,
    /// "archive" | "delete"
    action: String,
    /// Only mail older than this; 0 = everything.
    #[serde(default)]
    older_than_days: u32,
    /// Only count.
    #[serde(default)]
    dry: bool,
}

/// Archives or deletes (to Trash) what a sender left in the inbox. Starred mail stays.
pub async fn clean(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Json(input): Json<CleanInput>,
) -> AppResult<Json<Value>> {
    if !["archive", "delete"].contains(&input.action.as_str()) {
        return Err(AppError::bad("unknown action"));
    }
    let access = accessible_account(&state, user.id, input.account_id).await?;
    access.require_write()?;
    let acc = access.account;
    let from = address(&input.address)?;
    let before = (input.older_than_days > 0).then(|| Utc::now().timestamp() - input.older_than_days as i64 * 86400);
    let uids = if is_live(&acc) {
        live_uids(&state, &acc, &from, before).await?
    } else {
        let mut q = MessageIndex::find()
            .select_only()
            .column(message_index::Column::Uid)
            .filter(message_index::Column::AccountId.eq(acc.id))
            .filter(message_index::Column::Folder.eq(INBOX))
            .filter(message_index::Column::FromAddr.eq(from))
            .filter(message_index::Column::Flagged.eq(false));
        if let Some(t) = before {
            // without a date it can't be called old
            q = q.filter(message_index::Column::MsgDate.gt(0)).filter(message_index::Column::MsgDate.lt(t));
        }
        q.limit(CLEAN_MAX as u64).into_tuple::<i64>().all(&state.db).await?.into_iter().map(|u| u as u32).collect()
    };
    if input.dry || uids.is_empty() {
        return Ok(Json(json!({"count": uids.len()})));
    }
    if input.action == "delete" && !has_trash(&state, &acc).await? {
        // a single delete is then final, which is not what was asked for here
        return Err(AppError::bad("this account has no Trash folder, so nothing was deleted"));
    }
    act(&state, user.id, acc.id, &uids, &input.action).await?;
    Ok(Json(json!({"count": uids.len()})))
}

async fn live_uids(state: &AppState, acc: &account::Model, from: &str, before: Option<i64>) -> AppResult<Vec<u32>> {
    let filter = ListFilter { from: Some(from), before, ..Default::default() };
    let mut uids = vec![];
    for page in 0.. {
        let (total, list) = live_list(state, acc, INBOX, page, BLOCK, filter, &[]).await?;
        let empty = list.is_empty();
        uids.extend(
            list.into_iter()
                // servers match parts of names and addresses
                .filter(|m| m.from.as_ref().is_some_and(|a| a.address.eq_ignore_ascii_case(from)))
                .filter(|m| !m.flagged && before.is_none_or(|t| m.date < t))
                .map(|m| m.uid),
        );
        if empty || (page + 1) * BLOCK >= total || uids.len() >= CLEAN_MAX {
            break;
        }
    }
    Ok(uids)
}

async fn has_trash(state: &AppState, acc: &account::Model) -> AppResult<bool> {
    if mail::is_ews(acc) {
        return Ok(true); // Deleted Items can't be removed
    }
    if mail::is_jmap(acc) {
        return Ok(crate::jmap::folders(state, acc).await?.iter().any(|f| f.special == Some("trash")));
    }
    let mut sess = mail::connect_imap(state, acc).await?;
    let found = imap::find_special(&mut sess, "trash").await?;
    imap::logout(sess).await;
    Ok(found.is_some_and(|t| t != INBOX))
}

#[cfg(test)]
#[path = "inbox_tests.rs"]
mod tests;
