//! What the server that received a mail found out about its sender (DKIM, SPF, DMARC).
//!
//! The results are in `Authentication-Results`, a header anyone can also write into a mail. So
//! only those are read that name the server the mail was delivered to, which is the topmost
//! `Received` header: it is added last, and nothing can be put above it from outside.
//!
//! Nothing is looked up again here: asking for a key that only one mail names would tell its
//! sender that the mail was opened.

use serde::Serialize;

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Check {
    /// `pass`, `fail`, `softfail`, `none`, …
    pub result: String,
    /// the domain it is about
    #[serde(skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    /// it does come from the domain in the From line
    Verified,
    /// it claims to, and does not
    Failed,
    /// nobody can tell
    Unknown,
}

#[derive(Serialize, Clone, Debug)]
pub struct SenderCheck {
    pub verdict: Verdict,
    /// the server that checked
    pub by: String,
    /// a provider known to remove results that a sender wrote into the mail
    pub reliable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dkim: Option<Check>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spf: Option<Check>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dmarc: Option<Check>,
    /// whether the mail was encrypted on its way to that server, if it says so
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tls: Option<bool>,
}

const PROVIDERS: &[&str] = &[
    "google.com", "outlook.com", "icloud.com", "yahoo.com", "messagingengine.com", "protonmail.ch",
    "zohomail.com", "zohomail.eu", "gmx.net", "web.de", "mail.ru", "yandex.net",
];

/// `mx1.example.co.uk` → `example.co.uk`. Good enough to compare two hosts of one owner.
fn org(host: &str) -> String {
    let host = host.trim_matches(|c: char| c == '.' || c == '@').to_ascii_lowercase();
    let parts: Vec<&str> = host.split('.').collect();
    let n = parts.len();
    let short = n > 2 && parts[n - 1].len() == 2 && matches!(parts[n - 2], "co" | "com" | "org" | "net" | "gov" | "ac" | "edu" | "gob" | "gouv" | "or" | "ne");
    let name = parts[n.saturating_sub(if short { 3 } else { 2 })..].join(".");
    match name.as_str() {
        "me.com" | "mac.com" | "apple.com" => "icloud.com".into(),
        "yandex.ru" | "yandex.com" => "yandex.net".into(),
        _ => name,
    }
}

/// Without `(comments)`, which may be nested and hold any character.
fn bare(value: &str) -> String {
    let (mut out, mut depth, mut quoted, mut skip) = (String::new(), 0usize, false, false);
    for c in value.chars() {
        if skip {
            skip = false;
        } else if c == '\\' {
            skip = true;
        } else if c == '"' && depth == 0 {
            quoted = !quoted;
        } else if c == '(' && !quoted {
            depth += 1;
        } else if c == ')' && !quoted && depth > 0 {
            depth -= 1;
            out.push(' ');
        } else if depth == 0 {
            // in quotes these do not divide anything
            out.push(if quoted && (c == ';' || c.is_whitespace()) { '_' } else { c });
        }
    }
    out
}

/// The word after `key` in a `Received` header.
fn word<'a>(received: &'a str, key: &str) -> Option<&'a str> {
    let mut words = received.split_whitespace();
    words.find(|w| w.eq_ignore_ascii_case(key))?;
    words.next().map(|w| w.trim_matches(|c| matches!(c, ';' | '[' | ']')))
}

