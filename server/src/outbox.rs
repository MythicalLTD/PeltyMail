//! Outgoing mail: building messages, undo-send / scheduled send (the outbox), drafts saved
//! to the IMAP Drafts folder, and the background scheduler that also wakes snoozed mail.

use std::{sync::LazyLock, time::Duration};

use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::Utc;
use futures::TryStreamExt;
use lettre::{
    Address, Message,
    address::Envelope,
    message::{
        Attachment as LAttachment, Body, Mailbox, MultiPart, SinglePart,
        header::{ContentDisposition, ContentTransferEncoding, ContentType},
    },
};
use regex::{Captures, Regex};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, IntoActiveModel, QueryFilter,
    QueryOrder, sea_query::Expr,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    entities::{
        Account, Contact, Identity, Outbox, Snooze, account, contact, identity, outbox, snooze,
    },
    error::{AppError, AppResult},
    mail::{
        self,
        identity::{is_wildcard, matches},
        imap::{self, quote},
        smtp,
    },
    routes::smime,
    state::AppState,
};

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct AttachmentIn {
    pub filename: String,
    pub content_type: Option<String>,
    /// base64
    pub data: String,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct ReplyRef {
    pub account_id: i32,
    pub folder: String,
    pub uid: u32,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct SendInput {
    pub identity_id: i32,
    /// Required for wildcard identities (`*@domain`): the exact address to send from.
    pub from_address: Option<String>,
    #[serde(default)]
    pub to: Vec<String>,
    #[serde(default)]
    pub cc: Vec<String>,
    #[serde(default)]
    pub bcc: Vec<String>,
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub text: String,
    pub html: Option<String>,
    pub in_reply_to: Option<String>,
    #[serde(default)]
    pub references: Vec<String>,
    pub reply: Option<ReplyRef>,
    #[serde(default)]
    pub attachments: Vec<AttachmentIn>,
    /// Unix seconds: send later instead of now.
    pub send_at: Option<i64>,
    /// Draft this message was composed from (deleted after sending).
    pub draft_id: Option<String>,
    /// PGP/MIME: full Content-Type (incl. boundary) for a custom body subtree.
    #[serde(default)]
    pub mime_content_type: Option<String>,
    /// PGP/MIME: body bytes matching `mime_content_type` (multipart parts).
    #[serde(default)]
    pub mime_body: Option<String>,
    /// Remind the sender when nobody answered after this many days.
    #[serde(default)]
    pub remind_days: Option<u16>,
    #[serde(default)]
    pub smime_sign: bool,
    #[serde(default)]
    pub smime_encrypt: bool,
}

/// Signatures are plain text, or HTML when they were made with the editor.
pub fn is_rich(signature: &str) -> bool {
    static RICH: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^\s*<(p|div|table|img|ul|ol|h[1-6]|blockquote)[\s>]").unwrap());
    RICH.is_match(signature)
}

/// Text and HTML. Pictures in the HTML (data: URLs) become parts of the message, because
/// Gmail and Outlook do not show data: URLs.
fn html_part(text: &str, source: &str) -> MultiPart {
    static PICTURE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)(<img\b[^>]*?\ssrc=")data:image/(png|jpeg|gif|webp);base64,([a-z0-9+/=\s]+)""#).unwrap()
    });
    let mut pictures: Vec<(String, &str, SinglePart)> = vec![];
    let html = PICTURE.replace_all(source, |c: &Captures| {
        let (all, start, kind, data) = (&c[0], &c[1], c[2].to_lowercase(), &source[c.get(3).unwrap().range()]);
        // the same picture twice is sent once
        if let Some((cid, ..)) = pictures.iter().find(|p| p.1 == data) {
            return format!("{start}cid:{cid}\"");
        }
        let clean: String = data.split_whitespace().collect();
        let (Ok(bytes), Ok(ct)) = (STANDARD.decode(clean), ContentType::parse(&format!("image/{kind}"))) else {
            return all.to_string();
        };
        let cid = format!("{}@peltymail", uuid::Uuid::new_v4().simple());
        let name = format!("image{}.{}", pictures.len() + 1, if kind == "jpeg" { "jpg" } else { &kind });
        let part = LAttachment::new_inline_with_name(cid.clone(), name).body(bytes, ct);
        let start = format!("{start}cid:{cid}\"");
        pictures.push((cid, data, part));
        start
    });
    if pictures.is_empty() {
        return MultiPart::alternative_plain_html(text.to_string(), html.into_owned());
    }
    let related = MultiPart::related().singlepart(SinglePart::html(html.into_owned()));
    let related = pictures.into_iter().fold(related, |r, (_, _, p)| r.singlepart(p));
    MultiPart::alternative().singlepart(SinglePart::plain(text.to_string())).multipart(related)
}

