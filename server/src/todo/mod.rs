//! Tasks (iCalendar VTODO) and memos (VJOURNAL), and the remote shapes every sync source
//! (CalDAV, Google Tasks, Microsoft To Do, Exchange) is mapped to.

pub mod remote;

use chrono::{TimeZone, Utc};

use crate::{
    calendar::{parse_line, unescape, unfold, when},
    dav::{ical_escape, ical_fold},
    entities::{memo, task},
};

/// A task as read from a remote source.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RemoteTask {
    /// Key stored as `tasks.uid`: iCal UID (CalDAV) or the provider's id.
    pub uid: String,
    pub title: String,
    pub notes: Option<String>,
    pub due_at: Option<i64>,
    pub completed: bool,
    pub completed_at: Option<i64>,
    pub priority: i32,
    /// CalDAV object URL or provider id.
    pub href: Option<String>,
    pub raw: Option<String>,
}

/// A memo as read from a remote source.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RemoteMemo {
    pub uid: String,
    pub title: String,
    pub body: Option<String>,
    pub href: Option<String>,
    pub raw: Option<String>,
}

fn non_empty(s: String) -> Option<String> {
    let t = s.trim();
    (!t.is_empty()).then(|| t.to_string())
}

/// First line of a text, used as a title when there is no summary.
pub fn first_line(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let mut out: String = line.chars().take(120).collect();
    if out.is_empty() {
        out = "(untitled)".into();
    }
    out
}

/// Properties of the first `name` component (nested components such as VALARM skipped).
fn component_props(text: &str, name: &str) -> Option<Vec<crate::calendar::Prop>> {
    let begin = format!("BEGIN:{name}");
    let end = format!("END:{name}");
    let mut inside = false;
    let mut depth = 0;
    let mut props = vec![];
    for line in unfold(text) {
        if !inside {
            if line.eq_ignore_ascii_case(&begin) {
                inside = true;
            }
            continue;
        }
        if depth == 0 && line.eq_ignore_ascii_case(&end) {
            return Some(props);
        }
        let upper = line.to_ascii_uppercase();
        if upper.starts_with("BEGIN:") {
            depth += 1;
            continue;
        }
        if upper.starts_with("END:") {
            depth -= 1;
            continue;
        }
        if depth == 0
            && let Some(p) = parse_line(&line)
        {
            props.push(p);
        }
    }
    None
}

pub fn parse_vtodo(text: &str) -> Option<RemoteTask> {
    let props = component_props(text, "VTODO")?;
    let mut t = RemoteTask { raw: Some(text.to_string()), ..Default::default() };
    let mut status_done = false;
    let mut percent_done = false;
    for p in &props {
        match p.name.as_str() {
            "UID" => t.uid = p.value.trim().to_string(),
            "SUMMARY" => t.title = unescape(&p.value),
            "DESCRIPTION" => t.notes = non_empty(unescape(&p.value)),
            "DUE" => t.due_at = when(p).map(|(ts, _, _)| ts),
            "COMPLETED" => t.completed_at = when(p).map(|(ts, _, _)| ts),
            "STATUS" => status_done = p.value.trim().eq_ignore_ascii_case("COMPLETED"),
            "PERCENT-COMPLETE" => percent_done = p.value.trim() == "100",
            "PRIORITY" => t.priority = p.value.trim().parse::<i32>().unwrap_or(0).clamp(0, 9),
            _ => {}
        }
    }
    if t.uid.is_empty() {
        return None;
    }
    t.completed = status_done || percent_done || t.completed_at.is_some();
    if t.title.trim().is_empty() {
        t.title = t.notes.as_deref().map(first_line).unwrap_or_else(|| "(untitled)".into());
    }
    Some(t)
}

pub fn parse_vjournal(text: &str) -> Option<RemoteMemo> {
    let props = component_props(text, "VJOURNAL")?;
    let mut m = RemoteMemo { raw: Some(text.to_string()), ..Default::default() };
    let mut descriptions = vec![];
    for p in &props {
        match p.name.as_str() {
            "UID" => m.uid = p.value.trim().to_string(),
            "SUMMARY" => m.title = unescape(&p.value),
            // VJOURNAL may carry several DESCRIPTION properties.
            "DESCRIPTION" => descriptions.push(unescape(&p.value)),
            _ => {}
        }
    }
    if m.uid.is_empty() {
        return None;
    }
    m.body = non_empty(descriptions.join("\n\n"));
    if m.title.trim().is_empty() {
        m.title = m.body.as_deref().map(first_line).unwrap_or_else(|| "(untitled)".into());
    }
    Some(m)
}

