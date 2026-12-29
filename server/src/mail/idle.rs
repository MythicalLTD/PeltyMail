//! One background task per account keeps an IMAP IDLE connection on INBOX open and turns
//! new mail into Web Push notifications + live events for open tabs.

use std::{collections::HashMap, sync::Mutex, time::Duration};

use async_imap::extensions::idle::IdleResponse;
use futures::TryStreamExt;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, IntoActiveModel, QueryFilter,
};
use serde_json::json;
use tokio::task::AbortHandle;

use super::{
    imap::{self, ImapSession},
    parse::{self, Flags, SummaryInput},
};
use crate::{
    entities::{Account, Identity, account, identity},
    error::AppResult,
    state::AppState,
};

#[derive(Default)]
pub struct IdleManager {
    tasks: Mutex<HashMap<i32, AbortHandle>>,
    /// Background message-index sync, started and stopped alongside IDLE.
    pub sync: super::sync::SyncHub,
}

impl IdleManager {
    pub fn start(&self, state: &AppState, account_id: i32) {
        let st = state.clone();
        let handle = tokio::spawn(async move { worker(st, account_id).await }).abort_handle();
        if let Some(old) = self.tasks.lock().unwrap().insert(account_id, handle) {
            old.abort();
        }
        self.sync.start(state, account_id);
    }

    pub fn stop(&self, account_id: i32) {
        if let Some(h) = self.tasks.lock().unwrap().remove(&account_id) {
            h.abort();
        }
        self.sync.stop(account_id);
    }

    /// Account ids that currently have an IDLE / watch task.
    pub fn running_ids(&self) -> Vec<i32> {
        self.tasks.lock().unwrap().keys().copied().collect()
    }

    pub async fn start_all(&self, state: &AppState) {
        match Account::find().all(&state.db).await {
            Ok(accounts) => {
                for a in accounts {
                    self.start(state, a.id);
                }
            }
            Err(e) => tracing::error!("cannot load accounts for IDLE: {e}"),
        }
    }
}

async fn worker(state: AppState, account_id: i32) {
    if let Ok(Some(a)) = Account::find_by_id(account_id).one(&state.db).await {
        if super::is_ews(&a) {
            return super::ews_mail::watch(state, account_id).await;
        }
        if super::is_jmap(&a) {
            return crate::jmap::watch(state, account_id).await;
        }
    }
    let mut backoff = 5u64;
    loop {
        match run(&state, account_id).await {
            Ok(Stop) => {
                tracing::info!("account {account_id}: IDLE worker stopped");
                return;
            }
            Err(e) => {
                tracing::warn!("account {account_id}: IDLE error: {e}; retrying in {backoff}s");
            }
        }
        tokio::time::sleep(Duration::from_secs(backoff)).await;
        backoff = (backoff * 2).min(300);
    }
}

struct Stop;

async fn run(state: &AppState, account_id: i32) -> AppResult<Stop> {
    let Some(acc) = Account::find_by_id(account_id).one(&state.db).await? else {
        return Ok(Stop);
    };
    let mut sess = super::connect_imap_unlimited(state, &acc).await?;
    let mbox = imap::select(&mut sess, "INBOX").await?;
    let supports_idle = sess.capabilities().await?.has_str("IDLE");

    let validity = mbox.uid_validity.unwrap_or(0) as i64;
    let mut last_uid = acc.last_uid as u32;
    if acc.uid_validity != validity || last_uid == 0 {
        // First run (or mailbox recreated): start from "now", don't notify for old mail.
        last_uid = mbox.uid_next.unwrap_or(1).saturating_sub(1);
        save_position(state, account_id, last_uid, validity).await?;
    }
    tracing::info!(
        "account {account_id}: watching INBOX (idle: {supports_idle}, last uid {last_uid})"
    );

    loop {
        last_uid = check_new(state, &acc, &mut sess, last_uid, validity).await?;

        if supports_idle {
            let mut idle = sess.idle();
            idle.init().await?;
            let res = {
                // laptops change networks without telling us: look more often there
                let minutes = if state.cfg.desktop { 4 } else { 20 };
                let (fut, stop) = idle.wait_with_timeout(Duration::from_secs(minutes * 60));
                let r = fut.await;
                drop(stop);
                r
            };
            // on a connection that died (sleep, new network) this would hang until TCP gives up
            sess = tokio::time::timeout(Duration::from_secs(30), idle.done())
                .await
                .map_err(|_| crate::error::AppError::upstream("the server stopped answering"))??;
            match res? {
                IdleResponse::NewData(_) => {
                    state.idle.sync.trigger(acc.id, Some("INBOX"));
                    // flags may have changed on another device; let open tabs refresh
                    state.events.send(
                        acc.user_id,
                        json!({"type": "mailbox_changed", "account_id": acc.id, "folder": "INBOX"}),
                    );
                }
                IdleResponse::Timeout | IdleResponse::ManualInterrupt => {}
            }
        } else {
            tokio::time::sleep(Duration::from_secs(60)).await;
            sess.noop().await?;
        }

        // account may have been changed or deleted meanwhile
        if Account::find_by_id(account_id)
            .one(&state.db)
            .await?
            .is_none()
        {
            imap::logout(sess).await;
            return Ok(Stop);
        }
    }
}

