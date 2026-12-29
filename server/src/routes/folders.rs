//! Creating, renaming, moving, deleting and emptying mail folders, on every account type.

use axum::{
    Json,
    extract::{Path, Query, State},
};
use futures::TryStreamExt;
use sea_orm::{
    ColumnTrait, ConnectionTrait, EntityTrait, PaginatorTrait, QueryFilter, Statement,
    sea_query::Expr,
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::accounts::accessible_account;
use crate::{
    auth::AuthUser,
    entities::{Account, MessageIndex, Rule, account, message_index, rule},
    error::{AppError, AppResult},
    mail::{
        self,
        imap::{self, Folder, ImapSession},
    },
    state::AppState,
};

/// A server mailbox whose own folder operations we call: found, checked and writable.
async fn writable(state: &AppState, user: i32, id: i32) -> AppResult<account::Model> {
    let access = accessible_account(state, user, id).await?;
    access.require_write()?;
    Ok(access.account)
}

fn done(state: &AppState, user: i32, acc: &account::Model) {
    state.idle.sync.trigger(acc.id, None);
    state.events.send(
        user,
        json!({"type": "mailbox_changed", "account_id": acc.id}),
    );
}

// ------------------------------------------------------------------ the tree

/// The path of the folder `f` sits in, if that folder is listed.
fn parent_of<'a>(f: &Folder, all: &'a [Folder]) -> Option<&'a Folder> {
    let path = match (&f.parent, f.delimiter.as_deref()) {
        (Some(p), _) => p.as_str(),
        (None, Some(d)) if !d.is_empty() => f.path.rsplit_once(d)?.0,
        _ => return None,
    };
    all.iter().find(|x| x.path == path && x.path != f.path)
}

fn is_inside(f: &Folder, ancestor: &str, all: &[Folder]) -> bool {
    let mut cur = parent_of(f, all);
    for _ in 0..64 {
        match cur {
            Some(p) if p.path == ancestor => return true,
            Some(p) => cur = parent_of(p, all),
            None => return false,
        }
    }
    false
}

/// Everything below `path`, deepest first.
fn below<'a>(path: &str, all: &'a [Folder]) -> Vec<&'a Folder> {
    let mut list: Vec<&Folder> = all.iter().filter(|f| is_inside(f, path, all)).collect();
    let depth = |f: &Folder| {
        let (mut n, mut cur) = (0, parent_of(f, all));
        while let (Some(p), true) = (cur, n < 64) {
            n += 1;
            cur = parent_of(p, all);
        }
        n
    };
    list.sort_by_key(|f| std::cmp::Reverse(depth(f)));
    list
}

fn find<'a>(path: &str, all: &'a [Folder]) -> AppResult<&'a Folder> {
    all.iter().find(|f| f.path == path).ok_or(AppError::NotFound)
}

/// Folders with a job (Inbox, Sent, Trash…) keep their name and place.
fn ordinary<'a>(path: &str, all: &'a [Folder]) -> AppResult<&'a Folder> {
    let f = find(path, all)?;
    if f.special.is_some() || f.path == crate::outbox::SNOOZE_FOLDER {
        return Err(AppError::bad("this folder is needed by the mailbox and can't be changed"));
    }
    if below(path, all).iter().any(|c| c.special.is_some()) {
        return Err(AppError::bad("this folder contains a folder the mailbox needs"));
    }
    Ok(f)
}

fn trash(all: &[Folder]) -> Option<&Folder> {
    all.iter().find(|f| f.special == Some("trash"))
}

fn check_name(name: &str, delimiter: Option<&str>) -> AppResult<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(AppError::bad("give the folder a name"));
    }
    if name.chars().count() > 200 || name.chars().any(char::is_control) {
        return Err(AppError::bad("that folder name can't be used"));
    }
    if let Some(d) = delimiter.filter(|d| !d.is_empty() && name.contains(*d)) {
        return Err(AppError::bad(format!("a folder name can't contain \"{d}\"")));
    }
    Ok(name.to_string())
}

/// Refuses a name another folder in the same place already has.
fn check_free(name: &str, parent: Option<&str>, me: Option<&str>, all: &[Folder]) -> AppResult<()> {
    let taken = all.iter().any(|f| {
        Some(f.path.as_str()) != me
            && f.name.to_lowercase() == name.to_lowercase()
            && parent_of(f, all).map(|p| p.path.as_str()) == parent
    });
    if taken {
        return Err(AppError::bad(format!("there is already a folder called \"{name}\" here")));
    }
    Ok(())
}

