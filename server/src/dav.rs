//! CalDAV / CardDAV HTTP helpers (PROPFIND / PUT / DELETE + basic auth).

use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::{TimeZone, Utc};
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderValue};

use crate::{
    entities::{contact, event},
    error::{AppError, AppResult},
};

fn basic_auth(user: &str, pass: &str) -> HeaderValue {
    let token = STANDARD.encode(format!("{user}:{pass}"));
    HeaderValue::from_str(&format!("Basic {token}")).unwrap_or(HeaderValue::from_static("Basic"))
}

fn apply_auth(
    mut req: reqwest::RequestBuilder,
    auth_user: Option<&str>,
    auth_pass: Option<&str>,
) -> reqwest::RequestBuilder {
    if let (Some(u), Some(p)) = (auth_user.filter(|s| !s.is_empty()), auth_pass) {
        let mut headers = HeaderMap::new();
        headers.insert(AUTHORIZATION, basic_auth(u, p));
        req = req.headers(headers);
    }
    req
}

fn check_dav_status(status: u16, text: &str, allow_207: bool) -> AppResult<()> {
    if status == 401 || status == 403 {
        return Err(AppError::bad(
            "DAV server rejected credentials (check username/password)",
        ));
    }
    if status == 412 {
        return Err(AppError::bad(
            "DAV server rejected the change (it was changed somewhere else, sync and try again)",
        ));
    }
    let ok = (200..300).contains(&status) || (allow_207 && status == 207);
    if !ok {
        let hint = text.chars().take(120).collect::<String>();
        return Err(AppError::bad(format!(
            "DAV HTTP {status}{}",
            if hint.trim().is_empty() {
                String::new()
            } else {
                format!(": {hint}")
            }
        )));
    }
    Ok(())
}

pub async fn propfind(
    url: &str,
    depth: &str,
    body: &str,
    auth_user: Option<&str>,
    auth_pass: Option<&str>,
) -> AppResult<(u16, String)> {
    let client = crate::http::client();
    let method = reqwest::Method::from_bytes(b"PROPFIND").unwrap_or(reqwest::Method::GET);
    let req = apply_auth(
        client
            .request(method, url)
            .header("Depth", depth)
            .header(CONTENT_TYPE, "application/xml; charset=utf-8")
            .body(body.to_string()),
        auth_user,
        auth_pass,
    );
    let res = req
        .send()
        .await
        .map_err(|e| AppError::bad(format!("DAV request failed: {e}")))?;
    let status = res.status().as_u16();
    let text = res.text().await.unwrap_or_default();
    check_dav_status(status, &text, true)?;
    Ok((status, text))
}

/// CalDAV `calendar-query` REPORT (RFC 4791) for one component type, e.g. `VTODO`.
pub async fn calendar_query(
    url: &str,
    component: &str,
    auth_user: Option<&str>,
    auth_pass: Option<&str>,
) -> AppResult<String> {
    let body = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<c:calendar-query xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">
  <d:prop><d:getetag/><c:calendar-data/></d:prop>
  <c:filter><c:comp-filter name="VCALENDAR"><c:comp-filter name="{component}"/></c:comp-filter></c:filter>
</c:calendar-query>"#
    );
    let client = crate::http::client();
    let method = reqwest::Method::from_bytes(b"REPORT").unwrap_or(reqwest::Method::GET);
    let req = apply_auth(
        client
            .request(method, url)
            .header("Depth", "1")
            .header(CONTENT_TYPE, "application/xml; charset=utf-8")
            .body(body),
        auth_user,
        auth_pass,
    );
    let res = req
        .send()
        .await
        .map_err(|e| AppError::bad(format!("DAV request failed: {e}")))?;
    let status = res.status().as_u16();
    let text = res.text().await.unwrap_or_default();
    check_dav_status(status, &text, true)?;
    Ok(text)
}

/// Create or replace a calendar/addressbook object.
pub async fn put(
    url: &str,
    content_type: &str,
    body: &str,
    auth_user: Option<&str>,
    auth_pass: Option<&str>,
) -> AppResult<u16> {
    let client = crate::http::client();
    let req = apply_auth(
        client
            .put(url)
            .header(CONTENT_TYPE, content_type)
            .body(body.to_string()),
        auth_user,
        auth_pass,
    );
    let res = req
        .send()
        .await
        .map_err(|e| AppError::bad(format!("DAV PUT failed: {e}")))?;
    let status = res.status().as_u16();
    let text = res.text().await.unwrap_or_default();
    check_dav_status(status, &text, false)?;
    Ok(status)
}

/// Remove a calendar/addressbook object. 404 is treated as success (already gone).
pub async fn delete(
    url: &str,
    auth_user: Option<&str>,
    auth_pass: Option<&str>,
) -> AppResult<u16> {
    let client = crate::http::client();
    let req = apply_auth(client.delete(url), auth_user, auth_pass);
    let res = req
        .send()
        .await
        .map_err(|e| AppError::bad(format!("DAV DELETE failed: {e}")))?;
    let status = res.status().as_u16();
    if status == 404 {
        return Ok(status);
    }
    let text = res.text().await.unwrap_or_default();
    check_dav_status(status, &text, false)?;
    Ok(status)
}

