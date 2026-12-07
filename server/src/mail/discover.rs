//! Finds the IMAP/SMTP servers for an email address, in the same order Thunderbird does:
//! the domain's own autoconfig file, Mozilla's ISPDB, DNS SRV records (RFC 6186), MX hints,
//! and finally a port probe of the usual host names.

use std::{collections::HashSet, net::IpAddr, time::Duration};

use futures::future::join_all;
use hickory_resolver::{TokioResolver, proto::rr::RData};
use serde::Serialize;
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpStream,
    time::timeout,
};
use tokio_rustls::{TlsConnector, rustls::pki_types::ServerName};

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Server {
    pub host: String,
    pub port: u16,
    /// "tls" | "starttls" | "none"
    pub security: &'static str,
}

#[derive(Serialize, Debug, Default)]
pub struct Discovered {
    pub imap: Option<Server>,
    pub smtp: Option<Server>,
    /// "email" or "localpart": what to log in with
    pub username: Option<&'static str>,
    /// "preset" | "autoconfig" | "ispdb" | "dns" | "mx" | "probe"
    pub source: Option<&'static str>,
    /// web preset key when the domain's mail is hosted by a big provider
    pub provider: Option<&'static str>,
    /// a probed server answered, but its certificate isn't valid for its name
    pub untrusted_cert: bool,
}

impl Discovered {
    fn complete(&self) -> bool {
        self.imap.is_some() && self.smtp.is_some()
    }

    /// Fills whatever is still missing; the first source that contributed is kept as `source`.
    fn fill(&mut self, imap: Option<Server>, smtp: Option<Server>, source: &'static str) {
        let before = self.imap.is_some() as u8 + self.smtp.is_some() as u8;
        if self.imap.is_none() {
            self.imap = imap;
        }
        if self.smtp.is_none() {
            self.smtp = smtp;
        }
        let after = self.imap.is_some() as u8 + self.smtp.is_some() as u8;
        if after > before && self.source.is_none() {
            self.source = Some(source);
        }
    }
}

const TOTAL_BUDGET: Duration = Duration::from_secs(15);
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_XML: usize = 256 * 1024;

/// MX host suffix -> web preset key
const HOSTED: &[(&str, &str)] = &[
    (".google.com", "gmail"),
    (".googlemail.com", "gmail"),
    (".mail.protection.outlook.com", "outlook"),
    (".outlook.com", "outlook"),
    (".mail.icloud.com", "icloud"),
    (".yahoodns.net", "yahoo"),
    (".messagingengine.com", "fastmail"),
];

fn hosted_servers(key: &str) -> (Server, Server) {
    let s = |host: &str, port, security| Server {
        host: host.into(),
        port,
        security,
    };
    match key {
        "gmail" => (
            s("imap.gmail.com", 993, "tls"),
            s("smtp.gmail.com", 465, "tls"),
        ),
        "outlook" => (
            s("outlook.office365.com", 993, "tls"),
            s("smtp.office365.com", 587, "starttls"),
        ),
        "icloud" => (
            s("imap.mail.me.com", 993, "tls"),
            s("smtp.mail.me.com", 587, "starttls"),
        ),
        "fastmail" => (
            s("imap.fastmail.com", 993, "tls"),
            s("smtp.fastmail.com", 465, "tls"),
        ),
        "aol" => (s("imap.aol.com", 993, "tls"), s("smtp.aol.com", 465, "tls")),
        "gmx" => (s("imap.gmx.com", 993, "tls"), s("mail.gmx.com", 587, "starttls")),
        "gmxde" => (s("imap.gmx.net", 993, "tls"), s("mail.gmx.net", 587, "starttls")),
        _ => (
            s("imap.mail.yahoo.com", 993, "tls"),
            s("smtp.mail.yahoo.com", 465, "tls"),
        ),
    }
}