/// The IMAP path for a new place. Some servers keep every folder below INBOX.
fn imap_path(name: &str, parent: Option<&Folder>, all: &[Folder]) -> AppResult<String> {
    let delimiter = parent
        .and_then(|p| p.delimiter.clone())
        .or_else(|| all.iter().find_map(|f| f.delimiter.clone()))
        .filter(|d| !d.is_empty());
    let leaf = imap::encode_mutf7(name);
    match (parent, delimiter) {
        (Some(p), Some(d)) => Ok(format!("{}{d}{leaf}", p.path)),
        (Some(_), None) => Err(AppError::bad("this mail server has no subfolders")),
        (None, Some(d)) => {
            let prefix = format!("INBOX{d}");
            let mut others = all.iter().filter(|f| !f.path.eq_ignore_ascii_case("INBOX")).peekable();
            let nested = others.peek().is_some() && others.all(|f| f.path.starts_with(&prefix));
            Ok(if nested { prefix + &leaf } else { leaf })
        }
        (None, None) => Ok(leaf),
    }
}

// ------------------------------------------------------------------ create

#[derive(Deserialize)]
pub struct CreateInput {
    name: String,
    /// Path of the folder to put it in; none for the top level.
    #[serde(default)]
    parent: Option<String>,
}

pub async fn create(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
    Json(input): Json<CreateInput>,
) -> AppResult<Json<Value>> {
    let acc = writable(&state, user.id, id).await?;
    let parent = input.parent.as_deref().filter(|p| !p.is_empty());
    let path = if mail::is_ews(&acc) {
        let all = mail::ews_mail::folders(&state, &acc).await?;
        let name = check_name(&input.name, None)?;
        parent.map(|p| find(p, &all)).transpose()?;
        check_free(&name, parent, None, &all)?;
        crate::ews::mail::create_folder(&mail::ews_mail::creds(&state, &acc)?, &name, parent).await?
    } else if mail::is_jmap(&acc) {
        let all = crate::jmap::folders(&state, &acc).await?;
        let name = check_name(&input.name, Some("/"))?;
        parent.map(|p| find(p, &all)).transpose()?;
        check_free(&name, parent, None, &all)?;
        crate::jmap::create_folder(&state, &acc, &name, parent).await?
    } else {
        let mut sess = mail::connect_imap(&state, &acc).await?;
        let all = imap::list_folders(&mut sess).await?;
        let p = parent.map(|p| find(p, &all)).transpose()?;
        let delimiter = all.iter().find_map(|f| f.delimiter.as_deref());
        let name = check_name(&input.name, delimiter)?;
        let path = imap_path(&name, p, &all)?;
        if all.iter().any(|f| f.path == path) {
            return Err(AppError::bad(format!("there is already a folder called \"{name}\" here")));
        }
        sess.create(&path).await?;
        let _ = sess.subscribe(&path).await;
        imap::logout(sess).await;
        path
    };
    done(&state, user.id, &acc);
    Ok(Json(json!({ "path": path })))
}

// ------------------------------------------------------------------ rename / move

#[derive(Deserialize)]
pub struct UpdateInput {
    path: String,
    name: String,
    /// Where it should be afterwards; none for the top level.
    #[serde(default)]
    parent: Option<String>,
}