enum Part {
    Single(SinglePart),
    Multi(MultiPart),
}

pub struct Built {
    pub account: account::Model,
    pub message: Message,
    pub from: String,
}

fn parse_mailbox(s: &str) -> AppResult<Mailbox> {
    let cleaned = s
        .trim()
        .trim_matches(|c: char| c == ',' || c == ';' || c.is_whitespace());
    cleaned
        .parse::<Mailbox>()
        .map_err(|_| AppError::bad(format!("invalid recipient '{cleaned}'")))
}

fn wrap_id(id: &str) -> String {
    let id = id.trim();
    if id.starts_with('<') {
        id.to_string()
    } else {
        format!("<{id}>")
    }
}

pub async fn owned_identity(
    state: &AppState,
    user_id: i32,
    id: i32,
) -> AppResult<(identity::Model, account::Model)> {
    let ident = Identity::find_by_id(id)
        .one(&state.db)
        .await?
        .ok_or_else(|| AppError::bad("unknown sender identity"))?;
    // Owner identities: identity.user_id matches caller.
    if ident.user_id == user_id {
        let acc = Account::find_by_id(ident.account_id)
            .one(&state.db)
            .await?
            .filter(|a| a.user_id == user_id)
            .ok_or(AppError::NotFound)?;
        return Ok((ident, acc));
    }
    // Shared mailbox send: use an identity belonging to the mailbox owner when can_send.
    let access = crate::routes::accounts::accessible_account(state, user_id, ident.account_id).await?;
    access.require_send()?;
    if !access.shared {
        return Err(AppError::bad("unknown sender identity"));
    }
    Ok((ident, access.account))
}