async fn save_position(state: &AppState, id: i32, last_uid: u32, validity: i64) -> AppResult<()> {
    if let Some(a) = Account::find_by_id(id).one(&state.db).await? {
        let mut am = a.into_active_model();
        am.last_uid = Set(last_uid as i64);
        am.uid_validity = Set(validity);
        am.update(&state.db).await?;
    }
    Ok(())
}

async fn check_new(
    state: &AppState,
    acc: &account::Model,
    sess: &mut ImapSession,
    last_uid: u32,
    validity: i64,
) -> AppResult<u32> {
    let uids = sess.uid_search(format!("UID {}:*", last_uid + 1)).await?;
    let mut new: Vec<u32> = uids.into_iter().filter(|u| *u > last_uid).collect();
    if new.is_empty() {
        return Ok(last_uid);
    }
    new.sort_unstable();
    let max = *new.last().unwrap();
    // rules apply to everything new (capped so a long downtime can't stall the worker)
    let batch: Vec<String> = new.iter().rev().take(200).map(|u| u.to_string()).collect();

    let identities = Identity::find()
        .filter(identity::Column::AccountId.eq(acc.id))
        .all(&state.db)
        .await?;
    let fetched: Vec<_> = sess
        .uid_fetch(
            batch.join(","),
            "(UID FLAGS INTERNALDATE RFC822.SIZE BODY.PEEK[HEADER] BODY.PEEK[TEXT]<0.65536>)",
        )
        .await?
        .try_collect()
        .await?;

    let summaries: Vec<_> = fetched
        .iter()
        .filter_map(|f| {
            Some(parse::summary(
                SummaryInput {
                    uid: f.uid?,
                    raw_header: f.header()?,
                    flags: Flags::from_imap(f.flags()),
                    size: f.size.unwrap_or(0),
                    internal_date: f.internal_date().map(|d| d.timestamp()),
                    text_part: f.text(),
                },
                &identities,
            ))
        })
        .collect();

    if let Err(e) = crate::automation::process_new(
        state,
        acc,
        crate::automation::Applier::Imap(sess),
        summaries.clone(),
        new.len(),
    )
    .await
    {
        tracing::warn!("account {}: automation failed: {e}", acc.id);
    }
    for s in &summaries {
        if let Some(from) = s.from.as_ref().map(|a| a.address.as_str()) {
            if let Err(e) = crate::routes::suite::maybe_vacation_reply(state, acc, from).await {
                tracing::debug!("vacation reply skipped: {e}");
            }
        }
    }

    // (mail that rules moved elsewhere is picked up by the next full pass)
    state.idle.sync.trigger(acc.id, Some("INBOX"));
    state.events.send(
        acc.user_id,
        json!({"type": "new_mail", "account_id": acc.id, "folder": "INBOX", "count": new.len()}),
    );

    save_position(state, acc.id, max, validity).await?;
    Ok(max)
}
