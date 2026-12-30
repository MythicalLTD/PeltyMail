//! JMAP accounts (RFC 8620 core, RFC 8621 mail): Fastmail, Stalwart, Cyrus, Apache James…
//!
//! Messages are exposed to the rest of the app exactly like IMAP ones: JMAP string ids get a
//! stable number per account (table `jmap_ids`), and headers / raw messages go through the same
//! parser, so identity matching, threads, rules and the reader behave identically.
//!
//! Stored on the account: `imap_host` = session URL, `imap_username` = user name (empty for
//! token auth), `imap_password` = password or API token (encrypted), `imap_security` =
//! "basic" | "bearer".

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use sea_orm::{ActiveValue::Set, ColumnTrait, EntityTrait, QueryFilter};
use serde_json::{Value, json};

use crate::{
    automation::Decision,
    entities::{JmapId, account, identity, jmap_id, snooze},
    error::{AppError, AppResult},
    mail::{
        imap::Folder,
        parse::{self, Flags, Summary, SummaryInput},
    },
    state::AppState,
};

const CORE: &str = "urn:ietf:params:jmap:core";
const MAIL: &str = "urn:ietf:params:jmap:mail";
const SUBMISSION: &str = "urn:ietf:params:jmap:submission";

#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    auth: String,
    api_url: String,
    download_url: String,
    upload_url: String,
    pub account_id: String,
    pub can_submit: bool,
}

static SESSIONS: Mutex<Option<HashMap<i32, (Arc<Client>, Instant)>>> = Mutex::new(None);

fn upstream(e: impl std::fmt::Display) -> AppError {
    AppError::upstream(format!("JMAP: {e}"))
}

pub fn forget(account_id: i32) {
    if let Some(m) = SESSIONS.lock().unwrap().as_mut() {
        m.remove(&account_id);
    }
}

