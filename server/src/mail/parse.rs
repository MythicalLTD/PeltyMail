//! Turning raw RFC 5322 messages into API-friendly JSON, with safe HTML.

use std::{
    borrow::Cow,
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use base64::{Engine, engine::general_purpose::STANDARD};
use mail_parser::{AddressList, Message, MessageParser, MessagePart, PartKind, TextList};
use serde::{Deserialize, Serialize};

use super::identity::{self, IdentityMatch};
use crate::entities::identity as identity_entity;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Addr {
    pub name: Option<String>,
    pub address: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Summary {
    pub uid: u32,
    pub subject: String,
    pub from: Option<Addr>,
    pub to: Vec<Addr>,
    pub cc: Vec<Addr>,
    /// Unix timestamp (seconds).
    pub date: i64,
    pub seen: bool,
    pub flagged: bool,
    pub answered: bool,
    pub draft: bool,
    pub size: u32,
    pub has_attachments: bool,
    pub identity: Option<IdentityMatch>,
    /// First ~160 characters of the body for the message list (empty when not fetched).
    pub preview: String,
    /// Longer cleaned plaintext from the peeked body for FTS + rules (not sent to the list UI).
    #[serde(skip_serializing, default)]
    pub body_excerpt: String,
    pub message_id: Option<String>,
    /// Message-ID of the conversation's first message (for grouping).
    pub thread_root: Option<String>,
    /// How many messages of the same conversation this row stands for (list grouping).
    #[serde(skip_serializing_if = "is_one", default = "one")]
    pub thread_count: u32,
    /// Set in the unified inbox.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_id: Option<i32>,
    /// Folder the message lives in (thread view, unified inbox).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// List-Id header value when present (mailing lists / automation rules).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub list_id: Option<String>,
    /// Inbox tab for the reading user (`mail::category`), where it is known.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub category: Option<String>,
    /// Extra headers kept for automation matching (not shown in the list UI).
    #[serde(skip_serializing, default)]
    pub headers: HashMap<String, String>,
}

fn is_one(n: &u32) -> bool {
    *n == 1
}

fn one() -> u32 {
    1
}

#[derive(Serialize, Clone, Debug)]
pub struct Attachment {
    pub index: u32,
    pub filename: String,
    pub content_type: String,
    pub size: usize,
    pub inline: bool,
}

#[derive(Serialize, Debug)]
pub struct Detail {
    #[serde(flatten)]
    pub summary: Summary,
    pub reply_to: Vec<Addr>,
    pub message_id: Option<String>,
    pub in_reply_to: Option<String>,
    pub references: Vec<String>,
    pub text: Option<String>,
    /// Sanitized HTML fragment, safe to put in a sandboxed iframe.
    pub html: Option<String>,
    pub remote_images: usize,
    pub attachments: Vec<Attachment>,
    pub list_unsubscribe: Option<String>,
    /// The sender takes a one-click request (RFC 8058).
    pub list_unsubscribe_post: bool,
    pub bcc: Vec<Addr>,
    /// Set for drafts saved by PeltyMail (used to reopen them in the composer).
    pub draft_id: Option<String>,
    /// Calendar invitation carried by this message (text/calendar part).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub invite: Option<crate::calendar::Invite>,
    /// Your answer to the invite, if you're listed as an attendee.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub invite_status: Option<String>,
    /// Address that requested a read receipt (`Disposition-Notification-To`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disposition_notification_to: Option<String>,
    /// Your answer to the receipt request: `sent` or `ignored`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mdn_status: Option<String>,
    /// True when this message *is* a disposition-notification report (a receipt).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_read_receipt: bool,
    /// What the receiving server found out about the sender.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sender_check: Option<super::sender_check::SenderCheck>,
    /// Whether it was signed or encrypted with S/MIME. Everything else here is already decrypted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub smime: Option<crate::smime::Info>,
}

#[derive(Default)]
pub struct Flags {
    pub seen: bool,
    pub flagged: bool,
    pub answered: bool,
    pub draft: bool,
}

impl Flags {
    pub fn from_imap<'a>(flags: impl Iterator<Item = async_imap::types::Flag<'a>>) -> Self {
        use async_imap::types::Flag;
        let mut f = Flags {
            seen: false,
            flagged: false,
            answered: false,
            draft: false,
        };
        for flag in flags {
            match flag {
                Flag::Seen => f.seen = true,
                Flag::Flagged => f.flagged = true,
                Flag::Answered => f.answered = true,
                Flag::Draft => f.draft = true,
                _ => {}
            }
        }
        f
    }
}

fn addrs(a: Option<AddressList<'_>>) -> Vec<Addr> {
    a.map(|list| {
        list.mailboxes()
            .filter_map(|x| {
                let address = x.address()?.trim().to_string();
                if address.is_empty() {
                    return None;
                }
                Some(Addr {
                    name: x
                        .name()
                        .map(|n| n.trim().to_string())
                        .filter(|n| !n.is_empty()),
                    address,
                })
            })
            .collect()
    })
    .unwrap_or_default()
}

/// Collects every header value with the given name directly from raw header bytes,
/// so repeated headers like `Delivered-To` are all seen.
pub fn raw_header_values(raw: &[u8], name: &str) -> Vec<String> {
    let text = String::from_utf8_lossy(raw);
    let header_end = text
        .find("\r\n\r\n")
        .or_else(|| text.find("\n\n"))
        .unwrap_or(text.len());
    let mut out = Vec::new();
    let mut current: Option<String> = None;
    for line in text[..header_end].lines() {
        if line.starts_with([' ', '\t']) {
            if let Some(c) = current.as_mut() {
                *c = format!("{} {}", c, line.trim()).trim().to_string();
            }
            continue;
        }
        if let Some(c) = current.take() {
            out.push(c);
        }
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case(name) {
                current = Some(v.trim().to_string());
            }
        }
    }
    if let Some(c) = current {
        out.push(c);
    }
    out
}