fn known_provider(domain: &str) -> Option<&'static str> {
    match domain {
        "gmail.com" | "googlemail.com" => Some("gmail"),
        "outlook.com" | "hotmail.com" | "live.com" | "msn.com" => Some("outlook"),
        "icloud.com" | "me.com" | "mac.com" => Some("icloud"),
        "yahoo.com" | "yahoo.co.uk" | "yahoo.de" | "yahoo.fr" | "yahoo.it" | "yahoo.es" | "yahoo.ca" | "yahoo.com.au" | "yahoo.co.in" | "ymail.com" | "rocketmail.com" => Some("yahoo"),
        "proton.me" | "protonmail.com" | "protonmail.ch" | "pm.me" => Some("proton"),
        "fastmail.com" | "fastmail.fm" => Some("fastmail"),
        "aol.com" | "aim.com" => Some("aol"),
        "gmx.com" | "gmx.us" | "gmx.fr" | "gmx.es" => Some("gmx"),
        "gmx.de" | "gmx.net" | "gmx.at" | "gmx.ch" => Some("gmxde"),
        _ => None,
    }
}

pub async fn discover(email: &str, allow_private_http: bool) -> Discovered {
    timeout(TOTAL_BUDGET, run(email, allow_private_http))
        .await
        .unwrap_or_default()
}

async fn run(email: &str, allow_private_http: bool) -> Discovered {
    let mut out = Discovered::default();
    let Some((_, domain)) = email.rsplit_once('@') else {
        return out;
    };
    let domain = domain.trim().trim_end_matches('.').to_lowercase();
    if !crate::media::valid_domain(&domain) {
        return out;
    }
    if let Some(key) = known_provider(&domain) {
        out.provider = Some(key);
        out.source = Some("preset");
        out.username = Some("email");
        // Proton requires a locally configured Bridge; never guess public IMAP endpoints.
        if key != "proton" {
            let (imap, smtp) = hosted_servers(key);
            out.imap = Some(imap);
            out.smtp = Some(smtp);
        } else { out.username = None; }
        return out;
    }

    // 1 + 2: autoconfig on the domain itself, then Mozilla's ISPDB
    let (own, wk, ispdb) = tokio::join!(
        fetch_user_xml(
            format!("https://autoconfig.{domain}/mail/config-v1.1.xml?emailaddress={email}"),
            allow_private_http
        ),
        fetch_user_xml(
            format!(
                "https://{domain}/.well-known/autoconfig/mail/config-v1.1.xml?emailaddress={email}"
            ),
            allow_private_http
        ),
        fetch_ispdb(&domain),
    );
    for xml in [own, wk] {
        if let Some(cfg) = xml.as_deref().and_then(|x| parse_autoconfig(x, &domain)) {
            out.username = out.username.or(cfg.2);
            out.fill(cfg.0, cfg.1, "autoconfig");
        }
    }
    if let Some(cfg) = ispdb.as_deref().and_then(|x| parse_autoconfig(x, &domain)) {
        out.username = out.username.or(cfg.2);
        out.fill(cfg.0, cfg.1, "ispdb");
    }
    if out.complete() {
        return out;
    }

    // 3 + 4: DNS
    let Ok(resolver) = TokioResolver::builder_tokio().and_then(|b| b.build()) else {
        return probe_fill(out, &domain, None).await;
    };
    let (imaps, imap, subs, sub, mx) = tokio::join!(
        srv(&resolver, format!("_imaps._tcp.{domain}."), "tls"),
        srv(&resolver, format!("_imap._tcp.{domain}."), "starttls"),
        srv(&resolver, format!("_submissions._tcp.{domain}."), "tls"),
        srv(&resolver, format!("_submission._tcp.{domain}."), "starttls"),
        mx_host(&resolver, &domain),
    );
    out.fill(imaps.or(imap), subs.or(sub), "dns");
    if out.complete() {
        return out;
    }

    if let Some(mx) = &mx {
        if let Some((_, key)) = HOSTED.iter().find(|(suffix, _)| mx.ends_with(suffix)) {
            let (i, s) = hosted_servers(key);
            out.provider = Some(key);
            out.username = out.username.or(Some("email"));
            out.fill(Some(i), Some(s), "mx");
            return out;
        }
        // e.g. a domain whose MX is mx1.someprovider.net: ask ISPDB about someprovider.net
        let base = base_domain(mx);
        if base != domain
            && let Some(cfg) = fetch_ispdb(&base)
                .await
                .as_deref()
                .and_then(|x| parse_autoconfig(x, &domain))
        {
            out.username = out.username.or(cfg.2);
            out.fill(cfg.0, cfg.1, "ispdb");
        }
    }
    if out.complete() {
        return out;
    }

    // 5: see which of the usual hosts actually answer
    probe_fill(out, &domain, mx.as_deref()).await
}