/// Stable object URL under a collection: `{collection}/{safe-uid}.{ext}`.
pub fn object_url(collection: &str, uid: &str, ext: &str) -> String {
    let base = collection.trim_end_matches('/');
    let safe: String = uid
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '@' | '.') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let safe = if safe.is_empty() {
        "item".into()
    } else {
        safe
    };
    format!("{base}/{safe}.{ext}")
}

pub(crate) fn ical_escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace(';', "\\;")
        .replace(',', "\\,")
        .replace('\n', "\\n")
        .replace('\r', "")
}

pub(crate) fn ical_fold(line: &str) -> String {
    let bytes = line.as_bytes();
    if bytes.len() <= 75 {
        return line.to_string();
    }
    let mut out = String::new();
    let mut start = 0;
    while start < bytes.len() {
        let mut end = (start + 75).min(bytes.len());
        while end > start && !line.is_char_boundary(end) {
            end -= 1;
        }
        if start > 0 {
            out.push_str("\r\n ");
        }
        out.push_str(&line[start..end]);
        start = end;
    }
    out
}

fn dt_prop(name: &str, ts: i64, all_day: bool, tzid: Option<&str>) -> String {
    if all_day {
        let d = Utc
            .timestamp_opt(ts, 0)
            .single()
            .unwrap_or_else(Utc::now)
            .format("%Y%m%d");
        return format!("{name};VALUE=DATE:{d}");
    }
    if let Some(tz) = tzid.filter(|t| !t.is_empty() && *t != "UTC") {
        // Store as UTC instant labeled with TZID: servers accept this; ideal would convert.
        let d = Utc
            .timestamp_opt(ts, 0)
            .single()
            .unwrap_or_else(Utc::now)
            .format("%Y%m%dT%H%M%S");
        return format!("{name};TZID={tz}:{d}");
    }
    let d = Utc
        .timestamp_opt(ts, 0)
        .single()
        .unwrap_or_else(Utc::now)
        .format("%Y%m%dT%H%M%SZ");
    format!("{name}:{d}")
}

/// Minimal VCALENDAR wrapping one VEVENT from a local event row.
pub fn build_event_ics(e: &event::Model) -> String {
    let stamp = Utc::now().format("%Y%m%dT%H%M%SZ");
    let mut lines = vec![
        "BEGIN:VCALENDAR".into(),
        "PRODID:-//PeltyMail//EN".into(),
        "VERSION:2.0".into(),
        "CALSCALE:GREGORIAN".into(),
        "BEGIN:VEVENT".into(),
        format!("UID:{}", e.uid),
        format!("DTSTAMP:{stamp}"),
        dt_prop("DTSTART", e.start_at, e.all_day, e.tzid.as_deref()),
        dt_prop("DTEND", e.end_at, e.all_day, e.tzid.as_deref()),
        format!("SUMMARY:{}", ical_escape(&e.summary)),
    ];
    if let Some(d) = e.description.as_deref().filter(|s| !s.is_empty()) {
        lines.push(format!("DESCRIPTION:{}", ical_escape(d)));
    }
    if let Some(l) = e.location.as_deref().filter(|s| !s.is_empty()) {
        lines.push(format!("LOCATION:{}", ical_escape(l)));
    }
    if let Some(r) = e.rrule.as_deref().filter(|s| !s.is_empty()) {
        lines.push(format!("RRULE:{}", r.trim_start_matches("RRULE:")));
    }
    lines.push("END:VEVENT".into());
    lines.push("END:VCALENDAR".into());
    lines
        .iter()
        .map(|l| ical_fold(l))
        .collect::<Vec<_>>()
        .join("\r\n")
        + "\r\n"
}

/// Minimal vCard 3.0 from a local contact row.
pub fn build_vcard(c: &contact::Model) -> String {
    let uid = c
        .external_id
        .clone()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("peltymail-{}", c.id));
    let fn_name = c
        .name
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| c.email.clone());
    let mut lines = vec![
        "BEGIN:VCARD".into(),
        "VERSION:3.0".into(),
        format!("UID:{}", uid),
        format!("FN:{}", ical_escape(&fn_name)),
        format!("EMAIL;TYPE=INTERNET:{}", c.email),
    ];
    if let Some(t) = c.phone.as_deref().filter(|s| !s.is_empty()) {
        lines.push(format!("TEL;TYPE=VOICE:{}", ical_escape(t)));
    }
    if let Some(o) = c.org.as_deref().filter(|s| !s.is_empty()) {
        lines.push(format!("ORG:{}", ical_escape(o)));
    }
    if let Some(n) = c.notes.as_deref().filter(|s| !s.is_empty()) {
        lines.push(format!("NOTE:{}", ical_escape(n)));
    }
    lines.push("END:VCARD".into());
    lines.join("\r\n") + "\r\n"
}