/// Extracts bare addresses from a header value like `"Name" <a@b.c>, d@e.f`.
fn extract_addresses(value: &str) -> Vec<String> {
    value
        .split([',', ';', ' '])
        .filter_map(|tok| {
            let t = tok
                .trim()
                .trim_matches(|c| c == '<' || c == '>' || c == '"');
            (t.contains('@') && !t.contains(' ')).then(|| t.to_lowercase())
        })
        .collect()
}

fn recipient_candidates(msg: &Message<'_>, raw: &[u8], to: &[Addr], cc: &[Addr]) -> Vec<String> {
    let _ = msg;
    let mut c: Vec<String> = to
        .iter()
        .chain(cc.iter())
        .map(|a| a.address.to_lowercase())
        .collect();
    for h in [
        "X-Original-To",
        "Delivered-To",
        "Envelope-To",
        "X-Envelope-To",
        "X-Delivered-To",
    ] {
        for v in raw_header_values(raw, h) {
            c.extend(extract_addresses(&v));
        }
    }
    c
}

fn has_attachments(msg: &Message<'_>) -> bool {
    let mut count = 0usize;
    let mut non_inline = false;
    for p in msg.attachments() {
        // an S/MIME signature or envelope is no file someone attached
        if p.content_type().and_then(|c| c.subtype()).is_some_and(|s| s.to_ascii_lowercase().contains("pkcs7-")) {
            count += 1;
            continue;
        }
        count += 1;
        if !is_inline(&p) {
            non_inline = true;
        }
    }
    if count > 0 {
        return non_inline;
    }
    msg.content_type()
        .map(|ct| {
            ct.ctype().eq_ignore_ascii_case("multipart")
                && ct
                    .subtype()
                    .is_some_and(|s| s.eq_ignore_ascii_case("mixed"))
        })
        .unwrap_or(false)
}

fn is_inline(p: &MessagePart<'_>) -> bool {
    (p.is_inline()
        || p.content_disposition()
            .map(|d| d.ctype().eq_ignore_ascii_case("inline"))
            .unwrap_or(false))
        && p.content_id().is_some()
}

pub struct SummaryInput<'a> {
    pub uid: u32,
    pub raw_header: &'a [u8],
    pub flags: Flags,
    pub size: u32,
    pub internal_date: Option<i64>,
    /// Start of the body (BODY.PEEK[TEXT]<0.N>), used for list preview + FTS excerpt.
    pub text_part: Option<&'a [u8]>,
}

