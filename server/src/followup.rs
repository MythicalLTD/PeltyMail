//! "Remind me if nobody replies": remembers sent messages until an answer arrives or the time is up.

use chrono::Utc;
use sea_orm::{ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, QueryFilter, QueryOrder, QuerySelect};
use serde_json::json;

use crate::{
    entities::{Followup, Identity, MessageIndex, account, followup, identity, message_index},
    error::AppResult,
    mail::{identity::matches, parse::Summary},
    outbox::SendInput,
    state::AppState,
};

fn bare(id: &str) -> &str {
    id.trim().trim_matches(['<', '>'])
}

/// After `input` went out as `message_id`.
pub async fn remember(
    state: &AppState,
    user_id: i32,
    acc: &account::Model,
    input: &SendInput,
    message_id: &str,
) -> AppResult<()> {
    let Some(days) = input.remind_days.filter(|d| (1..=60).contains(d)) else { return Ok(()) };
    let now = Utc::now();
    let root = input.references.first().or(input.in_reply_to.as_ref()).map_or(message_id, |r| r.as_str());
    let join = |l: &[String]| l.iter().map(|s| s.trim()).collect::<Vec<_>>().join(", ");
    // Bcc stays marked, so that writing again does not show these people to each other
    let recipients = if input.to.is_empty() && input.cc.is_empty() {
        format!("Bcc: {}", join(&input.bcc))
    } else {
        join(&[&input.to[..], &input.cc[..]].concat())
    };
    followup::ActiveModel {
        user_id: Set(user_id),
        account_id: Set(acc.id),
        message_id: Set(bare(message_id).to_string()),
        thread_root: Set(bare(root).to_string()),
        subject: Set(state.cipher.seal(&input.subject)?),
        recipients: Set(state.cipher.seal(&recipients)?),
        sent_at: Set(now.timestamp()),
        due_at: Set(now.timestamp() + days as i64 * 86_400),
        reminded: Set(false),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;
    state.events.send(user_id, json!({"type": "followups_changed"}));
    Ok(())
}

fn answers(f: &followup::Model, s: &Summary, own: &[identity::Model]) -> bool {
    let from = s.from.as_ref().map_or("", |a| a.address.as_str());
    // our own next message is no answer, and neither is "I am on holiday"
    if from.is_empty() || own.iter().any(|i| matches(&i.email, from)) {
        return false;
    }
    if s.headers.get("auto-submitted").is_some_and(|v| !v.eq_ignore_ascii_case("no")) {
        return false;
    }
    let named = ["in-reply-to", "references"]
        .iter()
        .filter_map(|h| s.headers.get(*h))
        .flat_map(|v| v.split_whitespace())
        .any(|id| bare(id) == f.message_id);
    named || (s.date >= f.sent_at && s.thread_root.as_deref().map(bare) == Some(f.thread_root.as_str()))
}

/// New mail arrived: whoever answered needs no reminder.
pub async fn check(state: &AppState, acc: &account::Model, list: &[Summary]) -> AppResult<()> {
    let open = Followup::find().filter(followup::Column::AccountId.eq(acc.id)).all(&state.db).await?;
    if open.is_empty() {
        return Ok(());
    }
    let own = Identity::find().filter(identity::Column::AccountId.eq(acc.id)).all(&state.db).await?;
    for f in open {
        if list.iter().any(|s| answers(&f, s, &own)) {
            Followup::delete_by_id(f.id).exec(&state.db).await?;
            state.events.send(f.user_id, json!({"type": "followups_changed"}));
        }
    }
    Ok(())
}

/// Answers that a filter of the mail server put into another folder.
async fn answered_elsewhere(state: &AppState, f: &followup::Model) -> AppResult<bool> {
    let own = Identity::find().filter(identity::Column::AccountId.eq(f.account_id)).all(&state.db).await?;
    let rows = MessageIndex::find()
        .filter(message_index::Column::AccountId.eq(f.account_id))
        .filter(message_index::Column::MsgDate.gte(f.sent_at))
        .order_by_desc(message_index::Column::MsgDate)
        .limit(5000)
        .all(&state.db)
        .await?;
    Ok(rows.iter().any(|r| {
        let plain = state.cipher.open(&r.data).unwrap_or_default();
        serde_json::from_str::<Summary>(&plain).is_ok_and(|s| answers(f, &s, &own))
    }))
}

pub async fn run_due(state: &AppState) -> AppResult<()> {
    let due = Followup::find()
        .filter(followup::Column::Reminded.eq(false))
        .filter(followup::Column::DueAt.lte(Utc::now().timestamp()))
        .all(&state.db)
        .await?;
    for f in due {
        let user = f.user_id;
        if answered_elsewhere(state, &f).await? {
            Followup::delete_by_id(f.id).exec(&state.db).await?;
        } else {
            let to = state.cipher.open(&f.recipients).unwrap_or_default();
            let subject = state.cipher.open(&f.subject).unwrap_or_default();
            let payload = json!({
                "title": "No reply yet",
                "body": format!("{}\nTo {to}", if subject.is_empty() { "(no subject)" } else { &subject }),
                "tag": format!("pm-followup-{}", f.id),
                "url": "/snoozed",
            });
            let mut am: followup::ActiveModel = f.into();
            am.reminded = Set(true);
            am.update(&state.db).await?;
            state.push.notify_user(&state.db, user, &payload).await;
        }
        state.events.send(user, json!({"type": "followups_changed"}));
    }
    Ok(())
}
