//! Finding mail for the assistant: by words, and by meaning when that is switched on. For the
//! latter every mail becomes a vector once, in the background and newest first.

use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

use axum::{
    Json,
    extract::{Query, State},
};
use sea_orm::{
    ActiveValue::Set, ColumnTrait, ConnectionTrait, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder, QuerySelect,
    Statement, sea_query::OnConflict,
};
use serde::Serialize;
use serde_json::Value;
use tokio::sync::Notify;

use super::{Active, provider};
use crate::{
    entities::{Account, AiVector, MessageIndex, Setting, User, account, ai_vector, message_index, setting, user},
    error::{AppError, AppResult},
    routes::suite,
    state::AppState,
};

/// Older mail is still found by its words.
const MAX_MAILS: u64 = 20_000;
const BATCH: u64 = 32;
/// Mails of one user before the next one has a turn.
const TURN: usize = 20;
/// Embedding models read little, and the start says what a mail is about.
const CHARS: usize = 1800;
/// Less similar than this is noise.
const FLOOR: f32 = 0.2;

#[derive(Default, Clone, Serialize)]
pub struct Status {
    pub done: u64,
    pub total: u64,
    pub error: Option<String>,
    #[serde(skip)]
    retry: Option<Instant>,
}

static STATUS: LazyLock<Mutex<HashMap<i32, Status>>> = LazyLock::new(Default::default);
static WAKE: Notify = Notify::const_new();

pub fn status(user_id: i32) -> Status {
    STATUS.lock().unwrap().get(&user_id).cloned().unwrap_or_default()
}

/// The settings changed: try again now.
pub fn wake(user_id: i32) {
    STATUS.lock().unwrap().remove(&user_id);
    WAKE.notify_one();
}

pub fn spawn(state: AppState) {
    tokio::spawn(async move {
        loop {
            let more = match round(&state).await {
                Ok(more) => more,
                Err(e) => {
                    tracing::warn!("mail index for the assistant: {e}");
                    false
                }
            };
            if !more {
                let _ = tokio::time::timeout(Duration::from_secs(60), WAKE.notified()).await;
            }
        }
    });
}

async fn round(state: &AppState) -> AppResult<bool> {
    let ids: Vec<i32> = Setting::find()
        .filter(setting::Column::Key.like("user:%:ai_prefs"))
        .all(&state.db)
        .await?
        .iter()
        .filter_map(|s| s.key.split(':').nth(1)?.parse().ok())
        .collect();
    let mut more = false;
    for user in User::find().filter(user::Column::Id.is_in(ids)).all(&state.db).await? {
        if !super::prefs(state, user.id).await.semantic || status(user.id).retry.is_some_and(|t| t > Instant::now()) {
            continue;
        }
        let Some(a) = super::active(state, &user).await.ok().filter(|a| a.provider.can_embed()) else { continue };
        match fill(state, user.id, &a, TURN).await {
            Ok(m) => more |= m,
            Err(e) => {
                let mut map = STATUS.lock().unwrap();
                let s = map.entry(user.id).or_default();
                s.error = Some(e.to_string());
                s.retry = Some(Instant::now() + Duration::from_secs(300));
            }
        }
    }
    Ok(more)
}

/// Vectors of different models cannot be compared.
fn model_key(a: &Active) -> String {
    let id = format!("{}|{}", a.provider.embed_base().unwrap_or_default(), a.provider.embed_model);
    crate::crypto::sha256_hex(&id)[..32].to_string()
}

async fn own_accounts(state: &AppState, user_id: i32) -> AppResult<Vec<i32>> {
    Ok(Account::find()
        .select_only()
        .column(account::Column::Id)
        .filter(account::Column::UserId.eq(user_id))
        .into_tuple()
        .all(&state.db)
        .await?)
}

