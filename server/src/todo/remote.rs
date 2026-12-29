//! Google Tasks and Microsoft To Do (Graph) for task lists linked to an OAuth mailbox.

use chrono::{TimeZone, Utc};
use reqwest::Method;
use serde_json::{Value, json};

use super::RemoteTask;
use crate::{
    entities::{account, task},
    error::{AppError, AppResult},
    oauth::{self, ProviderId},
    provider_sync::{get_json, parse_rfc3339, send_json, urlencoding_encode as enc},
    state::AppState,
};

const GOOGLE: &str = "https://tasks.googleapis.com/tasks/v1";
const GRAPH: &str = "https://graph.microsoft.com/v1.0/me/todo";

/// A list on the provider, for the "which list?" picker.
#[derive(Debug, Clone, serde::Serialize)]
pub struct RemoteList {
    pub id: String,
    pub name: String,
    pub default: bool,
}

fn provider(acc: &account::Model) -> AppResult<ProviderId> {
    match ProviderId::parse(&acc.auth_type) {
        Ok(p @ (ProviderId::Google | ProviderId::Microsoft)) => Ok(p),
        _ => Err(AppError::bad("link a Google or Microsoft mailbox first")),
    }
}

/// Maps a reconnect hint onto permission errors, since task access was added later.
fn hint(e: AppError) -> AppError {
    match e {
        AppError::Upstream(m) if m.contains("401") || m.contains("403") => AppError::Upstream(format!(
            "{m} Task sync needs a fresh consent: reconnect the mailbox under Settings → Accounts."
        )),
        other => other,
    }
}

fn date_str(ts: i64) -> String {
    Utc.timestamp_opt(ts, 0).single().unwrap_or_else(Utc::now).format("%Y-%m-%d").to_string()
}

fn rfc3339(ts: i64) -> String {
    Utc.timestamp_opt(ts, 0)
        .single()
        .unwrap_or_else(Utc::now)
        .format("%Y-%m-%dT%H:%M:%S%.3fZ")
        .to_string()
}

/// Graph `dateTimeTimeZone` → unix seconds (UTC when no offset is given).
fn graph_time(v: &Value) -> Option<i64> {
    let raw = v["dateTime"].as_str()?;
    parse_rfc3339(raw).or_else(|| {
        chrono::NaiveDateTime::parse_from_str(raw, "%Y-%m-%dT%H:%M:%S%.f")
            .ok()
            .map(|n| n.and_utc().timestamp())
    })
}