/// Connects using explicit settings (used by the "add account" test).
pub async fn connect(url: &str, username: &str, secret: &str, bearer: bool) -> AppResult<Client> {
    let http = crate::http::builder()
        .timeout(Duration::from_secs(30))
        .user_agent(concat!("PeltyMail/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(upstream)?;
    let auth = if bearer {
        format!("Bearer {secret}")
    } else {
        format!("Basic {}", STANDARD.encode(format!("{username}:{secret}")))
    };
    let mut session_url = url.trim().trim_end_matches('/').to_string();
    if !session_url.contains("/jmap") && !session_url.contains(".well-known") {
        session_url = format!("{session_url}/.well-known/jmap");
    }
    let res = http
        .get(&session_url)
        .header("Authorization", &auth)
        .send()
        .await
        .map_err(upstream)?;
    if res.status() == reqwest::StatusCode::UNAUTHORIZED {
        return Err(AppError::BadRequest(
            "the JMAP server rejected these credentials".into(),
        ));
    }
    if !res.status().is_success() {
        return Err(upstream(format!(
            "session request failed (HTTP {})",
            res.status().as_u16()
        )));
    }
    let s: Value = res
        .json()
        .await
        .map_err(|_| upstream("that URL isn't a JMAP session endpoint"))?;
    let account_id = s["primaryAccounts"][MAIL]
        .as_str()
        .ok_or_else(|| upstream("the server has no mail account for this user"))?
        .to_string();
    let base = url::Url::parse(&session_url).map_err(upstream)?;
    let abs = |v: &Value| -> String {
        let raw = v.as_str().unwrap_or_default();
        base.join(raw)
            .map(|u| u.to_string().replace("%7B", "{").replace("%7D", "}"))
            .unwrap_or_else(|_| raw.to_string())
    };
    Ok(Client {
        http,
        auth,
        api_url: abs(&s["apiUrl"]),
        download_url: abs(&s["downloadUrl"]),
        upload_url: abs(&s["uploadUrl"]),
        can_submit: s["capabilities"].get(SUBMISSION).is_some(),
        account_id,
    })
}

pub async fn client(state: &AppState, acc: &account::Model) -> AppResult<Arc<Client>> {
    if let Some((c, at)) = SESSIONS
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .get(&acc.id)
    {
        if at.elapsed() < Duration::from_secs(600) {
            return Ok(c.clone());
        }
    }
    let secret = state
        .cipher
        .decrypt(&acc.imap_password)
        .map_err(|e| AppError::Internal(e.into()))?;
    let c = Arc::new(
        connect(
            &acc.imap_host,
            &acc.imap_username,
            &secret,
            acc.imap_security == "bearer",
        )
        .await?,
    );
    SESSIONS
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .insert(acc.id, (c.clone(), Instant::now()));
    Ok(c)
}

impl Client {
    /// Runs method calls; returns the arguments of each response in order. Method errors fail the call.
    pub async fn call(&self, calls: Vec<(&str, Value)>) -> AppResult<Vec<Value>> {
        let body = json!({
            "using": [CORE, MAIL, SUBMISSION],
            "methodCalls": calls.iter().enumerate().map(|(i, (n, a))| json!([n, a, format!("c{i}")])).collect::<Vec<_>>(),
        });
        let res = self
            .http
            .post(&self.api_url)
            .header("Authorization", &self.auth)
            .json(&body)
            .send()
            .await
            .map_err(upstream)?;
        if !res.status().is_success() {
            return Err(upstream(format!("HTTP {}", res.status().as_u16())));
        }
        let v: Value = res.json().await.map_err(upstream)?;
        let mut out = vec![];
        for r in v["methodResponses"].as_array().cloned().unwrap_or_default() {
            if r[0] == "error" {
                return Err(upstream(format!(
                    "{} {}",
                    r[1]["type"].as_str().unwrap_or("error"),
                    r[1]["description"].as_str().unwrap_or("")
                )));
            }
            out.push(r[1].clone());
        }
        Ok(out)
    }

    pub async fn download(&self, blob_id: &str) -> AppResult<Vec<u8>> {
        let url = self
            .download_url
            .replace("{accountId}", &self.account_id)
            .replace("{blobId}", blob_id)
            .replace("{type}", "message%2Frfc822")
            .replace("{name}", "message.eml");
        let res = self
            .http
            .get(url)
            .header("Authorization", &self.auth)
            .send()
            .await
            .map_err(upstream)?;
        if !res.status().is_success() {
            return Err(upstream(format!(
                "download failed (HTTP {})",
                res.status().as_u16()
            )));
        }
        Ok(res.bytes().await.map_err(upstream)?.to_vec())
    }

    pub async fn upload(&self, data: Vec<u8>) -> AppResult<String> {
        let url = self.upload_url.replace("{accountId}", &self.account_id);
        let res = self
            .http
            .post(url)
            .header("Authorization", &self.auth)
            .header("Content-Type", "message/rfc822")
            .body(data)
            .send()
            .await
            .map_err(upstream)?;
        if !res.status().is_success() {
            return Err(upstream(format!(
                "upload failed (HTTP {})",
                res.status().as_u16()
            )));
        }
        let v: Value = res.json().await.map_err(upstream)?;
        v["blobId"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| upstream("upload returned no blobId"))
    }
}

// ---------------------------------------------------------------- mailboxes

#[derive(Clone, Debug)]
pub struct Mbox {
    pub id: String,
    pub path: String,
    pub name: String,
    pub role: Option<String>,
    pub unread: u32,
    pub total: u32,
}

pub async fn mailboxes(c: &Client) -> AppResult<Vec<Mbox>> {
    let r = c.call(vec![("Mailbox/get", json!({"accountId": c.account_id, "ids": null, "properties": ["id", "name", "parentId", "role", "totalEmails", "unreadEmails", "sortOrder"]}))]).await?;
    let list = r[0]["list"].as_array().cloned().unwrap_or_default();
    let by_id: HashMap<String, Value> = list
        .iter()
        .filter_map(|m| Some((m["id"].as_str()?.to_string(), m.clone())))
        .collect();
    let path_of = |m: &Value| {
        let mut parts = vec![m["name"].as_str().unwrap_or("").to_string()];
        let mut cur = m["parentId"].as_str().map(str::to_string);
        let mut guard = 0;
        while let (Some(p), true) = (cur.clone(), guard < 16) {
            guard += 1;
            let Some(pm) = by_id.get(&p) else { break };
            parts.push(pm["name"].as_str().unwrap_or("").to_string());
            cur = pm["parentId"].as_str().map(str::to_string);
        }
        parts.reverse();
        parts.join("/")
    };
    let mut out: Vec<Mbox> = list
        .iter()
        .map(|m| {
            let role = m["role"].as_str().map(str::to_lowercase);
            let path = if role.as_deref() == Some("inbox") {
                "INBOX".to_string()
            } else {
                path_of(m)
            };
            Mbox {
                id: m["id"].as_str().unwrap_or("").to_string(),
                name: m["name"].as_str().unwrap_or("").to_string(),
                path,
                role,
                unread: m["unreadEmails"].as_u64().unwrap_or(0) as u32,
                total: m["totalEmails"].as_u64().unwrap_or(0) as u32,
            }
        })
        .collect();
    out.sort_by_key(|m| {
        (
            m.role.as_deref() != Some("inbox"),
            m.role.is_none(),
            m.path.to_lowercase(),
        )
    });
    Ok(out)
}

fn special(role: Option<&str>) -> Option<&'static str> {
    match role? {
        "inbox" => Some("inbox"),
        "sent" => Some("sent"),
        "drafts" => Some("drafts"),
        "trash" => Some("trash"),
        "junk" => Some("junk"),
        "archive" => Some("archive"),
        "all" => Some("all"),
        _ => None,
    }
}

pub async fn folders(state: &AppState, acc: &account::Model) -> AppResult<Vec<Folder>> {
    let c = client(state, acc).await?;
    Ok(mailboxes(&c)
        .await?
        .into_iter()
        .map(|m| Folder {
            special: special(m.role.as_deref()),
            name: m.name,
            path: m.path,
            delimiter: Some("/".into()),
            selectable: true,
            unread: Some(m.unread),
            total: Some(m.total),
            parent: None,
        })
        .collect())
}

async fn mailbox_id(c: &Client, path: &str, create: bool) -> AppResult<String> {
    let boxes = mailboxes(c).await?;
    if let Some(m) = boxes.iter().find(|m| {
        m.path == path || (path.eq_ignore_ascii_case("inbox") && m.role.as_deref() == Some("inbox"))
    }) {
        return Ok(m.id.clone());
    }
    if !create {
        return Err(AppError::NotFound);
    }
    let r = c
        .call(vec![(
            "Mailbox/set",
            json!({"accountId": c.account_id, "create": {"n": {"name": path, "parentId": null}}}),
        )])
        .await?;
    r[0]["created"]["n"]["id"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| upstream(format!("couldn't create {path}")))
}

// ------------------------------------------------------------------ folder changes

async fn mailbox_set(c: &Client, args: Value) -> AppResult<Value> {
    let mut all = json!({"accountId": c.account_id});
    all.as_object_mut().unwrap().extend(args.as_object().cloned().unwrap_or_default());
    let r = c.call(vec![("Mailbox/set", all)]).await?;
    for k in ["notCreated", "notUpdated", "notDestroyed"] {
        if let Some(e) = r[0][k].as_object().and_then(|m| m.values().next()) {
            let text = e["description"].as_str().or(e["type"].as_str()).unwrap_or("the server refused");
            return Err(AppError::bad(format!("couldn't change the folder: {text}")));
        }
    }
    Ok(r[0].clone())
}

async fn path_by_id(c: &Client, id: &str) -> AppResult<String> {
    let boxes = mailboxes(c).await?;
    boxes.into_iter().find(|b| b.id == id).map(|b| b.path).ok_or(AppError::NotFound)
}

async fn parent_id(c: &Client, parent: Option<&str>) -> AppResult<Value> {
    Ok(match parent {
        Some(p) => json!(mailbox_id(c, p, false).await?),
        None => Value::Null,
    })
}

pub async fn create_folder(state: &AppState, acc: &account::Model, name: &str, parent: Option<&str>) -> AppResult<String> {
    let c = client(state, acc).await?;
    let parent = parent_id(&c, parent).await?;
    let r = mailbox_set(&c, json!({"create": {"n": {"name": name, "parentId": parent}}})).await?;
    let id = r["created"]["n"]["id"].as_str().ok_or_else(|| upstream("the folder wasn't created"))?;
    path_by_id(&c, id).await
}

pub async fn update_folder(state: &AppState, acc: &account::Model, path: &str, name: &str, parent: Option<&str>) -> AppResult<String> {
    let c = client(state, acc).await?;
    let id = mailbox_id(&c, path, false).await?;
    let parent = parent_id(&c, parent).await?;
    mailbox_set(&c, json!({"update": {&id: {"name": name, "parentId": parent}}})).await?;
    path_by_id(&c, &id).await
}

/// Up to 200 messages of a mailbox, with the mailboxes each one is in.
async fn some_in(c: &Client, filter: Value) -> AppResult<Vec<Value>> {
    let r = c
        .call(vec![
            ("Email/query", json!({"accountId": c.account_id, "filter": filter, "limit": 200})),
            ("Email/get", json!({"accountId": c.account_id, "#ids": {"resultOf": "c0", "name": "Email/query", "path": "/ids"}, "properties": ["id", "mailboxIds"]})),
        ])
        .await?;
    Ok(r[1]["list"].as_array().cloned().unwrap_or_default())
}

/// Takes every message out of a mailbox. Mail that is nowhere else goes to `trash`, or is
/// deleted for good without one.
async fn clear(c: &Client, id: &str, trash: Option<&str>) -> AppResult<()> {
    let mut before = HashSet::new();
    loop {
        let list = some_in(c, json!({"inMailbox": id})).await?;
        if list.is_empty() {
            return Ok(());
        }
        let (mut update, mut destroy) = (serde_json::Map::new(), vec![]);
        for e in &list {
            let mid = e["id"].as_str().unwrap_or_default().to_string();
            if !before.insert(mid.clone()) {
                return Err(upstream("some messages could not be removed from the folder"));
            }
            let elsewhere = e["mailboxIds"].as_object().is_some_and(|m| m.keys().any(|k| k != id));
            match trash {
                _ if elsewhere => {
                    update.insert(mid, json!({format!("mailboxIds/{id}"): null}));
                }
                Some(t) => {
                    update.insert(mid, json!({"mailboxIds": {t: true}}));
                }
                None => destroy.push(mid),
            }
        }
        set(c, update, destroy).await?;
    }
}

pub async fn delete_folder(state: &AppState, acc: &account::Model, path: &str, trash: Option<&str>) -> AppResult<()> {
    let c = client(state, acc).await?;
    let id = mailbox_id(&c, path, false).await?;
    let bin = match trash {
        Some(t) => Some(mailbox_id(&c, t, false).await?),
        None => None,
    };
    clear(&c, &id, bin.as_deref()).await?;
    // without onDestroyRemoveEmails the server refuses if mail arrived meanwhile
    mailbox_set(&c, json!({"destroy": [id]})).await?;
    Ok(())
}

pub async fn empty_folder(state: &AppState, acc: &account::Model, path: &str) -> AppResult<()> {
    let c = client(state, acc).await?;
    let id = mailbox_id(&c, path, false).await?;
    clear(&c, &id, None).await
}

pub async fn mark_all_read(state: &AppState, acc: &account::Model, path: &str) -> AppResult<()> {
    let c = client(state, acc).await?;
    let id = mailbox_id(&c, path, false).await?;
    let mut done = HashSet::new();
    loop {
        let list = some_in(&c, json!({"inMailbox": id, "notKeyword": "$seen"})).await?;
        let ids: Vec<String> = list.iter().filter_map(|e| e["id"].as_str().map(str::to_string)).filter(|i| done.insert(i.clone())).collect();
        if ids.is_empty() {
            return Ok(());
        }
        set(&c, patch_all(&ids, json!({"keywords/$seen": true})), vec![]).await?;
    }
}

async fn role_id(c: &Client, role: &str) -> AppResult<Option<String>> {
    Ok(mailboxes(c)
        .await?
        .into_iter()
        .find(|m| m.role.as_deref() == Some(role))
        .map(|m| m.id))
}

// ---------------------------------------------------------------- id mapping

pub async fn uids_for(state: &AppState, account_id: i32, ids: &[String]) -> AppResult<Vec<u32>> {
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let mut known: HashMap<String, u32> = JmapId::find()
        .filter(jmap_id::Column::AccountId.eq(account_id))
        .filter(jmap_id::Column::EmailId.is_in(ids.to_vec()))
        .all(&state.db)
        .await?
        .into_iter()
        .map(|r| (r.email_id, r.id as u32))
        .collect();
    for id in ids {
        if !known.contains_key(id) {
            let ins = JmapId::insert(jmap_id::ActiveModel {
                account_id: Set(account_id),
                email_id: Set(id.clone()),
                ..Default::default()
            })
            .exec(&state.db)
            .await;
            let n = match ins {
                Ok(r) => r.last_insert_id,
                // raced with another request: read it back
                Err(_) => {
                    JmapId::find()
                        .filter(jmap_id::Column::AccountId.eq(account_id))
                        .filter(jmap_id::Column::EmailId.eq(id))
                        .one(&state.db)
                        .await?
                        .ok_or(AppError::NotFound)?
                        .id
                }
            };
            known.insert(id.clone(), n as u32);
        }
    }
    Ok(ids.iter().map(|i| known[i]).collect())
}

pub async fn ids_for(state: &AppState, account_id: i32, uids: &[u32]) -> AppResult<Vec<String>> {
    let rows = JmapId::find()
        .filter(jmap_id::Column::AccountId.eq(account_id))
        .filter(jmap_id::Column::Id.is_in(uids.iter().map(|u| *u as i32).collect::<Vec<_>>()))
        .all(&state.db)
        .await?;
    Ok(rows.into_iter().map(|r| r.email_id).collect())
}

// ---------------------------------------------------------------- messages

const PROPS: &[&str] = &[
    "id",
    "blobId",
    "threadId",
    "mailboxIds",
    "keywords",
    "size",
    "receivedAt",
    "preview",
    "hasAttachment",
    "headers",
];

fn flags(kw: &Value) -> Flags {
    let has = |k: &str| kw.get(k).and_then(Value::as_bool).unwrap_or(false);
    Flags {
        seen: has("$seen"),
        flagged: has("$flagged"),
        answered: has("$answered"),
        draft: has("$draft"),
    }
}

fn received(v: &Value) -> Option<i64> {
    v["receivedAt"]
        .as_str()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|d| d.timestamp())
}