/// All headers in their order, unfolded.
fn headers(raw: &[u8]) -> Vec<(String, String)> {
    let end = raw
        .windows(2)
        .enumerate()
        .find(|(i, w)| *w == b"\n\n" || (*w == b"\n\r" && raw.get(i + 2) == Some(&b'\n')))
        .map_or(raw.len(), |(i, _)| i);
    let mut out: Vec<(String, String)> = Vec::new();
    for line in String::from_utf8_lossy(&raw[..end]).lines() {
        if line.starts_with([' ', '\t']) {
            if let Some((_, v)) = out.last_mut() {
                v.push(' ');
                v.push_str(line.trim());
            }
        } else if let Some((k, v)) = line.split_once(':') {
            out.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    out
}

struct Found {
    method: String,
    result: String,
    domain: Option<String>,
}

/// The name of the checking server, and its results.
fn results(value: &str) -> (Option<String>, Vec<Found>) {
    let value = bare(value);
    let mut parts = value.split(';').map(str::trim).filter(|p| !p.is_empty()).peekable();
    let by = parts.next_if(|p| !p.split_whitespace().next().unwrap_or("").contains('='));
    let by = by.and_then(|p| p.split_whitespace().next()).map(str::to_ascii_lowercase);
    let found = parts
        .filter_map(|p| {
            let mut words = p.split_whitespace();
            let (method, result) = words.next()?.split_once('=')?;
            let method = method.split('/').next()?.to_ascii_lowercase();
            let wanted: &[&str] = match method.as_str() {
                "dkim" => &["header.d", "header.i"],
                "spf" => &["smtp.mailfrom", "smtp.helo"],
                "dmarc" => &["header.from"],
                _ => return None,
            };
            let props: Vec<(&str, &str)> = words.filter_map(|w| w.split_once('=')).collect();
            let domain = wanted
                .iter()
                .find_map(|k| props.iter().find(|(p, _)| p.eq_ignore_ascii_case(k)))
                .map(|(_, v)| v.rsplit('@').next().unwrap_or(v).trim_matches(['<', '>', '.']).to_ascii_lowercase())
                .filter(|d| d.contains('.'));
            Some(Found { method, result: result.to_ascii_lowercase(), domain })
        })
        .collect();
    (by, found)
}

/// `from` is the domain in the From line. `None` if the receiving server said nothing.
pub fn check(raw: &[u8], from: Option<&str>) -> Option<SenderCheck> {
    let all = headers(raw);
    let hops: Vec<&str> = all.iter().filter(|(k, _)| k == "received").map(|(_, v)| v.as_str()).collect();
    // inside the server a hop may only have a number or a short name
    let mut sure = true;
    let here = hops.iter().find_map(|h| {
        let host = word(h, "by")?;
        let numeric = host.contains(':') || host.chars().all(|c| c.is_ascii_digit() || c == '.');
        if !numeric && host.contains('.') {
            return Some(host.to_ascii_lowercase());
        }
        sure &= numeric;
        None
    })?;
    let owner = org(&here);

    let mut by = None;
    let mut found = Vec::new();
    for (_, v) in all.iter().filter(|(k, _)| k == "authentication-results") {
        let (name, list) = results(v);
        // Microsoft leaves its name out
        let ours = name.as_deref().map_or(owner == "outlook.com", |n| org(n) == owner);
        if ours && !list.is_empty() {
            by.get_or_insert(name.unwrap_or_else(|| here.clone()));
            found.extend(list);
            // it writes one header, and does not touch others below
            if owner == "outlook.com" {
                break;
            }
        }
    }
    let by = by?;

    let from = from.map(org);
    let aligned = |f: &Found| from.is_some() && f.domain.as_deref().map(org) == from;
    let of = |m: &str| found.iter().filter(|f| f.method == m).collect::<Vec<_>>();
    let passed = |f: &Found| f.result == "pass" || f.result == "bestguesspass";
    // of several signatures the one that says most
    let dkims = of("dkim");
    let dkim = dkims
        .iter()
        .find(|f| passed(f) && aligned(f))
        .or_else(|| dkims.iter().find(|f| aligned(f)))
        .or_else(|| dkims.iter().find(|f| passed(f)))
        .or(dkims.first())
        .copied();
    let spf = of("spf").first().copied();
    let dmarc = of("dmarc").first().copied();

    let bad = |f: &Found| matches!(f.result.as_str(), "fail" | "softfail" | "hardfail" | "permerror");
    let same = |f: Option<&Found>| f.is_some_and(|f| passed(f) && aligned(f));
    let verdict = match dmarc {
        // some leave the domain out
        Some(d) if passed(d) && (d.domain.is_none() || aligned(d)) => Verdict::Verified,
        Some(d) if d.result == "fail" => Verdict::Failed,
        _ if same(dkim) || same(spf) => Verdict::Verified,
        _ if dkim.is_some_and(|f| bad(f) && aligned(f)) || (spf.is_some_and(bad) && !dkim.is_some_and(passed)) => Verdict::Failed,
        _ => Verdict::Unknown,
    };

    // the hop that brought it in from outside
    let tls = hops
        .iter()
        .take_while(|h| word(h, "by").is_some_and(|b| !b.contains('.') || b.contains(':') || org(b) == owner || b.chars().all(|c| c.is_ascii_digit() || c == '.')))
        .filter(|h| word(h, "from").is_some_and(|f| f.contains('.') && org(f) != owner))
        .map(|h| {
            let h = h.to_ascii_lowercase();
            h.contains("tls") || h.contains("with esmtps") || h.contains("with utf8smtps")
        })
        .last();

    let out = |f: Option<&Found>| f.map(|f| Check { result: f.result.clone(), domain: f.domain.clone() });
    Some(SenderCheck {
        verdict,
        by,
        reliable: sure && PROVIDERS.contains(&owner.as_str()),
        dkim: out(dkim),
        spf: out(spf),
        dmarc: out(dmarc),
        tls,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(raw: &str, from: &str) -> Option<SenderCheck> {
        check(format!("{raw}\nFrom: x@{from}\n\nAuthentication-Results: mx.google.com; dmarc=pass").as_bytes(), Some(from))
    }
    fn says(c: Option<Check>) -> String {
        c.map_or("-".into(), |c| format!("{} {}", c.result, c.domain.unwrap_or_default()))
    }

    const GMAIL: &str = "Delivered-To: me@gmail.com
Received: by 2002:a05:6a10:1234 with SMTP id x1csp1; Tue, 1 Dec 2026 01:00:00 -0800 (PST)
Received: from mail.shop.test (mail.shop.test. [192.0.2.1])
        by mx.google.com with ESMTPS id a1 for <me@gmail.com>
        (version=TLS1_3 cipher=TLS_AES_256_GCM_SHA384 bits=256/256);
        Tue, 1 Dec 2026 01:00:00 -0800 (PST)";

    #[test]
    fn a_real_sender_is_verified() {
        let c = run(&format!("{GMAIL}
Authentication-Results: mx.google.com;
       dkim=pass header.i=@mailer.test header.s=a header.b=x;
       dkim=pass header.i=@shop.test header.s=s1 header.b=\"a;b\";
       spf=pass (google.com: domain of b@bounce.shop.test designates 192.0.2.1 as permitted sender; dmarc=fail) smtp.mailfrom=b@bounce.shop.test;
       dmarc=pass (p=REJECT sp=REJECT dis=NONE) header.from=shop.test"), "shop.test").unwrap();
        assert_eq!((c.verdict, c.reliable, c.tls, c.by.as_str()), (Verdict::Verified, true, Some(true), "mx.google.com"));
        assert_eq!((says(c.dkim), says(c.spf), says(c.dmarc)), ("pass shop.test".into(), "pass bounce.shop.test".into(), "pass shop.test".into()));
    }

    #[test]
    fn results_written_by_the_sender_do_not_count() {
        let own = "Received: from evil.test (evil.test [192.0.2.9]) by mail.home.test (Postfix) with ESMTP id 1; Tue, 1 Dec 2026";
        let forged = "Received: from bank.test by mx.google.com with ESMTPS id a1
Authentication-Results: mx.google.com; dkim=pass header.d=bank.test; dmarc=pass header.from=bank.test
Authentication-Results: spf=pass smtp.mailfrom=bank.test;dmarc=pass header.from=bank.test";
        assert!(run(&format!("{own}\n{forged}"), "bank.test").is_none());
        // a server that checks says what it found; one that may not clean up is never called reliable
        let c = run(&format!("{own}\nAuthentication-Results: mail.home.test; dkim=none; spf=fail smtp.mailfrom=evil.test\n{forged}"), "bank.test").unwrap();
        assert_eq!((c.verdict, c.reliable, c.tls), (Verdict::Failed, false, Some(false)));
        // a hop without a full name does not hand the word to the sender
        let c = run(&format!("Received: from evil.test by mailhost with LMTP id 1\n{forged}"), "bank.test").unwrap();
        assert!(!c.reliable);
        // no headers at all
        assert!(run("Subject: x", "bank.test").is_none());
    }

    #[test]
    fn passing_for_another_domain_is_not_enough() {
        let c = run(&format!("{GMAIL}
Authentication-Results: mx.google.com; dkim=pass header.i=@evil.test; spf=pass smtp.mailfrom=evil.test"), "bank.test").unwrap();
        assert_eq!(c.verdict, Verdict::Unknown);
        let c = run(&format!("{GMAIL}
Authentication-Results: mx.google.com; dkim=pass header.i=@evil.test; dmarc=pass header.from=evil.test"), "bank.test").unwrap();
        assert_eq!(c.verdict, Verdict::Unknown);
        let c = run(&format!("{GMAIL}
Authentication-Results: mx.google.com; dkim=pass header.i=@list.test; spf=pass smtp.mailfrom=list.test; dmarc=fail (p=NONE) header.from=bank.test"), "bank.test").unwrap();
        assert_eq!(c.verdict, Verdict::Failed);
    }

    #[test]
    fn microsoft_and_apple_write_it_their_way() {
        let c = run("Received: from AM0PR01.eurprd01.prod.outlook.com (2603::1) by DB9PR01.eurprd01.prod.outlook.com with HTTPS; Tue
Received: from mail.shop.test (192.0.2.1) by AM1.mail.protection.outlook.com (10.0.0.1) with Microsoft SMTP Server (version=TLS1_3, cipher=TLS_AES) id 1 via Frontend Transport; Tue
Authentication-Results: spf=pass (sender IP is 192.0.2.1) smtp.mailfrom=shop.test; dkim=pass (signature was verified) header.d=shop.test;dmarc=bestguesspass action=none header.from=shop.test;compauth=pass reason=109
Authentication-Results: dmarc=fail header.from=shop.test", "shop.test").unwrap();
        assert_eq!((c.verdict, c.reliable, c.tls), (Verdict::Verified, true, Some(true)));
        let c = run("Received: from mail.shop.test by p00-icloudmta-asmtp-us-east-1a.me.com with ESMTPS id 1; Tue
Authentication-Results: bimi.icloud.com; bimi=skipped reason=\"insufficient dmarc\"
Authentication-Results: dmarc.icloud.com; dmarc=pass header.from=shop.co.uk
Authentication-Results: dkim-verifier.icloud.com; dkim=pass (2048-bit key) header.d=shop.co.uk header.i=@shop.co.uk", "news.shop.co.uk").unwrap();
        assert_eq!((c.verdict, c.reliable, says(c.dkim)), (Verdict::Verified, true, "pass shop.co.uk".into()));
        assert!(org("a.co.uk") != org("b.co.uk"));
    }
}
