//! Calendar invitations (iTIP over email, RFC 5546): reading REQUEST/CANCEL invites and
//! building REPLY messages for Accept / Maybe / Decline.

use chrono::{NaiveDate, NaiveDateTime, TimeZone, Utc};
use mail_parser::MessageParser;
use serde::Serialize;

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Attendee {
    pub email: String,
    pub name: Option<String>,
    /// NEEDS-ACTION | ACCEPTED | DECLINED | TENTATIVE
    pub status: String,
}

#[derive(Serialize, Debug, Clone)]
pub struct Invite {
    /// REQUEST | CANCEL | REPLY | PUBLISH
    pub method: String,
    pub uid: String,
    pub sequence: i64,
    pub summary: String,
    pub location: Option<String>,
    pub description: Option<String>,
    /// Unix seconds when the time is absolute (UTC or floating read as UTC)
    pub start: Option<i64>,
    pub end: Option<i64>,
    pub all_day: bool,
    /// set when times are in a named zone; start/end are then wall-clock times in that zone
    pub tzid: Option<String>,
    pub organizer: Option<Attendee>,
    pub attendees: Vec<Attendee>,
    #[serde(skip)]
    raw: String,
}

/// One content line: NAME;PARAM=V;PARAM2=V:VALUE
#[derive(Debug, Clone)]
pub(crate) struct Prop {
    pub(crate) name: String,
    params: Vec<(String, String)>,
    pub(crate) value: String,
    line: String,
}

impl Prop {
    pub(crate) fn param(&self, k: &str) -> Option<&str> {
        self.params
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(k))
            .map(|(_, v)| v.as_str())
    }
}

pub(crate) fn unfold(text: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if (line.starts_with(' ') || line.starts_with('\t')) && !out.is_empty() {
            out.last_mut().unwrap().push_str(&line[1..]);
        } else if !line.is_empty() {
            out.push(line.to_string());
        }
    }
    out
}

pub(crate) fn parse_line(line: &str) -> Option<Prop> {
    // find the first ':' that is not inside a quoted parameter
    let mut in_q = false;
    let mut split = None;
    for (i, c) in line.char_indices() {
        match c {
            '"' => in_q = !in_q,
            ':' if !in_q => {
                split = Some(i);
                break;
            }
            _ => {}
        }
    }
    let i = split?;
    let (head, value) = (&line[..i], &line[i + 1..]);
    let mut parts = head.split(';');
    let name = parts.next()?.to_ascii_uppercase();
    let params = parts
        .filter_map(|p| p.split_once('='))
        .map(|(k, v)| (k.to_ascii_uppercase(), v.trim_matches('"').to_string()))
        .collect();
    Some(Prop {
        name,
        params,
        value: value.to_string(),
        line: line.to_string(),
    })
}

pub(crate) fn unescape(v: &str) -> String {
    v.replace("\\n", "\n")
        .replace("\\N", "\n")
        .replace("\\,", ",")
        .replace("\\;", ";")
        .replace("\\\\", "\\")
}

fn escape(v: &str) -> String {
    v.replace('\\', "\\\\")
        .replace(';', "\\;")
        .replace(',', "\\,")
        .replace('\n', "\\n")
}

fn mailto(v: &str) -> String {
    let v = v.trim();
    v.strip_prefix("mailto:")
        .or_else(|| v.strip_prefix("MAILTO:"))
        .unwrap_or(v)
        .to_lowercase()
}

fn person(p: &Prop) -> Attendee {
    Attendee {
        email: mailto(&p.value),
        name: p.param("CN").map(str::to_string).filter(|s| !s.is_empty()),
        status: p
            .param("PARTSTAT")
            .unwrap_or("NEEDS-ACTION")
            .to_ascii_uppercase(),
    }
}

/// (unix seconds, all-day, tzid)
pub(crate) fn when(p: &Prop) -> Option<(i64, bool, Option<String>)> {
    let v = p.value.trim();
    if p.param("VALUE") == Some("DATE") || v.len() == 8 {
        let d = NaiveDate::parse_from_str(v, "%Y%m%d").ok()?;
        return Some((d.and_hms_opt(0, 0, 0)?.and_utc().timestamp(), true, None));
    }
    if let Some(z) = v.strip_suffix('Z') {
        let t = NaiveDateTime::parse_from_str(z, "%Y%m%dT%H%M%S").ok()?;
        return Some((Utc.from_utc_datetime(&t).timestamp(), false, None));
    }
    let t = NaiveDateTime::parse_from_str(v, "%Y%m%dT%H%M%S").ok()?;
    Some((
        t.and_utc().timestamp(),
        false,
        p.param("TZID").map(str::to_string),
    ))
}