/// Builds the RFC 5322 message. `draft` relaxes validation (no recipients needed).
pub async fn build(
    state: &AppState,
    user_id: i32,
    input: &SendInput,
    draft: bool,
) -> AppResult<Built> {
    let (ident, acc) = owned_identity(state, user_id, input.identity_id).await?;
    if !draft && !ident.can_send {
        return Err(AppError::bad("this address is receive-only"));
    }
    let from_addr = if is_wildcard(&ident.email) {
        match input
            .from_address
            .as_deref()
            .map(|s| s.trim().to_lowercase())
            .filter(|s| !s.is_empty() && !s.starts_with('@'))
        {
            Some(a) => {
                if !matches(&ident.email, &a) {
                    return Err(AppError::bad(format!(
                        "{a} does not belong to {}",
                        ident.email
                    )));
                }
                a
            }
            None if draft => acc.email.clone(),
            None => return Err(AppError::bad("choose the address to send from")),
        }
    } else {
        ident.email.clone()
    };
    if !draft && input.to.is_empty() && input.cc.is_empty() && input.bcc.is_empty() {
        return Err(AppError::bad("add at least one recipient"));
    }
    let from_parsed: Address = from_addr
        .parse()
        .map_err(|_| AppError::bad("invalid sender address"))?;
    let from = Mailbox::new(
        Some(ident.name.clone()).filter(|n| !n.is_empty()),
        from_parsed.clone(),
    );
    let mut b = Message::builder()
        .from(from)
        .subject(input.subject.trim())
        .date_now();
    for t in input.to.iter().filter(|t| !t.trim().is_empty()) {
        b = b.to(parse_mailbox(t)?);
    }
    for t in input.cc.iter().filter(|t| !t.trim().is_empty()) {
        b = b.cc(parse_mailbox(t)?);
    }
    if !draft {
        for t in input.bcc.iter().filter(|t| !t.trim().is_empty()) {
            b = b.bcc(parse_mailbox(t)?);
        }
    }
    if let Some(rt) = ident.reply_to.as_deref() {
        b = b.reply_to(parse_mailbox(rt)?);
    }
    if let Some(irt) = input.in_reply_to.as_deref().filter(|s| !s.is_empty()) {
        b = b.in_reply_to(wrap_id(irt));
    }
    if !input.references.is_empty() {
        b = b.references(
            input
                .references
                .iter()
                .map(|r| wrap_id(r))
                .collect::<Vec<_>>()
                .join(" "),
        );
    }
    let domain = from_addr
        .split('@')
        .nth(1)
        .unwrap_or("localhost")
        .to_string();
    b = b.message_id(Some(format!("<{}@{}>", uuid::Uuid::new_v4(), domain)));
    b = b.user_agent(format!("PeltyMail/{}", env!("CARGO_PKG_VERSION")));
    if draft {
        b = b.envelope(
            Envelope::new(Some(from_parsed.clone()), vec![from_parsed])
                .map_err(|e| AppError::bad(e.to_string()))?,
        );
    }

    let mime_ct = input
        .mime_content_type
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let mime_body = input
        .mime_body
        .as_deref()
        .map(str::trim_start)
        .filter(|s| !s.is_empty());

    let message = if let (Some(ct), Some(body)) = (mime_ct, mime_body) {
        // PGP/MIME (or other client-built MIME): Content-Type carries the boundary.
        let parsed = ContentType::parse(ct)
            .map_err(|e| AppError::bad(format!("invalid mime_content_type: {e}")))?;
        if input.smime_sign || input.smime_encrypt {
            return Err(AppError::bad("use either PGP or S/MIME, not both"));
        }
        b.singlepart(
            SinglePart::builder()
                .header(parsed)
                .body(body.as_bytes().to_vec()),
        )
    } else {
        let has_html = input.html.as_deref().is_some_and(|h| !h.trim().is_empty());
        let body_part = || match input.html.as_deref().filter(|h| !h.trim().is_empty()) {
            Some(html) => html_part(&input.text, html),
            None => MultiPart::mixed().singlepart(SinglePart::plain(input.text.clone())),
        };
        let part = if input.attachments.is_empty() {
            if has_html {
                Part::Multi(body_part())
            } else {
                Part::Single(SinglePart::plain(input.text.clone()))
            }
        } else {
            let mut mixed = MultiPart::mixed().multipart(body_part());
            for a in &input.attachments {
                let data = STANDARD
                    .decode(a.data.split(',').next_back().unwrap_or(""))
                    .map_err(|_| {
                        AppError::bad(format!("attachment {} is not valid base64", a.filename))
                    })?;
                let ct = a
                    .content_type
                    .as_deref()
                    .and_then(|c| ContentType::parse(c).ok())
                    .unwrap_or_else(|| ContentType::parse("application/octet-stream").unwrap());
                mixed = mixed.singlepart(LAttachment::new(a.filename.clone()).body(data, ct));
            }
            Part::Multi(mixed)
        };
        if input.smime_encrypt || (input.smime_sign && !draft) {
            if input.smime_encrypt && !draft && input.bcc.iter().any(|t| !t.trim().is_empty()) {
                return Err(AppError::bad(
                    "An encrypted message shows for whom it was encrypted, so it cannot have Bcc recipients",
                ));
            }
            let mut to = vec![];
            if !draft {
                for t in input.to.iter().chain(&input.cc).filter(|t| !t.trim().is_empty()) {
                    to.push(parse_mailbox(t)?.email.to_string());
                }
            }
            let entity = match &part {
                Part::Single(p) => p.formatted(),
                Part::Multi(p) => p.formatted(),
            };
            let how = smime::Protect {
                from: &from_addr,
                to: smime::bare(to.into_iter()),
                sign: input.smime_sign,
                encrypt: input.smime_encrypt,
                draft,
            };
            let done = smime::protect(state, user_id, entity, how).await?;
            let ct = ContentType::parse(&done.content_type).map_err(|e| AppError::Internal(e.into()))?;
            let single = SinglePart::builder().header(ct);
            if input.smime_encrypt {
                let body = Body::new_with_encoding(done.body, ContentTransferEncoding::Base64)
                    .map_err(|_| AppError::bad("cannot build message"))?;
                b.singlepart(single.header(ContentDisposition::attachment("smime.p7m")).body(body))
            } else {
                // exactly these bytes were signed
                b.singlepart(single.body(Body::dangerous_pre_encoded(done.body, ContentTransferEncoding::SevenBit)))
            }
        } else {
            match part {
                Part::Single(p) => b.singlepart(p),
                Part::Multi(p) => b.multipart(p),
            }
        }
    }
    .map_err(|e| AppError::bad(format!("cannot build message: {e}")))?;
    Ok(Built {
        account: acc,
        message,
        from: from_addr,
    })
}