/// Extract getctag / sync-token hints from a multistatus body.
pub fn extract_ctag(body: &str) -> Option<String> {
    for tag in ["getctag", "sync-token", "syncToken"] {
        let open = format!("<{tag}");
        if let Some(i) = body.find(&open) {
            if let Some(gt) = body[i..].find('>') {
                let rest = &body[i + gt + 1..];
                if let Some(end) = rest.find('<') {
                    let v = rest[..end].trim();
                    if !v.is_empty() {
                        return Some(v.to_string());
                    }
                }
            }
        }
    }
    None
}

/// Split multistatus / calendar-data payloads into VEVENT blocks.
pub fn vevent_blocks(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    for chunk in body.split("BEGIN:VEVENT") {
        if let Some((inner, _)) = chunk.split_once("END:VEVENT") {
            out.push(format!("BEGIN:VEVENT{inner}END:VEVENT"));
        }
    }
    out
}

/// Split into VCARD blocks.
pub fn vcard_blocks(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    for chunk in body.split("BEGIN:VCARD") {
        if chunk.contains("END:VCARD") {
            out.push(format!("BEGIN:VCARD{chunk}"));
        }
    }
    out
}

#[derive(Debug, Default)]
pub struct VCard {
    pub uid: Option<String>,
    pub fn_name: Option<String>,
    pub email: Option<String>,
    pub tel: Option<String>,
    pub org: Option<String>,
    pub note: Option<String>,
}

pub fn parse_vcard(text: &str) -> Option<VCard> {
    let mut c = VCard::default();
    for raw in text.lines() {
        let line = raw.trim_end_matches('\r');
        if line.starts_with(' ') || line.starts_with('\t') {
            continue;
        }
        let upper = line.to_ascii_uppercase();
        if upper.starts_with("UID:") {
            c.uid = Some(line[4..].trim().to_string());
        } else if upper.starts_with("FN:") {
            c.fn_name = Some(line[3..].trim().to_string());
        } else if upper.starts_with("EMAIL") {
            if let Some(v) = line.split(':').next_back() {
                let e = v.trim().to_lowercase();
                if e.contains('@') {
                    c.email = Some(e);
                }
            }
        } else if upper.starts_with("TEL") {
            if let Some(v) = line.split(':').next_back() {
                let t = v.trim();
                if !t.is_empty() {
                    c.tel = Some(t.to_string());
                }
            }
        } else if upper.starts_with("ORG:") {
            c.org = Some(line[4..].trim().replace(';', " · "));
        } else if upper.starts_with("NOTE:") {
            c.note = Some(line[5..].trim().to_string());
        }
    }
    if c.email.is_some() || c.uid.is_some() {
        Some(c)
    } else {
        None
    }
}

pub const CALDAV_PROPFIND: &str = r#"<?xml version="1.0"?>
<d:propfind xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav" xmlns:cs="http://calendarserver.org/ns/">
  <d:prop>
    <d:displayname/>
    <cs:getctag/>
    <d:sync-token/>
    <c:calendar-data/>
  </d:prop>
</d:propfind>"#;

pub const CARDDAV_PROPFIND: &str = r#"<?xml version="1.0"?>
<d:propfind xmlns:d="DAV:" xmlns:card="urn:ietf:params:xml:ns:carddav">
  <d:prop>
    <d:getetag/>
    <card:address-data/>
  </d:prop>
</d:propfind>"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn object_url_sanitizes_uid() {
        assert_eq!(
            object_url("https://dav.example/cal/", "a@b/c", "ics"),
            "https://dav.example/cal/a@b-c.ics"
        );
    }

    #[test]
    fn event_ics_contains_uid_and_summary() {
        let e = event::Model {
            id: 1,
            calendar_id: 1,
            uid: "evt-1".into(),
            summary: "Hello, world".into(),
            description: Some("line1\nline2".into()),
            location: None,
            start_at: 1_700_000_000,
            end_at: 1_700_003_600,
            all_day: false,
            tzid: None,
            rrule: None,
            attendees: "[]".into(),
            raw_ics: None,
            updated_at: 0,
        };
        let ics = build_event_ics(&e);
        assert!(ics.contains("UID:evt-1"));
        assert!(ics.contains("SUMMARY:Hello\\, world"));
        assert!(ics.contains("BEGIN:VEVENT"));
    }

    #[test]
    fn vcard_contains_email() {
        let c = contact::Model {
            id: 9,
            user_id: 1,
            email: "a@b.c".into(),
            name: Some("Ada".into()),
            times: 0,
            last_used: 0,
            phone: Some("+1".into()),
            org: None,
            notes: None,
            avatar_url: None,
            source: "carddav".into(),
            external_id: Some("uid-9".into()),
            source_id: Some(1),
        };
        let v = build_vcard(&c);
        assert!(v.contains("UID:uid-9"));
        assert!(v.contains("EMAIL;TYPE=INTERNET:a@b.c"));
        assert!(v.contains("FN:Ada"));
    }
}