pub fn parse(text: &str) -> Option<Invite> {
    let lines = unfold(text);
    let mut method = "PUBLISH".to_string();
    let mut depth_event = false;
    let mut seen_event = false;
    let mut inv = Invite {
        method: String::new(),
        uid: String::new(),
        sequence: 0,
        summary: String::new(),
        location: None,
        description: None,
        start: None,
        end: None,
        all_day: false,
        tzid: None,
        organizer: None,
        attendees: vec![],
        raw: text.to_string(),
    };
    for l in &lines {
        let Some(p) = parse_line(l) else { continue };
        match (p.name.as_str(), p.value.to_ascii_uppercase().as_str()) {
            ("METHOD", _) if !depth_event => method = p.value.trim().to_ascii_uppercase(),
            ("BEGIN", "VEVENT") if !seen_event => depth_event = true,
            ("END", "VEVENT") if depth_event => {
                depth_event = false;
                seen_event = true;
            }
            _ if depth_event => match p.name.as_str() {
                "UID" => inv.uid = p.value.trim().to_string(),
                "SEQUENCE" => inv.sequence = p.value.trim().parse().unwrap_or(0),
                "SUMMARY" => inv.summary = unescape(&p.value),
                "LOCATION" => {
                    inv.location = Some(unescape(&p.value)).filter(|s| !s.trim().is_empty())
                }
                "DESCRIPTION" => {
                    inv.description = Some(unescape(&p.value)).filter(|s| !s.trim().is_empty())
                }
                "DTSTART" => {
                    if let Some((t, all_day, tz)) = when(&p) {
                        inv.start = Some(t);
                        inv.all_day = all_day;
                        inv.tzid = tz;
                    }
                }
                "DTEND" => inv.end = when(&p).map(|w| w.0),
                "ORGANIZER" => inv.organizer = Some(person(&p)),
                "ATTENDEE" => inv.attendees.push(person(&p)),
                _ => {}
            },
            _ => {}
        }
    }
    if !seen_event || inv.uid.is_empty() {
        return None;
    }
    inv.method = method;
    Some(inv)
}

/// Finds the first text/calendar part (inline or attached) of a raw message.
pub fn from_message(raw: &[u8]) -> Option<Invite> {
    let msg = MessageParser::default().parse(raw)?;
    for part in msg.parts() {
        let Some(ct) = part.content_type() else {
            continue;
        };
        let t = format!("{}/{}", ct.ctype(), ct.subtype().unwrap_or("")).to_ascii_lowercase();
        if t == "text/calendar" || t == "application/ics" {
            let text = String::from_utf8_lossy(&part.decoded()).to_string();
            if let Some(i) = parse(&text) {
                return Some(i);
            }
        }
    }
    None
}

impl Invite {
    pub fn status_of(&self, email: &str) -> Option<&str> {
        let e = email.to_lowercase();
        self.attendees
            .iter()
            .find(|a| a.email == e)
            .map(|a| a.status.as_str())
    }

    /// The invite as a standalone .ics file (for "add to calendar").
    pub fn ics(&self) -> String {
        let mut out = self.raw.replace("\r\n", "\n").replace('\n', "\r\n");
        if !out.ends_with("\r\n") {
            out.push_str("\r\n");
        }
        out
    }

    /// iTIP REPLY for `me` with `partstat` (ACCEPTED, TENTATIVE, DECLINED).
    pub fn reply(&self, me: &str, my_name: Option<&str>, partstat: &str) -> String {
        let lines = unfold(&self.raw);
        let mut keep: Vec<String> = vec![];
        // copy VTIMEZONE blocks and the event's identifying properties verbatim
        let mut in_tz = false;
        let mut in_ev = false;
        let mut done_ev = false;
        let mut ev_props: Vec<String> = vec![];
        for l in &lines {
            let up = l.to_ascii_uppercase();
            if up == "BEGIN:VTIMEZONE" {
                in_tz = true;
            }
            if in_tz {
                keep.push(l.clone());
                if up == "END:VTIMEZONE" {
                    in_tz = false;
                }
                continue;
            }
            if up == "BEGIN:VEVENT" && !done_ev {
                in_ev = true;
                continue;
            }
            if up == "END:VEVENT" && in_ev {
                in_ev = false;
                done_ev = true;
                continue;
            }
            if in_ev {
                if let Some(p) = parse_line(l) {
                    if [
                        "UID",
                        "SEQUENCE",
                        "DTSTART",
                        "DTEND",
                        "DURATION",
                        "SUMMARY",
                        "ORGANIZER",
                        "RECURRENCE-ID",
                        "LOCATION",
                    ]
                    .contains(&p.name.as_str())
                    {
                        ev_props.push(p.line.clone());
                    }
                }
            }
        }
        let stamp = Utc::now().format("%Y%m%dT%H%M%SZ");
        let cn = my_name
            .map(|n| format!(";CN=\"{}\"", n.replace('"', "")))
            .unwrap_or_default();
        let mut out = vec![
            "BEGIN:VCALENDAR".to_string(),
            "PRODID:-//PeltyMail//EN".into(),
            "VERSION:2.0".into(),
            "CALSCALE:GREGORIAN".into(),
            "METHOD:REPLY".into(),
        ];
        out.extend(keep);
        out.push("BEGIN:VEVENT".into());
        out.extend(ev_props);
        out.push(format!("DTSTAMP:{stamp}"));
        out.push(format!("ATTENDEE;PARTSTAT={partstat}{cn}:mailto:{me}"));
        out.push("END:VEVENT".into());
        out.push("END:VCALENDAR".into());
        out.iter().map(|l| fold(l)).collect::<Vec<_>>().join("\r\n") + "\r\n"
    }

