//! What happens when new mail arrives: rules (move, mark read, star, notification override),
//! per-address notification settings, push notifications and webhooks (Discord or signed JSON).

use std::{collections::BTreeMap, time::Duration};

use chrono::Utc;
use futures::TryStreamExt;
use hmac::{Hmac, KeyInit, Mac};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, Condition, EntityTrait, IntoActiveModel,
    QueryFilter, QueryOrder,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::Sha256;

use crate::{
    entities::{Identity, Rule, Webhook, account, identity, rule, webhook},
    error::AppResult,
    mail::{
        identity as ident,
        imap::{self, ImapSession},
        parse::Summary,
    },
    state::AppState,
};

#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq)]
pub struct Conditions {
    /// true: every filled condition must match; false: any of them
    #[serde(default = "yes")]
    pub match_all: bool,
    /// substring of sender name or address
    pub from: Option<String>,
    /// address, *@domain, or substring of any recipient
    pub to: Option<String>,
    /// substring of the subject
    pub subject: Option<String>,
    pub has_attachment: Option<bool>,
    /// substring of the body excerpt (falls back to list preview)
    pub body: Option<String>,
    /// substring of the List-Id header
    pub list_id: Option<String>,
    /// header name to match (e.g. "List-Id"); value matched via `header_contains`
    pub header_name: Option<String>,
    /// substring that must appear in `header_name`
    pub header_contains: Option<String>,
    /// message size (bytes) must be greater than this
    pub size_gt: Option<u32>,
    /// addressed only to one of the user's identities (single To, empty Cc)
    pub to_me_only: Option<bool>,
    /// Regex matched against subject, body excerpt, and/or from (see `regex_field`).
    /// Invalid patterns never match (fail closed).
    pub regex: Option<String>,
    /// "subject" | "body" | "from" | "any" (default)
    pub regex_field: Option<String>,
}

fn yes() -> bool {
    true
}

#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq)]
pub struct Actions {
    pub move_to: Option<String>,
    #[serde(default)]
    pub mark_read: bool,
    #[serde(default)]
    pub star: bool,
    /// "never" | "always"; absent = normal behaviour
    pub notify: Option<String>,
    pub webhook_id: Option<i32>,
    /// PeltyMail label ids to apply (add-only).
    #[serde(default)]
    pub label_ids: Vec<i32>,
}

#[derive(Debug, Default, PartialEq)]
pub struct Decision {
    pub move_to: Option<String>,
    pub mark_read: bool,
    pub star: bool,
    pub notify: Option<String>,
    pub webhooks: Vec<i32>,
    pub label_ids: Vec<i32>,
}

fn contains(hay: &str, needle: &str) -> bool {
    hay.to_lowercase().contains(&needle.trim().to_lowercase())
}

fn recipients(s: &Summary) -> Vec<String> {
    let mut v: Vec<String> =
        s.to.iter()
            .chain(&s.cc)
            .map(|a| a.address.to_lowercase())
            .collect();
    if let Some(m) = &s.identity {
        v.push(m.address.to_lowercase());
    }
    v
}

fn header_value(s: &Summary, name: &str) -> Option<String> {
    let key = name.trim().to_ascii_lowercase();
    if let Some(v) = s.headers.get(&key) {
        return Some(v.clone());
    }
    if key == "list-id" {
        return s.list_id.clone();
    }
    None
}

fn to_me_only(s: &Summary) -> bool {
    let Some(me) = s.identity.as_ref() else {
        return false;
    };
    if s.to.len() != 1 || !s.cc.is_empty() {
        return false;
    }
    s.to.first()
        .is_some_and(|a| a.address.eq_ignore_ascii_case(&me.address))
}

fn body_text(s: &Summary) -> &str {
    if !s.body_excerpt.is_empty() {
        s.body_excerpt.as_str()
    } else {
        s.preview.as_str()
    }
}

