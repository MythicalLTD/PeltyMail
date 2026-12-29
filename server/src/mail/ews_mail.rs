//! Bridge Exchange's opaque item IDs and the numeric UID mail API. A move can
//! change the Exchange ID; listing the destination then assigns a new UID.
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

use super::{
    imap::Folder,
    parse::{Flags, Summary},
};
use crate::{
    entities::{Account, Identity, account, ews_mail_id as mapping, identity},
    error::{AppError, AppResult},
    ews::{Creds, mail as remote},
    jmap::ListFilter,
    state::AppState,
};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, DatabaseConnection, EntityTrait,
    IntoActiveModel, QueryFilter,
    sea_query::OnConflict,
};

pub(crate) fn creds(state: &AppState, acc: &account::Model) -> AppResult<Creds> {
    Ok(Creds {
        url: acc.imap_host.clone(),
        login: acc.imap_username.clone(),
        password: state.cipher.decrypt(&acc.imap_password)?,
        accept_invalid_certs: acc.accept_invalid_certs,
    })
}

async fn assign(
    db: &DatabaseConnection,
    account_id: i32,
    ids: &[String],
) -> AppResult<HashMap<String, u32>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let query = || {
        mapping::Entity::find()
            .filter(mapping::Column::AccountId.eq(account_id))
            .filter(mapping::Column::ItemId.is_in(ids.iter().cloned()))
    };
    let mut known: HashMap<_, _> = query()
        .all(db)
        .await?
        .into_iter()
        .map(|r| (r.item_id, r.id as u32))
        .collect();
    let missing: HashSet<_> = ids.iter().filter(|id| !known.contains_key(*id)).collect();
    if !missing.is_empty() {
        mapping::Entity::insert_many(missing.into_iter().map(|item| mapping::ActiveModel {
            account_id: Set(account_id),
            item_id: Set(item.clone()),
            ..Default::default()
        }))
        .on_conflict(
            OnConflict::columns([mapping::Column::AccountId, mapping::Column::ItemId])
                .do_nothing()
                .to_owned(),
        )
        .exec_without_returning(db)
        .await?;
        known.extend(
            query()
                .all(db)
                .await?
                .into_iter()
                .map(|r| (r.item_id, r.id as u32)),
        );
    }
    Ok(known)
}

async fn resolve(db: &DatabaseConnection, account_id: i32, uids: &[u32]) -> AppResult<Vec<String>> {
    let mut result = Vec::new();
    for chunk in uids.chunks(400) {
        let rows: HashMap<_, _> = mapping::Entity::find()
            .filter(mapping::Column::AccountId.eq(account_id))
            .filter(mapping::Column::Id.is_in(chunk.iter().map(|u| *u as i32)))
            .all(db)
            .await?
            .into_iter()
            .map(|r| (r.id as u32, r.item_id))
            .collect();
        for uid in chunk {
            result.push(rows.get(uid).ok_or(AppError::NotFound)?.clone());
        }
    }
    Ok(result)
}

pub async fn folders(state: &AppState, acc: &account::Model) -> AppResult<Vec<Folder>> {
    remote::list_folders(&creds(state, acc)?).await
}

pub async fn list(
    state: &AppState,
    acc: &account::Model,
    folder: &str,
    page: u32,
    size: u32,
    filter: ListFilter<'_>,
    identities: &[identity::Model],
) -> AppResult<(u32, Vec<Summary>)> {
    let c = creds(state, acc)?;
    let mut offset = page
        .checked_mul(size)
        .ok_or_else(|| AppError::bad("page out of range"))?;
    let mut list = Vec::new();
    loop {
        let limit = (size - list.len() as u32).min(100);
        let (total, rows) = remote::list_messages(&c, folder, offset, limit, &filter).await?;
        let count = rows.len() as u32;
        let rows = rows.into_iter().map(|(id, s)| (folder.to_string(), id, s)).collect();
        list.extend(adopt(state, acc, rows, identities).await?);
        offset = offset.saturating_add(count);
        if count == 0 || offset >= total || list.len() as u32 >= size {
            return Ok((total, list));
        }
    }
}