/// Makes the missing vectors. True when there are still some left.
pub async fn fill(state: &AppState, user_id: i32, a: &Active, batches: usize) -> AppResult<bool> {
    let accounts = own_accounts(state, user_id).await?;
    if accounts.is_empty() {
        return Ok(false);
    }
    let model = model_key(a);
    let list = accounts.iter().map(i32::to_string).collect::<Vec<_>>().join(",");
    let sql = format!(
        "SELECT n.id FROM (SELECT id, coalesce(msg_date, 0) AS d FROM message_index \
         WHERE account_id IN ({list}) ORDER BY coalesce(msg_date, 0) DESC, id DESC LIMIT {MAX_MAILS}) n \
         LEFT JOIN ai_vectors v ON v.index_id = n.id AND v.model = '{model}' \
         WHERE v.index_id IS NULL ORDER BY n.d DESC LIMIT {BATCH}"
    );
    let mut left = false;
    for _ in 0..batches {
        let stmt = Statement::from_string(state.db.get_database_backend(), sql.clone());
        let ids: Vec<i32> = state.db.query_all_raw(stmt).await?.iter().filter_map(|r| r.try_get_by_index(0).ok()).collect();
        left = ids.len() as u64 == BATCH;
        if ids.is_empty() {
            break;
        }
        let rows = MessageIndex::find().filter(message_index::Column::Id.is_in(ids)).all(&state.db).await?;
        let texts: Vec<String> = rows
            .iter()
            .map(|r| r.search_text.as_deref().unwrap_or("").chars().take(CHARS).collect::<String>())
            .map(|t| if t.trim().is_empty() { "(empty)".into() } else { t })
            .collect();
        let vectors = provider::embed(a, &texts).await?;
        let mut new = vec![];
        for (r, v) in rows.iter().zip(&vectors) {
            new.push(ai_vector::ActiveModel {
                index_id: Set(r.id),
                account_id: Set(r.account_id),
                model: Set(model.clone()),
                data: Set(state.cipher.encrypt_bytes(&pack(v))?),
            });
        }
        // a mail that was deleted meanwhile makes this fail; the next round leaves it out
        AiVector::insert_many(new)
            .on_conflict(
                OnConflict::column(ai_vector::Column::IndexId)
                    .update_columns([ai_vector::Column::Model, ai_vector::Column::Data])
                    .to_owned(),
            )
            .exec(&state.db)
            .await?;
        if !left {
            break;
        }
    }
    let done = AiVector::find()
        .filter(ai_vector::Column::AccountId.is_in(accounts.clone()))
        .filter(ai_vector::Column::Model.eq(&model))
        .count(&state.db)
        .await?;
    let total = MessageIndex::find().filter(message_index::Column::AccountId.is_in(accounts)).count(&state.db).await?;
    STATUS.lock().unwrap().insert(user_id, Status { done, total: total.min(MAX_MAILS).max(done), error: None, retry: None });
    Ok(left)
}

/// Forgets the vectors, when search by meaning is switched off.
pub async fn clear(state: &AppState, user_id: i32) -> AppResult<()> {
    let accounts = own_accounts(state, user_id).await?;
    AiVector::delete_many().filter(ai_vector::Column::AccountId.is_in(accounts)).exec(&state.db).await?;
    Ok(())
}

/// Length 1, then one byte per number: a quarter of the size and as good for ranking.
fn pack(v: &[f32]) -> Vec<u8> {
    let len = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(f32::MIN_POSITIVE);
    let top = v.iter().fold(0f32, |m, x| m.max((x / len).abs())).max(f32::MIN_POSITIVE);
    let mut out = top.to_le_bytes().to_vec();
    out.extend(v.iter().map(|x| (x / len / top * 127.0).round() as i8 as u8));
    out
}

fn similarity(query: &[f32], packed: &[u8]) -> f32 {
    let Some((top, rest)) = packed.split_first_chunk::<4>() else { return 0.0 };
    if rest.len() != query.len() {
        return 0.0;
    }
    let len = query.iter().map(|x| x * x).sum::<f32>().sqrt().max(f32::MIN_POSITIVE);
    let dot: f32 = query.iter().zip(rest).map(|(q, b)| q * (*b as i8) as f32).sum();
    dot * f32::from_le_bytes(*top) / 127.0 / len
}