pub async fn update(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
    Json(input): Json<UpdateInput>,
) -> AppResult<Json<Value>> {
    let acc = writable(&state, user.id, id).await?;
    let parent = input.parent.as_deref().filter(|p| !p.is_empty());
    let check_parent = |all: &[Folder]| -> AppResult<()> {
        let Some(p) = parent else { return Ok(()) };
        let target = find(p, all)?;
        if p == input.path || is_inside(target, &input.path, all) {
            return Err(AppError::bad("a folder can't go inside itself"));
        }
        Ok(())
    };
    let new = if mail::is_ews(&acc) {
        let all = mail::ews_mail::folders(&state, &acc).await?;
        let f = ordinary(&input.path, &all)?;
        check_parent(&all)?;
        let name = check_name(&input.name, None)?;
        check_free(&name, parent, Some(&f.path), &all)?;
        let c = mail::ews_mail::creds(&state, &acc)?;
        if name != f.name {
            crate::ews::mail::rename_folder(&c, &f.path, &name).await?;
        }
        if parent != parent_of(f, &all).map(|p| p.path.as_str()) {
            crate::ews::mail::move_folder(&c, &f.path, parent).await?
        } else {
            f.path.clone()
        }
    } else if mail::is_jmap(&acc) {
        let all = crate::jmap::folders(&state, &acc).await?;
        let f = ordinary(&input.path, &all)?;
        check_parent(&all)?;
        let name = check_name(&input.name, Some("/"))?;
        check_free(&name, parent, Some(&f.path), &all)?;
        crate::jmap::update_folder(&state, &acc, &f.path, &name, parent).await?
    } else {
        let mut sess = mail::connect_imap(&state, &acc).await?;
        let all = imap::list_folders(&mut sess).await?;
        let f = ordinary(&input.path, &all)?;
        check_parent(&all)?;
        let name = check_name(&input.name, f.delimiter.as_deref())?;
        let p = parent.map(|p| find(p, &all)).transpose()?;
        let path = imap_path(&name, p, &all)?;
        if path != f.path {
            if all.iter().any(|x| x.path == path) {
                return Err(AppError::bad(format!("there is already a folder called \"{name}\" here")));
            }
            // subfolders come along
            sess.rename(&f.path, &path).await?;
            for old in std::iter::once(f).chain(below(&f.path, &all)) {
                let _ = sess.unsubscribe(&old.path).await;
                let _ = sess.subscribe(format!("{path}{}", &old.path[f.path.len()..])).await;
            }
        }
        imap::logout(sess).await;
        path
    };
    if new != input.path {
        let delimiter = if mail::is_ews(&acc) { None } else { delimiter_in(&input.path, &new) };
        follow(&state, &acc, &input.path, &new, delimiter.as_deref()).await?;
    }
    done(&state, user.id, &acc);
    Ok(Json(json!({ "path": new })))
}

/// The separators a path can use; both forms are tried when renaming what refers to it.
fn delimiter_in(a: &str, b: &str) -> Option<String> {
    ["/", ".", "\\"].iter().find(|d| a.contains(**d) || b.contains(**d)).map(|d| d.to_string())
}

/// Points everything stored about a folder (and its subfolders) to its new path, so labels,
/// notes, snoozes and rules survive a rename.
async fn follow(state: &AppState, acc: &account::Model, old: &str, new: &str, delimiter: Option<&str>) -> AppResult<()> {
    let backend = state.db.get_database_backend();
    let mut pairs = vec![(old.to_string(), new.to_string())];
    // the exact subfolder names come from what is stored
    let stored: Vec<String> = {
        use sea_orm::{QuerySelect, QueryTrait};
        let q = MessageIndex::find()
            .select_only()
            .column(message_index::Column::Folder)
            .distinct()
            .filter(message_index::Column::AccountId.eq(acc.id));
        state
            .db
            .query_all_raw(q.build(backend))
            .await?
            .iter()
            .filter_map(|r| r.try_get_by_index::<String>(0).ok())
            .collect()
    };
    let moved = |path: &str| -> Option<String> {
        let rest = path.strip_prefix(old)?;
        let below = rest.is_empty() || ["/", ".", "\\"].iter().any(|d| rest.starts_with(d));
        (below && (rest.is_empty() || delimiter.is_none_or(|d| rest.starts_with(d)))).then(|| format!("{new}{rest}"))
    };
    if !mail::is_ews(acc) {
        pairs.extend(stored.iter().filter(|p| *p != old).filter_map(|p| Some((p.clone(), moved(p)?))));
    }
    for (from, to) in &pairs {
        for table in ["message_index", "folder_sync", "message_labels"] {
            // leftovers under the new name would clash with the renamed rows
            state.db.execute_raw(Statement::from_sql_and_values(backend, bind(backend, &format!("DELETE FROM {table} WHERE account_id = ? AND folder = ?")), [acc.id.into(), to.clone().into()])).await?;
        }
        for table in ["message_index", "folder_sync", "message_labels", "message_assignments", "message_notes", "snoozes"] {
            state.db.execute_raw(Statement::from_sql_and_values(backend, bind(backend, &format!("UPDATE {table} SET folder = ? WHERE account_id = ? AND folder = ?")), [to.clone().into(), acc.id.into(), from.clone().into()])).await?;
        }
        mail::fts::reindex_folder(&state.db, acc.id, from).await?;
        mail::fts::reindex_folder(&state.db, acc.id, to).await?;
    }
    // A rule for all accounts only clearly means this folder when there is one account.
    let only = Account::find().filter(account::Column::UserId.eq(acc.user_id)).count(&state.db).await? == 1;
    for r in Rule::find().filter(rule::Column::UserId.eq(acc.user_id)).all(&state.db).await? {
        if r.account_id != Some(acc.id) && !(r.account_id.is_none() && only) {
            continue;
        }
        let Ok(mut actions) = serde_json::from_str::<Value>(&r.actions) else { continue };
        let Some(to) = actions["move_to"].as_str().and_then(moved) else { continue };
        actions["move_to"] = json!(to);
        Rule::update_many()
            .col_expr(rule::Column::Actions, Expr::value(actions.to_string()))
            .filter(rule::Column::Id.eq(r.id))
            .exec(&state.db)
            .await?;
    }
    Ok(())
}

