//! Full-text search over message_index (SQLite FTS5; Postgres falls back to ILIKE).

use sea_orm::{
    ColumnTrait, ConnectionTrait, DatabaseBackend, DatabaseConnection, EntityTrait, QueryFilter,
    QueryOrder, QuerySelect, Statement,
};

use crate::{
    entities::{MessageIndex, message_index},
    error::{AppError, AppResult},
};

fn sql_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// Escape user tokens for FTS5 MATCH (prefix search per term).
fn fts5_match(terms: &[String]) -> String {
    terms
        .iter()
        .filter_map(|t| {
            let clean: String = t
                .chars()
                .filter(|c| c.is_alphanumeric() || *c == '@' || *c == '.' || *c == '-' || *c == '_')
                .collect();
            if clean.is_empty() {
                None
            } else {
                Some(format!("\"{clean}\"*"))
            }
        })
        .collect::<Vec<_>>()
        .join(" AND ")
}

/// Rebuild FTS rows for one folder from message_index (SQLite only).
pub async fn reindex_folder(db: &DatabaseConnection, account_id: i32, folder: &str) -> AppResult<()> {
    if !matches!(db.get_database_backend(), DatabaseBackend::Sqlite) {
        return Ok(());
    }
    let folder_q = sql_quote(folder);
    db.execute_unprepared(&format!(
        "DELETE FROM message_fts WHERE account_id = {account_id} AND folder = {folder_q}"
    ))
    .await?;
    db.execute_unprepared(&format!(
        "INSERT INTO message_fts(
            rowid, search_text, account_id, folder, uid, seen, has_attachment, msg_date, from_addr, to_addrs
         )
         SELECT id,
                coalesce(search_text, ''),
                account_id,
                folder,
                uid,
                CASE WHEN seen THEN 1 ELSE 0 END,
                CASE WHEN has_attachment THEN 1 ELSE 0 END,
                msg_date,
                coalesce(from_addr, ''),
                coalesce(to_addrs, '')
         FROM message_index
         WHERE account_id = {account_id} AND folder = {folder_q}"
    ))
    .await?;
    Ok(())
}

pub struct SearchFilters {
    pub free: Vec<String>,
    pub has_attachment: bool,
    pub unread: bool,
    pub from: Option<String>,
    pub to: Option<String>,
    pub before: Option<i64>,
    pub after: Option<i64>,
    pub account_ids: Vec<i32>,
    pub limit: u64,
}

/// Search indexed mail. Prefer FTS5 on SQLite; otherwise filter message_index in SQL.
pub async fn search(
    db: &DatabaseConnection,
    cipher_open: impl Fn(&str) -> Result<String, anyhow::Error>,
    f: SearchFilters,
) -> AppResult<Vec<(message_index::Model, String)>> {
    if f.account_ids.is_empty() {
        return Ok(vec![]);
    }

    if matches!(db.get_database_backend(), DatabaseBackend::Sqlite) && !f.free.is_empty() {
        if let Ok(rows) = search_fts5(db, &f).await {
            return Ok(load_summaries(&cipher_open, rows));
        }
    }

    let mut q = MessageIndex::find()
        .filter(message_index::Column::AccountId.is_in(f.account_ids.clone()))
        .order_by_desc(message_index::Column::Uid)
        .limit(f.limit.saturating_mul(3).max(f.limit));
    if f.unread {
        q = q.filter(message_index::Column::Seen.eq(false));
    }
    if f.has_attachment {
        q = q.filter(message_index::Column::HasAttachment.eq(true));
    }
    if let Some(ref from) = f.from {
        q = q.filter(message_index::Column::FromAddr.contains(from));
    }
    if let Some(ref to) = f.to {
        q = q.filter(message_index::Column::ToAddrs.contains(to));
    }
    if let Some(b) = f.before {
        q = q.filter(message_index::Column::MsgDate.lt(b));
    }
    if let Some(a) = f.after {
        q = q.filter(message_index::Column::MsgDate.gte(a));
    }
    let mut rows = q.all(db).await?;
    if !f.free.is_empty() {
        rows.retain(|r| {
            let text = r.search_text.clone().unwrap_or_default().to_lowercase();
            f.free.iter().all(|t| text.contains(t))
        });
    }
    rows.truncate(f.limit as usize);
    Ok(load_summaries(&cipher_open, rows))
}

async fn search_fts5(db: &DatabaseConnection, f: &SearchFilters) -> AppResult<Vec<message_index::Model>> {
    let match_q = fts5_match(&f.free);
    if match_q.is_empty() {
        return Err(AppError::bad("empty search"));
    }
    let ids = f
        .account_ids
        .iter()
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let mut sql = format!(
        "SELECT rowid FROM message_fts WHERE message_fts MATCH {} AND account_id IN ({ids})",
        sql_quote(&match_q)
    );
    if f.unread {
        sql.push_str(" AND seen = 0");
    }
    if f.has_attachment {
        sql.push_str(" AND has_attachment = 1");
    }
    if let Some(ref from) = f.from {
        sql.push_str(&format!(
            " AND from_addr LIKE {}",
            sql_quote(&format!("%{from}%"))
        ));
    }
    if let Some(ref to) = f.to {
        sql.push_str(&format!(
            " AND to_addrs LIKE {}",
            sql_quote(&format!("%{to}%"))
        ));
    }
    if let Some(b) = f.before {
        sql.push_str(&format!(" AND msg_date IS NOT NULL AND msg_date < {b}"));
    }
    if let Some(a) = f.after {
        sql.push_str(&format!(" AND msg_date IS NOT NULL AND msg_date >= {a}"));
    }
    sql.push_str(&format!(" ORDER BY uid DESC LIMIT {}", f.limit));

    let stmt = Statement::from_string(DatabaseBackend::Sqlite, sql);
    let rows = db.query_all_raw(stmt).await?;
    let mut out = Vec::new();
    for row in rows {
        let id: i64 = row.try_get_by_index(0).unwrap_or(0);
        if let Some(m) = MessageIndex::find_by_id(id as i32).one(db).await? {
            out.push(m);
        }
    }
    Ok(out)
}

fn load_summaries(
    cipher_open: &impl Fn(&str) -> Result<String, anyhow::Error>,
    rows: Vec<message_index::Model>,
) -> Vec<(message_index::Model, String)> {
    rows.into_iter()
        .map(|row| {
            let data = cipher_open(&row.data).unwrap_or_default();
            (row, data)
        })
        .collect()
}

/// Build denormalized search fields from a summary.
pub fn index_fields(summary: &crate::mail::parse::Summary) -> (String, i64, bool, String, String) {
    let search = crate::routes::suite::search_text_for(summary);
    let from = summary
        .from
        .as_ref()
        .map(|a| a.address.to_lowercase())
        .unwrap_or_default();
    let to = summary
        .to
        .iter()
        .chain(summary.cc.iter())
        .map(|a| a.address.to_lowercase())
        .collect::<Vec<_>>()
        .join(" ");
    (search, summary.date, summary.has_attachments, from, to)
}