/// Rebuilds the header block from JMAP's raw header list and runs it through the shared parser.
fn summarize(e: &Value, uid: u32, identities: &[identity::Model]) -> Summary {
    let mut raw = String::new();
    for h in e["headers"].as_array().into_iter().flatten() {
        raw.push_str(h["name"].as_str().unwrap_or(""));
        raw.push(':');
        raw.push_str(h["value"].as_str().unwrap_or(""));
        raw.push_str("\r\n");
    }
    raw.push_str("\r\n");
    let mut s = parse::summary(
        SummaryInput {
            uid,
            raw_header: raw.as_bytes(),
            flags: flags(&e["keywords"]),
            size: e["size"].as_u64().unwrap_or(0) as u32,
            internal_date: received(e),
            text_part: None,
        },
        identities,
    );
    if let Some(p) = e["preview"].as_str() {
        s.preview = p.chars().take(160).collect();
        if s.body_excerpt.is_empty() {
            s.body_excerpt = p.to_string();
        }
    }
    if e["hasAttachment"].as_bool() == Some(true) {
        s.has_attachments = true;
    }
    s
}

async fn summaries(
    state: &AppState,
    acc: &account::Model,
    emails: &[Value],
    identities: &[identity::Model],
) -> AppResult<Vec<Summary>> {
    let ids: Vec<String> = emails
        .iter()
        .filter_map(|e| e["id"].as_str().map(str::to_string))
        .collect();
    let uids = uids_for(state, acc.id, &ids).await?;
    Ok(emails
        .iter()
        .zip(uids)
        .map(|(e, u)| summarize(e, u, identities))
        .collect())
}

