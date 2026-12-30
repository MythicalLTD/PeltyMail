//! What the assistant can do. Everything goes through the app's own handlers, so it sees and
//! changes only what the signed-in user could.

use axum::{
    Json,
    extract::{Path, Query, State},
};
use chrono::{DateTime, NaiveDate, SecondsFormat};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder, QuerySelect};
use serde_json::{Value, json};

use super::{AiPrefs, index};
use crate::{
    entities::{Calendar, Event, Identity, MessageIndex, Note, calendar, event, identity, message_index, note, user},
    error::{AppError, AppResult},
    mail::parse,
    routes::{accounts, compose, mail, suite},
    state::AppState,
};

/// Characters of a mail or note that are passed on.
const LONG: usize = 12_000;

pub struct Ctx<'a> {
    pub state: &'a AppState,
    pub user: &'a user::Model,
    pub active: &'a super::Active,
    pub prefs: &'a AiPrefs,
}

/// These change something, so the user is asked first.
pub fn needs_ok(name: &str) -> bool {
    matches!(name, "mail_action" | "create_event")
}

fn group(name: &str) -> &'static str {
    match name {
        "search_notes" | "read_note" => "notes",
        "list_events" => "calendar",
        "search_contacts" => "contacts",
        "mail_action" | "create_event" => "actions",
        _ => "mail",
    }
}

fn def(name: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    json!({
        "name": name,
        "description": description,
        "parameters": {"type": "object", "properties": properties, "required": required},
    })
}

pub fn defs(prefs: &AiPrefs) -> Vec<Value> {
    let place = json!({
        "account_id": {"type": "integer"},
        "folder": {"type": "string", "description": "As given in search results, for example INBOX"},
        "uid": {"type": "integer"},
    });
    let all = [
        def("list_accounts", "The user's mailboxes, their addresses and folders.", json!({}), &[]),
        def(
            "search_mail",
            "Search all mail. Use a few key words, not a sentence. Returns the best matches with account_id, folder and uid for read_message.",
            json!({
                "query": {"type": "string", "description": "Key words. May be empty when a filter is given."},
                "from": {"type": "string", "description": "Part of the sender's address"},
                "to": {"type": "string", "description": "Part of a recipient's address"},
                "after": {"type": "string", "description": "YYYY-MM-DD"},
                "before": {"type": "string", "description": "YYYY-MM-DD"},
                "unread": {"type": "boolean"},
                "has_attachment": {"type": "boolean"},
                "limit": {"type": "integer", "description": "1 to 25, default 10"},
            }),
            &["query"],
        ),
        def(
            "list_messages",
            "The newest mails of a folder, newest first. Leave account_id out for the inboxes of all mailboxes.",
            json!({
                "account_id": {"type": "integer"},
                "folder": {"type": "string", "description": "Default INBOX"},
                "unread": {"type": "boolean", "description": "Only unread ones"},
                "limit": {"type": "integer", "description": "1 to 40, default 20"},
            }),
            &[],
        ),
        def("read_message", "The full text of one mail. Does not mark it as read.", place.clone(), &["account_id", "folder", "uid"]),
        def("read_thread", "All mails of the conversation one mail belongs to, oldest first.", place, &["account_id", "folder", "uid"]),
        def(
            "draft_email",
            "Write a mail for the user. Shows it as a card; the user checks it, may change it and sends it. Nothing is sent by this. For a reply give reply_to; subject and recipients are then filled in unless given. Do not add a signature, the app does that.",
            json!({
                "to": {"type": "array", "items": {"type": "string"}},
                "cc": {"type": "array", "items": {"type": "string"}},
                "subject": {"type": "string"},
                "body": {"type": "string", "description": "Plain text"},
                "reply_to": {
                    "type": "object",
                    "description": "The mail that is answered",
                    "properties": {"account_id": {"type": "integer"}, "folder": {"type": "string"}, "uid": {"type": "integer"}},
                },
            }),
            &["body"],
        ),
        def("search_notes", "Search the user's own notes by words. Empty query = the latest.", json!({"query": {"type": "string"}}), &["query"]),
        def("read_note", "The full text of a note.", json!({"key": {"type": "string"}}), &["key"]),
        def(
            "list_events",
            "Calendar events between two moments.",
            json!({
                "from": {"type": "string", "description": "RFC 3339 with the user's offset, or YYYY-MM-DD"},
                "to": {"type": "string", "description": "The same"},
            }),
            &["from", "to"],
        ),
        def("search_contacts", "Find people and their addresses.", json!({"query": {"type": "string", "description": "Part of a name or address"}}), &["query"]),
        def(
            "mail_action",
            "Change mails: mark, move, archive or delete them. The user is asked before it happens.",
            json!({
                "account_id": {"type": "integer"},
                "folder": {"type": "string"},
                "uids": {"type": "array", "items": {"type": "integer"}},
                "action": {"type": "string", "enum": ["read", "unread", "flag", "unflag", "archive", "delete", "spam", "move"]},
                "to": {"type": "string", "description": "Folder to move to"},
            }),
            &["account_id", "folder", "uids", "action"],
        ),
        def(
            "create_event",
            "Put an event into the user's calendar. The user is asked before it happens.",
            json!({
                "title": {"type": "string"},
                "start": {"type": "string", "description": "RFC 3339 with the user's offset; YYYY-MM-DD for a whole day"},
                "end": {"type": "string", "description": "The same"},
                "location": {"type": "string"},
                "description": {"type": "string"},
                "calendar_id": {"type": "integer", "description": "From list_events; leave out for the default one"},
            }),
            &["title", "start", "end"],
        ),
    ];
    all.into_iter().filter(|d| allowed(prefs, d["name"].as_str().unwrap_or(""))).collect()
}