/// Crude HTML → text for To Do notes written by Outlook.
pub(crate) fn html_to_text(s: &str) -> String {
    let s = s
        .replace("<br>", "\n")
        .replace("<br/>", "\n")
        .replace("<br />", "\n")
        .replace("</p>", "\n")
        .replace("</div>", "\n");
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for ch in s.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

pub fn google_task(item: &Value) -> Option<RemoteTask> {
    if item["deleted"].as_bool() == Some(true) {
        return None;
    }
    let id = item["id"].as_str()?.to_string();
    let title = item["title"].as_str().unwrap_or("").trim().to_string();
    let notes = item["notes"].as_str().map(str::to_string).filter(|s| !s.trim().is_empty());
    if title.is_empty() && notes.is_none() {
        return None; // Google keeps blank placeholder rows
    }
    // Google only stores the date part of `due`.
    let due_at = item["due"]
        .as_str()
        .and_then(parse_rfc3339)
        .map(|ts| ts.div_euclid(86_400) * 86_400);
    let completed = item["status"].as_str() == Some("completed");
    Some(RemoteTask {
        uid: id.clone(),
        title: if title.is_empty() { super::first_line(notes.as_deref().unwrap_or("")) } else { title },
        notes,
        due_at,
        completed,
        completed_at: item["completed"].as_str().and_then(parse_rfc3339),
        priority: 0,
        href: Some(id),
        raw: None,
    })
}

pub fn google_body(t: &task::Model) -> Value {
    json!({
        "title": t.title,
        "notes": t.notes.clone().unwrap_or_default(),
        "status": if t.completed { "completed" } else { "needsAction" },
        "due": t.due_at.map(|d| format!("{}T00:00:00.000Z", date_str(d))),
        "completed": if t.completed { Some(rfc3339(t.completed_at.unwrap_or_else(|| Utc::now().timestamp()))) } else { None },
    })
}

pub fn graph_task(item: &Value) -> Option<RemoteTask> {
    let id = item["id"].as_str()?.to_string();
    let body = item["body"]["content"].as_str().unwrap_or("");
    let notes = if item["body"]["contentType"].as_str() == Some("html") {
        html_to_text(body)
    } else {
        body.trim().to_string()
    };
    let priority = match item["importance"].as_str() {
        Some("high") => 1,
        Some("low") => 9,
        _ => 0,
    };
    Some(RemoteTask {
        uid: id.clone(),
        title: item["title"].as_str().unwrap_or("(untitled)").to_string(),
        notes: (!notes.is_empty()).then_some(notes),
        due_at: graph_time(&item["dueDateTime"]),
        completed: item["status"].as_str() == Some("completed"),
        completed_at: graph_time(&item["completedDateTime"]),
        priority,
        href: Some(id),
        raw: None,
    })
}

pub fn graph_body(t: &task::Model) -> Value {
    let importance = match t.priority {
        1..=4 => "high",
        6..=9 => "low",
        _ => "normal",
    };
    let mut b = json!({
        "title": t.title,
        "body": { "content": t.notes.clone().unwrap_or_default(), "contentType": "text" },
        "status": if t.completed { "completed" } else { "notStarted" },
        "importance": importance,
        "dueDateTime": t.due_at.map(|d| json!({
            "dateTime": Utc.timestamp_opt(d, 0).single().unwrap_or_else(Utc::now).format("%Y-%m-%dT%H:%M:%S").to_string(),
            "timeZone": "UTC",
        })),
    });
    if t.completed {
        b["completedDateTime"] = json!({
            "dateTime": Utc.timestamp_opt(t.completed_at.unwrap_or_else(|| Utc::now().timestamp()), 0)
                .single().unwrap_or_else(Utc::now).format("%Y-%m-%dT%H:%M:%S").to_string(),
            "timeZone": "UTC",
        });
    }
    b
}

pub async fn lists(state: &AppState, acc: &account::Model) -> AppResult<Vec<RemoteList>> {
    let token = oauth::todo_access_token(state, acc).await?;
    let mut out = vec![];
    match provider(acc)? {
        ProviderId::Google => {
            let v = get_json(&format!("{GOOGLE}/users/@me/lists?maxResults=100"), &token).await.map_err(hint)?;
            for (i, l) in v["items"].as_array().into_iter().flatten().enumerate() {
                if let Some(id) = l["id"].as_str() {
                    out.push(RemoteList {
                        id: id.into(),
                        name: l["title"].as_str().unwrap_or("Tasks").into(),
                        default: i == 0,
                    });
                }
            }
        }
        _ => {
            let mut url = format!("{GRAPH}/lists");
            for _ in 0..10 {
                let v = get_json(&url, &token).await.map_err(hint)?;
                for l in v["value"].as_array().into_iter().flatten() {
                    if let Some(id) = l["id"].as_str() {
                        out.push(RemoteList {
                            id: id.into(),
                            name: l["displayName"].as_str().unwrap_or("Tasks").into(),
                            default: l["wellknownListName"].as_str() == Some("defaultList"),
                        });
                    }
                }
                match v["@odata.nextLink"].as_str() {
                    Some(n) => url = n.to_string(),
                    None => break,
                }
            }
        }
    }
    Ok(out)
}

pub async fn fetch(state: &AppState, acc: &account::Model, list_id: &str) -> AppResult<Vec<RemoteTask>> {
    let token = oauth::todo_access_token(state, acc).await?;
    let mut out = vec![];
    match provider(acc)? {
        ProviderId::Google => {
            let base = format!(
                "{GOOGLE}/lists/{}/tasks?showCompleted=true&showHidden=true&maxResults=100",
                enc(list_id)
            );
            let mut url = base.clone();
            for _ in 0..50 {
                let v = get_json(&url, &token).await.map_err(hint)?;
                out.extend(v["items"].as_array().into_iter().flatten().filter_map(google_task));
                match v["nextPageToken"].as_str() {
                    Some(p) if !p.is_empty() => url = format!("{base}&pageToken={}", enc(p)),
                    _ => break,
                }
            }
        }
        _ => {
            let mut url = format!("{GRAPH}/lists/{}/tasks?$top=100", enc(list_id));
            for _ in 0..50 {
                let v = get_json(&url, &token).await.map_err(hint)?;
                out.extend(v["value"].as_array().into_iter().flatten().filter_map(graph_task));
                match v["@odata.nextLink"].as_str() {
                    Some(n) => url = n.to_string(),
                    None => break,
                }
            }
        }
    }
    Ok(out)
}

/// Creates or updates a task. Returns the provider id.
pub async fn upsert(
    state: &AppState,
    acc: &account::Model,
    list_id: &str,
    t: &task::Model,
) -> AppResult<String> {
    let token = oauth::todo_access_token(state, acc).await?;
    let existing = t.remote_href.as_deref().filter(|h| !h.is_empty());
    let v = match provider(acc)? {
        ProviderId::Google => {
            let body = google_body(t);
            match existing {
                Some(id) => {
                    send_json(Method::PATCH, &format!("{GOOGLE}/lists/{}/tasks/{}", enc(list_id), enc(id)), &token, Some(&body)).await
                }
                None => send_json(Method::POST, &format!("{GOOGLE}/lists/{}/tasks", enc(list_id)), &token, Some(&body)).await,
            }
        }
        _ => {
            let body = graph_body(t);
            match existing {
                Some(id) => {
                    send_json(Method::PATCH, &format!("{GRAPH}/lists/{}/tasks/{}", enc(list_id), enc(id)), &token, Some(&body)).await
                }
                None => send_json(Method::POST, &format!("{GRAPH}/lists/{}/tasks", enc(list_id)), &token, Some(&body)).await,
            }
        }
    }
    .map_err(hint)?;
    v["id"]
        .as_str()
        .map(str::to_string)
        .or_else(|| existing.map(str::to_string))
        .ok_or_else(|| AppError::upstream("the provider saved the task but returned no id"))
}

pub async fn delete(state: &AppState, acc: &account::Model, list_id: &str, id: &str) -> AppResult<()> {
    let token = oauth::todo_access_token(state, acc).await?;
    let url = match provider(acc)? {
        ProviderId::Google => format!("{GOOGLE}/lists/{}/tasks/{}", enc(list_id), enc(id)),
        _ => format!("{GRAPH}/lists/{}/tasks/{}", enc(list_id), enc(id)),
    };
    match send_json(Method::DELETE, &url, &token, None).await {
        Ok(_) => Ok(()),
        // already gone remotely
        Err(AppError::Upstream(m)) if m.contains("404") => Ok(()),
        Err(e) => Err(hint(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_google_tasks() {
        let t = google_task(&json!({
            "id": "MTIz", "title": "Renew passport", "notes": "bring photos",
            "status": "completed", "due": "2026-02-01T00:00:00.000Z", "completed": "2026-01-30T08:00:00.000Z"
        }))
        .unwrap();
        assert_eq!(t.uid, "MTIz");
        assert!(t.completed);
        assert_eq!(t.due_at, Some(1_769_904_000));
        assert!(google_task(&json!({"id": "x", "title": "", "status": "needsAction"})).is_none());
        assert!(google_task(&json!({"id": "x", "title": "a", "deleted": true})).is_none());
    }

    #[test]
    fn maps_graph_tasks() {
        let t = graph_task(&json!({
            "id": "AAMk", "title": "Call Dana", "importance": "high", "status": "notStarted",
            "body": {"content": "<html><body><p>Ask about <b>Q3</b> &amp; budget</p></body></html>", "contentType": "html"},
            "dueDateTime": {"dateTime": "2026-02-01T00:00:00.0000000", "timeZone": "UTC"}
        }))
        .unwrap();
        assert_eq!(t.priority, 1);
        assert_eq!(t.notes.as_deref(), Some("Ask about Q3 & budget"));
        assert_eq!(t.due_at, Some(1_769_904_000));
        assert!(!t.completed);
    }

    #[test]
    fn builds_bodies() {
        let m = task::Model {
            id: 1, list_id: 1, uid: "u".into(), title: "T".into(), notes: None,
            due_at: Some(1_769_904_000), completed: false, completed_at: None, priority: 9,
            raw_ics: None, remote_href: None, created_at: 0, updated_at: 0,
        };
        let g = google_body(&m);
        assert_eq!(g["due"], "2026-02-01T00:00:00.000Z");
        assert_eq!(g["status"], "needsAction");
        assert!(g["completed"].is_null());
        let ms = graph_body(&m);
        assert_eq!(ms["importance"], "low");
        assert_eq!(ms["dueDateTime"]["dateTime"], "2026-02-01T00:00:00");
    }
}