#[derive(Clone, Copy, Default)]
pub struct ListFilter<'a> {
    pub text: Option<&'a str>,
    pub to: Option<&'a str>,
    /// Sender address.
    pub from: Option<&'a str>,
    /// Received before this time (Unix seconds).
    pub before: Option<i64>,
    pub unread: bool,
    pub flagged: bool,
    /// Also fill `Summary::headers`. JMAP always does; Exchange sends much more for it.
    pub headers: bool,
}

/// (total, newest first)
pub async fn list(
    state: &AppState,
    acc: &account::Model,
    folder: &str,
    page: u32,
    size: u32,
    f: ListFilter<'_>,
    identities: &[identity::Model],
) -> AppResult<(u32, Vec<Summary>)> {
    let c = client(state, acc).await?;
    let mbox = mailbox_id(&c, folder, false).await?;
    let mut conds = vec![json!({"inMailbox": mbox})];
    if let Some(t) = f.text.map(str::trim).filter(|t| !t.is_empty()) {
        conds.push(json!({"text": t}));
    }
    if let Some(t) = f.to.map(str::trim).filter(|t| !t.is_empty()) {
        conds.push(json!({"to": t.strip_prefix('*').unwrap_or(t)}));
    }
    if let Some(a) = f.from {
        conds.push(json!({"from": a}));
    }
    if let Some(t) = f.before.and_then(|t| chrono::DateTime::from_timestamp(t, 0)) {
        conds.push(json!({"before": t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)}));
    }
    if f.unread {
        conds.push(json!({"notKeyword": "$seen"}));
    }
    if f.flagged {
        conds.push(json!({"hasKeyword": "$flagged"}));
    }
    let filter = if conds.len() == 1 {
        conds.remove(0)
    } else {
        json!({"operator": "AND", "conditions": conds})
    };
    let r = c
        .call(vec![
            ("Email/query", json!({"accountId": c.account_id, "filter": filter, "sort": [{"property": "receivedAt", "isAscending": false}], "position": page * size, "limit": size, "calculateTotal": true})),
            ("Email/get", json!({"accountId": c.account_id, "#ids": {"resultOf": "c0", "name": "Email/query", "path": "/ids"}, "properties": PROPS})),
        ])
        .await?;
    let total = r[0]["total"].as_u64().unwrap_or(0) as u32;
    let emails = r[1]["list"].as_array().cloned().unwrap_or_default();
    let mut list = summaries(state, acc, &emails, identities).await?;
    for s in list.iter_mut() {
        s.folder = Some(folder.to_string());
    }
    Ok((total, list))
}