/// Answers a message with a few words, the way the composer would. Goes through the outbox, so
/// a failure is reported and the text is kept.
pub async fn quick_reply(
    state: &AppState,
    user_id: i32,
    account_id: i32,
    folder: &str,
    uid: u32,
    text: &str,
) -> AppResult<()> {
    let text = text.trim();
    if text.is_empty() {
        return Err(AppError::bad("the reply is empty"));
    }
    let access = crate::routes::accounts::accessible_account(state, user_id, account_id).await?;
    access.require_send()?;
    let acc = access.account;
    let identities = Identity::find().filter(identity::Column::AccountId.eq(acc.id)).all(&state.db).await?;
    let (raw, flags, date) = crate::routes::mail::load_raw(state, &acc, folder, uid).await?;
    let (raw, protection) = smime::open(state, user_id, raw, date).await?;
    let known = identities.clone();
    let mut m = tokio::task::spawn_blocking(move || mail::parse::detail(uid, &raw, flags, date, &known))
        .await
        .map_err(|e| AppError::Internal(e.into()))?
        .ok_or_else(|| AppError::upstream("could not parse this message"))?;
    m.smime = protection;
    let input = reply_to(&m, &identities, account_id, folder, text)?;
    enqueue(state, user_id, &input, Utc::now().timestamp()).await?;
    let read = crate::routes::mail::ActionInput {
        folder: folder.to_string(),
        uids: vec![uid],
        action: "read".into(),
        to: None,
    };
    if let Err(e) = crate::routes::mail::run_action(state, user_id, account_id, read).await {
        tracing::info!("answered, but not marked as read: {e}");
    }
    Ok(())
}

fn reply_to(
    m: &mail::parse::Detail,
    identities: &[identity::Model],
    account_id: i32,
    folder: &str,
    text: &str,
) -> AppResult<SendInput> {
    let full = |a: &mail::parse::Addr| match a.name.as_deref().filter(|n| !n.is_empty()) {
        Some(n) => format!("\"{}\" <{}>", n.replace(['"', '\\'], ""), a.address),
        None => a.address.clone(),
    };
    let to: Vec<String> = if m.reply_to.is_empty() {
        m.summary.from.iter().map(full).collect()
    } else {
        m.reply_to.iter().map(full).collect()
    };

    // from the address it was sent to, else from the account's main one
    let hit = m.summary.identity.as_ref();
    let ident = hit
        .and_then(|h| identities.iter().find(|i| i.id == h.identity_id && i.can_send))
        .or_else(|| {
            let mut own: Vec<_> = identities.iter().filter(|i| i.can_send && !is_wildcard(&i.email)).collect();
            own.sort_by_key(|i| !i.is_default);
            own.first().copied()
        })
        .ok_or_else(|| AppError::bad("this account has no address to send from"))?;
    let from_address = hit.filter(|_| is_wildcard(&ident.email)).map(|h| h.address.clone());

    let subject = m.summary.subject.trim();
    let subject = if subject.to_lowercase().starts_with("re:") { subject.to_string() } else { format!("Re: {subject}") };
    let who = m.summary.from.as_ref().map_or_else(|| "someone".into(), full);
    let day = chrono::DateTime::from_timestamp(m.summary.date, 0).unwrap_or_default().format("%-d %B %Y");
    let intro = format!("On {day}, {who} wrote:");
    let old = m.text.as_deref().unwrap_or_default().trim_end();
    let signature = ident.signature.as_deref().map(str::trim).filter(|s| !s.is_empty());

    let esc = |t: &str| {
        t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\n', "<br>")
    };
    let quoted: String = old.lines().map(|l| format!("> {l}\n")).collect();
    let mut plain = format!("{text}\n\n{intro}\n{quoted}");
    let mut html = format!("<p>{}</p><p>{}</p><blockquote><p>{}</p></blockquote>", esc(text), esc(&intro), esc(old));
    if let Some(s) = signature {
        if is_rich(s) {
            plain.push_str(&format!("\n-- \n{}", crate::todo::remote::html_to_text(s)));
            html.push_str(&format!("<p>--</p>{s}"));
        } else {
            plain.push_str(&format!("\n-- \n{s}"));
            html.push_str(&format!("<p>--<br>{}</p>", esc(s)));
        }
    }
    let mut references = m.references.clone();
    references.extend(m.message_id.clone());
    Ok(SendInput {
        identity_id: ident.id,
        from_address,
        to,
        cc: vec![],
        bcc: vec![],
        subject,
        text: plain,
        html: Some(html),
        in_reply_to: m.message_id.clone(),
        references,
        reply: Some(ReplyRef { account_id, folder: folder.to_string(), uid: m.summary.uid }),
        attachments: vec![],
        send_at: None,
        draft_id: None,
        mime_content_type: None,
        mime_body: None,
        remind_days: None,
        // what was secret stays secret
        smime_sign: m.smime.as_ref().is_some_and(|s| s.encrypted),
        smime_encrypt: m.smime.as_ref().is_some_and(|s| s.encrypted),
    })
}