// ------------------------------------------------------------------ http

async fn fetch_user_xml(url: String, allow_private: bool) -> Option<String> {
    let client = crate::automation::safe_client(&url, allow_private)
        .await
        .ok()?;
    read_xml(client.get(&url).send().await.ok()?).await
}

async fn fetch_ispdb(domain: &str) -> Option<String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(6))
        .user_agent(concat!("PeltyMail/", env!("CARGO_PKG_VERSION")))
        .build()
        .ok()?;
    let url = format!("https://autoconfig.thunderbird.net/v1.1/{domain}");
    read_xml(client.get(url).send().await.ok()?).await
}

async fn read_xml(res: reqwest::Response) -> Option<String> {
    if !res.status().is_success() || res.content_length().is_some_and(|l| l as usize > MAX_XML) {
        return None;
    }
    let body = res.bytes().await.ok()?;
    if body.len() > MAX_XML {
        return None;
    }
    String::from_utf8(body.to_vec()).ok()
}

// ------------------------------------------------------------- autoconfig

/// Minimal reader for Thunderbird's clientConfig XML; returns (imap, smtp, username style).
fn parse_autoconfig(
    xml: &str,
    domain: &str,
) -> Option<(Option<Server>, Option<Server>, Option<&'static str>)> {
    if !xml.contains("<clientConfig") {
        return None;
    }
    let imap = blocks(xml, "incomingServer")
        .filter(|(head, _)| head.contains("imap"))
        .find_map(|(_, body)| server_from(body, domain));
    let smtp = blocks(xml, "outgoingServer")
        .filter(|(head, _)| head.contains("smtp"))
        .find_map(|(_, body)| server_from(body, domain));
    if imap.is_none() && smtp.is_none() {
        return None;
    }
    let username = blocks(xml, "incomingServer")
        .filter(|(head, _)| head.contains("imap"))
        .find_map(|(_, body)| tag(body, "username"))
        .map(|u| {
            if u.contains("%EMAILLOCALPART%") {
                "localpart"
            } else {
                "email"
            }
        });
    Some((imap, smtp, username))
}

/// Yields (opening tag attributes, inner body) for every `<name ...>...</name>`.
fn blocks<'a>(xml: &'a str, name: &'a str) -> impl Iterator<Item = (&'a str, &'a str)> + 'a {
    let open = format!("<{name}");
    let close = format!("</{name}>");
    let mut rest = xml;
    std::iter::from_fn(move || {
        let start = rest.find(&open)?;
        let after = &rest[start + open.len()..];
        let head_end = after.find('>')?;
        let head = &after[..head_end];
        let body_start = &after[head_end + 1..];
        let end = body_start.find(&close)?;
        let body = &body_start[..end];
        rest = &body_start[end + close.len()..];
        Some((head, body))
    })
}

fn tag<'a>(body: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("<{name}>");
    let start = body.find(&open)? + open.len();
    let end = body[start..].find(&format!("</{name}>"))?;
    Some(body[start..start + end].trim())
}

fn server_from(body: &str, domain: &str) -> Option<Server> {
    let host = tag(body, "hostname")?
        .replace("%EMAILDOMAIN%", domain)
        .to_lowercase();
    if host.is_empty() || host.contains(['%', '/', ' ', ':']) {
        return None;
    }
    let port = tag(body, "port")?.parse().ok()?;
    let security = match tag(body, "socketType")?.to_ascii_uppercase().as_str() {
        "SSL" | "TLS" => "tls",
        "STARTTLS" => "starttls",
        "PLAIN" => "none",
        _ => return None,
    };
    Some(Server {
        host,
        port,
        security,
    })
}