/// Gives rows (folder path, item id, summary) their numeric UIDs.
async fn adopt(
    state: &AppState,
    acc: &account::Model,
    rows: Vec<(String, String, Summary)>,
    identities: &[identity::Model],
) -> AppResult<Vec<Summary>> {
    let ids = rows.iter().map(|(_, id, _)| id.clone()).collect::<Vec<_>>();
    let uids = assign(&state.db, acc.id, &ids).await?;
    rows.into_iter()
        .map(|(folder, id, mut s)| {
            s.uid = *uids.get(&id).ok_or(AppError::NotFound)?;
            s.folder = Some(folder);
            s.identity = super::identity::find(
                identities,
                &s.to
                    .iter()
                    .chain(&s.cc)
                    .map(|a| a.address.clone())
                    .collect::<Vec<_>>(),
            );
            Ok(s)
        })
        .collect()
}

/// The whole conversation, oldest first, from this folder, the inbox and Sent.
pub async fn thread(
    state: &AppState,
    acc: &account::Model,
    folder: &str,
    uid: u32,
    identities: &[identity::Model],
) -> AppResult<Vec<Summary>> {
    let c = creds(state, acc)?;
    let ids = resolve(&state.db, acc.id, &[uid]).await?;
    let mut paths = vec![folder.to_string()];
    for f in remote::list_folders(&c).await? {
        if matches!(f.special, Some("inbox" | "sent")) && !paths.contains(&f.path) {
            paths.push(f.path);
        }
    }
    let rows = remote::conversation(&c, &ids[0], &paths).await?;
    let rows = rows.into_iter().map(|(f, id, s)| (paths[f].clone(), id, s)).collect();
    let mut list = adopt(state, acc, rows, identities).await?;
    // mail to yourself is in two folders; keep the copy from the folder being read
    list.sort_by_key(|s| s.folder.as_deref() != Some(folder));
    let mut seen = HashSet::new();
    list.retain(|s| s.message_id.as_ref().is_none_or(|id| seen.insert(id.clone())));
    list.sort_by_key(|s| s.date);
    Ok(list)
}

/// Searches every folder of the mailbox, newest first.
pub async fn search(
    state: &AppState,
    acc: &account::Model,
    query: &remote::Search,
    limit: u32,
) -> AppResult<Vec<Summary>> {
    let c = creds(state, acc)?;
    let paths: Vec<String> = remote::list_folders(&c).await?.into_iter().map(|f| f.path).collect();
    let hits = remote::search(&c, &paths, query, limit).await?;
    let mut rows = Vec::new();
    for part in hits.chunks(100) {
        let ids: Vec<String> = part.iter().map(|h| h.id.clone()).collect();
        let found = remote::hydrate(&c, &ids).await?;
        rows.extend(part.iter().zip(found).map(|(h, (id, s))| (paths[h.folder].clone(), id, s)));
    }
    adopt(state, acc, rows, &[]).await
}

/// Saves a draft, replacing earlier copies only once the new one is stored.
pub async fn save_draft(
    state: &AppState,
    acc: &account::Model,
    draft_id: &str,
    mime: &[u8],
    bcc: &[String],
) -> AppResult<()> {
    let c = creds(state, acc)?;
    let old = remote::find_drafts(&c, draft_id).await?;
    remote::create_draft(&c, draft_id, mime, bcc).await?;
    purge(&c, &old).await
}

pub async fn delete_draft(state: &AppState, acc: &account::Model, draft_id: &str) -> AppResult<()> {
    let c = creds(state, acc)?;
    purge(&c, &remote::find_drafts(&c, draft_id).await?).await
}