async fn by_meaning(state: &AppState, user_id: i32, a: &Active, text: &str, limit: usize) -> AppResult<Vec<i32>> {
    let query = provider::embed(a, &[super::cut(text, CHARS)]).await?.remove(0);
    let accounts = own_accounts(state, user_id).await?;
    let model = model_key(a);
    let mut best: Vec<(f32, i32)> = vec![];
    let mut last = 0;
    loop {
        let rows = AiVector::find()
            .filter(ai_vector::Column::AccountId.is_in(accounts.clone()))
            .filter(ai_vector::Column::Model.eq(&model))
            .filter(ai_vector::Column::IndexId.gt(last))
            .order_by_asc(ai_vector::Column::IndexId)
            .limit(2000)
            .all(&state.db)
            .await?;
        let Some(end) = rows.last() else { break };
        last = end.index_id;
        for r in &rows {
            let Ok(v) = state.cipher.decrypt_bytes(&r.data) else { continue };
            let s = similarity(&query, &v);
            if s > FLOOR {
                best.push((s, r.index_id));
            }
        }
        best.sort_by(|a, b| b.0.total_cmp(&a.0));
        best.truncate(limit);
        tokio::task::yield_now().await;
    }
    Ok(best.into_iter().map(|(_, id)| id).collect())
}

/// One mail that was found.
#[derive(Clone, Serialize, Debug)]
pub struct Hit {
    pub account_id: i32,
    pub folder: String,
    pub uid: i64,
    pub from: String,
    pub subject: String,
    /// Unix seconds.
    pub date: i64,
    pub unread: bool,
    pub excerpt: String,
}

fn hit(v: &Value) -> Hit {
    let s = &v["summary"];
    let from = &s["from"];
    let address = from["address"].as_str().unwrap_or("");
    Hit {
        account_id: v["account_id"].as_i64().unwrap_or(0) as i32,
        folder: v["folder"].as_str().unwrap_or("INBOX").into(),
        uid: v["uid"].as_i64().unwrap_or(0),
        from: match from["name"].as_str() {
            Some(n) if !n.is_empty() => format!("{n} <{address}>"),
            _ => address.into(),
        },
        subject: s["subject"].as_str().unwrap_or("").into(),
        date: s["date"].as_i64().unwrap_or(0),
        unread: s["seen"].as_bool() == Some(false),
        excerpt: s["preview"].as_str().unwrap_or("").into(),
    }
}

async fn by_words(state: &AppState, user: &user::Model, q: &str, limit: usize) -> AppResult<Vec<Hit>> {
    let query = suite::SearchQ { q: q.into(), limit: Some(limit as u64) };
    let Json(v) = suite::search_mail(State(state.clone()), super::auth(user), Query(query)).await?;
    Ok(v.as_array().into_iter().flatten().map(hit).collect())
}

fn is_filter(w: &str) -> bool {
    ["from:", "to:", "has:", "is:", "before:", "after:"].iter().any(|f| w.starts_with(f))
}

/// `q` may hold filters such as `from:` and `after:`, like in the search of the app.
pub async fn search(state: &AppState, user: &user::Model, a: &Active, semantic: bool, q: &str, limit: usize) -> AppResult<Vec<Hit>> {
    let (filters, words): (Vec<&str>, Vec<&str>) = q.split_whitespace().partition(|w| is_filter(w));
    let mut lists = vec![by_words(state, user, q, limit * 2).await?];
    if lists[0].is_empty() && words.len() > 1 {
        // all words together are often too much to ask
        let mut long: Vec<&str> = words.iter().copied().filter(|w| w.chars().count() > 3).collect();
        long.sort_by_key(|w| std::cmp::Reverse(w.chars().count()));
        for w in long.into_iter().take(4) {
            let one = filters.iter().copied().chain([w]).collect::<Vec<_>>().join(" ");
            lists.push(by_words(state, user, &one, limit).await?);
        }
    }
    if semantic && !words.is_empty() && a.provider.can_embed() {
        match by_meaning(state, user.id, a, &words.join(" "), limit * if filters.is_empty() { 2 } else { 10 }).await {
            Ok(ids) => lists.push(rows(state, &ids, &filters).await?),
            // the words still work
            Err(e) => tracing::info!("search by meaning failed: {e}"),
        }
    }
    Ok(merge(lists, limit))
}