/// `?` placeholders, numbered for Postgres.
fn bind(backend: sea_orm::DatabaseBackend, sql: &str) -> String {
    if backend != sea_orm::DatabaseBackend::Postgres {
        return sql.to_string();
    }
    let mut n = 0;
    sql.chars()
        .map(|c| if c == '?' { n += 1; format!("${n}") } else { c.to_string() })
        .collect()
}

// ------------------------------------------------------------------ delete

#[derive(Deserialize)]
pub struct PathQuery {
    path: String,
}

/// Deletes a folder and its subfolders. Their mail goes to Trash, unless the folder already
/// was in Trash.
pub async fn delete(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
    Query(q): Query<PathQuery>,
) -> AppResult<Json<Value>> {
    let acc = writable(&state, user.id, id).await?;
    if mail::is_ews(&acc) {
        let all = mail::ews_mail::folders(&state, &acc).await?;
        let f = ordinary(&q.path, &all)?;
        let gone = trash(&all).is_some_and(|t| is_inside(f, &t.path, &all));
        crate::ews::mail::delete_folder(&mail::ews_mail::creds(&state, &acc)?, &f.path, gone).await?;
    } else if mail::is_jmap(&acc) {
        let all = crate::jmap::folders(&state, &acc).await?;
        let f = ordinary(&q.path, &all)?;
        let bin = trash(&all).filter(|t| !is_inside(f, &t.path, &all));
        for f in below(&f.path, &all).into_iter().chain([f]) {
            crate::jmap::delete_folder(&state, &acc, &f.path, bin.map(|t| t.path.as_str())).await?;
        }
    } else {
        let mut sess = mail::connect_imap(&state, &acc).await?;
        let all = imap::list_folders(&mut sess).await?;
        let f = ordinary(&q.path, &all)?;
        let doomed: Vec<&Folder> = below(&f.path, &all).into_iter().chain([f]).collect();
        // On Gmail folders are labels: the mail itself stays in All Mail.
        let labels = sess.capabilities().await?.has_str("X-GM-EXT-1");
        let bin = trash(&all);
        if !labels && !bin.is_some_and(|t| is_inside(f, &t.path, &all)) {
            for d in doomed.iter().filter(|d| d.selectable) {
                move_all(&mut sess, &d.path, bin.map(|t| t.path.as_str())).await?;
            }
        }
        // some servers won't delete the folder that is open
        imap::select(&mut sess, "INBOX").await?;
        for d in &doomed {
            sess.delete(&d.path).await?;
            let _ = sess.unsubscribe(&d.path).await;
        }
        imap::logout(sess).await;
    }
    done(&state, user.id, &acc);
    Ok(Json(json!({"ok": true})))
}

async fn move_all(sess: &mut ImapSession, from: &str, trash: Option<&str>) -> AppResult<()> {
    if imap::select(sess, from).await?.exists == 0 {
        return Ok(());
    }
    let to = trash.ok_or_else(|| AppError::bad("this mailbox has no Trash folder; empty the folder first"))?;
    let caps = sess.capabilities().await?;
    if caps.has_str("MOVE") {
        sess.uid_mv("1:*", to).await?;
    } else {
        // Only what was copied may be removed: mail can arrive in between.
        let uids = uid_sets(sess, "ALL").await?;
        for set in &uids {
            sess.uid_copy(set, to).await?;
            store(sess, set, "+FLAGS.SILENT (\\Deleted)").await?;
        }
        super::mail::expunge(sess, &uids.join(","), caps.has_str("UIDPLUS")).await?;
    }
    if imap::select(sess, from).await?.exists > 0 {
        return Err(AppError::upstream("not every message could be moved to Trash; the folder was kept"));
    }
    Ok(())
}