async fn purge(c: &Creds, ids: &[String]) -> AppResult<()> {
    for id in ids {
        match remote::action(c, id, "purge", None).await {
            Ok(_) | Err(AppError::NotFound) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Carries out rule decisions on inbox mail.
pub async fn apply(
    state: &AppState,
    acc: &account::Model,
    decisions: &[(u32, crate::automation::Decision)],
) -> AppResult<()> {
    for (uid, d) in decisions {
        // moving last: it gives the message a new id
        if d.mark_read {
            action(state, acc, None, &[*uid], "read", None).await?;
        }
        if d.star {
            action(state, acc, None, &[*uid], "flag", None).await?;
        }
        if let Some(to) = &d.move_to {
            action(state, acc, None, &[*uid], "move", Some(to)).await?;
        }
    }
    Ok(())
}

pub async fn raw(
    state: &AppState,
    acc: &account::Model,
    uid: u32,
) -> AppResult<(Vec<u8>, Flags, Option<i64>)> {
    let ids = resolve(&state.db, acc.id, &[uid]).await?;
    remote::raw(&creds(state, acc)?, &ids[0]).await
}

pub async fn action(
    state: &AppState,
    acc: &account::Model,
    folder: Option<&str>,
    uids: &[u32],
    op: &str,
    target: Option<&str>,
) -> AppResult<()> {
    if !matches!(
        op,
        "read" | "unread" | "flag" | "unflag" | "delete" | "archive" | "move" | "spam"
    ) {
        return Err(AppError::bad("unknown Exchange mail action"));
    }
    let ids = resolve(&state.db, acc.id, uids).await?;
    let c = creds(state, acc)?;
    // deleting from Trash is final, as on every other account
    let op = match folder {
        Some(f) if op == "delete" && remote::is_trash(&c, f).await? => "purge",
        _ => op,
    };
    let archive;
    let target = if op == "archive" && target.is_none() {
        archive = remote::list_folders(&c)
            .await?
            .into_iter()
            .find(|f| f.special == Some("archive") || f.name.eq_ignore_ascii_case("Archive"))
            .ok_or_else(|| AppError::bad("no Archive folder found"))?
            .path;
        Some(archive.as_str())
    } else {
        target
    };
    let mut done = HashSet::new();
    for id in ids {
        if done.insert(id.clone()) {
            remote::action(&c, &id, op, target).await?;
        }
    }
    Ok(())
}

pub async fn send(
    state: &AppState,
    acc: &account::Model,
    raw: &[u8],
    bcc: &[String],
) -> AppResult<()> {
    remote::send(&creds(state, acc)?, raw, bcc).await
}

// ------------------------------------------------------------------ new mail

/// Mail can land slightly out of order, so each look reaches back this far.
const OVERLAP: i64 = 300;
/// Without notifications, how often to look.
const POLL: Duration = Duration::from_secs(30);
/// With notifications, look anyway this often in case one was lost.
const RECHECK: Duration = Duration::from_secs(120);

/// Which inbox mail was already handled.
struct Seen {
    /// Received time of the newest handled mail (kept in the account's `last_uid`).
    mark: i64,
    /// Message ids around the mark. Item ids change when mail is moved out and back.
    ids: HashMap<String, i64>,
}

/// Watches the inbox for as long as the account exists.
pub async fn watch(state: AppState, account_id: i32) {
    use crate::ews::stream::{self, Next, Stream};
    let mut seen: Option<Seen> = None;
    let mut stream: Option<Stream> = None;
    let mut retry_stream = Instant::now();
    let mut backoff = 5u64;
    loop {
        let acc = match Account::find_by_id(account_id).one(&state.db).await {
            Ok(Some(a)) => a,
            Ok(None) => return,
            Err(e) => {
                tracing::warn!("account {account_id}: {e}");
                tokio::time::sleep(POLL).await;
                continue;
            }
        };
        // Subscribe first, so nothing slips in between looking and listening.
        if stream.is_none() && Instant::now() >= retry_stream {
            let opened = match creds(&state, &acc) {
                Ok(c) => stream::open(&c).await,
                Err(e) => Err(e),
            };
            match opened {
                Ok(s) => stream = Some(s),
                Err(e) => {
                    tracing::info!("account {account_id}: no Exchange notifications ({e}); checking every {}s", POLL.as_secs());
                    retry_stream = Instant::now() + Duration::from_secs(600);
                }
            }
        }
        if let Err(e) = check_new(&state, &acc, &mut seen).await {
            tracing::warn!("account {account_id}: checking Exchange mail failed: {e}; retrying in {backoff}s");
            stream = None;
            tokio::time::sleep(Duration::from_secs(backoff)).await;
            backoff = (backoff * 2).min(300);
            continue;
        }
        backoff = 5;
        let Some(s) = stream.as_mut() else {
            tokio::time::sleep(POLL).await;
            continue;
        };
        match s.next(RECHECK).await {
            // reading or moving mail elsewhere counts too: refresh open tabs
            Ok(Next::Changed) => state.idle.sync.trigger(acc.id, Some("INBOX")),
            Ok(Next::Quiet) => {}
            Ok(Next::Closed) => {
                stream = None;
                // don't spin if the server hangs up straight away
                retry_stream = Instant::now() + Duration::from_secs(5);
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
            Err(e) => {
                tracing::info!("account {account_id}: Exchange notifications stopped ({e}); checking every {}s", POLL.as_secs());
                stream = None;
                retry_stream = Instant::now() + Duration::from_secs(600);
            }
        }
    }
}

async fn check_new(state: &AppState, acc: &account::Model, seen: &mut Option<Seen>) -> AppResult<()> {
    let c = creds(state, acc)?;
    let now = chrono::Utc::now().timestamp();
    let first = seen.is_none();
    let known = seen.get_or_insert_with(|| Seen {
        // A new account starts from now: no notifications for old mail.
        mark: if acc.last_uid > 0 { acc.last_uid } else { now },
        ids: HashMap::new(),
    });
    let hits = remote::received_since(&c, known.mark - OVERLAP).await?;
    let ids: Vec<String> = hits.into_iter().map(|h| h.id).collect();
    let rows = remote::hydrate(&c, &ids).await?;
    let start = known.mark;
    let mut fresh = Vec::new();
    for (id, s) in rows {
        let key = s.message_id.clone().unwrap_or_else(|| id.clone());
        let handled_before = first && s.date <= start;
        if known.ids.insert(key, s.date).is_none() && !handled_before {
            fresh.push(("INBOX".to_string(), id, s));
        }
    }
    // The server's clock may run ahead of ours, but a bogus far-future date must not
    // hide everything that arrives after it.
    let mark = fresh.iter().map(|(_, _, s)| s.date.min(now + OVERLAP)).fold(start, i64::max);
    known.mark = mark;
    known.ids.retain(|_, date| *date >= mark - OVERLAP);
    if mark != acc.last_uid {
        // Saved first: an error in a rule must not repeat every notification.
        let mut am = acc.clone().into_active_model();
        am.last_uid = Set(mark);
        am.update(&state.db).await?;
    }
    if fresh.is_empty() {
        return Ok(());
    }

    let identities = Identity::find()
        .filter(identity::Column::AccountId.eq(acc.id))
        .all(&state.db)
        .await?;
    let count = fresh.len();
    let mut list = adopt(state, acc, fresh, &identities).await?;
    for s in list.iter_mut().filter(|s| s.size < 1_000_000).take(20) {
        // Rules can look at headers and text, which Exchange's own summary lacks.
        if let Ok((raw, flags, date)) = self::raw(state, acc, s.uid).await {
            let split = raw.windows(4).position(|w| w == b"\r\n\r\n").map_or(raw.len(), |p| p + 4);
            let (head, text) = raw.split_at(split);
            let full = super::parse::summary(
                super::parse::SummaryInput {
                    uid: s.uid,
                    raw_header: head,
                    flags,
                    size: s.size,
                    internal_date: date,
                    text_part: Some(&text[..text.len().min(65536)]),
                },
                &identities,
            );
            *s = Summary { folder: s.folder.take(), has_attachments: s.has_attachments, ..full };
        }
    }
    if let Err(e) = crate::automation::process_new(state, acc, crate::automation::Applier::Ews, list, count).await {
        tracing::warn!("account {}: automation failed: {e}", acc.id);
    }
    state.events.send(
        acc.user_id,
        serde_json::json!({"type": "new_mail", "account_id": acc.id, "folder": "INBOX", "count": count}),
    );
    Ok(())
}

#[cfg(test)]
#[path = "ews_mail_tests.rs"]
pub(crate) mod tests;