async fn get_one(c: &Client, id: &str, props: &[&str]) -> AppResult<Value> {
    let r = c
        .call(vec![(
            "Email/get",
            json!({"accountId": c.account_id, "ids": [id], "properties": props}),
        )])
        .await?;
    r[0]["list"]
        .as_array()
        .and_then(|l| l.first().cloned())
        .ok_or(AppError::NotFound)
}

async fn one_id(state: &AppState, acc: &account::Model, uid: u32) -> AppResult<String> {
    ids_for(state, acc.id, &[uid])
        .await?
        .into_iter()
        .next()
        .ok_or(AppError::NotFound)
}

/// Full raw message + flags + received time.
pub async fn raw(
    state: &AppState,
    acc: &account::Model,
    uid: u32,
) -> AppResult<(Vec<u8>, Flags, Option<i64>)> {
    let c = client(state, acc).await?;
    let id = one_id(state, acc, uid).await?;
    let e = get_one(&c, &id, &["id", "blobId", "keywords", "receivedAt"]).await?;
    let blob = e["blobId"].as_str().ok_or(AppError::NotFound)?;
    Ok((c.download(blob).await?, flags(&e["keywords"]), received(&e)))
}

/// Patch email keywords / mailboxIds from a pre-built Email/set update map.
pub async fn set_keywords(
    state: &AppState,
    acc: &account::Model,
    update: serde_json::Map<String, Value>,
) -> AppResult<()> {
    if update.is_empty() {
        return Ok(());
    }
    let c = client(state, acc).await?;
    set(&c, update, vec![]).await
}

async fn set(
    c: &Client,
    update: serde_json::Map<String, Value>,
    destroy: Vec<String>,
) -> AppResult<()> {
    let mut args = json!({"accountId": c.account_id});
    if !update.is_empty() {
        args["update"] = Value::Object(update);
    }
    if !destroy.is_empty() {
        args["destroy"] = json!(destroy);
    }
    let r = c.call(vec![("Email/set", args)]).await?;
    if let Some(nu) = r[0]["notUpdated"].as_object().filter(|m| !m.is_empty()) {
        return Err(upstream(format!(
            "couldn't update {} message(s): {}",
            nu.len(),
            nu.values()
                .next()
                .and_then(|v| v["type"].as_str())
                .unwrap_or("")
        )));
    }
    Ok(())
}