pub fn allowed(prefs: &AiPrefs, name: &str) -> bool {
    prefs.tools.iter().any(|t| t == group(name))
}

// ------------------------------------------------------------------ arguments

fn text<'a>(args: &'a Value, key: &str) -> &'a str {
    args[key].as_str().unwrap_or("").trim()
}

/// Small models like to write numbers as text.
fn int(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str()?.trim().parse().ok())
}

fn number(args: &Value, key: &str) -> AppResult<i64> {
    int(&args[key]).ok_or_else(|| AppError::bad(format!("{key} is missing")))
}

fn yes(args: &Value, key: &str) -> bool {
    args[key].as_bool().unwrap_or(args[key] == "true")
}

fn limit(args: &Value, default: i64, max: i64) -> usize {
    int(&args["limit"]).unwrap_or(default).clamp(1, max) as usize
}

fn place(args: &Value) -> AppResult<(i32, String, u32)> {
    let folder = text(args, "folder");
    let uid = u32::try_from(number(args, "uid")?).map_err(|_| AppError::NotFound)?;
    let account = i32::try_from(number(args, "account_id")?).map_err(|_| AppError::NotFound)?;
    Ok((account, if folder.is_empty() { "INBOX".into() } else { folder.into() }, uid))
}

/// A moment, and whether only a day was given.
fn moment(s: &str) -> AppResult<(i64, bool)> {
    if let Ok(d) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        return Ok((d.and_hms_opt(0, 0, 0).unwrap().and_utc().timestamp(), true));
    }
    DateTime::parse_from_rfc3339(s)
        .map(|d| (d.timestamp(), false))
        .map_err(|_| AppError::bad(format!("'{s}' must look like 2027-01-31T14:00:00+01:00 or 2027-01-31")))
}

fn when(ts: i64) -> String {
    DateTime::from_timestamp(ts, 0).map(|d| d.to_rfc3339_opts(SecondsFormat::Secs, true)).unwrap_or_default()
}

fn addr(a: &parse::Addr) -> String {
    match a.name.as_deref().filter(|n| !n.is_empty()) {
        Some(n) => format!("{n} <{}>", a.address),
        None => a.address.clone(),
    }
}

// -------------------------------------------------------------------- reading

fn query(v: Value) -> AppResult<mail::FolderQuery> {
    serde_json::from_value(v).map_err(|e| AppError::Internal(e.into()))
}

/// The text of a mail, or a message why it stays private.
pub async fn load(ctx: &Ctx<'_>, account: i32, folder: &str, uid: u32) -> AppResult<parse::Detail> {
    let q = query(json!({"folder": folder, "mark_seen": false}))?;
    let Json(mut m) = mail::message(State(ctx.state.clone()), super::auth(ctx.user), Path((account, uid)), Query(q)).await?;
    // it was encrypted so that nobody else reads it
    if m.smime.as_ref().is_some_and(|s| s.encrypted) {
        return Err(AppError::Forbidden("This mail is encrypted, so it is not shown to the AI.".into()));
    }
    if m.text.as_deref().is_none_or(|t| t.trim().is_empty()) {
        m.text = m.html.as_deref().map(crate::todo::remote::html_to_text);
    }
    Ok(m)
}

