//! Calendar replies, and moving mail in and out: .eml download, .mbox export, .eml/.mbox import.

use axum::{
    Json,
    body::{Body, Bytes},
    extract::{Path, Query, State},
    http::{HeaderValue, header},
    response::Response,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use futures::TryStreamExt;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    accounts::owned_account,
    mail::{account_identities, load_raw, open},
};
use crate::{
    auth::AuthUser,
    calendar,
    error::{AppError, AppResult},
    mail::{identity as ident, imap},
    outbox::{self, AttachmentIn, SendInput},
    state::AppState,
};

#[derive(Deserialize)]
pub struct FolderQ {
    folder: Option<String>,
}

fn download(bytes: Vec<u8>, mime: &'static str, filename: &str) -> Response {
    let safe: String = filename
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "-_. ".contains(c) {
                c
            } else {
                '_'
            }
        })
        .take(80)
        .collect();
    let mut res = Response::new(Body::from(bytes));
    let h = res.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    h.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!("attachment; filename=\"{safe}\""))
            .unwrap_or(HeaderValue::from_static("attachment")),
    );
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    res
}

pub fn rsvp_key(user_id: i32, uid: &str) -> String {
    format!("user:{user_id}:rsvp:{uid}")
}

pub fn mdn_key(user_id: i32, account_id: i32, folder: &str, uid: u32) -> String {
    format!("user:{user_id}:mdn:{account_id}:{folder}:{uid}")
}

// ------------------------------------------------------------- calendar

pub async fn invite_ics(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path((id, uid)): Path<(i32, u32)>,
    Query(q): Query<FolderQ>,
) -> AppResult<Response> {
    let acc = owned_account(&state, user.id, id).await?;
    let (raw, _, date) = load_raw(&state, &acc, q.folder.as_deref().unwrap_or("INBOX"), uid).await?;
    let (raw, _) = super::smime::open(&state, user.id, raw, date).await?;
    let inv = calendar::from_message(&raw).ok_or(AppError::NotFound)?;
    Ok(download(
        inv.ics().into_bytes(),
        "text/calendar; charset=utf-8",
        &format!(
            "{}.ics",
            if inv.summary.is_empty() {
                "invite"
            } else {
                &inv.summary
            }
        ),
    ))
}

#[derive(Deserialize)]
pub struct RsvpInput {
    folder: Option<String>,
    /// accepted | tentative | declined
    response: String,
}

pub async fn rsvp(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path((id, uid)): Path<(i32, u32)>,
    Json(input): Json<RsvpInput>,
) -> AppResult<Json<Value>> {
    let partstat = match input.response.as_str() {
        "accepted" => "ACCEPTED",
        "tentative" => "TENTATIVE",
        "declined" => "DECLINED",
        _ => {
            return Err(AppError::BadRequest(
                "response must be accepted, tentative or declined".into(),
            ));
        }
    };
    let acc = owned_account(&state, user.id, id).await?;
    let identities = account_identities(&state, acc.id).await?;
    let (raw, _, date) = load_raw(
        &state,
        &acc,
        input.folder.as_deref().unwrap_or("INBOX"),
        uid,
    )
    .await?;
    let (raw, _) = super::smime::open(&state, user.id, raw, date).await?;

    let inv = calendar::from_message(&raw)
        .ok_or_else(|| AppError::BadRequest("this message has no invitation".into()))?;
    if inv.method != "REQUEST" {
        return Err(AppError::BadRequest(
            "this isn't an invitation you can answer".into(),
        ));
    }
    let organizer = inv.organizer.clone().ok_or_else(|| {
        AppError::BadRequest("the invitation has no organizer to reply to".into())
    })?;

    // answer as the address that was invited (exact identity, or the address under a wildcard)
    let (identity, me) = inv
        .attendees
        .iter()
        .find_map(|a| {
            identities
                .iter()
                .filter(|i| ident::matches(&i.email, &a.email))
                .min_by_key(|i| i.email.starts_with('*'))
                .map(|i| (i.clone(), a.email.clone()))
        })
        .or_else(|| {
            identities
                .iter()
                .find(|i| i.is_default)
                .or(identities.first())
                .map(|i| (i.clone(), i.email.replace("*@", "me@")))
        })
        .ok_or_else(|| {
            AppError::BadRequest("add a sender address for this account first".into())
        })?;
    if me.starts_with("me@") && identity.email.starts_with("*@") {
        return Err(AppError::BadRequest(
            "you're not on the guest list with any of your addresses".into(),
        ));
    }

    let name = Some(identity.name.as_str()).filter(|n| !n.trim().is_empty());
    let ics = inv.reply(&me, name, partstat);
    let input = SendInput {
        identity_id: identity.id,
        from_address: identity.email.starts_with("*@").then(|| me.clone()),
        to: vec![organizer.email.clone()],
        cc: vec![],
        bcc: vec![],
        subject: inv.reply_subject(partstat),
        text: inv.reply_text(&me, partstat),
        html: None,
        in_reply_to: None,
        references: vec![],
        reply: None,
        attachments: vec![AttachmentIn {
            filename: "invite.ics".into(),
            content_type: Some("text/calendar; method=REPLY; charset=UTF-8".into()),
            data: STANDARD.encode(ics.as_bytes()),
        }],
        send_at: None,
        draft_id: None,
        mime_content_type: None,
        mime_body: None,
        remind_days: None,
        smime_sign: false,
        smime_encrypt: false,
    };
    outbox::deliver(&state, user.id, &input).await?;
    state
        .set_setting(&rsvp_key(user.id, &inv.uid), partstat)
        .await?;
    let _ = super::suite::upsert_invite_event(&state, user.id, &inv, partstat).await;
    Ok(Json(
        json!({"ok": true, "status": partstat, "to": organizer.email}),
    ))
}