fn patch_all(ids: &[String], p: Value) -> serde_json::Map<String, Value> {
    ids.iter().map(|i| (i.clone(), p.clone())).collect()
}

pub async fn mark_seen(state: &AppState, acc: &account::Model, uid: u32) -> AppResult<()> {
    let c = client(state, acc).await?;
    let id = one_id(state, acc, uid).await?;
    set(
        &c,
        patch_all(&[id], json!({"keywords/$seen": true})),
        vec![],
    )
    .await
}

/// read | unread | flag | unflag | move | delete | archive | spam
pub async fn action(
    state: &AppState,
    acc: &account::Model,
    folder: &str,
    uids: &[u32],
    action: &str,
    to: Option<&str>,
) -> AppResult<()> {
    let c = client(state, acc).await?;
    let ids = ids_for(state, acc.id, uids).await?;
    let kw = |k: &str, on: bool| json!({ format!("keywords/{k}"): if on { Value::Bool(true) } else { Value::Null } });
    let move_to = |mid: String| json!({"mailboxIds": {mid: true}});
    match action {
        "read" => set(&c, patch_all(&ids, kw("$seen", true)), vec![]).await,
        "unread" => set(&c, patch_all(&ids, kw("$seen", false)), vec![]).await,
        "flag" => set(&c, patch_all(&ids, kw("$flagged", true)), vec![]).await,
        "unflag" => set(&c, patch_all(&ids, kw("$flagged", false)), vec![]).await,
        "move" => {
            let dest = mailbox_id(
                &c,
                to.ok_or_else(|| AppError::bad("missing target folder"))?,
                true,
            )
            .await?;
            set(&c, patch_all(&ids, move_to(dest)), vec![]).await
        }
        "archive" => {
            let dest = match role_id(&c, "archive").await? {
                Some(d) => d,
                None => mailbox_id(&c, "Archive", true).await?,
            };
            set(&c, patch_all(&ids, move_to(dest)), vec![]).await
        }
        "spam" => {
            let dest = role_id(&c, "junk")
                .await?
                .ok_or_else(|| AppError::bad("this account has no junk folder"))?;
            set(&c, patch_all(&ids, move_to(dest)), vec![]).await
        }
        "delete" => {
            let trash = role_id(&c, "trash").await?;
            let here = mailbox_id(&c, folder, false).await.ok();
            match trash {
                Some(t) if here.as_ref() != Some(&t) => {
                    set(&c, patch_all(&ids, move_to(t)), vec![]).await
                }
                _ => set(&c, Default::default(), ids).await,
            }
        }
        _ => Err(AppError::bad("unknown action")),
    }
}

/// Every message of the conversation, oldest first.
pub async fn thread(
    state: &AppState,
    acc: &account::Model,
    uid: u32,
    identities: &[identity::Model],
) -> AppResult<Vec<Summary>> {
    let c = client(state, acc).await?;
    let id = one_id(state, acc, uid).await?;
    let e = get_one(&c, &id, &["threadId"]).await?;
    let tid = e["threadId"].as_str().ok_or(AppError::NotFound)?;
    let boxes = mailboxes(&c).await?;
    let r = c
        .call(vec![
            ("Thread/get", json!({"accountId": c.account_id, "ids": [tid]})),
            ("Email/get", json!({"accountId": c.account_id, "#ids": {"resultOf": "c0", "name": "Thread/get", "path": "/list/*/emailIds"}, "properties": PROPS})),
        ])
        .await?;
    let emails = r[1]["list"].as_array().cloned().unwrap_or_default();
    let mut list = summaries(state, acc, &emails, identities).await?;
    for (s, e) in list.iter_mut().zip(&emails) {
        let mid = e["mailboxIds"]
            .as_object()
            .and_then(|m| m.keys().next().cloned())
            .unwrap_or_default();
        s.folder = boxes.iter().find(|b| b.id == mid).map(|b| b.path.clone());
    }
    list.sort_by_key(|s| s.date);
    Ok(list)
}

/// Applies rule decisions (flags and moves) to INBOX messages.
pub async fn apply(
    state: &AppState,
    acc: &account::Model,
    decisions: &[(u32, Decision)],
) -> AppResult<()> {
    let c = client(state, acc).await?;
    let mut upd = serde_json::Map::new();
    for (uid, d) in decisions {
        let Some(id) = ids_for(state, acc.id, &[*uid]).await?.into_iter().next() else {
            continue;
        };
        let mut p = serde_json::Map::new();
        if d.mark_read {
            p.insert("keywords/$seen".into(), Value::Bool(true));
        }
        if d.star {
            p.insert("keywords/$flagged".into(), Value::Bool(true));
        }
        if let Some(f) = &d.move_to {
            p.insert(
                "mailboxIds".into(),
                json!({ mailbox_id(&c, f, true).await?: true }),
            );
        }
        if !p.is_empty() {
            upd.insert(id, Value::Object(p));
        }
    }
    if upd.is_empty() {
        return Ok(());
    }
    set(&c, upd, vec![]).await
}

// ---------------------------------------------------------------- writing