pub fn describe(m: &parse::Detail, account: i32, folder: &str, max: usize) -> Value {
    let s = &m.summary;
    json!({
        "account_id": account,
        "folder": folder,
        "uid": s.uid,
        "from": s.from.as_ref().map(addr),
        "to": s.to.iter().map(addr).collect::<Vec<_>>(),
        "cc": s.cc.iter().map(addr).collect::<Vec<_>>(),
        "date": when(s.date),
        "subject": s.subject,
        "attachments": m.attachments.iter().filter(|a| !a.inline).map(|a| a.filename.clone()).collect::<Vec<_>>(),
        "text": super::cut(m.text.as_deref().unwrap_or(""), max),
    })
}

pub async fn thread(ctx: &Ctx<'_>, account: i32, folder: &str, uid: u32) -> AppResult<Vec<parse::Summary>> {
    let q = query(json!({"folder": folder}))?;
    let Json(list) = mail::thread(State(ctx.state.clone()), super::auth(ctx.user), Path((account, uid)), Query(q)).await?;
    Ok(list)
}

fn short(account: i32, folder: &str, s: &Value) -> Value {
    let from = &s["from"];
    json!({
        "account_id": s["account_id"].as_i64().unwrap_or(account as i64),
        "folder": s["folder"].as_str().unwrap_or(folder),
        "uid": s["uid"],
        "from": match from["name"].as_str() { Some(n) if !n.is_empty() => format!("{n} <{}>", from["address"].as_str().unwrap_or("")), _ => from["address"].as_str().unwrap_or("").into() },
        "date": when(s["date"].as_i64().unwrap_or(0)),
        "subject": s["subject"],
        "unread": s["seen"].as_bool() == Some(false),
        "preview": s["preview"],
    })
}

// -------------------------------------------------------------------- running