fn regex_matches(pattern: &str, field: Option<&str>, s: &Summary) -> bool {
    let Ok(re) = regex::RegexBuilder::new(pattern.trim())
        .case_insensitive(true)
        .size_limit(1 << 20)
        .dfa_size_limit(1 << 20)
        .build()
    else {
        return false; // invalid pattern never fires
    };
    let from = s.from.as_ref().map(|a| {
        format!(
            "{} {}",
            a.name.as_deref().unwrap_or(""),
            a.address
        )
    });
    let body = body_text(s);
    let field = field.unwrap_or("any").trim().to_ascii_lowercase();
    match field.as_str() {
        "subject" => re.is_match(&s.subject),
        "body" => re.is_match(body),
        "from" => from.as_deref().is_some_and(|f| re.is_match(f)),
        _ => {
            re.is_match(&s.subject)
                || re.is_match(body)
                || from.as_deref().is_some_and(|f| re.is_match(f))
        }
    }
}

pub fn condition_matches(c: &Conditions, s: &Summary) -> bool {
    let mut checks: Vec<bool> = vec![];
    if let Some(f) = c.from.as_deref().filter(|f| !f.trim().is_empty()) {
        let hit = s.from.as_ref().is_some_and(|a| {
            contains(&a.address, f) || a.name.as_deref().is_some_and(|n| contains(n, f))
        });
        checks.push(hit);
    }
    if let Some(t) = c.to.as_deref().filter(|t| !t.trim().is_empty()) {
        let rec = recipients(s);
        let hit = if t.contains('@') {
            rec.iter().any(|r| ident::matches(t, r))
        } else {
            rec.iter().any(|r| contains(r, t))
        };
        checks.push(hit);
    }
    if let Some(sub) = c.subject.as_deref().filter(|t| !t.trim().is_empty()) {
        checks.push(contains(&s.subject, sub));
    }
    if let Some(a) = c.has_attachment {
        checks.push(s.has_attachments == a);
    }
    if let Some(b) = c.body.as_deref().filter(|t| !t.trim().is_empty()) {
        checks.push(contains(body_text(s), b));
    }
    if let Some(lid) = c.list_id.as_deref().filter(|t| !t.trim().is_empty()) {
        checks.push(s.list_id.as_deref().is_some_and(|v| contains(v, lid)));
    }
    if let Some(name) = c.header_name.as_deref().filter(|t| !t.trim().is_empty()) {
        let needle = c.header_contains.as_deref().unwrap_or("").trim();
        let hit = header_value(s, name).is_some_and(|v| {
            if needle.is_empty() {
                !v.is_empty()
            } else {
                contains(&v, needle)
            }
        });
        checks.push(hit);
    }
    if let Some(min) = c.size_gt {
        checks.push(s.size > min);
    }
    if let Some(want) = c.to_me_only {
        checks.push(to_me_only(s) == want);
    }
    if let Some(pat) = c.regex.as_deref().filter(|t| !t.trim().is_empty()) {
        checks.push(regex_matches(pat, c.regex_field.as_deref(), s));
    }
    if checks.is_empty() {
        return false; // a rule without conditions never fires
    }
    if c.match_all {
        checks.iter().all(|x| *x)
    } else {
        checks.iter().any(|x| *x)
    }
}

/// Combines every matching rule (in order). The first move wins; flags accumulate;
/// "never" beats "always" for notifications.
pub fn decide(rules: &[rule::Model], s: &Summary) -> Decision {
    let mut d = Decision::default();
    for r in rules.iter().filter(|r| r.enabled) {
        let (Ok(c), Ok(a)) = (
            serde_json::from_str::<Conditions>(&r.conditions),
            serde_json::from_str::<Actions>(&r.actions),
        ) else {
            continue;
        };
        if !condition_matches(&c, s) {
            continue;
        }
        if d.move_to.is_none() {
            d.move_to = a.move_to.filter(|m| !m.trim().is_empty());
        }
        d.mark_read |= a.mark_read;
        d.star |= a.star;
        match a.notify.as_deref() {
            Some("never") => d.notify = Some("never".into()),
            Some("always") if d.notify.is_none() => d.notify = Some("always".into()),
            _ => {}
        }
        if let Some(w) = a.webhook_id {
            if !d.webhooks.contains(&w) {
                d.webhooks.push(w);
            }
        }
        for id in a.label_ids {
            if id > 0 && !d.label_ids.contains(&id) {
                d.label_ids.push(id);
            }
        }
    }
    d
}