// -------------------------------------------------------- read receipts

#[derive(Deserialize)]
pub struct MdnInput {
    folder: Option<String>,
    /// send | ignore
    action: String,
}

/// Send or permanently ignore a Disposition-Notification-To request for a message.
pub async fn mdn(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path((id, uid)): Path<(i32, u32)>,
    Json(input): Json<MdnInput>,
) -> AppResult<Json<Value>> {
    let action = match input.action.as_str() {
        "send" | "ignore" => input.action.as_str(),
        _ => {
            return Err(AppError::BadRequest(
                "action must be send or ignore".into(),
            ));
        }
    };
    let acc = owned_account(&state, user.id, id).await?;
    let folder = input.folder.as_deref().unwrap_or("INBOX");
    let key = mdn_key(user.id, acc.id, folder, uid);
    if let Some(prev) = state.get_setting(&key).await {
        return Ok(Json(json!({"ok": true, "status": prev})));
    }

    if action == "ignore" {
        state.set_setting(&key, "ignored").await?;
        return Ok(Json(json!({"ok": true, "status": "ignored"})));
    }

    let identities = account_identities(&state, acc.id).await?;
    let (raw, _, _) = load_raw(&state, &acc, folder, uid).await?;
    let detail = crate::mail::parse::detail(
        uid,
        &raw,
        crate::mail::parse::Flags {
            seen: true,
            flagged: false,
            answered: false,
            draft: false,
        },
        None,
        &identities,
    )
    .ok_or_else(|| AppError::BadRequest("could not parse this message".into()))?;

    let to = detail
        .disposition_notification_to
        .clone()
        .ok_or_else(|| AppError::BadRequest("this message does not request a read receipt".into()))?;

    let (identity, from_address) = detail
        .summary
        .identity
        .as_ref()
        .and_then(|m| {
            identities
                .iter()
                .find(|i| i.id == m.identity_id)
                .map(|i| (i.clone(), m.address.clone()))
        })
        .or_else(|| {
            identities
                .iter()
                .find(|i| i.is_default)
                .or(identities.first())
                .map(|i| (i.clone(), i.email.replace("*@", "me@")))
        })
        .ok_or_else(|| {
            AppError::BadRequest("add a sender address for this account first".into())
        })?;

    let subj = if detail.summary.subject.is_empty() {
        "Read: (no subject)".into()
    } else if detail.summary.subject.to_lowercase().starts_with("read:") {
        detail.summary.subject.clone()
    } else {
        format!("Read: {}", detail.summary.subject)
    };
    let text = format!(
        "The message{} was displayed.\n\nThis is a read receipt generated by PeltyMail.",
        detail
            .message_id
            .as_deref()
            .map(|id| format!(" with Message-ID {id}"))
            .unwrap_or_default()
    );

    let send = SendInput {
        identity_id: identity.id,
        from_address: identity.email.starts_with("*@").then_some(from_address),
        to: vec![to.clone()],
        cc: vec![],
        bcc: vec![],
        subject: subj,
        text,
        html: None,
        in_reply_to: detail.message_id.clone(),
        references: detail
            .message_id
            .clone()
            .into_iter()
            .chain(detail.references.iter().cloned())
            .collect(),
        reply: None,
        attachments: vec![],
        send_at: None,
        draft_id: None,
        mime_content_type: None,
        mime_body: None,
        remind_days: None,
        smime_sign: false,
        smime_encrypt: false,
    };
    outbox::deliver(&state, user.id, &send).await?;
    state.set_setting(&key, "sent").await?;
    Ok(Json(json!({"ok": true, "status": "sent", "to": to})))
}

// --------------------------------------------------------------- export