fn utc_stamp(ts: i64) -> String {
    Utc.timestamp_opt(ts, 0)
        .single()
        .unwrap_or_else(Utc::now)
        .format("%Y%m%dT%H%M%SZ")
        .to_string()
}

/// Due dates at UTC midnight are written as all-day (`VALUE=DATE`).
fn due_prop(ts: i64) -> String {
    if ts.rem_euclid(86_400) == 0 {
        let d = Utc.timestamp_opt(ts, 0).single().unwrap_or_else(Utc::now).format("%Y%m%d");
        format!("DUE;VALUE=DATE:{d}")
    } else {
        format!("DUE:{}", utc_stamp(ts))
    }
}

fn finish(lines: Vec<String>) -> String {
    lines.iter().map(|l| ical_fold(l)).collect::<Vec<_>>().join("\r\n") + "\r\n"
}

pub fn build_vtodo(t: &task::Model) -> String {
    let now = Utc::now().timestamp();
    let mut lines = vec![
        "BEGIN:VCALENDAR".into(),
        "PRODID:-//PeltyMail//EN".into(),
        "VERSION:2.0".into(),
        "BEGIN:VTODO".into(),
        format!("UID:{}", t.uid),
        format!("DTSTAMP:{}", utc_stamp(now)),
        format!("CREATED:{}", utc_stamp(t.created_at)),
        format!("LAST-MODIFIED:{}", utc_stamp(t.updated_at.max(t.created_at))),
        format!("SUMMARY:{}", ical_escape(&t.title)),
    ];
    if let Some(n) = t.notes.as_deref().filter(|s| !s.trim().is_empty()) {
        lines.push(format!("DESCRIPTION:{}", ical_escape(n)));
    }
    if let Some(d) = t.due_at {
        lines.push(due_prop(d));
    }
    if t.priority > 0 {
        lines.push(format!("PRIORITY:{}", t.priority.clamp(1, 9)));
    }
    if t.completed {
        lines.push("STATUS:COMPLETED".into());
        lines.push("PERCENT-COMPLETE:100".into());
        lines.push(format!("COMPLETED:{}", utc_stamp(t.completed_at.unwrap_or(now))));
    } else {
        lines.push("STATUS:NEEDS-ACTION".into());
    }
    lines.push("END:VTODO".into());
    lines.push("END:VCALENDAR".into());
    finish(lines)
}

pub fn build_vjournal(m: &memo::Model) -> String {
    let day = Utc
        .timestamp_opt(m.created_at, 0)
        .single()
        .unwrap_or_else(Utc::now)
        .format("%Y%m%d");
    let mut lines = vec![
        "BEGIN:VCALENDAR".into(),
        "PRODID:-//PeltyMail//EN".into(),
        "VERSION:2.0".into(),
        "BEGIN:VJOURNAL".into(),
        format!("UID:{}", m.uid),
        format!("DTSTAMP:{}", utc_stamp(Utc::now().timestamp())),
        format!("DTSTART;VALUE=DATE:{day}"),
        format!("CREATED:{}", utc_stamp(m.created_at)),
        format!("LAST-MODIFIED:{}", utc_stamp(m.updated_at.max(m.created_at))),
        format!("SUMMARY:{}", ical_escape(&m.title)),
    ];
    if let Some(b) = m.body.as_deref().filter(|s| !s.trim().is_empty()) {
        lines.push(format!("DESCRIPTION:{}", ical_escape(b)));
    }
    lines.push("END:VJOURNAL".into());
    lines.push("END:VCALENDAR".into());
    finish(lines)
}