// -------------------------------------------------------------------- dns

async fn srv(resolver: &TokioResolver, name: String, security: &'static str) -> Option<Server> {
    let lookup = resolver.srv_lookup(name).await.ok()?;
    lookup
        .answers()
        .iter()
        .filter_map(|r| match &r.data {
            RData::SRV(s) => Some(s),
            _ => None,
        })
        // a target of "." means the service is explicitly not offered
        .filter(|s| !s.target.is_root() && s.port != 0)
        .min_by_key(|s| (s.priority, u16::MAX - s.weight))
        .map(|s| Server {
            host: s.target.to_ascii().trim_end_matches('.').to_lowercase(),
            port: s.port,
            security,
        })
}

async fn mx_host(resolver: &TokioResolver, domain: &str) -> Option<String> {
    let lookup = resolver.mx_lookup(format!("{domain}.")).await.ok()?;
    lookup
        .answers()
        .iter()
        .filter_map(|r| match &r.data {
            RData::MX(m) => Some(m),
            _ => None,
        })
        .filter(|m| !m.exchange.is_root())
        .min_by_key(|m| m.preference)
        .map(|m| m.exchange.to_ascii().trim_end_matches('.').to_lowercase())
}

/// mx1.mail.example.co -> example.co (good enough to ask ISPDB)
fn base_domain(host: &str) -> String {
    let parts: Vec<&str> = host.split('.').collect();
    if parts.len() > 2 {
        parts[parts.len() - 2..].join(".")
    } else {
        host.to_string()
    }
}

// ------------------------------------------------------------------ probe

#[derive(Clone, Copy)]
enum Proto {
    Imap,
    Smtp,
}

/// A host name to try. Guessed names (imap., mail., smtp.) prove nothing on a domain with
/// wildcard DNS, so they need a certificate that is valid for them; names from MX or the
/// bare domain were published on purpose.
struct Candidate {
    host: String,
    guessed: bool,
}

async fn probe_fill(mut out: Discovered, domain: &str, mx: Option<&str>) -> Discovered {
    let guessed = |h: String| Candidate {
        guessed: mx != Some(h.as_str()),
        host: h,
    };
    let explicit = |h: &str| Candidate {
        host: h.to_string(),
        guessed: false,
    };

    let mut imap_hosts = vec![
        guessed(format!("imap.{domain}")),
        guessed(format!("mail.{domain}")),
    ];
    let mut smtp_hosts = vec![
        guessed(format!("smtp.{domain}")),
        guessed(format!("mail.{domain}")),
    ];
    for list in [&mut imap_hosts, &mut smtp_hosts] {
        if let Some(mx) = mx {
            list.push(explicit(mx));
        }
        list.push(explicit(domain));
        let mut seen = HashSet::new();
        list.retain(|c| seen.insert(c.host.clone()));
    }

    let wildcard = wildcard_ips(domain).await;
    let (imap, smtp) = tokio::join!(
        best_server(
            &imap_hosts,
            &[(993, "tls"), (143, "starttls")],
            Proto::Imap,
            &wildcard
        ),
        best_server(
            &smtp_hosts,
            &[(465, "tls"), (587, "starttls")],
            Proto::Smtp,
            &wildcard
        ),
    );
    if out.imap.is_none() || out.smtp.is_none() {
        out.username = out.username.or(Some("email"));
    }
    let untrusted = |s: &Option<(Server, bool)>| s.as_ref().is_some_and(|(_, trusted)| !trusted);
    let before = (out.imap.is_none(), out.smtp.is_none());
    if (before.0 && untrusted(&imap)) || (before.1 && untrusted(&smtp)) {
        out.untrusted_cert = true;
    }
    out.fill(imap.map(|s| s.0), smtp.map(|s| s.0), "probe");
    out
}