pub async fn raw_message(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path((id, uid)): Path<(i32, u32)>,
    Query(q): Query<FolderQ>,
) -> AppResult<Response> {
    let acc = owned_account(&state, user.id, id).await?;
    let (raw, _, _) = load_raw(&state, &acc, q.folder.as_deref().unwrap_or("INBOX"), uid).await?;
    let subject = mail_parser::MessageParser::default()
        .parse(&raw)
        .and_then(|m| m.subject().map(str::to_string))
        .unwrap_or_else(|| format!("message-{uid}"));
    Ok(download(raw, "message/rfc822", &format!("{subject}.eml")))
}

/// mboxrd: "From " lines in bodies get a leading '>' (and existing ">From " one more).
pub fn mbox_entry(raw: &[u8], from: &str, date: chrono::DateTime<chrono::Utc>) -> Vec<u8> {
    let mut out = format!(
        "From {} {}\n",
        if from.is_empty() {
            "MAILER-DAEMON"
        } else {
            from
        },
        date.format("%a %b %e %H:%M:%S %Y")
    )
    .into_bytes();
    let text = raw.split(|b| *b == b'\n');
    for line in text {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let stripped: &[u8] = {
            let mut i = 0;
            while i < line.len() && line[i] == b'>' {
                i += 1;
            }
            &line[i..]
        };
        if stripped.starts_with(b"From ") {
            out.push(b'>');
        }
        out.extend_from_slice(line);
        out.push(b'\n');
    }
    if !out.ends_with(b"\n\n") {
        out.push(b'\n');
    }
    out
}

pub fn split_mbox(data: &[u8]) -> Vec<Vec<u8>> {
    let mut out: Vec<Vec<u8>> = vec![];
    let mut cur: Option<Vec<u8>> = None;
    let mut prev_blank = true;
    for line in data.split(|b| *b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.starts_with(b"From ") && prev_blank {
            if let Some(m) = cur.take() {
                out.push(m);
            }
            cur = Some(vec![]);
            prev_blank = false;
            continue;
        }
        if let Some(m) = cur.as_mut() {
            let mut l = line;
            let quoted = {
                let mut i = 0;
                while i < l.len() && l[i] == b'>' {
                    i += 1;
                }
                i > 0 && l[i..].starts_with(b"From ")
            };
            if quoted {
                l = &l[1..];
            }
            m.extend_from_slice(l);
            m.extend_from_slice(b"\r\n");
        }
        prev_blank = line.is_empty();
    }
    if let Some(m) = cur {
        out.push(m);
    }
    for m in out.iter_mut() {
        while m.ends_with(b"\r\n\r\n") {
            m.truncate(m.len() - 2);
        }
    }
    out.retain(|m| !m.is_empty());
    out
}