const BODY_EXCERPT_CHARS: usize = 32_000;

fn cleaned_body_text(header: &[u8], text: &[u8], max_chars: usize) -> String {
    let mut raw = header.to_vec();
    if !raw.ends_with(b"\r\n\r\n") && !raw.ends_with(b"\n\n") {
        raw.extend_from_slice(b"\r\n");
    }
    raw.extend_from_slice(text);
    let Some(msg) = MessageParser::default().parse(&raw) else {
        return String::new();
    };
    // Prefer a large body preview; fall back to joining text parts when available.
    let mut p = msg
        .body_preview(max_chars.saturating_mul(2).min(64_000))
        .map(|c| c.into_owned())
        .unwrap_or_default();
    if p.trim().is_empty() {
        let joined: String = msg
            .text_body()
            .enumerate()
            .filter_map(|(i, _)| msg.body_text(i).map(|c| c.into_owned()))
            .collect::<Vec<_>>()
            .join("\n");
        p = joined;
    }
    let p = decode_stray_qp(&p);
    let cleaned: String = p.split_whitespace().collect::<Vec<_>>().join(" ");
    // drop quoted-reply noise and base64-looking garbage from truncated parts
    if cleaned.len() > 40 && !cleaned.contains(' ') {
        return String::new();
    }
    cleaned.chars().take(max_chars).collect()
}

fn make_body_excerpt(header: &[u8], text: &[u8]) -> String {
    cleaned_body_text(header, text, BODY_EXCERPT_CHARS)
}