pub async fn run(ctx: &Ctx<'_>, name: &str, args: &Value) -> AppResult<Value> {
    if !allowed(ctx.prefs, name) {
        return Err(AppError::Forbidden("The user has switched this tool off.".into()));
    }
    let (state, user) = (ctx.state, ctx.user);
    let st = || State(state.clone());
    let me = || super::auth(user);
    match name {
        "list_accounts" => {
            let Json(list) = accounts::list(st(), me()).await?;
            let list = serde_json::to_value(list).unwrap_or_default();
            let mut out = vec![];
            for a in list.as_array().into_iter().flatten() {
                let id = a["id"].as_i64().unwrap_or(0) as i32;
                let addresses: Vec<String> = Identity::find()
                    .filter(identity::Column::AccountId.eq(id))
                    .all(&state.db)
                    .await?
                    .into_iter()
                    .map(|i| i.email)
                    .collect();
                let folders = match mail::folders(st(), me(), Path(id)).await {
                    Ok(Json(v)) => serde_json::to_value(v).unwrap_or_default(),
                    Err(_) => json!([]),
                };
                let folders: Vec<Value> = folders
                    .as_array()
                    .or(folders["folders"].as_array())
                    .into_iter()
                    .flatten()
                    .map(|f| json!({"path": f["path"], "special": f["special"], "unread": f["unread"]}))
                    .collect();
                out.push(json!({"account_id": id, "name": a["name"], "email": a["email"], "addresses": addresses, "folders": folders}));
            }
            Ok(json!({"accounts": out}))
        }
        "search_mail" => {
            let mut q = vec![text(args, "query").to_string()];
            for (key, filter) in [("from", "from"), ("to", "to"), ("after", "after"), ("before", "before")] {
                let v = text(args, key).split_whitespace().next().unwrap_or("");
                if !v.is_empty() {
                    q.push(format!("{filter}:{v}"));
                }
            }
            if yes(args, "unread") {
                q.push("is:unread".into());
            }
            if yes(args, "has_attachment") {
                q.push("has:attachment".into());
            }
            let q = q.join(" ");
            if q.trim().is_empty() {
                return Err(AppError::bad("give a query or a filter"));
            }
            let hits = index::search(state, user, ctx.active, ctx.prefs.semantic, &q, limit(args, 10, 25)).await?;
            let hits: Vec<Value> = hits
                .into_iter()
                .map(|h| {
                    let date = when(h.date);
                    let mut v = json!(h);
                    v["date"] = date.into();
                    v
                })
                .collect();
            Ok(json!({"messages": hits}))
        }
        "list_messages" => {
            let folder = Some(text(args, "folder")).filter(|f| !f.is_empty()).unwrap_or("INBOX");
            let size = limit(args, 20, 40);
            let account = int(&args["account_id"]).map(|i| i as i32);
            let common = json!({"folder": folder, "unread": yes(args, "unread"), "page_size": size});
            let bad = |e: serde_json::Error| AppError::Internal(e.into());
            let page = match account {
                Some(id) => mail::messages(st(), me(), Path(id), Query(serde_json::from_value(common).map_err(bad)?)).await?.0,
                None => mail::unified(st(), me(), Query(serde_json::from_value(common).map_err(bad)?)).await?.0,
            };
            let list: Vec<Value> =
                page["messages"].as_array().into_iter().flatten().take(size).map(|m| short(account.unwrap_or(0), folder, m)).collect();
            Ok(json!({"total": page["total"], "messages": list}))
        }
        "read_message" => {
            let (account, folder, uid) = place(args)?;
            Ok(describe(&load(ctx, account, &folder, uid).await?, account, &folder, LONG))
        }
        "read_thread" => {
            let (account, folder, uid) = place(args)?;
            let list = thread(ctx, account, &folder, uid).await?;
            let skip = list.len().saturating_sub(12);
            let mails: Vec<Value> = list
                .iter()
                .skip(skip)
                .map(|s| {
                    json!({
                        "folder": s.folder.as_deref().unwrap_or(&folder), "uid": s.uid,
                        "from": s.from.as_ref().map(addr), "date": when(s.date), "subject": s.subject,
                        "text": super::cut(if s.body_excerpt.is_empty() { &s.preview } else { &s.body_excerpt }, 3000),
                    })
                })
                .collect();
            Ok(json!({"account_id": account, "left_out": skip, "messages": mails}))
        }
        "draft_email" => {
            if text(args, "body").is_empty() {
                return Err(AppError::bad("body is empty"));
            }
            Ok(json!({"shown": true, "note": "The user sees the draft and can open it in the editor. It has not been sent."}))
        }
        "search_notes" => {
            let words: Vec<String> = text(args, "query").to_lowercase().split_whitespace().map(str::to_string).collect();
            let rows = Note::find()
                .filter(note::Column::UserId.eq(user.id))
                .filter(note::Column::State.eq(0))
                .order_by_desc(note::Column::UpdatedAt)
                .limit(5000)
                .all(&state.db)
                .await?;
            let mut found = vec![];
            for n in rows {
                let (title, body) = (state.cipher.open(&n.title)?, state.cipher.open(&n.body)?);
                let low = format!("{title}\n{body}").to_lowercase();
                if words.iter().all(|w| low.contains(w)) {
                    found.push(json!({"key": n.key, "title": title, "updated": when(n.updated_at), "start": super::cut(&body, 300)}));
                    if found.len() == 15 {
                        break;
                    }
                }
            }
            Ok(json!({"notes": found}))
        }
        "read_note" => {
            let n = Note::find()
                .filter(note::Column::UserId.eq(user.id))
                .filter(note::Column::Key.eq(text(args, "key")))
                .filter(note::Column::State.eq(0))
                .one(&state.db)
                .await?
                .ok_or(AppError::NotFound)?;
            Ok(json!({"title": state.cipher.open(&n.title)?, "text": super::cut(&state.cipher.open(&n.body)?, LONG)}))
        }
        "list_events" => {
            let from = moment(text(args, "from"))?.0;
            let (to, day) = moment(text(args, "to"))?;
            let to = if day { to + 86_399 } else { to };
            let calendars = Calendar::find().filter(calendar::Column::UserId.eq(user.id)).all(&state.db).await?;
            let rows = Event::find()
                .filter(event::Column::CalendarId.is_in(calendars.iter().map(|c| c.id)))
                .filter(event::Column::EndAt.gte(from))
                .filter(event::Column::StartAt.lte(to))
                .order_by_asc(event::Column::StartAt)
                .limit(100)
                .all(&state.db)
                .await?;
            let events: Vec<Value> = rows
                .into_iter()
                .map(|e| {
                    json!({
                        "title": e.summary, "start": when(e.start_at), "end": when(e.end_at), "all_day": e.all_day,
                        "location": e.location, "repeats": e.rrule, "calendar_id": e.calendar_id,
                        "description": e.description.map(|d| super::cut(&d, 500)),
                    })
                })
                .collect();
            Ok(json!({
                "times": "in UTC",
                "calendars": calendars.iter().map(|c| json!({"id": c.id, "name": c.name})).collect::<Vec<_>>(),
                "events": events,
            }))
        }
        "search_contacts" => {
            let q: compose::ContactQuery =
                serde_json::from_value(json!({"q": text(args, "query")})).map_err(|e| AppError::Internal(e.into()))?;
            let Json(list) = compose::contacts(st(), me(), Query(q)).await?;
            let list = serde_json::to_value(list).unwrap_or_default();
            let people: Vec<Value> = list
                .as_array()
                .into_iter()
                .flatten()
                .take(20)
                .map(|c| json!({"name": c["name"], "email": c["email"], "phone": c["phone"], "org": c["org"]}))
                .collect();
            Ok(json!({"contacts": people}))
        }
        "mail_action" => {
            let (account, input) = action(args)?;
            let _ = mail::run_action(state, user.id, account, input).await?;
            Ok(json!({"done": true}))
        }
        "create_event" => {
            let (start, day) = moment(text(args, "start"))?;
            let (end, _) = moment(text(args, "end"))?;
            let id = match int(&args["calendar_id"]) {
                Some(id) => id as i32,
                None => suite::ensure_default_calendar(state, user.id).await?.id,
            };
            let input: suite::EventInput = serde_json::from_value(json!({
                "summary": text(args, "title"),
                "description": args["description"].as_str(),
                "location": args["location"].as_str(),
                "start_at": start,
                "end_at": end,
                "all_day": day,
            }))
            .map_err(|e| AppError::Internal(e.into()))?;
            let _ = suite::create_event(st(), me(), Path(id), Json(input)).await?;
            Ok(json!({"created": true}))
        }
        _ => Err(AppError::bad(format!("there is no tool {name}"))),
    }
}