/// Sends right now and does the bookkeeping (Sent copy, \Answered, draft cleanup, contacts).
pub async fn deliver(state: &AppState, user_id: i32, input: &SendInput) -> AppResult<String> {
    let built = build(state, user_id, input, false).await?;
    let mut raw = built.message.formatted();
    // Opt-in MDN: prepend so we avoid lettre's unstructured Header trait friction.
    if crate::routes::compose::user_prefs(state, user_id)
        .await
        .request_read_receipt
    {
        let mut prefixed =
            format!("Disposition-Notification-To: <{}>\r\n", built.from).into_bytes();
        prefixed.extend_from_slice(&raw);
        raw = prefixed;
    }
    if mail::is_ews(&built.account) {
        // Lettre strips Bcc from formatted MIME. Exchange accepts the blind
        // delivery addresses separately from the visible message headers.
        let bcc = input.bcc.iter().filter(|s| !s.trim().is_empty())
            .map(|s| parse_mailbox(s).map(|m| m.email.to_string())).collect::<AppResult<Vec<_>>>()?;
        mail::ews_mail::send(state, &built.account, &raw, &bcc).await?;
    } else if mail::is_jmap(&built.account) {
        crate::jmap::send_raw(state, &built.account, &built.message, &raw).await?;
    } else {
        smtp::send_raw(
            &mail::smtp_settings(state, &built.account).await?,
            built.message.envelope(),
            &raw,
        )
        .await?;
    }
    learn_contacts(state, user_id, input).await;
    if let Some(id) = built.message.headers().get_raw("Message-ID")
        && let Err(e) = crate::followup::remember(state, user_id, &built.account, input, id).await
    {
        tracing::warn!("no reminder for this message: {e}");
    }
    let st = state.clone();
    let acc = built.account.clone();
    let reply = input.reply.clone();
    let draft = input.draft_id.clone();
    tokio::spawn(async move {
        if let Err(e) = after_send(&st, user_id, &acc, raw, reply, draft).await {
            tracing::warn!("post-send bookkeeping failed: {e}");
        }
    });
    Ok(built.from)
}

async fn after_send(
    state: &AppState,
    user_id: i32,
    acc: &account::Model,
    raw: Vec<u8>,
    reply: Option<ReplyRef>,
    draft: Option<String>,
) -> AppResult<()> {
    if mail::is_jmap(acc) || mail::is_ews(acc) {
        if let Some(d) = draft {
            let _ = delete_draft(state, acc, &d).await;
        }
        state.events.send(
            user_id,
            json!({"type": "mailbox_changed", "account_id": acc.id}),
        );
        return Ok(());
    }
    let mut sess = mail::connect_imap(state, acc).await?;
    // Gmail and Microsoft 365 store messages sent over SMTP in Sent automatically.
    if !mail::is_oauth(acc) {
        if let Some(sent) = imap::find_special(&mut sess, "sent").await? {
            sess.append(&sent, Some("(\\Seen)"), None, &raw).await?;
        }
    }
    if let Some(r) = reply.filter(|r| r.account_id == acc.id) {
        imap::select(&mut sess, &r.folder).await?;
        let s = sess
            .uid_store(r.uid.to_string(), "+FLAGS.SILENT (\\Answered)")
            .await?;
        let _: Vec<_> = s.try_collect().await?;
    }
    if let Some(d) = draft {
        let _ = remove_draft_in(&mut sess, &d).await;
    }
    imap::logout(sess).await;
    state.events.send(
        user_id,
        json!({"type": "mailbox_changed", "account_id": acc.id}),
    );
    Ok(())
}