/// (absolute object URL, calendar-data) pairs from a CalDAV multistatus response.
pub fn multistatus_objects(collection: &str, body: &str) -> Vec<(String, String)> {
    let Some(doc) = crate::ews::parse_xml(body) else {
        return vec![];
    };
    let base = url::Url::parse(collection).ok();
    let mut responses = vec![];
    doc.find_all("response", &mut responses);
    let mut out = vec![];
    for r in responses {
        let Some(href) = r.text_of("href") else { continue };
        let Some(data) = r.find("calendar-data").map(|n| n.text.trim().to_string()) else {
            continue;
        };
        if data.is_empty() {
            continue;
        }
        let abs = base
            .as_ref()
            .and_then(|b| b.join(&href).ok())
            .map(|u| u.to_string())
            .unwrap_or(href);
        out.push((abs, data));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const VTODO: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VTODO\r\nUID:abc-123\r\nSUMMARY:Pay invoice\\, then file it\r\nDESCRIPTION:Line one\\nLine two\r\nDUE;VALUE=DATE:20260120\r\nPRIORITY:1\r\nSTATUS:NEEDS-ACTION\r\nBEGIN:VALARM\r\nACTION:DISPLAY\r\nDESCRIPTION:Reminder\r\nEND:VALARM\r\nEND:VTODO\r\nEND:VCALENDAR\r\n";

    #[test]
    fn parses_vtodo() {
        let t = parse_vtodo(VTODO).unwrap();
        assert_eq!(t.uid, "abc-123");
        assert_eq!(t.title, "Pay invoice, then file it");
        assert_eq!(t.notes.as_deref(), Some("Line one\nLine two"));
        assert_eq!(t.due_at, Some(1_768_867_200));
        assert_eq!(t.priority, 1);
        assert!(!t.completed);
        let done = parse_vtodo(&VTODO.replace("STATUS:NEEDS-ACTION", "STATUS:COMPLETED\r\nCOMPLETED:20260118T101500Z")).unwrap();
        assert!(done.completed);
        assert_eq!(done.completed_at, Some(1_768_731_300));
    }

    fn model() -> task::Model {
        task::Model {
            id: 1,
            list_id: 1,
            uid: "u-1".into(),
            title: "Ship; it, now".into(),
            notes: Some("multi\nline".into()),
            due_at: Some(1_768_867_200),
            completed: true,
            completed_at: Some(1_768_731_300),
            priority: 5,
            raw_ics: None,
            remote_href: None,
            created_at: 1_768_000_000,
            updated_at: 1_768_100_000,
        }
    }

    #[test]
    fn vtodo_roundtrip() {
        let ics = build_vtodo(&model());
        assert!(ics.contains("DUE;VALUE=DATE:20260120\r\n"));
        let back = parse_vtodo(&ics).unwrap();
        assert_eq!(back.title, "Ship; it, now");
        assert_eq!(back.notes.as_deref(), Some("multi\nline"));
        assert_eq!(back.due_at, Some(1_768_867_200));
        assert!(back.completed);
        assert_eq!(back.completed_at, Some(1_768_731_300));
        assert_eq!(back.priority, 5);
        let mut timed = model();
        timed.due_at = Some(1_768_867_200 + 3600);
        assert!(build_vtodo(&timed).contains("DUE:20260120T010000Z"));
    }

    #[test]
    fn vjournal_roundtrip_and_title_fallback() {
        let m = memo::Model {
            id: 1,
            list_id: 1,
            uid: "m-1".into(),
            title: "Ideas".into(),
            body: Some("one\ntwo".into()),
            raw_ics: None,
            remote_href: None,
            created_at: 1_768_000_000,
            updated_at: 1_768_000_000,
        };
        let back = parse_vjournal(&build_vjournal(&m)).unwrap();
        assert_eq!(back.title, "Ideas");
        assert_eq!(back.body.as_deref(), Some("one\ntwo"));
        let untitled = "BEGIN:VJOURNAL\r\nUID:x\r\nDESCRIPTION:  \r\nDESCRIPTION:Shopping list\\nmilk\r\nEND:VJOURNAL";
        assert_eq!(parse_vjournal(untitled).unwrap().title, "Shopping list");
    }

    #[test]
    fn reads_multistatus() {
        let body = r#"<?xml version="1.0"?>
<d:multistatus xmlns:d="DAV:" xmlns:cal="urn:ietf:params:xml:ns:caldav">
 <d:response><d:href>/dav/cal/tasks/abc-123.ics</d:href>
  <d:propstat><d:prop><d:getetag>"1"</d:getetag>
   <cal:calendar-data>BEGIN:VCALENDAR&#13;
BEGIN:VTODO&#13;
UID:abc-123&#13;
SUMMARY:Q&amp;A prep&#13;
END:VTODO&#13;
END:VCALENDAR&#13;
</cal:calendar-data></d:prop></d:propstat></d:response>
 <d:response><d:href>/dav/cal/tasks/</d:href><d:propstat><d:prop/></d:propstat></d:response>
</d:multistatus>"#;
        let objs = multistatus_objects("https://dav.example.com/dav/cal/tasks/", body);
        assert_eq!(objs.len(), 1);
        assert_eq!(objs[0].0, "https://dav.example.com/dav/cal/tasks/abc-123.ics");
        let t = parse_vtodo(&objs[0].1).unwrap();
        assert_eq!(t.title, "Q&A prep");
    }
}