/// Stores a raw message in a mailbox; returns its JMAP id.
pub async fn import(
    state: &AppState,
    acc: &account::Model,
    folder_or_role: &str,
    raw: Vec<u8>,
    keywords: &[&str],
    received_at: Option<i64>,
) -> AppResult<String> {
    let c = client(state, acc).await?;
    let mid = match role_id(&c, folder_or_role).await? {
        Some(id) => id,
        None => mailbox_id(&c, folder_or_role, true).await?,
    };
    let blob = c.upload(raw).await?;
    let kw: serde_json::Map<String, Value> = keywords
        .iter()
        .map(|k| (k.to_string(), Value::Bool(true)))
        .collect();
    let mut e = json!({"blobId": blob, "mailboxIds": {mid: true}, "keywords": kw});
    if let Some(t) = received_at.and_then(|t| chrono::DateTime::from_timestamp(t, 0)) {
        e["receivedAt"] = json!(t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
    }
    let r = c
        .call(vec![(
            "Email/import",
            json!({"accountId": c.account_id, "emails": {"m": e}}),
        )])
        .await?;
    if let Some(err) = r[0]["notCreated"]["m"].as_object() {
        return Err(upstream(format!(
            "import failed: {}",
            err.get("type").and_then(Value::as_str).unwrap_or("")
        )));
    }
    r[0]["created"]["m"]["id"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| upstream("import returned no id"))
}

pub async fn send_raw(
    state: &AppState,
    acc: &account::Model,
    msg: &lettre::Message,
    raw: &[u8],
) -> AppResult<()> {
    let c = client(state, acc).await?;
    if !c.can_submit {
        return Err(AppError::bad(
            "this JMAP server doesn't allow sending (no submission capability)",
        ));
    }
    let env = msg.envelope();
    let from = env
        .from()
        .map(|a| a.to_string())
        .unwrap_or_else(|| acc.email.clone());
    let rcpt: Vec<Value> = env
        .to()
        .iter()
        .map(|a| json!({"email": a.to_string()}))
        .collect();
    let email_id = import(state, acc, "sent", raw.to_vec(), &["$seen"], None).await?;
    // the identity whose address matches the sender (or the domain wildcard); else the first one
    let r = c
        .call(vec![(
            "Identity/get",
            json!({"accountId": c.account_id, "ids": null}),
        )])
        .await?;
    let idents = r[0]["list"].as_array().cloned().unwrap_or_default();
    let pick = idents
        .iter()
        .find(|i| {
            i["email"]
                .as_str()
                .is_some_and(|e| e.eq_ignore_ascii_case(&from))
        })
        .or_else(|| {
            idents.iter().find(|i| {
                i["email"]
                    .as_str()
                    .is_some_and(|e| e.starts_with("*@") && from.ends_with(&e[1..]))
            })
        })
        .or(idents.first())
        .and_then(|i| i["id"].as_str())
        .ok_or_else(|| AppError::bad("the JMAP account has no sending identity"))?;
    let r = c
        .call(vec![(
            "EmailSubmission/set",
            json!({"accountId": c.account_id, "create": {"s": {"identityId": pick, "emailId": email_id, "envelope": {"mailFrom": {"email": from}, "rcptTo": rcpt}}}}),
        )])
        .await?;
    if let Some(e) = r[0]["notCreated"]["s"].as_object() {
        // don't leave a "sent" copy of something that never went out
        let _ = set(&c, Default::default(), vec![email_id]).await;
        return Err(upstream(format!(
            "the server refused to send: {} {}",
            e.get("type").and_then(Value::as_str).unwrap_or(""),
            e.get("description").and_then(Value::as_str).unwrap_or("")
        )));
    }
    Ok(())
}

async fn find_by_header(
    c: &Client,
    header: &str,
    value: &str,
    mailbox: Option<String>,
) -> AppResult<Vec<String>> {
    let mut conds = vec![json!({"header": [header, value]})];
    if let Some(m) = mailbox {
        conds.push(json!({"inMailbox": m}));
    }
    let filter = if conds.len() == 1 {
        conds.remove(0)
    } else {
        json!({"operator": "AND", "conditions": conds})
    };
    let r = c
        .call(vec![(
            "Email/query",
            json!({"accountId": c.account_id, "filter": filter, "limit": 50}),
        )])
        .await?;
    Ok(r[0]["ids"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect())
}

pub async fn save_draft(
    state: &AppState,
    acc: &account::Model,
    id: &str,
    raw: &[u8],
) -> AppResult<()> {
    let _ = delete_draft(state, acc, id).await;
    import(
        state,
        acc,
        "drafts",
        raw.to_vec(),
        &["$draft", "$seen"],
        None,
    )
    .await
    .map(|_| ())
}

pub async fn delete_draft(state: &AppState, acc: &account::Model, id: &str) -> AppResult<()> {
    let c = client(state, acc).await?;
    let ids = find_by_header(&c, "X-PeltyMail-Draft", id, role_id(&c, "drafts").await?).await?;
    if !ids.is_empty() {
        set(&c, Default::default(), ids).await?;
    }
    Ok(())
}

pub async fn snooze(state: &AppState, acc: &account::Model, uids: &[u32]) -> AppResult<()> {
    action(
        state,
        acc,
        "",
        uids,
        "move",
        Some(crate::outbox::SNOOZE_FOLDER),
    )
    .await
}

pub async fn unsnooze(state: &AppState, acc: &account::Model, s: &snooze::Model) -> AppResult<()> {
    let c = client(state, acc).await?;
    let snoozed = mailbox_id(&c, crate::outbox::SNOOZE_FOLDER, false)
        .await
        .ok();
    let ids = find_by_header(
        &c,
        "Message-ID",
        s.message_id.trim_matches(|c| c == '<' || c == '>'),
        snoozed,
    )
    .await?;
    if ids.is_empty() {
        return Ok(());
    }
    let dest = mailbox_id(&c, &s.folder, true).await?;
    set(
        &c,
        patch_all(
            &ids,
            json!({"mailboxIds": {dest: true}, "keywords/$seen": null}),
        ),
        vec![],
    )
    .await
}

/// Every message of a folder, oldest first, as (raw, received) pairs, streamed in pages.
pub async fn export_page(
    state: &AppState,
    acc: &account::Model,
    folder: &str,
    position: u32,
) -> AppResult<(Vec<(Vec<u8>, Option<i64>, String)>, bool)> {
    let c = client(state, acc).await?;
    let mbox = mailbox_id(&c, folder, false).await?;
    let r = c
        .call(vec![
            ("Email/query", json!({"accountId": c.account_id, "filter": {"inMailbox": mbox}, "sort": [{"property": "receivedAt", "isAscending": true}], "position": position, "limit": 50})),
            ("Email/get", json!({"accountId": c.account_id, "#ids": {"resultOf": "c0", "name": "Email/query", "path": "/ids"}, "properties": ["blobId", "receivedAt", "from"]})),
        ])
        .await?;
    let list = r[1]["list"].as_array().cloned().unwrap_or_default();
    let mut out = vec![];
    for e in &list {
        let Some(b) = e["blobId"].as_str() else {
            continue;
        };
        let from = e["from"][0]["email"].as_str().unwrap_or("").to_string();
        out.push((c.download(b).await?, received(e), from));
    }
    Ok((out, list.len() == 50))
}

// ---------------------------------------------------------------- new mail

/// Polls Email/changes and hands new INBOX mail to the automation (rules, push, webhooks).
pub async fn watch(state: AppState, account_id: i32) {
    let mut since: Option<String> = None;
    let mut backoff = 5u64;
    loop {
        let Ok(Some(acc)) = crate::entities::Account::find_by_id(account_id)
            .one(&state.db)
            .await
        else {
            return;
        };
        match poll(&state, &acc, &mut since).await {
            Ok(()) => backoff = 5,
            Err(e) => {
                tracing::warn!("jmap account {account_id}: {e}");
                forget(account_id);
                backoff = (backoff * 2).min(300);
            }
        }
        tokio::time::sleep(Duration::from_secs(if backoff > 5 { backoff } else { 20 })).await;
    }
}

async fn poll(state: &AppState, acc: &account::Model, since: &mut Option<String>) -> AppResult<()> {
    let c = client(state, acc).await?;
    let Some(s) = since.clone() else {
        let r = c
            .call(vec![(
                "Email/get",
                json!({"accountId": c.account_id, "ids": [], "properties": ["id"]}),
            )])
            .await?;
        *since = r[0]["state"].as_str().map(str::to_string);
        tracing::info!("jmap account {}: watching for new mail", acc.id);
        return Ok(());
    };
    let r = c
        .call(vec![
            ("Email/changes", json!({"accountId": c.account_id, "sinceState": s, "maxChanges": 200})),
            ("Email/get", json!({"accountId": c.account_id, "#ids": {"resultOf": "c0", "name": "Email/changes", "path": "/created"}, "properties": PROPS})),
        ])
        .await?;
    *since = r[0]["newState"].as_str().map(str::to_string).or(Some(s));
    let created = r[1]["list"].as_array().cloned().unwrap_or_default();
    if created.is_empty() {
        return Ok(());
    }
    let inbox = role_id(&c, "inbox").await?;
    let fresh: Vec<Value> = created
        .into_iter()
        .filter(|e| {
            inbox
                .as_ref()
                .is_some_and(|i| e["mailboxIds"].get(i).is_some())
        })
        .collect();
    if fresh.is_empty() {
        state.events.send(
            acc.user_id,
            json!({"type": "mailbox_changed", "account_id": acc.id}),
        );
        return Ok(());
    }
    let identities = crate::entities::Identity::find()
        .filter(identity::Column::AccountId.eq(acc.id))
        .all(&state.db)
        .await?;
    let list = summaries(state, acc, &fresh, &identities).await?;
    let n = list.len();
    if let Err(e) =
        crate::automation::process_new(state, acc, crate::automation::Applier::Jmap, list, n).await
    {
        tracing::warn!("jmap account {}: automation failed: {e}", acc.id);
    }
    state.events.send(
        acc.user_id,
        json!({"type": "new_mail", "account_id": acc.id, "folder": "INBOX", "count": n}),
    );
    Ok(())
}