fn action(args: &Value) -> AppResult<(i32, mail::ActionInput)> {
    let account = i32::try_from(number(args, "account_id")?).map_err(|_| AppError::NotFound)?;
    let uids: Vec<u32> = args["uids"].as_array().into_iter().flatten().filter_map(|u| u32::try_from(int(u)?).ok()).collect();
    if uids.is_empty() || uids.len() > 200 {
        return Err(AppError::bad("uids must name 1 to 200 mails"));
    }
    let name = text(args, "action");
    if !["read", "unread", "flag", "unflag", "archive", "delete", "spam", "move"].contains(&name) {
        return Err(AppError::bad("unknown action"));
    }
    let to = Some(text(args, "to")).filter(|t| !t.is_empty()).map(str::to_string);
    if name == "move" && to.is_none() {
        return Err(AppError::bad("'to' is missing"));
    }
    Ok((account, mail::ActionInput { folder: text(args, "folder").into(), uids, action: name.into(), to }))
}

/// What the user is asked, in the server's own words: those of the model could mislead.
pub async fn question(ctx: &Ctx<'_>, name: &str, args: &Value) -> AppResult<(String, Vec<String>)> {
    if !allowed(ctx.prefs, name) {
        return Err(AppError::Forbidden("The user has switched this tool off.".into()));
    }
    if name == "create_event" {
        moment(text(args, "start"))?;
        moment(text(args, "end"))?;
        let mut lines = vec![format!("{} – {}", text(args, "start"), text(args, "end"))];
        lines.extend(Some(text(args, "location")).filter(|l| !l.is_empty()).map(str::to_string));
        return Ok((format!("Add “{}” to your calendar?", text(args, "title")), lines));
    }
    let (account, input) = action(args)?;
    let access = accounts::accessible_account(ctx.state, ctx.user.id, account).await?;
    access.require_write()?;
    let n = input.uids.len();
    let what = if n == 1 { "this mail".to_string() } else { format!("these {n} mails") };
    let title = match input.action.as_str() {
        "read" => format!("Mark {what} as read?"),
        "unread" => format!("Mark {what} as unread?"),
        "flag" => format!("Star {what}?"),
        "unflag" => format!("Remove the star from {what}?"),
        "archive" => format!("Archive {what}?"),
        "delete" => format!("Delete {what}?"),
        "spam" => format!("Mark {what} as spam?"),
        _ => format!("Move {what} to {}?", input.to.as_deref().unwrap_or("")),
    };
    let rows = MessageIndex::find()
        .filter(message_index::Column::AccountId.eq(account))
        .filter(message_index::Column::Folder.eq(&input.folder))
        .filter(message_index::Column::Uid.is_in(input.uids.iter().map(|u| *u as i64)))
        .limit(8)
        .all(&ctx.state.db)
        .await?;
    let mut lines: Vec<String> = rows
        .iter()
        .filter_map(|r| serde_json::from_str::<Value>(&ctx.state.cipher.open(&r.data).ok()?).ok())
        .map(|s| format!("{} · {}", s["from"]["address"].as_str().unwrap_or(""), s["subject"].as_str().unwrap_or("")))
        .collect();
    if lines.is_empty() {
        lines.push(format!("In {} of {}", input.folder, access.account.email));
    } else if n > lines.len() {
        lines.push(format!("and {} more", n - lines.len()));
    }
    Ok((title, lines))
}