pub async fn user_rules(
    state: &AppState,
    user_id: i32,
    account_id: i32,
) -> AppResult<Vec<rule::Model>> {
    Ok(Rule::find()
        .filter(rule::Column::UserId.eq(user_id))
        .filter(
            Condition::any()
                .add(rule::Column::AccountId.is_null())
                .add(rule::Column::AccountId.eq(account_id)),
        )
        .order_by_asc(rule::Column::Position)
        .order_by_asc(rule::Column::Id)
        .all(&state.db)
        .await?)
}

async fn run_store(sess: &mut ImapSession, uids: &[u32], cmd: &str) -> AppResult<()> {
    if uids.is_empty() {
        return Ok(());
    }
    let set = uids
        .iter()
        .map(|u| u.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let s = sess.uid_store(&set, cmd).await?;
    let _: Vec<_> = s.try_collect().await?;
    Ok(())
}

/// Applies rule decisions to messages in the selected folder. Returns the uids that were moved away.
pub async fn apply(sess: &mut ImapSession, decisions: &[(u32, Decision)]) -> AppResult<Vec<u32>> {
    let read: Vec<u32> = decisions
        .iter()
        .filter(|(_, d)| d.mark_read)
        .map(|(u, _)| *u)
        .collect();
    let star: Vec<u32> = decisions
        .iter()
        .filter(|(_, d)| d.star)
        .map(|(u, _)| *u)
        .collect();
    run_store(sess, &read, "+FLAGS.SILENT (\\Seen)").await?;
    run_store(sess, &star, "+FLAGS.SILENT (\\Flagged)").await?;

    let mut by_folder: BTreeMap<String, Vec<u32>> = BTreeMap::new();
    for (u, d) in decisions {
        if let Some(f) = &d.move_to {
            by_folder.entry(f.clone()).or_default().push(*u);
        }
    }
    let mut moved = vec![];
    if by_folder.is_empty() {
        return Ok(moved);
    }
    let existing: Vec<String> = imap::list_folders(sess)
        .await?
        .into_iter()
        .map(|f| f.path)
        .collect();
    // list_folders does not change the selection, but be explicit for servers that care
    imap::select(sess, "INBOX").await?;
    let caps = sess.capabilities().await?;
    for (folder, uids) in by_folder {
        if !existing.contains(&folder) {
            let _ = sess.create(&folder).await;
            let _ = sess.subscribe(&folder).await;
        }
        let set = uids
            .iter()
            .map(|u| u.to_string())
            .collect::<Vec<_>>()
            .join(",");
        if caps.has_str("MOVE") {
            sess.uid_mv(&set, &folder).await?;
        } else {
            sess.uid_copy(&set, &folder).await?;
            run_store(sess, &uids, "+FLAGS.SILENT (\\Deleted)").await?;
            let s = sess.expunge().await?;
            let _: Vec<_> = s.try_collect().await?;
        }
        moved.extend(uids);
    }
    Ok(moved)
}

/// Where rule actions get carried out.
pub enum Applier<'a> {
    /// an IMAP session with INBOX selected
    Imap(&'a mut ImapSession),
    Jmap,
    Ews,
}

/// Everything that should happen for freshly arrived INBOX mail.
pub async fn process_new(
    state: &AppState,
    acc: &account::Model,
    applier: Applier<'_>,
    mut list: Vec<Summary>,
    total_new: usize,
) -> AppResult<()> {
    list.sort_by_key(|s| s.uid);
    if let Err(e) = crate::followup::check(state, acc, &list).await {
        tracing::warn!("account {}: reply reminders: {e}", acc.id);
    }
    let rules = user_rules(state, acc.user_id, acc.id).await?;
    let identities = Identity::find()
        .filter(identity::Column::AccountId.eq(acc.id))
        .all(&state.db)
        .await?;
    let hooks = Webhook::find()
        .filter(webhook::Column::UserId.eq(acc.user_id))
        .filter(webhook::Column::Enabled.eq(true))
        .filter(
            Condition::any()
                .add(webhook::Column::AccountId.is_null())
                .add(webhook::Column::AccountId.eq(acc.id)),
        )
        .all(&state.db)
        .await?;

    let decisions: Vec<(u32, Decision)> = list.iter().map(|s| (s.uid, decide(&rules, s))).collect();
    let needs_apply = decisions.iter().any(|(_, d)| {
        d.mark_read || d.star || d.move_to.is_some() || !d.label_ids.is_empty()
    });
    if needs_apply {
        // Labels before move so INBOX UIDs still match.
        if let Err(e) =
            crate::routes::suite::apply_rule_labels(state, acc, "INBOX", &decisions).await
        {
            tracing::warn!("account {}: applying rule labels failed: {e}", acc.id);
        }
        let res = match applier {
            Applier::Imap(sess) => apply(sess, &decisions).await.map(|_| ()),
            Applier::Jmap => crate::jmap::apply(state, acc, &decisions).await,
            Applier::Ews => crate::mail::ews_mail::apply(state, acc, &decisions).await,
        };
        if let Err(e) = res {
            tracing::warn!("account {}: applying rules failed: {e}", acc.id);
        }
    }

    // notifications: newest first, at most 5 (unless a rule says "always")
    let skipped = total_new.saturating_sub(list.len());
    let mut sent = 0;
    for (s, (_, d)) in list.iter().zip(&decisions).rev() {
        if s.seen || d.mark_read {
            continue;
        }
        let address_on = s
            .identity
            .as_ref()
            .and_then(|m| identities.iter().find(|i| i.id == m.identity_id))
            .map(|i| i.notify)
            .unwrap_or(true);
        let always = d.notify.as_deref() == Some("always");
        let wanted = always || (d.notify.as_deref() != Some("never") && acc.notify && address_on);
        if !wanted {
            continue;
        }
        sent += 1;
        let from = s
            .from
            .as_ref()
            .map(|f| f.name.clone().unwrap_or_else(|| f.address.clone()))
            .unwrap_or_else(|| "Unknown sender".into());
        let folder = d.move_to.clone().unwrap_or_else(|| "INBOX".into());
        let mut payload = json!({
            "title": from,
            "from": s.from.as_ref().map_or("", |f| f.address.as_str()),
            "at": Utc::now().timestamp(),
            "body": if s.subject.is_empty() { "(no subject)".to_string() } else { s.subject.clone() },
            "to": s.identity.as_ref().map(|m| m.address.clone()).unwrap_or_else(|| acc.email.clone()),
            "tag": format!("pm-{}-{}", acc.id, s.uid),
            "url": if d.move_to.is_some() { format!("/mail/{}/{}", acc.id, urlencode(&folder)) } else { format!("/mail/{}/INBOX/{}", acc.id, s.uid) },
            "account": acc.name,
            "more": skipped,
        });
        if d.move_to.is_none() {
            // for the buttons in the notification
            payload["mail"] = json!({"account_id": acc.id, "folder": folder, "uid": s.uid});
        }
        if sent > 5 && !always {
            state.push.notify_apps(acc.user_id, &payload);
        } else {
            state.push.notify_user(&state.db, acc.user_id, &payload).await;
        }
    }

    // webhooks: fired when a rule points at them, when their address filter matches,
    // or (no filter, not rule-only) for every new message
    for (s, (_, d)) in list.iter().zip(&decisions) {
        for h in &hooks {
            let fire = if d.webhooks.contains(&h.id) {
                true
            } else if let Some(f) = h.filter_to.as_deref().filter(|f| !f.trim().is_empty()) {
                recipients(s).iter().any(|r| ident::matches(f, r))
            } else {
                !rule_only(h)
            };
            if fire {
                let st = state.clone();
                let hook = h.clone();
                let body = message_event(acc, s, d.move_to.as_deref());
                tokio::spawn(async move {
                    let _ = deliver_webhook(&st, hook, body).await;
                });
            }
        }
    }
    Ok(())
}

/// A webhook named with a leading "rule:" only fires when a rule points at it.
fn rule_only(h: &webhook::Model) -> bool {
    h.name.to_lowercase().starts_with("rule:")
}

fn urlencode(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

pub fn message_event(acc: &account::Model, s: &Summary, folder: Option<&str>) -> Value {
    json!({
        "event": "message.received",
        "account": {"id": acc.id, "email": acc.email, "name": acc.name},
        "message": {
            "uid": s.uid,
            "folder": folder.unwrap_or("INBOX"),
            "subject": s.subject,
            "from": s.from,
            "to": s.to,
            "cc": s.cc,
            "date": s.date,
            "preview": s.preview,
            "sent_to": s.identity.as_ref().map(|m| m.address.clone()),
            "has_attachments": s.has_attachments,
            "message_id": s.message_id,
        }
    })
}

fn discord_body(event: &Value) -> Value {
    let m = &event["message"];
    let from = m["from"]["name"]
        .as_str()
        .or(m["from"]["address"].as_str())
        .unwrap_or("Unknown sender");
    let to = m["sent_to"]
        .as_str()
        .or(event["account"]["email"].as_str())
        .unwrap_or("");
    let subject = m["subject"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("(no subject)");
    let preview: String = m["preview"]
        .as_str()
        .unwrap_or("")
        .chars()
        .take(300)
        .collect();
    let ts = chrono::DateTime::from_timestamp(m["date"].as_i64().unwrap_or(0), 0)
        .unwrap_or_else(Utc::now)
        .to_rfc3339();
    json!({
        "username": "PeltyMail",
        "allowed_mentions": {"parse": []},
        "embeds": [{
            "author": {"name": from},
            "title": subject,
            "description": preview,
            "fields": [{"name": "To", "value": to, "inline": true}],
            "footer": {"text": event["account"]["email"].as_str().unwrap_or("")},
            "timestamp": ts,
        }]
    })
}

fn is_public(ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    match ip {
        IpAddr::V4(v) => {
            !(v.is_private()
                || v.is_loopback()
                || v.is_link_local()
                || v.is_unspecified()
                || v.is_broadcast()
                || v.is_documentation()
                || v.octets()[0] == 100 && (v.octets()[1] & 0xc0) == 64
                || v.octets()[0] == 0)
        }
        IpAddr::V6(v) => {
            if let Some(m) = v.to_ipv4_mapped() {
                return is_public(IpAddr::V4(m));
            }
            !(v.is_loopback()
                || v.is_unspecified()
                || (v.segments()[0] & 0xfe00) == 0xfc00
                || (v.segments()[0] & 0xffc0) == 0xfe80)
        }
    }
}

/// HTTP client pinned to the resolved address, refusing internal networks (SSRF) unless allowed.
pub async fn safe_client(url: &str, allow_private: bool) -> Result<reqwest::Client, String> {
    safe_builder(url, allow_private).await?.timeout(Duration::from_secs(10)).build().map_err(|e| e.to_string())
}

/// The same without a timeout, for callers with their own.
pub async fn safe_builder(url: &str, allow_private: bool) -> Result<reqwest::ClientBuilder, String> {
    let u = url::Url::parse(url).map_err(|e| e.to_string())?;
    let host = u.host_str().ok_or("URL has no host")?.to_string();
    let port = u.port_or_known_default().unwrap_or(443);
    let addrs: Vec<std::net::SocketAddr> =
        tokio::net::lookup_host((host.trim_matches(|c| c == '[' || c == ']'), port))
            .await
            .map_err(|e| format!("can't resolve {host}: {e}"))?
            .collect();
    if addrs.is_empty() {
        return Err(format!("can't resolve {host}"));
    }
    if !allow_private && addrs.iter().any(|a| !is_public(a.ip())) {
        return Err(format!(
            "{host} points to a private network address (set PELTYMAIL_WEBHOOK_ALLOW_PRIVATE=true to allow)"
        ));
    }
    Ok(crate::http::builder()
        .redirect(reqwest::redirect::Policy::none())
        // all of them: "localhost" is often two, and a program may listen on one only
        .resolve_to_addrs(&host, &addrs))
}

pub fn sign(secret: &str, body: &[u8]) -> String {
    let mut mac =
        Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("hmac accepts any key length");
    mac.update(body);
    format!("sha256={}", hex::encode(mac.finalize().into_bytes()))
}

/// Posts one event; records the outcome on the webhook.
pub async fn deliver_webhook(
    state: &AppState,
    hook: webhook::Model,
    event: Value,
) -> Result<u16, String> {
    let result = async {
        let url = state.cipher.decrypt(&hook.url).map_err(|e| e.to_string())?;
        let client = safe_client(&url, state.cfg.webhook_allow_private).await?;
        let (body, discord) = if hook.kind == "discord" {
            (discord_body(&event), true)
        } else {
            (event.clone(), false)
        };
        let bytes = serde_json::to_vec(&body).map_err(|e| e.to_string())?;
        let mut req = client
            .post(&url)
            .header("Content-Type", "application/json")
            .header(
                "User-Agent",
                concat!("PeltyMail-Webhook/", env!("CARGO_PKG_VERSION")),
            );
        if !discord {
            req = req.header(
                "X-PeltyMail-Event",
                event["event"].as_str().unwrap_or("message.received"),
            );
            if let Some(secret) = hook
                .secret
                .as_deref()
                .and_then(|s| state.cipher.decrypt(s).ok())
            {
                req = req.header("X-PeltyMail-Signature", sign(&secret, &bytes));
            }
        }
        let res = req.body(bytes).send().await.map_err(|e| e.to_string())?;
        let code = res.status().as_u16();
        if res.status().is_success() {
            Ok(code)
        } else {
            Err(format!("HTTP {code}"))
        }
    }
    .await;
    let status = match &result {
        Ok(c) => format!("ok {c} · {}", Utc::now().format("%Y-%m-%d %H:%M")),
        Err(e) => format!("error: {e} · {}", Utc::now().format("%Y-%m-%d %H:%M")),
    };
    let mut am = hook.into_active_model();
    am.last_status = Set(Some(status.chars().take(200).collect()));
    let _ = am.update(&state.db).await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mail::{identity::IdentityMatch, parse::Addr};

    fn mail(from: &str, to: &str, subject: &str) -> Summary {
        Summary {
            uid: 1,
            subject: subject.into(),
            from: Some(Addr {
                name: Some("Stripe".into()),
                address: from.into(),
            }),
            to: vec![Addr {
                name: None,
                address: to.into(),
            }],
            cc: vec![],
            date: 0,
            seen: false,
            flagged: false,
            answered: false,
            draft: false,
            size: 0,
            has_attachments: false,
            identity: Some(IdentityMatch {
                identity_id: 1,
                address: to.into(),
            }),
            preview: String::new(),
            body_excerpt: String::new(),
            message_id: None,
            thread_root: None,
            thread_count: 1,
            account_id: None,
            folder: None,
            list_id: None,
            category: None,
            headers: Default::default(),
        }
    }

    fn r(id: i32, pos: i32, c: Conditions, a: Actions) -> rule::Model {
        rule::Model {
            id,
            user_id: 1,
            account_id: None,
            name: format!("r{id}"),
            enabled: true,
            position: pos,
            conditions: serde_json::to_string(&c).unwrap(),
            actions: serde_json::to_string(&a).unwrap(),
            created_at: Utc::now(),
        }
    }

    #[test]
    fn conditions() {
        let m = mail(
            "receipts@stripe.com",
            "billing@veyriumlabs.com",
            "Your receipt #42",
        );
        let c = |from: Option<&str>, to: Option<&str>, subject: Option<&str>, all| Conditions {
            match_all: all,
            from: from.map(Into::into),
            to: to.map(Into::into),
            subject: subject.map(Into::into),
            ..Default::default()
        };
        assert!(condition_matches(&c(Some("stripe"), None, None, true), &m));
        assert!(condition_matches(
            &c(None, Some("*@veyriumlabs.com"), None, true),
            &m
        ));
        assert!(condition_matches(
            &c(None, Some("billing@veyriumlabs.com"), Some("RECEIPT"), true),
            &m
        ));
        assert!(!condition_matches(
            &c(Some("paypal"), None, Some("receipt"), true),
            &m
        ));
        assert!(condition_matches(
            &c(Some("paypal"), None, Some("receipt"), false),
            &m
        ));
        assert!(!condition_matches(
            &c(None, Some("*@other.com"), None, true),
            &m
        ));
        assert!(
            !condition_matches(&Conditions::default(), &m),
            "empty rule never fires"
        );

        let mut rich = m.clone();
        rich.preview = "Invoice total $42 due Friday".into();
        rich.list_id = Some("<news.stripe.com>".into());
        rich.size = 50_000;
        assert!(condition_matches(
            &Conditions {
                match_all: true,
                body: Some("invoice".into()),
                list_id: Some("stripe.com".into()),
                size_gt: Some(10_000),
                to_me_only: Some(true),
                ..Default::default()
            },
            &rich
        ));
        assert!(condition_matches(
            &Conditions {
                match_all: true,
                header_name: Some("List-Id".into()),
                header_contains: Some("news.stripe".into()),
                ..Default::default()
            },
            &rich
        ));
        assert!(!condition_matches(
            &Conditions {
                match_all: true,
                size_gt: Some(100_000),
                ..Default::default()
            },
            &rich
        ));
        assert!(condition_matches(
            &Conditions {
                match_all: true,
                regex: Some(r"invoice\s+total".into()),
                regex_field: Some("body".into()),
                ..Default::default()
            },
            &rich
        ));
        assert!(!condition_matches(
            &Conditions {
                match_all: true,
                regex: Some(r"(unclosed".into()),
                ..Default::default()
            },
            &rich
        ));
    }

    #[test]
    fn decisions_combine() {
        let m = mail("receipts@stripe.com", "billing@veyriumlabs.com", "Receipt");
        let rules = vec![
            r(
                1,
                0,
                Conditions {
                    match_all: true,
                    from: Some("stripe".into()),
                    ..Default::default()
                },
                Actions {
                    move_to: Some("Billing".into()),
                    mark_read: true,
                    notify: Some("always".into()),
                    ..Default::default()
                },
            ),
            r(
                2,
                1,
                Conditions {
                    match_all: true,
                    to: Some("*@veyriumlabs.com".into()),
                    ..Default::default()
                },
                Actions {
                    move_to: Some("Veyrium".into()),
                    star: true,
                    notify: Some("never".into()),
                    webhook_id: Some(7),
                    ..Default::default()
                },
            ),
        ];
        let d = decide(&rules, &m);
        assert_eq!(
            d,
            Decision {
                move_to: Some("Billing".into()),
                mark_read: true,
                star: true,
                notify: Some("never".into()),
                webhooks: vec![7],
                label_ids: vec![],
            }
        );
    }

    #[test]
    fn decisions_merge_label_ids() {
        let m = mail("a@b.com", "me@x.com", "Hi");
        let rules = vec![
            r(
                1,
                0,
                Conditions {
                    match_all: true,
                    from: Some("a@b.com".into()),
                    ..Default::default()
                },
                Actions {
                    label_ids: vec![3, 5],
                    ..Default::default()
                },
            ),
            r(
                2,
                1,
                Conditions {
                    match_all: true,
                    subject: Some("Hi".into()),
                    ..Default::default()
                },
                Actions {
                    label_ids: vec![5, 9],
                    mark_read: true,
                    ..Default::default()
                },
            ),
        ];
        let d = decide(&rules, &m);
        assert_eq!(d.label_ids, vec![3, 5, 9]);
        assert!(d.mark_read);
    }

    #[test]
    fn private_ranges() {
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "192.168.1.1",
            "172.16.0.1",
            "169.254.169.254",
            "100.64.0.1",
            "::1",
            "fd00::1",
            "::ffff:127.0.0.1",
            "0.0.0.0",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["1.1.1.1", "162.159.135.232", "2606:4700::1111"] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn webhook_signature() {
        // printf '{"a":1}' | openssl dgst -sha256 -hmac secret
        assert_eq!(
            sign("secret", br#"{"a":1}"#),
            "sha256=aa9e2e3575f5d7098b6caccd790888c36d5fdb63342a73bada2d6a51747a8494"
        );
    }
}