// ------------------------------------------------------------------ contacts

pub async fn learn_contacts(state: &AppState, user_id: i32, input: &SendInput) {
    let now = Utc::now().timestamp();
    for raw in input.to.iter().chain(&input.cc).chain(&input.bcc) {
        let Ok(mb) = raw.trim().parse::<Mailbox>() else {
            continue;
        };
        let email = mb.email.to_string().to_lowercase();
        // leaving a mailing list by mail makes nobody a contact
        if email.split('@').next().is_some_and(|l| l.contains("unsub")) {
            continue;
        }
        let name = mb.name.clone().filter(|n| !n.trim().is_empty());
        let existing = Contact::find()
            .filter(contact::Column::UserId.eq(user_id))
            .filter(contact::Column::Email.eq(&email))
            .one(&state.db)
            .await;
        let res = match existing {
            Ok(Some(c)) => {
                let times = c.times + 1;
                let keep_name = c.name.clone();
                let mut am = c.into_active_model();
                am.times = Set(times);
                am.last_used = Set(now);
                if keep_name.is_none() && name.is_some() {
                    am.name = Set(name.clone());
                }
                am.update(&state.db).await.map(|_| ())
            }
            Ok(None) => contact::ActiveModel {
                user_id: Set(user_id),
                email: Set(email.clone()),
                name: Set(name.clone()),
                times: Set(1),
                last_used: Set(now),
                ..Default::default()
            }
            .insert(&state.db)
            .await
            .map(|_| ()),
            Err(e) => Err(e),
        };
        if let Err(e) = res {
            tracing::debug!("contact learning failed: {e}");
        }
    }
}

// --------------------------------------------------------------------- outbox

pub async fn enqueue(
    state: &AppState,
    user_id: i32,
    input: &SendInput,
    send_at: i64,
) -> AppResult<outbox::Model> {
    // validate now so the user sees errors immediately, not 10 seconds later
    let built = build(state, user_id, input, false).await?;
    let recipients = input
        .to
        .iter()
        .chain(&input.cc)
        .chain(&input.bcc)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    let payload = state
        .cipher
        .encrypt(&serde_json::to_string(input).map_err(|e| AppError::Internal(e.into()))?)?;
    // the message now lives in the outbox: remove its draft (Undo re-saves it from the composer)
    if let Some(d) = input.draft_id.clone() {
        let st = state.clone();
        let acc = built.account.clone();
        tokio::spawn(async move {
            if let Err(e) = delete_draft(&st, &acc, &d).await {
                tracing::debug!("could not remove draft {d}: {e}");
            }
            st.events.send(
                user_id,
                json!({"type": "mailbox_changed", "account_id": acc.id}),
            );
        });
    }
    Ok(outbox::ActiveModel {
        user_id: Set(user_id),
        account_id: Set(built.account.id),
        payload: Set(payload),
        send_at: Set(send_at),
        status: Set("pending".into()),
        error: Set(None),
        subject: Set(state
            .cipher
            .seal(&input.subject.chars().take(250).collect::<String>())?),
        recipients: Set(state
            .cipher
            .seal(&recipients.chars().take(250).collect::<String>())?),
        created_at: Set(Utc::now()),
        ..Default::default()
    }
    .insert(&state.db)
    .await?)
}

pub fn payload(state: &AppState, row: &outbox::Model) -> AppResult<SendInput> {
    let json = state.cipher.decrypt(&row.payload)?;
    serde_json::from_str(&json).map_err(|e| AppError::Internal(e.into()))
}