/// Addresses a random, surely-unused subdomain resolves to. Non-empty means `*.domain` exists.
async fn wildcard_ips(domain: &str) -> HashSet<IpAddr> {
    let probe = format!("pm-{:016x}.{domain}", rand::random::<u64>());
    resolve(&probe).await
}

async fn resolve(host: &str) -> HashSet<IpAddr> {
    match timeout(PROBE_TIMEOUT, tokio::net::lookup_host((host, 0))).await {
        Ok(Ok(addrs)) => addrs.map(|a| a.ip()).collect(),
        _ => HashSet::new(),
    }
}

/// Talks to every host/port at once. Returns the first (in preference order) that is a real
/// mail server with a certificate valid for its name; failing that, the first real mail server
/// at a published name, flagged as untrusted.
async fn best_server(
    hosts: &[Candidate],
    ports: &[(u16, &'static str)],
    proto: Proto,
    wildcard: &HashSet<IpAddr>,
) -> Option<(Server, bool)> {
    let candidates: Vec<(Server, bool)> = hosts
        .iter()
        .flat_map(|h| {
            ports.iter().map(move |(port, security)| {
                (
                    Server {
                        host: h.host.clone(),
                        port: *port,
                        security,
                    },
                    h.guessed,
                )
            })
        })
        .collect();
    let results = join_all(candidates.iter().map(|(c, guessed)| async move {
        let ips = resolve(&c.host).await;
        if ips.is_empty() {
            return None;
        }
        let only_wildcard = *guessed && !wildcard.is_empty() && ips.is_subset(wildcard);
        let trusted = timeout(PROBE_TIMEOUT, check(c, proto))
            .await
            .ok()
            .flatten()?;
        // a name that only exists through *.domain must prove itself with its certificate
        (trusted || !only_wildcard).then_some(trusted)
    }))
    .await;
    let found: Vec<(Server, bool)> = candidates
        .into_iter()
        .zip(results)
        .filter_map(|((c, _), r)| r.map(|trusted| (c, trusted)))
        .collect();
    found
        .iter()
        .find(|(_, trusted)| *trusted)
        .or_else(|| found.first())
        .cloned()
}

type Tls = tokio_rustls::client::TlsStream<TcpStream>;

async fn tls(tcp: TcpStream, host: &str, verify: bool) -> Option<Tls> {
    let name = ServerName::try_from(host.to_string()).ok()?;
    TlsConnector::from(super::imap::tls_config(!verify))
        .connect(name, tcp)
        .await
        .ok()
}

/// None: not an IMAP/SMTP server. Some(trusted): it greeted us, and `trusted` says whether
/// its certificate is valid for exactly this host name.
async fn check(c: &Server, proto: Proto) -> Option<bool> {
    let tcp = || TcpStream::connect((c.host.as_str(), c.port));
    if c.security == "tls" {
        if let Some(s) = tls(tcp().await.ok()?, &c.host, true).await {
            return greeted(&mut BufReader::new(s), proto).await.then_some(true);
        }
        let s = tls(tcp().await.ok()?, &c.host, false).await?;
        return greeted(&mut BufReader::new(s), proto)
            .await
            .then_some(false);
    }

    // STARTTLS: plain-text greeting, ask to upgrade, then check the certificate
    let mut s = BufReader::new(tcp().await.ok()?);
    if !greeted(&mut s, proto).await {
        return None;
    }
    match proto {
        Proto::Imap => {
            s.write_all(b"a1 STARTTLS\r\n").await.ok()?;
            loop {
                let line = read_line(&mut s).await?;
                if line.starts_with("a1 ") {
                    if !line.starts_with("a1 OK") {
                        return None;
                    }
                    break;
                }
            }
        }
        Proto::Smtp => {
            s.write_all(b"EHLO peltymail.invalid\r\n").await.ok()?;
            loop {
                let line = read_line(&mut s).await?;
                if !line.starts_with("250") {
                    return None;
                }
                if !line.starts_with("250-") {
                    break;
                }
            }
            s.write_all(b"STARTTLS\r\n").await.ok()?;
            if !read_line(&mut s).await?.starts_with("220") {
                return None;
            }
        }
    }
    Some(tls(s.into_inner(), &c.host, true).await.is_some())
}

async fn greeted<S: AsyncBufRead + Unpin>(s: &mut S, proto: Proto) -> bool {
    match proto {
        Proto::Imap => read_line(s)
            .await
            .is_some_and(|l| l.starts_with("* OK") || l.starts_with("* PREAUTH")),
        Proto::Smtp => loop {
            let Some(line) = read_line(s).await else {
                return false;
            };
            if !line.starts_with("220") {
                return false;
            }
            if !line.starts_with("220-") {
                return true;
            }
        },
    }
}

async fn read_line<S: AsyncBufRead + Unpin>(s: &mut S) -> Option<String> {
    let mut line = String::new();
    let n = s.take(1024).read_line(&mut line).await.ok()?;
    (n > 0).then_some(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn known_providers_skip_network_and_proton_requires_bridge() {
        let yahoo = discover("person@YMaiL.com", false).await;
        assert_eq!(yahoo.provider, Some("yahoo"));
        assert_eq!(yahoo.imap.unwrap().host, "imap.mail.yahoo.com");
        let proton = discover("person@pm.me", false).await;
        assert_eq!(proton.provider, Some("proton"));
        assert!(proton.imap.is_none() && proton.smtp.is_none());
        for (domain, provider, smtp) in [("fastmail.com", "fastmail", "smtp.fastmail.com"), ("aol.com", "aol", "smtp.aol.com"), ("gmx.com", "gmx", "mail.gmx.com"), ("gmx.de", "gmxde", "mail.gmx.net")] {
            let found = discover(&format!("person@{domain}"), false).await;
            assert_eq!(found.provider, Some(provider));
            assert_eq!(found.smtp.unwrap().host, smtp);
        }
        assert_eq!(known_provider("evil-gmx.com"), None);
        assert_eq!(known_provider("proton.me.evil.com"), None);
    }

    const XML: &str = r#"<?xml version="1.0"?>
<clientConfig version="1.1">
  <emailProvider id="example.com">
    <incomingServer type="pop3"><hostname>pop.example.com</hostname><port>995</port><socketType>SSL</socketType></incomingServer>
    <incomingServer type="imap">
      <hostname>imap.%EMAILDOMAIN%</hostname>
      <port>993</port>
      <socketType>SSL</socketType>
      <username>%EMAILLOCALPART%</username>
    </incomingServer>
    <outgoingServer type="smtp">
      <hostname>smtp.example.com</hostname>
      <port>587</port>
      <socketType>STARTTLS</socketType>
    </outgoingServer>
  </emailProvider>
</clientConfig>"#;

    #[test]
    fn parses_thunderbird_autoconfig() {
        let (imap, smtp, user) = parse_autoconfig(XML, "example.com").unwrap();
        assert_eq!(
            imap,
            Some(Server {
                host: "imap.example.com".into(),
                port: 993,
                security: "tls"
            })
        );
        assert_eq!(
            smtp,
            Some(Server {
                host: "smtp.example.com".into(),
                port: 587,
                security: "starttls"
            })
        );
        assert_eq!(user, Some("localpart"));
    }

    #[test]
    fn rejects_non_autoconfig() {
        assert!(parse_autoconfig("<html>nope</html>", "example.com").is_none());
    }

    /// Hits the network: cargo test live_discover -- --ignored --nocapture
    #[tokio::test]
    #[ignore]
    async fn live_discover() {
        for email in [
            "someone@gmail.com",
            "someone@fastmail.com",
            "cassian@mythical.systems",
            "someone@github.com",
            "someone@netlify.app",
        ] {
            let domain = email.split('@').nth(1).unwrap();
            println!("{email} (wildcard: {:?})", wildcard_ips(domain).await);
            println!("  {:?}", discover(email, false).await);
        }
    }

    #[test]
    fn base_domain_of_mx() {
        assert_eq!(base_domain("mx1.mail.example.com"), "example.com");
        assert_eq!(base_domain("example.com"), "example.com");
    }
}