async fn store(sess: &mut ImapSession, set: &str, cmd: &str) -> AppResult<()> {
    let s = sess.uid_store(set, cmd).await?;
    let _: Vec<_> = s.try_collect().await?;
    Ok(())
}

/// Matching UIDs as sets short enough for one command.
async fn uid_sets(sess: &mut ImapSession, search: &str) -> AppResult<Vec<String>> {
    let mut uids: Vec<u32> = sess.uid_search(search).await?.into_iter().collect();
    uids.sort_unstable();
    Ok(uids
        .chunks(500)
        .map(|c| c.iter().map(u32::to_string).collect::<Vec<_>>().join(","))
        .collect())
}

// ------------------------------------------------------------------ empty / mark read

#[derive(Deserialize)]
pub struct PathInput {
    path: String,
}

/// Permanently deletes everything in Trash or Junk, including folders inside it.
pub async fn empty(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
    Json(input): Json<PathInput>,
) -> AppResult<Json<Value>> {
    let acc = writable(&state, user.id, id).await?;
    let allowed = |all: &[Folder]| -> AppResult<()> {
        match find(&input.path, all)?.special {
            Some("trash" | "junk") => Ok(()),
            _ => Err(AppError::bad("only Trash and Junk can be emptied")),
        }
    };
    if mail::is_ews(&acc) {
        allowed(&mail::ews_mail::folders(&state, &acc).await?)?;
        crate::ews::mail::empty_folder(&mail::ews_mail::creds(&state, &acc)?, &input.path).await?;
    } else if mail::is_jmap(&acc) {
        let all = crate::jmap::folders(&state, &acc).await?;
        allowed(&all)?;
        for f in below(&input.path, &all) {
            crate::jmap::delete_folder(&state, &acc, &f.path, None).await?;
        }
        crate::jmap::empty_folder(&state, &acc, &input.path).await?;
    } else {
        let mut sess = mail::connect_imap(&state, &acc).await?;
        let all = imap::list_folders(&mut sess).await?;
        allowed(&all)?;
        if imap::select(&mut sess, &input.path).await?.exists > 0 {
            store(&mut sess, "1:*", "+FLAGS.SILENT (\\Deleted)").await?;
            let s = sess.expunge().await?;
            let _: Vec<_> = s.try_collect().await?;
        }
        imap::select(&mut sess, "INBOX").await?;
        for f in below(&input.path, &all) {
            sess.delete(&f.path).await?;
            let _ = sess.unsubscribe(&f.path).await;
        }
        imap::logout(sess).await;
        MessageIndex::delete_many()
            .filter(message_index::Column::AccountId.eq(acc.id))
            .filter(message_index::Column::Folder.eq(&input.path))
            .exec(&state.db)
            .await?;
        mail::fts::reindex_folder(&state.db, acc.id, &input.path).await?;
    }
    done(&state, user.id, &acc);
    Ok(Json(json!({"ok": true})))
}

pub async fn mark_read(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
    Json(input): Json<PathInput>,
) -> AppResult<Json<Value>> {
    let acc = writable(&state, user.id, id).await?;
    if mail::is_ews(&acc) {
        crate::ews::mail::mark_all_read(&mail::ews_mail::creds(&state, &acc)?, &input.path).await?;
    } else if mail::is_jmap(&acc) {
        crate::jmap::mark_all_read(&state, &acc, &input.path).await?;
    } else {
        let mut sess = mail::connect_imap(&state, &acc).await?;
        imap::select(&mut sess, &input.path).await?;
        for set in uid_sets(&mut sess, "UNSEEN").await? {
            store(&mut sess, &set, "+FLAGS.SILENT (\\Seen)").await?;
            let uids: Vec<i64> = set.split(',').filter_map(|u| u.parse().ok()).collect();
            MessageIndex::update_many()
                .col_expr(message_index::Column::Seen, Expr::value(true))
                .filter(message_index::Column::AccountId.eq(acc.id))
                .filter(message_index::Column::Folder.eq(&input.path))
                .filter(message_index::Column::Uid.is_in(uids))
                .exec(&state.db)
                .await?;
        }
        imap::logout(sess).await;
    }
    done(&state, user.id, &acc);
    Ok(Json(json!({"ok": true})))
}

#[cfg(test)]
#[path = "folders_tests.rs"]
mod tests;