    pub fn reply_subject(&self, partstat: &str) -> String {
        let verb = match partstat {
            "ACCEPTED" => "Accepted",
            "TENTATIVE" => "Tentative",
            _ => "Declined",
        };
        format!("{verb}: {}", self.summary)
    }

    pub fn reply_text(&self, me: &str, partstat: &str) -> String {
        let verb = match partstat {
            "ACCEPTED" => "accepted",
            "TENTATIVE" => "tentatively accepted",
            _ => "declined",
        };
        format!(
            "{me} has {verb} the invitation: {}",
            escape(&self.summary)
                .replace("\\,", ",")
                .replace("\\;", ";")
        )
    }
}

/// Lines longer than 75 octets are folded (RFC 5545 §3.1).
fn fold(line: &str) -> String {
    let mut out = String::new();
    let mut count = 0;
    for c in line.chars() {
        let n = c.len_utf8();
        if count + n > 75 {
            out.push_str("\r\n ");
            count = 1;
        }
        out.push(c);
        count += n;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const INVITE: &str = "BEGIN:VCALENDAR\r\nPRODID:-//Google Inc//Google Calendar 70.9054//EN\r\nVERSION:2.0\r\nMETHOD:REQUEST\r\nBEGIN:VTIMEZONE\r\nTZID:Europe/Bucharest\r\nBEGIN:STANDARD\r\nTZOFFSETFROM:+0300\r\nTZOFFSETTO:+0200\r\nDTSTART:19701025T040000\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\nBEGIN:VEVENT\r\nDTSTART;TZID=Europe/Bucharest:20261203T150000\r\nDTEND;TZID=Europe/Bucharest:20261203T160000\r\nDTSTAMP:20261126T090000Z\r\nORGANIZER;CN=Andrei Popescu:mailto:andrei@clientco.ro\r\nUID:abc123@google.com\r\nATTENDEE;CUTYPE=INDIVIDUAL;ROLE=REQ-PARTICIPANT;PARTSTAT=NEEDS-ACTION;CN=sales\r\n @veyriumlabs.test;X-NUM-GUESTS=0:mailto:sales@veyriumlabs.test\r\nATTENDEE;PARTSTAT=ACCEPTED;CN=Andrei Popescu:mailto:andrei@clientco.ro\r\nSEQUENCE:2\r\nSUMMARY:Ofertă hosting\\, discuție\r\nLOCATION:https://meet.google.com/abc-defg-hij\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

    #[test]
    fn parses_google_invite() {
        let i = parse(INVITE).unwrap();
        assert_eq!(i.method, "REQUEST");
        assert_eq!(i.uid, "abc123@google.com");
        assert_eq!(i.sequence, 2);
        assert_eq!(i.summary, "Ofertă hosting, discuție");
        assert_eq!(i.tzid.as_deref(), Some("Europe/Bucharest"));
        assert!(!i.all_day);
        assert_eq!(i.organizer.as_ref().unwrap().email, "andrei@clientco.ro");
        assert_eq!(i.status_of("SALES@veyriumlabs.test"), Some("NEEDS-ACTION"));
        assert_eq!(i.attendees.len(), 2);
    }

    #[test]
    fn builds_reply() {
        let i = parse(INVITE).unwrap();
        let r = i.reply("sales@veyriumlabs.test", Some("Sales"), "ACCEPTED");
        assert!(r.contains("METHOD:REPLY"));
        assert!(r.contains("UID:abc123@google.com"));
        assert!(r.contains("SEQUENCE:2"));
        assert!(r.contains("BEGIN:VTIMEZONE"));
        assert!(
            r.contains("ATTENDEE;PARTSTAT=ACCEPTED;CN=\"Sales\":mailto:sales@veyriumlabs.test")
        );
        assert!(
            !r.contains("andrei@clientco.ro\r\nATTENDEE;PARTSTAT=ACCEPTED;CN=Andrei"),
            "other attendees are not echoed"
        );
        assert!(r.lines().all(|l| l.len() <= 76));
        let back = parse(&r).unwrap();
        assert_eq!(back.method, "REPLY");
        assert_eq!(back.attendees[0].status, "ACCEPTED");
    }

    #[test]
    fn all_day() {
        let i = parse("BEGIN:VCALENDAR\nMETHOD:REQUEST\nBEGIN:VEVENT\nUID:x\nDTSTART;VALUE=DATE:20261224\nSUMMARY:Craciun\nEND:VEVENT\nEND:VCALENDAR").unwrap();
        assert!(i.all_day);
        assert_eq!(i.start, Some(1798070400));
    }
}