/// Runs forever: delivers due outbox messages and wakes snoozed mail.
pub fn spawn_scheduler(state: AppState) {
    tokio::spawn(async move {
        // messages interrupted by a crash/restart go back to the queue
        let _ = Outbox::update_many()
            .col_expr(outbox::Column::Status, Expr::value("pending"))
            .filter(outbox::Column::Status.eq("sending"))
            .exec(&state.db)
            .await;
        let mut tick: u64 = 0;
        loop {
            if let Err(e) = run_outbox(&state).await {
                tracing::warn!("outbox: {e}");
            }
            if tick % 10 == 0 {
                if let Err(e) = wake_snoozed(&state).await {
                    tracing::warn!("snooze: {e}");
                }
                if let Err(e) = crate::followup::run_due(&state).await {
                    tracing::warn!("reply reminders: {e}");
                }
            }
            tick += 1;
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    });
}

async fn run_outbox(state: &AppState) -> AppResult<()> {
    let now = Utc::now().timestamp();
    let due = Outbox::find()
        .filter(outbox::Column::Status.eq("pending"))
        .filter(outbox::Column::SendAt.lte(now))
        .order_by_asc(outbox::Column::SendAt)
        .all(&state.db)
        .await?;
    for row in due {
        // claim it (another instance or an "undo" may have raced us)
        let claimed = Outbox::update_many()
            .col_expr(outbox::Column::Status, Expr::value("sending"))
            .filter(outbox::Column::Id.eq(row.id))
            .filter(outbox::Column::Status.eq("pending"))
            .exec(&state.db)
            .await?;
        if claimed.rows_affected == 0 {
            continue;
        }
        let result = match payload(state, &row) {
            Ok(input) => deliver(state, row.user_id, &input).await,
            Err(e) => Err(e),
        };
        match result {
            Ok(from) => {
                Outbox::delete_by_id(row.id).exec(&state.db).await?;
                state.events.send(
                    row.user_id,
                    json!({"type": "outbox_changed", "sent": row.id, "from": from}),
                );
            }
            Err(e) => {
                tracing::warn!("outbox {}: send failed: {e}", row.id);
                let mut am = row.clone().into_active_model();
                am.status = Set("failed".into());
                am.error = Set(Some(e.to_string()));
                am.update(&state.db).await?;
                state.events.send(
                    row.user_id,
                    json!({"type": "outbox_changed", "failed": row.id}),
                );
                state
                    .push
                    .notify_user(
                        &state.db,
                        row.user_id,
                        &json!({"title": "Message not sent", "body": format!("{}: {e}", state.cipher.open(&row.subject).unwrap_or_else(|_| "(encrypted)".into())), "tag": format!("pm-outbox-{}", row.id), "url": "/outbox"}),
                    )
                    .await;
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------- drafts

const DRAFT_HEADER: &str = "X-PeltyMail-Draft";

/// Saves (replaces) a draft in the account's Drafts folder. Returns the draft id.
pub async fn save_draft(
    state: &AppState,
    user_id: i32,
    input: &SendInput,
) -> AppResult<(String, i32)> {
    let built = build(state, user_id, input, true).await?;
    let id = input
        .draft_id
        .clone()
        .filter(|d| d.len() <= 64 && d.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    if mail::is_ews(&built.account) {
        // half-typed addresses stay out: Exchange rejects them as recipients
        let bcc: Vec<String> = input.bcc.iter().filter_map(|s| Some(parse_mailbox(s).ok()?.email.to_string())).collect();
        mail::ews_mail::save_draft(state, &built.account, &id, &built.message.formatted(), &bcc).await?;
        state.events.send(user_id, json!({"type": "mailbox_changed", "account_id": built.account.id}));
        return Ok((id, built.account.id));
    }
    // extra headers keep the draft id and Bcc (which lettre leaves out of the formatted message)
    let mut raw = format!("{DRAFT_HEADER}: {id}\r\n").into_bytes();
    let bcc: Vec<&str> = input
        .bcc
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if !bcc.is_empty() {
        raw.extend(format!("Bcc: {}\r\n", bcc.join(", ")).into_bytes());
    }
    raw.extend(built.message.formatted());

    if mail::is_jmap(&built.account) {
        crate::jmap::save_draft(state, &built.account, &id, &raw).await?;
        return Ok((id, built.account.id));
    }
    let mut sess = mail::connect_imap(state, &built.account).await?;
    let folder = match imap::find_special(&mut sess, "drafts").await? {
        Some(f) => f,
        None => {
            let _ = sess.create("Drafts").await;
            "Drafts".to_string()
        }
    };
    imap::select(&mut sess, &folder).await?;
    remove_draft_in(&mut sess, &id).await?;
    sess.append(&folder, Some("(\\Draft \\Seen)"), None, &raw)
        .await?;
    imap::logout(sess).await;
    state.events.send(
        user_id,
        json!({"type": "mailbox_changed", "account_id": built.account.id, "folder": folder}),
    );
    Ok((id, built.account.id))
}

/// Deletes every copy of a draft (expects the Drafts folder or any folder to be selectable).
async fn remove_draft_in(sess: &mut imap::ImapSession, id: &str) -> AppResult<()> {
    let Some(folder) = imap::find_special(sess, "drafts").await? else {
        return Ok(());
    };
    imap::select(sess, &folder).await?;
    let uids = sess
        .uid_search(format!("HEADER {DRAFT_HEADER} {}", quote(id)))
        .await?;
    if uids.is_empty() {
        return Ok(());
    }
    let set = uids
        .iter()
        .map(|u| u.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let s = sess.uid_store(&set, "+FLAGS.SILENT (\\Deleted)").await?;
    let _: Vec<_> = s.try_collect().await?;
    let caps = sess.capabilities().await?;
    if caps.has_str("UIDPLUS") {
        let s = sess.uid_expunge(&set).await?;
        let _: Vec<_> = s.try_collect().await?;
    } else {
        let s = sess.expunge().await?;
        let _: Vec<_> = s.try_collect().await?;
    }
    Ok(())
}

pub async fn delete_draft(state: &AppState, acc: &account::Model, id: &str) -> AppResult<()> {
    if mail::is_jmap(acc) {
        return crate::jmap::delete_draft(state, acc, id).await;
    }
    if mail::is_ews(acc) {
        return mail::ews_mail::delete_draft(state, acc, id).await;
    }
    let mut sess = mail::connect_imap(state, acc).await?;
    remove_draft_in(&mut sess, id).await?;
    imap::logout(sess).await;
    Ok(())
}

// ---------------------------------------------------------------------- snooze

pub const SNOOZE_FOLDER: &str = "Snoozed";

async fn wake_snoozed(state: &AppState) -> AppResult<()> {
    let now = Utc::now().timestamp();
    let due = Snooze::find()
        .filter(snooze::Column::WakeAt.lte(now))
        .all(&state.db)
        .await?;
    for s in due {
        if let Err(e) = wake(state, &s).await {
            tracing::warn!("snooze {}: {e}", s.id);
            // give up after a day of failures
            if s.wake_at + 86_400 > now {
                continue;
            }
        }
        Snooze::delete_by_id(s.id).exec(&state.db).await?;
    }
    Ok(())
}

pub async fn wake(state: &AppState, s: &snooze::Model) -> AppResult<()> {
    let acc = Account::find_by_id(s.account_id)
        .one(&state.db)
        .await?
        .ok_or(AppError::NotFound)?;
    if mail::is_jmap(&acc) {
        crate::jmap::unsnooze(state, &acc, s).await?;
    } else {
        let mut sess = mail::connect_imap(state, &acc).await?;
        imap::select(&mut sess, SNOOZE_FOLDER).await?;
        let uids = sess
            .uid_search(format!("HEADER Message-ID {}", quote(&s.message_id)))
            .await?;
        if let Some(uid) = uids.into_iter().max() {
            let set = uid.to_string();
            let st = sess.uid_store(&set, "-FLAGS.SILENT (\\Seen)").await?;
            let _: Vec<_> = st.try_collect().await?;
            let caps = sess.capabilities().await?;
            if caps.has_str("MOVE") {
                sess.uid_mv(&set, &s.folder).await?;
            } else {
                sess.uid_copy(&set, &s.folder).await?;
                let st = sess.uid_store(&set, "+FLAGS.SILENT (\\Deleted)").await?;
                let _: Vec<_> = st.try_collect().await?;
                let st = sess.expunge().await?;
                let _: Vec<_> = st.try_collect().await?;
            }
        }
        imap::logout(sess).await;
    }
    state.events.send(
        s.user_id,
        json!({"type": "mailbox_changed", "account_id": s.account_id}),
    );
    state
        .push
        .notify_user(
            &state.db,
            s.user_id,
            &{
                let sender = state.cipher.open(&s.sender).unwrap_or_default();
                let subject = state.cipher.open(&s.subject).unwrap_or_default();
                json!({
                    "title": sender,
                    "body": format!("⏰ {}", if subject.is_empty() { "(no subject)" } else { &subject }),
                    "tag": format!("pm-snooze-{}", s.id),
                    "url": format!("/mail/{}/{}", s.account_id, s.folder),
                })
            },
        )
        .await;
    Ok(())
}