pub async fn export_mbox(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
    Query(q): Query<FolderQ>,
) -> AppResult<Response> {
    let acc = owned_account(&state, user.id, id).await?;
    let folder = q.folder.unwrap_or_else(|| "INBOX".into());
    if crate::mail::is_jmap(&acc) {
        let (tx, rx) = tokio::sync::mpsc::channel::<Result<Vec<u8>, std::io::Error>>(4);
        let (st, a, f) = (state.clone(), acc.clone(), folder.clone());
        tokio::spawn(async move {
            let mut pos = 0;
            loop {
                match crate::jmap::export_page(&st, &a, &f, pos).await {
                    Ok((items, more)) => {
                        pos += items.len() as u32;
                        for (raw, date, from) in items {
                            let d = date
                                .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
                                .unwrap_or_else(chrono::Utc::now);
                            if tx.send(Ok(mbox_entry(&raw, &from, d))).await.is_err() {
                                return;
                            }
                        }
                        if !more {
                            return;
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(Err(std::io::Error::other(e.to_string()))).await;
                        return;
                    }
                }
            }
        });
        let mut res = download(
            vec![],
            "application/mbox",
            &format!("{}-{}.mbox", acc.email, folder.replace('/', "-")),
        );
        *res.body_mut() = Body::from_stream(tokio_stream::wrappers::ReceiverStream::new(rx));
        return Ok(res);
    }
    let mut sess = open(&state, &acc).await?;
    let mb = imap::select(&mut sess, &folder).await?;
    let total = mb.exists;
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<Vec<u8>, std::io::Error>>(4);
    tokio::spawn(async move {
        let mut start = 1u32;
        while start <= total {
            let end = (start + 99).min(total);
            let batch: Result<Vec<_>, _> = match sess
                .fetch(format!("{start}:{end}"), "(INTERNALDATE BODY.PEEK[])")
                .await
            {
                Ok(s) => s.try_collect().await,
                Err(e) => Err(e),
            };
            let Ok(batch) = batch else {
                let _ = tx
                    .send(Err(std::io::Error::other("mail server stopped answering")))
                    .await;
                return;
            };
            for f in batch {
                let Some(body) = f.body() else { continue };
                let from = mail_parser::MessageParser::default()
                    .parse_headers(body)
                    .and_then(|m| {
                        m.from()
                            .and_then(|a| a.first())
                            .and_then(|a| a.address().map(str::to_string))
                    })
                    .unwrap_or_default();
                let date = f
                    .internal_date()
                    .map(|d| d.with_timezone(&chrono::Utc))
                    .unwrap_or_else(chrono::Utc::now);
                if tx.send(Ok(mbox_entry(body, &from, date))).await.is_err() {
                    return;
                }
            }
            start = end + 1;
        }
        imap::logout(sess).await;
    });
    let stream = tokio_stream::wrappers::ReceiverStream::new(rx);
    let name = format!("{}-{}.mbox", acc.email, folder.replace('/', "-"));
    let mut res = download(vec![], "application/mbox", &name);
    *res.body_mut() = Body::from_stream(stream);
    Ok(res)
}

// --------------------------------------------------------------- import

pub async fn import(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
    Query(q): Query<FolderQ>,
    body: Bytes,
) -> AppResult<Json<Value>> {
    let acc = owned_account(&state, user.id, id).await?;
    let folder = q.folder.unwrap_or_else(|| "INBOX".into());
    let messages = if body.starts_with(b"From ") {
        split_mbox(&body)
    } else {
        vec![body.to_vec()]
    };
    let looks_like_mail = |m: &[u8]| {
        mail_parser::MessageParser::default()
            .parse_headers(m)
            .is_some_and(|p| {
                p.from().is_some()
                    || p.subject().is_some()
                    || p.message_id().is_some()
                    || p.date().is_some()
            })
    };
    if messages.is_empty() || !messages.iter().take(3).all(|m| looks_like_mail(m)) {
        return Err(AppError::BadRequest(
            "that doesn't look like an .eml or .mbox file".into(),
        ));
    }
    if crate::mail::is_jmap(&acc) {
        let mut ok = 0;
        for m in &messages {
            let date = mail_parser::MessageParser::default()
                .parse_headers(m)
                .and_then(|p| p.date().map(|d| d.to_timestamp()));
            match crate::jmap::import(&state, &acc, &folder, m.clone(), &["$seen"], date).await {
                Ok(_) => ok += 1,
                Err(e) => tracing::warn!("import into {folder}: {e}"),
            }
        }
        state.events.send(
            user.id,
            json!({"type": "mailbox_changed", "account_id": acc.id, "folder": folder}),
        );
        return Ok(Json(
            json!({"imported": ok, "total": messages.len(), "folder": folder}),
        ));
    }
    let mut sess = open(&state, &acc).await?;
    let existing: Vec<String> = imap::list_folders(&mut sess)
        .await?
        .into_iter()
        .map(|f| f.path)
        .collect();
    if !existing.contains(&folder) {
        sess.create(&folder).await?;
        let _ = sess.subscribe(&folder).await;
    }
    let mut ok = 0usize;
    for m in &messages {
        let date = mail_parser::MessageParser::default()
            .parse_headers(m)
            .and_then(|p| p.date().map(|d| d.to_timestamp()))
            .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
            .map(|d| d.format("\"%d-%b-%Y %H:%M:%S +0000\"").to_string());
        match tokio::time::timeout(
            std::time::Duration::from_secs(30),
            sess.append(&folder, Some("(\\Seen)"), date.as_deref(), m),
        )
        .await
        {
            Ok(Ok(())) => ok += 1,
            Ok(Err(e)) => tracing::warn!("import into {folder}: {e}"),
            Err(_) => {
                return Err(AppError::upstream(
                    "the mail server stopped answering during the import",
                ));
            }
        }
    }
    imap::logout(sess).await;
    state.events.send(
        user.id,
        json!({"type": "mailbox_changed", "account_id": acc.id, "folder": folder}),
    );
    Ok(Json(
        json!({"imported": ok, "total": messages.len(), "folder": folder}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mbox_roundtrip() {
        let a = b"From: a@x.com\r\nSubject: one\r\n\r\nhello\r\nFrom the start\r\n>From quoted\r\n"
            .to_vec();
        let b = b"From: b@x.com\r\nSubject: two\r\n\r\nbye\r\n".to_vec();
        let now = chrono::Utc::now();
        let mut mbox = mbox_entry(&a, "a@x.com", now);
        mbox.extend(mbox_entry(&b, "b@x.com", now));
        let s = String::from_utf8_lossy(&mbox);
        assert!(s.contains("\n>From the start\n"));
        assert!(s.contains("\n>>From quoted\n"));
        let back = split_mbox(&mbox);
        assert_eq!(back.len(), 2);
        assert_eq!(back[0], a);
        assert_eq!(back[1], b);
    }
}