/// Mails of the index in the order of `ids`, without those the filters rule out.
async fn rows(state: &AppState, ids: &[i32], filters: &[&str]) -> AppResult<Vec<Hit>> {
    let mut found: HashMap<i32, message_index::Model> = MessageIndex::find()
        .filter(message_index::Column::Id.is_in(ids.to_vec()))
        .all(&state.db)
        .await?
        .into_iter()
        .map(|r| (r.id, r))
        .collect();
    let (_, attachment, unread, from, to, before, after) = suite::parse_search(&filters.join(" "));
    let has = |v: &Option<String>, want: &Option<String>| want.as_ref().is_none_or(|w| v.as_deref().unwrap_or("").contains(w.as_str()));
    Ok(ids
        .iter()
        .filter_map(|id| found.remove(id))
        .filter(|r| {
            let date = r.msg_date.unwrap_or(0);
            (!attachment || r.has_attachment)
                && (!unread || !r.seen)
                && has(&r.from_addr, &from)
                && has(&r.to_addrs, &to)
                && before.is_none_or(|b| date < b)
                && after.is_none_or(|a| date >= a)
        })
        .filter_map(|r| {
            let summary: Value = serde_json::from_str(&state.cipher.open(&r.data).ok()?).ok()?;
            Some(hit(&serde_json::json!({"account_id": r.account_id, "folder": r.folder, "uid": r.uid, "summary": summary})))
        })
        .collect())
}

/// Reciprocal rank fusion: what several searches put near the top comes first.
fn merge(lists: Vec<Vec<Hit>>, limit: usize) -> Vec<Hit> {
    let mut score: HashMap<(i32, String, i64), f32> = HashMap::new();
    let mut all = vec![];
    let mut seen = HashSet::new();
    for list in lists {
        for (i, h) in list.into_iter().enumerate() {
            let k = (h.account_id, h.folder.clone(), h.uid);
            *score.entry(k.clone()).or_default() += 1.0 / (60.0 + i as f32);
            if seen.insert(k.clone()) {
                all.push((k, h));
            }
        }
    }
    all.sort_by(|a, b| score[&b.0].total_cmp(&score[&a.0]));
    all.into_iter().map(|(_, h)| h).take(limit).collect()
}

/// The start of a mail as it is in the index, for models that cannot open it themselves.
pub async fn beginning(state: &AppState, h: &Hit, max: usize) -> AppResult<String> {
    let row = MessageIndex::find()
        .filter(message_index::Column::AccountId.eq(h.account_id))
        .filter(message_index::Column::Folder.eq(&h.folder))
        .filter(message_index::Column::Uid.eq(h.uid))
        .one(&state.db)
        .await
        .map_err(AppError::from)?;
    Ok(row.and_then(|r| r.search_text).map_or_else(|| h.excerpt.clone(), |t| super::cut(&t, max)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_vectors_keep_their_order() {
        let q = [0.9f32, 0.1, -0.3, 0.2];
        let near = pack(&[1.8, 0.3, -0.5, 0.4]);
        let far = pack(&[-0.2, 0.9, 0.1, 0.0]);
        assert!((similarity(&q, &pack(&q)) - 1.0).abs() < 0.02);
        assert!(similarity(&q, &near) > 0.95 && similarity(&q, &far) < 0.1);
        // another model's vector
        assert_eq!(similarity(&q, &pack(&[1.0, 2.0])), 0.0);
        assert_eq!(similarity(&q, &[]), 0.0);
    }
}