/// When a partial TEXT peek cuts a multipart message mid-part, the parser can hand back
/// quoted-printable still encoded (`zur=C3=BCck`, soft line breaks). Decode when it looks like QP.
fn decode_stray_qp(s: &str) -> Cow<'_, str> {
    let b = s.as_bytes();
    let is_hex = |c: u8| c.is_ascii_digit() || (b'A'..=b'F').contains(&c);
    let escapes = b
        .windows(3)
        .filter(|w| w[0] == b'=' && is_hex(w[1]) && is_hex(w[2]))
        .count();
    if escapes < 2 {
        return Cow::Borrowed(s);
    }
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'=' {
            // soft line break
            if b.get(i + 1) == Some(&b'\r') && b.get(i + 2) == Some(&b'\n') {
                i += 3;
                continue;
            }
            if b.get(i + 1) == Some(&b'\n') {
                i += 2;
                continue;
            }
            if let (Some(&h), Some(&l)) = (b.get(i + 1), b.get(i + 2)) {
                if is_hex(h) && is_hex(l) {
                    let v = (char::from(h).to_digit(16).unwrap() * 16 + char::from(l).to_digit(16).unwrap()) as u8;
                    out.push(v);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(b[i]);
        i += 1;
    }
    Cow::Owned(String::from_utf8_lossy(&out).into_owned())
}

pub fn summary(input: SummaryInput<'_>, identities: &[identity_entity::Model]) -> Summary {
    let parser = MessageParser::default();
    let msg = parser.parse_headers(input.raw_header);
    let mut ids: (Option<String>, Option<String>) = (None, None);
    let (subject, from, to, cc, date, attach, ident) = match &msg {
        Some(m) => {
            let mid = m.message_id().map(str::to_string);
            let refs = header_ids(m.references());
            let irt = header_ids(m.in_reply_to());
            let root = refs
                .first()
                .cloned()
                .or_else(|| irt.first().cloned())
                .or_else(|| mid.clone());
            ids = (mid, root);
            let to = addrs(m.to());
            let cc = addrs(m.cc());
            let cands = recipient_candidates(m, input.raw_header, &to, &cc);
            (
                m.subject().unwrap_or("").trim().to_string(),
                addrs(m.from()).into_iter().next(),
                to.clone(),
                cc.clone(),
                m.date().map(|d| d.to_timestamp()),
                has_attachments(m),
                identity::find(identities, &cands),
            )
        }
        None => (String::new(), None, vec![], vec![], None, false, None),
    };
    let body_excerpt = input
        .text_part
        .map(|t| make_body_excerpt(input.raw_header, t))
        .unwrap_or_default();
    let preview = body_excerpt.chars().take(160).collect();
    let list_id = raw_header_values(input.raw_header, "List-Id")
        .into_iter()
        .next()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let headers = kept_headers(input.raw_header);
    Summary {
        preview,
        body_excerpt,
        message_id: ids.0,
        thread_root: ids.1,
        thread_count: 1,
        account_id: None,
        folder: None,
        list_id,
        category: None,
        headers,
        uid: input.uid,
        subject,
        from,
        to,
        cc,
        date: date.or(input.internal_date).unwrap_or(0),
        seen: input.flags.seen,
        flagged: input.flags.flagged,
        answered: input.flags.answered,
        draft: input.flags.draft,
        size: input.size,
        has_attachments: attach,
        identity: ident,
    }
}

/// The headers rules and inbox tabs look at, by lowercase name.
pub fn kept_headers(raw: &[u8]) -> HashMap<String, String> {
    [
        "List-Id",
        "List-Unsubscribe",
        "List-Unsubscribe-Post",
        "List-Post",
        "X-Mailer",
        "Precedence",
        "Auto-Submitted",
        "In-Reply-To",
        "References",
    ]
    .into_iter()
    .filter_map(|name| {
        let v = raw_header_values(raw, name).into_iter().next()?.trim().to_string();
        (!v.is_empty()).then(|| (name.to_ascii_lowercase(), v))
    })
    .collect()
}

fn header_ids(v: Option<TextList<'_>>) -> Vec<String> {
    v.map(|l| l.iter().map(|s| s.to_string()).collect())
        .unwrap_or_default()
}

pub fn detail(
    uid: u32,
    raw: &[u8],
    flags: Flags,
    internal_date: Option<i64>,
    identities: &[identity_entity::Model],
) -> Option<Detail> {
    let msg = MessageParser::default().parse(raw)?;
    let summary = summary(
        SummaryInput {
            uid,
            raw_header: raw,
            flags,
            size: raw.len() as u32,
            internal_date,
            text_part: None,
        },
        identities,
    );

    // inline images referenced by cid: are embedded as data: URLs
    let mut cid_map: HashMap<String, String> = HashMap::new();
    let mut embedded_bytes = 0usize;
    let mut attachments = Vec::new();
    for (i, part) in msg.attachments().enumerate() {
        let ct = part
            .content_type()
            .map(|c| match c.subtype() {
                Some(s) => format!("{}/{}", c.ctype(), s),
                None => c.ctype().to_string(),
            })
            .unwrap_or_else(|| "application/octet-stream".into())
            .to_lowercase();
        let contents = part.decoded();
        if let Some(cid) = part.content_id() {
            if ct.starts_with("image/") && embedded_bytes + contents.len() < 8 * 1024 * 1024 {
                embedded_bytes += contents.len();
                let cid = cid.trim_matches(|c| c == '<' || c == '>').to_string();
                cid_map.insert(
                    cid,
                    format!("data:{ct};base64,{}", STANDARD.encode(contents.as_ref())),
                );
            }
        }
        let filename = part
            .attachment_name()
            .map(str::to_string)
            .or_else(|| {
                part.nested()
                    .and_then(|m| m.subject().map(|s| format!("{s}.eml")))
            })
            .unwrap_or_else(|| format!("attachment-{}", i + 1));
        attachments.push(Attachment {
            index: i as u32,
            filename,
            content_type: ct,
            size: contents.len(),
            inline: is_inline(&part),
        });
    }

    let real_html = msg.html_body().any(|p| matches!(p.kind(), PartKind::Html));

    let (html, remote_images) = if real_html {
        let joined: String = msg
            .html_body()
            .enumerate()
            .filter_map(|(i, _)| msg.body_html(i).map(|c| c.into_owned()))
            .collect::<Vec<_>>()
            .join("\n");
        let (h, n) = sanitize_html(&joined, cid_map);
        (Some(h), n)
    } else {
        (None, 0)
    };

    let text = {
        let t: Vec<String> = msg
            .text_body()
            .enumerate()
            .filter_map(|(i, _)| msg.body_text(i).map(|c| c.into_owned()))
            .collect();
        (!t.is_empty()).then(|| t.join("\n"))
    };

    let list_unsubscribe = raw_header_values(raw, "List-Unsubscribe")
        .into_iter()
        .next()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let draft_id = raw_header_values(raw, "X-PeltyMail-Draft")
        .into_iter()
        .next();

    let disposition_notification_to = raw_header_values(raw, "Disposition-Notification-To")
        .into_iter()
        .flat_map(|v| extract_addresses(&v))
        .next();
    let is_read_receipt = is_mdn_report(&msg);

    let invite = crate::calendar::from_message(raw);
    Some(Detail {
        reply_to: addrs(msg.reply_to()),
        message_id: msg.message_id().map(str::to_string),
        in_reply_to: header_ids(msg.in_reply_to()).into_iter().next(),
        references: header_ids(msg.references()),
        text,
        html,
        remote_images,
        attachments,
        list_unsubscribe,
        list_unsubscribe_post: summary.headers.contains_key("list-unsubscribe-post"),
        bcc: addrs(msg.bcc()),
        draft_id,
        invite_status: invite
            .as_ref()
            .zip(summary.identity.as_ref())
            .and_then(|(i, m)| i.status_of(&m.address).map(str::to_string)),
        invite,
        disposition_notification_to,
        mdn_status: None,
        is_read_receipt,
        sender_check: super::sender_check::check(raw, summary.from.as_ref().and_then(|f| f.address.rsplit_once('@')).map(|(_, d)| d)),
        smime: None,
        summary,
    })
}

fn is_mdn_report(msg: &Message<'_>) -> bool {
    let Some(ct) = msg.content_type() else {
        return false;
    };
    let multipart_report = ct.ctype().eq_ignore_ascii_case("multipart")
        && ct
            .subtype()
            .map(|s| s.eq_ignore_ascii_case("report"))
            .unwrap_or(false);
    if multipart_report {
        return true;
    }
    msg.attachments().any(|part| {
        part.content_type().is_some_and(|c| {
            c.ctype().eq_ignore_ascii_case("message")
                && c.subtype()
                    .map(|s| s.eq_ignore_ascii_case("disposition-notification"))
                    .unwrap_or(false)
        })
    })
}

/// Returns (filename, content type, bytes) for an attachment.
pub fn attachment(raw: &[u8], index: u32) -> Option<(String, String, Vec<u8>)> {
    let msg = MessageParser::default().parse(raw)?;
    let part = msg.attachments().nth(index as usize)?;
    let ct = part
        .content_type()
        .map(|c| match c.subtype() {
            Some(s) => format!("{}/{}", c.ctype(), s),
            None => c.ctype().to_string(),
        })
        .unwrap_or_else(|| "application/octet-stream".into());
    let name = part.attachment_name().unwrap_or("attachment").to_string();
    Some((name, ct, part.decoded().into_owned()))
}

/// Sanitizes untrusted email HTML. Scripts, forms, event handlers and dangerous URLs are
/// removed; `cid:` images are replaced by embedded data URLs. Remote content is *not*
/// removed here; the client blocks it with a CSP until the user allows it.
/// `<body>` is not an allowed tag, so its attributes (background colour, margins,
/// `bgcolor`) would be lost and the email would render without its page colour.
/// Rename it to a `<div>` first so those attributes survive sanitizing.
fn body_to_div(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut out = String::with_capacity(html.len() + 16);
    let mut last = 0;
    let mut i = 0;
    while let Some(off) = lower[i..].find('<') {
        let at = i + off;
        let (skip, close) = if lower[at..].starts_with("</body") {
            (6, true)
        } else if lower[at..].starts_with("<body") {
            (5, false)
        } else {
            i = at + 1;
            continue;
        };
        // must be the whole tag name: `<body>`, `<body ...>`, not `<bodyfoo>`
        let next = bytes.get(at + skip).copied().unwrap_or(b'>');
        if next == b'>' || next == b'/' || next.is_ascii_whitespace() {
            out.push_str(&html[last..at]);
            out.push_str(if close { "</div" } else { "<div" });
            last = at + skip;
        }
        i = at + skip;
    }
    out.push_str(&html[last..]);
    out
}

pub fn sanitize_html(html: &str, cid_map: HashMap<String, String>) -> (String, usize) {
    let html = body_to_div(html);
    let html = html.as_str();
    let remote = Arc::new(AtomicUsize::new(0));
    let counter = remote.clone();
    let cid_map = Arc::new(cid_map);

    let mut b = ammonia::Builder::default();
    b.add_tags([
        "style", "center", "font", "u", "s", "strike", "small", "big", "sup", "sub",
    ])
    .rm_clean_content_tags(["style"])
    // <title>/<head> text would otherwise leak into the body as a stray line
    .add_clean_content_tags(["title"])
    .add_generic_attributes([
        "style",
        "class",
        "align",
        "valign",
        "width",
        "height",
        "bgcolor",
        "color",
        "border",
        "cellpadding",
        "cellspacing",
        "dir",
        "face",
        "size",
        "role",
        "background",
    ])
    .add_tag_attributes("img", ["src", "alt", "title", "width", "height"])
    .add_tag_attributes("a", ["href", "title"])
    .add_url_schemes(["data", "cid"])
    .link_rel(Some("noopener noreferrer nofollow"))
    .set_tag_attribute_value("a", "target", "_blank")
    .attribute_filter(move |element, attribute, value| {
        if attribute == "src" || attribute == "background" {
            let v = value.trim();
            if let Some(cid) = v.strip_prefix("cid:") {
                return cid_map
                    .get(cid.trim_matches(|c| c == '<' || c == '>'))
                    .map(|d| Cow::Owned(d.clone()));
            }
            if v.starts_with("http://") || v.starts_with("https://") || v.starts_with("//") {
                counter.fetch_add(1, Ordering::Relaxed);
            }
            if element == "img" && v.starts_with("data:") && !v.starts_with("data:image/") {
                return None;
            }
        }
        Some(Cow::Borrowed(value))
    });
    let clean = b.clean(html).to_string();
    (clean, remote.load(Ordering::Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stray_quoted_printable_previews_are_decoded() {
        assert_eq!(decode_stray_qp("kehrt zur=C3=BCck =F0=9F=94=A5 heute"), "kehrt zurück 🔥 heute");
        assert_eq!(decode_stray_qp("soft=\r\nbreak =C3=A4"), "softbreak ä");
        // a lone "=" or an ordinary sentence is left alone
        assert_eq!(decode_stray_qp("a = b, x=1"), "a = b, x=1");
    }

    #[test]
    fn body_attributes_survive_and_title_is_dropped() {
        let (h, _) = sanitize_html(
            "<html><head><title>Hi there</title></head><BODY bgcolor=\"#f4f4f4\" style=\"margin:0\"><p>x</p></BODY><bodyguard>y</bodyguard></html>",
            HashMap::new(),
        );
        assert!(!h.contains("Hi there"), "{h}");
        assert!(h.contains("bgcolor=\"#f4f4f4\""), "{h}");
        assert!(h.contains("<p>x</p>"), "{h}");
        assert!(h.contains('y'), "{h}");
    }

    #[test]
    fn sanitizer_strips_scripts_and_counts_remote() {
        let (h, n) = sanitize_html(
            r#"<p onclick="x()">Hi<script>alert(1)</script><img src="https://t.example/p.gif"><a href="javascript:alert(1)">x</a></p>"#,
            HashMap::new(),
        );
        assert!(!h.contains("script"));
        assert!(!h.contains("onclick"));
        assert!(!h.contains("javascript"));
        assert_eq!(n, 1);
    }

    #[test]
    fn delivered_to_headers() {
        let raw = b"Delivered-To: catchall@x.com\r\nX-Original-To: sales@x.com\r\nDelivered-To:\r\n second@x.com\r\nSubject: hi\r\n\r\nbody";
        assert_eq!(
            raw_header_values(raw, "delivered-to"),
            vec!["catchall@x.com", "second@x.com"]
        );
        assert_eq!(
            extract_addresses("\"S\" <Sales@X.com>, b@y.org"),
            vec!["sales@x.com", "b@y.org"]
        );
    }
}
