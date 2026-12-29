//! Microsoft Exchange Web Services (EWS): mail, calendars and contacts for Exchange Server
//! 2010 SP2 / 2013 / 2016 / 2019 and hosted Exchange.
//!
//! Native SOAP mail operations live in `mail`. Authentication is Basic or
//! NTLMv2 (picked from the server's `WWW-Authenticate` challenge). Microsoft 365 turned off
//! Basic auth for EWS, so cloud mailboxes use the Microsoft sign-in (Graph) path instead.
//!
//! All times are exchanged in UTC (`TimeZoneContext` = UTC), so instants round-trip exactly.

pub mod mail;
pub mod oof;
pub mod stream;
pub mod oab;
pub mod ntlm;

use std::{
    collections::{HashMap, HashSet},
    sync::Mutex,
    time::Duration,
};

use chrono::{TimeZone, Utc};
use quick_xml::{
    Reader,
    escape::escape,
    events::{BytesStart, Event as XmlEvent},
};

use crate::{
    calendar::Attendee,
    entities::{contact, event},
    error::{AppError, AppResult},
};

// ------------------------------------------------------------------ settings

/// Where and how to reach a mailbox's EWS endpoint.
#[derive(Clone, Debug)]
pub struct Creds {
    /// `https://mail.example.com/EWS/Exchange.asmx`
    pub url: String,
    /// `user@example.com`, `DOMAIN\user` or a plain user name.
    pub login: String,
    pub password: String,
    pub accept_invalid_certs: bool,
}

/// Normalises what people paste: a bare host, a host with `/ews`, or the full `.asmx` URL.
pub fn normalize_url(input: &str) -> Option<String> {
    let s = input.trim().trim_end_matches('/');
    if s.is_empty() {
        return None;
    }
    let with_scheme = if s.contains("://") {
        s.to_string()
    } else {
        format!("https://{s}")
    };
    let mut u = url::Url::parse(&with_scheme).ok()?;
    if !matches!(u.scheme(), "http" | "https") || u.host_str().is_none() {
        return None;
    }
    let path = u.path().trim_end_matches('/').to_ascii_lowercase();
    if path.is_empty() || path == "/" || path == "/ews" {
        u.set_path("/EWS/Exchange.asmx");
    }
    Some(u.to_string())
}

// ------------------------------------------------------------------ xml dom

/// A tiny namespace-blind DOM: elements are matched by local name.
#[derive(Debug, Default, Clone)]
pub struct Node {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
    pub text: String,
}

impl Node {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    pub fn child(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|c| c.name == name)
    }

    pub fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> {
        self.children.iter().filter(move |c| c.name == name)
    }

    /// First descendant (depth-first) with this local name.
    pub fn find(&self, name: &str) -> Option<&Node> {
        for c in &self.children {
            if c.name == name {
                return Some(c);
            }
            if let Some(f) = c.find(name) {
                return Some(f);
            }
        }
        None
    }

    pub fn find_all<'a>(&'a self, name: &str, out: &mut Vec<&'a Node>) {
        for c in &self.children {
            if c.name == name {
                out.push(c);
            }
            c.find_all(name, out);
        }
    }

    /// Trimmed text of a direct child, if non-empty.
    pub fn text_of(&self, name: &str) -> Option<String> {
        self.child(name)
            .map(|c| c.text.trim().to_string())
            .filter(|s| !s.is_empty())
    }
}

fn local(name: &str) -> String {
    name.rsplit_once(':').map_or(name, |(_, l)| l).to_string()
}

fn element(e: &BytesStart<'_>) -> Node {
    let attrs = e
        .attributes()
        .flatten()
        .map(|a| {
            let v = a
                .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                .map(|c| c.into_owned())
                .unwrap_or_else(|_| a.value.to_string());
            (local(a.key.as_ref()), v)
        })
        .collect();
    Node {
        name: local(e.name().as_ref()),
        attrs,
        ..Default::default()
    }
}

/// Parses a document into a synthetic root node whose children are the top-level elements.
pub fn parse_xml(xml: &str) -> Option<Node> {
    let mut reader = Reader::from_str(xml);
    let mut stack = vec![Node::default()];
    loop {
        match reader.read_event().ok()? {
            XmlEvent::Start(e) => stack.push(element(&e)),
            XmlEvent::Empty(e) => stack.last_mut()?.children.push(element(&e)),
            XmlEvent::End(_) => {
                let done = stack.pop()?;
                stack.last_mut()?.children.push(done);
            }
            XmlEvent::Text(t) => stack.last_mut()?.text.push_str(&t.into_inner()),
            XmlEvent::CData(t) => stack.last_mut()?.text.push_str(&t.into_inner()),
            XmlEvent::GeneralRef(r) => {
                let resolved = match r.resolve_char_ref() {
                    Ok(Some(c)) => Some(c.to_string()),
                    _ => match r.into_inner().as_ref() {
                        "lt" => Some("<".into()),
                        "gt" => Some(">".into()),
                        "amp" => Some("&".into()),
                        "apos" => Some("'".into()),
                        "quot" => Some("\"".into()),
                        _ => None,
                    },
                };
                if let Some(s) = resolved {
                    stack.last_mut()?.text.push_str(&s);
                }
            }
            XmlEvent::Eof => break,
            _ => {}
        }
    }
    if stack.len() == 1 { stack.pop() } else { None }
}

fn x(s: &str) -> String {
    escape(s).into_owned()
}

// ------------------------------------------------------------------ transport

#[derive(Clone, Copy, Debug, PartialEq)]
enum AuthMode {
    Basic,
    /// NTLM token under the `NTLM` (false) or `Negotiate` (true) scheme.
    Ntlm(bool),
}

/// Which scheme worked last for (url, login), so later calls skip the Basic probe.
static AUTH_MODES: Mutex<Option<HashMap<String, AuthMode>>> = Mutex::new(None);

fn remembered_mode(key: &str) -> Option<AuthMode> {
    AUTH_MODES.lock().unwrap().as_ref()?.get(key).copied()
}

fn remember_mode(key: &str, mode: AuthMode) {
    AUTH_MODES
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .insert(key.to_string(), mode);
}

fn http_client(accept_invalid_certs: bool, follow_redirects: bool) -> AppResult<reqwest::Client> {
    let tls = (*crate::mail::imap::tls_config(accept_invalid_certs)).clone();
    reqwest::Client::builder()
        .use_preconfigured_tls(tls)
        .timeout(Duration::from_secs(60))
        .connect_timeout(Duration::from_secs(15))
        .user_agent(concat!("PeltyMail/", env!("CARGO_PKG_VERSION")))
        // NTLM authenticates the TCP connection, so the three legs must share one.
        .pool_max_idle_per_host(1)
        .redirect(if follow_redirects {
            reqwest::redirect::Policy::limited(5)
        } else {
            reqwest::redirect::Policy::none()
        })
        .build()
        .map_err(|e| AppError::upstream(format!("Exchange: {e}")))
}

fn ntlm_offer(res: &reqwest::Response) -> Option<bool> {
    let mut negotiate = None;
    for v in res.headers().get_all(reqwest::header::WWW_AUTHENTICATE) {
        let v = v.to_str().unwrap_or("").trim();
        let scheme = v.split_whitespace().next().unwrap_or("");
        if scheme.eq_ignore_ascii_case("NTLM") {
            return Some(false);
        }
        if scheme.eq_ignore_ascii_case("Negotiate") {
            negotiate = Some(true);
        }
    }
    negotiate
}

fn ntlm_challenge(res: &reqwest::Response) -> Option<ntlm::Challenge> {
    res.headers()
        .get_all(reqwest::header::WWW_AUTHENTICATE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .filter_map(|v| v.trim().split_once(' '))
        .filter(|(s, _)| s.eq_ignore_ascii_case("NTLM") || s.eq_ignore_ascii_case("Negotiate"))
        .find_map(|(_, tok)| ntlm::parse_challenge(tok))
}

fn transport_err(url: &str, e: reqwest::Error) -> AppError {
    let mut msg = format!("could not reach Exchange at {url}: {e}");
    let mut src = std::error::Error::source(&e);
    while let Some(s) = src {
        msg.push_str(&format!(": {s}"));
        src = s.source();
    }
    if msg.contains("certificate") || msg.contains("UnknownIssuer") {
        msg.push_str(". If this is your own server with a self-signed certificate, turn on \"Accept self-signed / invalid certificates\" for the mailbox.");
    }
    AppError::upstream(msg)
}

/// POSTs an XML body with Basic or NTLM auth. Returns (status, body).
async fn post_xml(
    client: &reqwest::Client,
    url: &str,
    login: &str,
    password: &str,
    content_type: &str,
    body: &str,
) -> AppResult<(u16, String)> {
    let res = post(client, url, login, password, content_type, body, &Extra::default()).await?;
    let status = res.status().as_u16();
    Ok((status, res.text().await.unwrap_or_default()))
}

/// What only the notification stream needs.
#[derive(Default)]
struct Extra {
    /// Replaces the client's 60 s limit for the whole response.
    timeout: Option<Duration>,
    /// Backend affinity cookies; a subscription lives on one server of a cluster.
    cookie: Option<String>,
}

/// Signs in and returns the response with its body unread.
async fn post(
    client: &reqwest::Client,
    url: &str,
    login: &str,
    password: &str,
    content_type: &str,
    body: &str,
    extra: &Extra,
) -> AppResult<reqwest::Response> {
    let key = format!("{url}\u{0}{login}");
    let send = |auth: Option<String>| {
        let mut req = client
            .post(url)
            .header(reqwest::header::CONTENT_TYPE, content_type)
            .body(body.to_string());
        if let Some(a) = auth {
            req = req.header(reqwest::header::AUTHORIZATION, a);
        }
        if let Some(t) = extra.timeout {
            req = req.timeout(t);
        }
        if let Some(c) = &extra.cookie {
            req = req.header(reqwest::header::COOKIE, c);
        }
        req.send()
    };
    let basic = || {
        use base64::{Engine, engine::general_purpose::STANDARD};
        format!("Basic {}", STANDARD.encode(format!("{login}:{password}")))
    };

    let mode = remembered_mode(&key);
    let ntlm_scheme = match mode {
        Some(AuthMode::Ntlm(neg)) => Some(neg),
        _ => {
            let res = send(Some(basic()))
                .await
                .map_err(|e| transport_err(url, e))?;
            let status = res.status().as_u16();
            if status != 401 {
                if mode.is_none() && status < 400 {
                    remember_mode(&key, AuthMode::Basic);
                }
                return Ok(res);
            }
            let Some(neg) = ntlm_offer(&res) else {
                return Ok(res);
            };
            let _ = res.bytes().await; // drain so the connection is reused
            Some(neg)
        }
    };
    let neg = ntlm_scheme.unwrap_or(false);
    let scheme = if neg { "Negotiate" } else { "NTLM" };
    let res = send(Some(format!("{scheme} {}", ntlm::negotiate())))
        .await
        .map_err(|e| transport_err(url, e))?;
    let status = res.status().as_u16();
    if status != 401 {
        // Already authenticated on this connection (or no auth needed).
        return Ok(res);
    }
    let Some(challenge) = ntlm_challenge(&res) else {
        return Ok(res);
    };
    let _ = res.bytes().await;
    let token = ntlm::authenticate(&challenge, login, password);
    let res = send(Some(format!("{scheme} {token}")))
        .await
        .map_err(|e| transport_err(url, e))?;
    if res.status().as_u16() < 400 {
        remember_mode(&key, AuthMode::Ntlm(neg));
    }
    Ok(res)
}

fn envelope(body: &str) -> String {
    format!(
        concat!(
            r#"<?xml version="1.0" encoding="utf-8"?>"#,
            r#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/" "#,
            r#"xmlns:t="http://schemas.microsoft.com/exchange/services/2006/types" "#,
            r#"xmlns:m="http://schemas.microsoft.com/exchange/services/2006/messages">"#,
            r#"<soap:Header><t:RequestServerVersion Version="Exchange2010_SP2"/>"#,
            r#"<t:TimeZoneContext><t:TimeZoneDefinition Id="UTC"/></t:TimeZoneContext></soap:Header>"#,
            r#"<soap:Body>{}</soap:Body></soap:Envelope>"#
        ),
        body
    )
}

/// One EWS operation. Returns the parsed `soap:Body` children.
async fn call(c: &Creds, body: &str) -> AppResult<Node> {
    let client = http_client(c.accept_invalid_certs, false)?;
    let (status, text) = post_xml(
        &client,
        &c.url,
        &c.login,
        &c.password,
        "text/xml; charset=utf-8",
        &envelope(body),
    )
    .await?;
    read_reply(c, status, &text)
}

/// Like `call`, on a given client, also returning the server's cookies.
async fn call_with(
    c: &Creds,
    client: &reqwest::Client,
    body: &str,
) -> AppResult<(Node, Option<String>)> {
    let res = post(client, &c.url, &c.login, &c.password, "text/xml; charset=utf-8", &envelope(body), &Extra::default()).await?;
    let cookies: Vec<&str> = res
        .headers()
        .get_all(reqwest::header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok()?.split(';').next())
        .collect();
    let cookie = (!cookies.is_empty()).then(|| cookies.join("; "));
    let status = res.status().as_u16();
    let text = res.text().await.unwrap_or_default();
    Ok((read_reply(c, status, &text)?, cookie))
}

fn read_reply(c: &Creds, status: u16, text: &str) -> AppResult<Node> {
    if status == 401 || status == 403 {
        return Err(AppError::bad(
            "Exchange rejected the sign-in. Check the username (try DOMAIN\\user or your full email address) and password.",
        ));
    }
    let doc = parse_xml(text);
    if let Some(fault) = doc.as_ref().and_then(|d| d.find("Fault")) {
        let msg = fault
            .find("faultstring")
            .map(|n| n.text.trim().to_string())
            .unwrap_or_else(|| "SOAP fault".into());
        return Err(AppError::upstream(format!("Exchange: {msg}")));
    }
    if !(200..300).contains(&status) {
        let hint: String = text.chars().take(160).collect();
        return Err(AppError::upstream(format!(
            "Exchange HTTP {status} from {}{}",
            c.url,
            if hint.trim().is_empty() {
                String::new()
            } else {
                format!(": {}", hint.trim())
            }
        )));
    }
    let doc = doc
        .ok_or_else(|| AppError::upstream(format!("Exchange: {} did not return EWS XML", c.url)))?;
    doc.find("Body")
        .cloned()
        .ok_or_else(|| AppError::upstream("Exchange: response has no SOAP body"))
}

/// A failed `*ResponseMessage`.
#[derive(Debug)]
struct EwsError {
    code: String,
    text: String,
}

impl From<EwsError> for AppError {
    fn from(e: EwsError) -> Self {
        AppError::upstream(format!("Exchange {}: {}", e.code, e.text))
    }
}

/// Response messages of a call, each checked for `ResponseClass="Error"`.
fn messages(body: &Node) -> Vec<Result<&Node, EwsError>> {
    let mut out = vec![];
    let Some(list) = body.find("ResponseMessages") else {
        return out;
    };
    for m in &list.children {
        if m.attr("ResponseClass") == Some("Error") {
            out.push(Err(EwsError {
                code: m.text_of("ResponseCode").unwrap_or_else(|| "Error".into()),
                text: m.text_of("MessageText").unwrap_or_default(),
            }));
        } else {
            out.push(Ok(m));
        }
    }
    out
}

fn first_message(body: &Node) -> AppResult<&Node> {
    messages(body)
        .into_iter()
        .next()
        .ok_or_else(|| AppError::upstream("Exchange: empty response"))?
        .map_err(Into::into)
}

// ------------------------------------------------------------------ autodiscover

const AUTODISCOVER_REQ: &str = concat!(
    r#"<?xml version="1.0" encoding="utf-8"?>"#,
    r#"<Autodiscover xmlns="http://schemas.microsoft.com/exchange/autodiscover/outlook/requestschema/2006">"#,
    r#"<Request><EMailAddress>{email}</EMailAddress>"#,
    r#"<AcceptableResponseSchema>http://schemas.microsoft.com/exchange/autodiscover/outlook/responseschema/2006a</AcceptableResponseSchema>"#,
    r#"</Request></Autodiscover>"#
);

enum Pox {
    /// EWS endpoints and OAB directories, in preference order.
    Ews(Vec<String>, Vec<String>),
    RedirectAddr(String),
    RedirectUrl(String),
}

/// Reads an Outlook (POX) autodiscover response.
fn parse_autodiscover(xml: &str) -> Option<Pox> {
    let doc = parse_xml(xml)?;
    let account = doc.find("Account")?;
    match account.text_of("Action").as_deref() {
        Some("redirectAddr") => return account.text_of("RedirectAddr").map(Pox::RedirectAddr),
        Some("redirectUrl") => return account.text_of("RedirectUrl").map(Pox::RedirectUrl),
        _ => {}
    }
    let (mut urls, mut oabs) = (vec![], vec![]);
    // External (EXPR) first: PeltyMail usually runs outside the Exchange LAN.
    for ty in ["EXPR", "EXCH", "WEB", ""] {
        for p in account.children_named("Protocol") {
            if !(ty.is_empty() || p.text_of("Type").as_deref() == Some(ty)) {
                continue;
            }
            if let Some(u) = p.text_of("EwsUrl").or_else(|| p.text_of("ASUrl"))
                && u.to_ascii_lowercase().ends_with(".asmx")
                && !urls.contains(&u)
            {
                urls.push(u);
            }
            if let Some(u) = p.text_of("OABUrl")
                && u.to_ascii_lowercase().starts_with("https://")
                && !oabs.contains(&u)
            {
                oabs.push(u);
            }
        }
    }
    Some(Pox::Ews(urls, oabs))
}

async fn autodiscover_at(
    client: &reqwest::Client,
    url: &str,
    email: &str,
    login: &str,
    password: &str,
) -> Option<Pox> {
    let body = AUTODISCOVER_REQ.replace("{email}", &x(email));
    let (status, text) = post_xml(
        client,
        url,
        login,
        password,
        "text/xml; charset=utf-8",
        &body,
    )
    .await
    .ok()?;
    if !(200..300).contains(&status) {
        return None;
    }
    parse_autodiscover(&text)
}

async fn srv_autodiscover(domain: &str) -> Option<String> {
    use hickory_resolver::{TokioResolver, proto::rr::RData};
    let resolver = TokioResolver::builder_tokio().ok()?.build().ok()?;
    let lookup = resolver
        .srv_lookup(format!("_autodiscover._tcp.{domain}."))
        .await
        .ok()?;
    lookup
        .answers()
        .iter()
        .filter_map(|r| match &r.data {
            RData::SRV(s) => Some(s),
            _ => None,
        })
        .filter(|s| !s.target.is_root())
        .min_by_key(|s| (s.priority, u16::MAX - s.weight))
        .map(|s| {
            let host = s.target.to_ascii().trim_end_matches('.').to_lowercase();
            if s.port == 443 {
                format!("https://{host}/autodiscover/autodiscover.xml")
            } else {
                format!("https://{host}:{}/autodiscover/autodiscover.xml", s.port)
            }
        })
}

/// `http://autodiscover.<domain>/autodiscover/autodiscover.xml` answers with a redirect to
/// the real (HTTPS) endpoint on many hosted Exchange setups.
async fn http_redirect_autodiscover(domain: &str) -> Option<String> {
    let client = http_client(false, false).ok()?;
    let res = client
        .get(format!(
            "http://autodiscover.{domain}/autodiscover/autodiscover.xml"
        ))
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .ok()?;
    if !res.status().is_redirection() {
        return None;
    }
    let loc = res
        .headers()
        .get(reqwest::header::LOCATION)?
        .to_str()
        .ok()?;
    loc.starts_with("https://").then(|| loc.to_string())
}

/// Finds the EWS URL for a mailbox: Outlook autodiscover (domain, autodiscover.<domain>,
/// SRV record, HTTP redirect), then common `/EWS/Exchange.asmx` locations. Every
/// candidate is verified with a real, authenticated EWS call before it is returned.
/// What Autodiscover found for a mailbox. `oab` is only set when it shares the EWS origin,
/// because the OAB download sends the same credentials.
pub struct Discovered {
    pub ews: String,
    pub oab: Option<String>,
}

pub async fn autodiscover(
    email: &str,
    login: &str,
    password: &str,
    accept_invalid_certs: bool,
    hint_hosts: &[String],
) -> AppResult<String> {
    Ok(discover(email, login, password, accept_invalid_certs, hint_hosts).await?.ews)
}

/// Finds the EWS endpoint (and OAB directory) like Outlook does. `hint_hosts` are tried
/// first, e.g. the host of the webmail page the user gave.
pub async fn discover(
    email: &str,
    login: &str,
    password: &str,
    accept_invalid_certs: bool,
    hint_hosts: &[String],
) -> AppResult<Discovered> {
    let budget = Duration::from_secs(60);
    tokio::time::timeout(
        budget,
        autodiscover_inner(email, login, password, accept_invalid_certs, hint_hosts),
    )
    .await
    .unwrap_or_else(|_| {
        Err(AppError::bad(
            "Couldn't find the Exchange server in time. Enter its EWS URL under Advanced (e.g. https://mail.example.com/EWS/Exchange.asmx).",
        ))
    })
}

/// The mailbox address for a `DOMAIN\user` (or bare user) login, via ResolveNames.
/// Only an unambiguous answer is accepted, so we never adopt a colleague's address.
pub async fn own_address(c: &Creds, login: &str) -> AppResult<Option<String>> {
    let account = login.rsplit('\\').next().unwrap_or(login).trim();
    if account.is_empty() || account.contains('@') {
        return Ok(None);
    }
    let body = call(
        c,
        &format!(
            r#"<m:ResolveNames ReturnFullContactData="false" SearchScope="ActiveDirectory"><m:UnresolvedEntry>{}</m:UnresolvedEntry></m:ResolveNames>"#,
            x(account)
        ),
    )
    .await?;
    Ok(match first_message(&body) {
        Ok(m) => pick_own_address(m, account),
        // ErrorNameResolutionNoResults and friends: let the user type it.
        Err(_) => None,
    })
}

fn pick_own_address(message: &Node, account: &str) -> Option<String> {
    let mut found = vec![];
    if let Some(set) = message.find("ResolutionSet") {
        for r in set.children_named("Resolution") {
            let Some(mb) = r.child("Mailbox") else { continue };
            let routing = mb.text_of("RoutingType").unwrap_or_else(|| "SMTP".into());
            let kind = mb.text_of("MailboxType").unwrap_or_else(|| "Mailbox".into());
            if let Some(e) = mb.text_of("EmailAddress")
                && routing.eq_ignore_ascii_case("SMTP")
                && kind == "Mailbox"
                && e.split_once('@').is_some_and(|(l, d)| !l.is_empty() && d.contains('.'))
                && !found.contains(&e)
            {
                found.push(e);
            }
        }
    }
    if found.len() == 1 {
        return found.pop();
    }
    let mut exact = found.into_iter().filter(|e| {
        e.split('@').next().is_some_and(|l| l.eq_ignore_ascii_case(account))
    });
    match (exact.next(), exact.next()) {
        (Some(e), None) => Some(e),
        _ => None,
    }
}

/// Asks Autodiscover only for the OAB directory, once EWS already works. Best effort.
pub async fn find_oab(
    email: &str,
    login: &str,
    password: &str,
    hint_hosts: &[String],
    ews_url: &str,
) -> Option<String> {
    let domain = email.split_once('@')?.1.to_lowercase();
    let origin = |u: &str| url::Url::parse(u).ok().map(|u| u.origin());
    let work = async {
        let client = http_client(false, true).ok()?;
        let mut queue: Vec<String> = hint_hosts
            .iter()
            .map(|h| format!("https://{h}/autodiscover/autodiscover.xml"))
            .collect();
        queue.push(format!("https://autodiscover.{domain}/autodiscover/autodiscover.xml"));
        queue.push(format!("https://{domain}/autodiscover/autodiscover.xml"));
        for url in queue {
            if let Some(Pox::Ews(_, oabs)) = autodiscover_at(&client, &url, email, login, password).await
                && let Some(o) = oabs.into_iter().find(|o| origin(o).is_some() && origin(o) == origin(ews_url))
            {
                return Some(o);
            }
        }
        None
    };
    tokio::time::timeout(Duration::from_secs(25), work).await.ok().flatten()
}

/// EWS endpoints to verify, best first. Autodiscover often lists an internal URL first, so
/// keep the usual guesses behind at most two of its answers: hint hosts (e.g. the webmail
/// host), then the email domain's common names.
fn ews_candidates(autodiscovered: &[String], hint_hosts: &[String], email: &str) -> Vec<String> {
    let mut candidates: Vec<String> = autodiscovered.iter().take(2).cloned().collect();
    candidates.extend(hint_hosts.iter().map(|h| format!("https://{h}/EWS/Exchange.asmx")));
    candidates.extend(autodiscovered.iter().skip(2).cloned());
    let domain = email.split('@').nth(1).unwrap_or_default();
    if !domain.is_empty() {
        for h in [
            format!("mail.{domain}"),
            format!("exchange.{domain}"),
            format!("owa.{domain}"),
            domain.to_string(),
        ] {
            candidates.push(format!("https://{h}/EWS/Exchange.asmx"));
        }
    }
    let mut seen = HashSet::new();
    candidates.retain(|u| seen.insert(u.to_ascii_lowercase()));
    candidates
}

async fn autodiscover_inner(
    email: &str,
    login: &str,
    password: &str,
    accept_invalid_certs: bool,
    hint_hosts: &[String],
) -> AppResult<Discovered> {
    let mut email = email.trim().to_lowercase();
    let client = http_client(accept_invalid_certs, true)?;
    let mut tried: HashSet<String> = HashSet::new();
    let mut found: Vec<String> = vec![];
    let mut oabs: Vec<String> = vec![];
    let mut auth_failed = false;

    for _hop in 0..3 {
        let Some((_, domain)) = email
            .split_once('@')
            .map(|(a, b)| (a.to_string(), b.to_string()))
        else {
            break;
        };
        // Known hosts first: unreachable guesses can each burn the connect timeout.
        let mut queue: Vec<String> = hint_hosts
            .iter()
            .map(|h| format!("https://{h}/autodiscover/autodiscover.xml"))
            .collect();
        queue.push(format!("https://{domain}/autodiscover/autodiscover.xml"));
        queue.push(format!("https://autodiscover.{domain}/autodiscover/autodiscover.xml"));
        let (srv, redirect) = tokio::join!(
            srv_autodiscover(&domain),
            http_redirect_autodiscover(&domain)
        );
        queue.extend(srv);
        queue.extend(redirect);

        let mut redirected_to = None;
        let mut i = 0;
        while i < queue.len() && i < 12 {
            let url = queue[i].clone();
            i += 1;
            if !tried.insert(url.clone()) {
                continue;
            }
            match autodiscover_at(&client, &url, &email, login, password).await {
                Some(Pox::Ews(urls, o)) if !urls.is_empty() => {
                    found = urls;
                    oabs = o;
                    break;
                }
                Some(Pox::RedirectUrl(u)) if u.starts_with("https://") => queue.push(u),
                Some(Pox::RedirectAddr(a)) if a.contains('@') => {
                    redirected_to = Some(a.to_lowercase());
                    break;
                }
                _ => {}
            }
        }
        if !found.is_empty() {
            break;
        }
        match redirected_to {
            Some(a) if a != email => email = a,
            _ => break,
        }
    }

    let found = ews_candidates(&found, hint_hosts, &email);

    let mut last_err = None;
    for url in found.into_iter().take(8) {
        let creds = Creds {
            url: url.clone(),
            login: login.to_string(),
            password: password.to_string(),
            accept_invalid_certs,
        };
        match verify(&creds).await {
            Ok(()) => {
                let origin = |u: &str| url::Url::parse(u).ok().map(|u| u.origin());
                let oab = oabs.into_iter().find(|o| origin(o).is_some() && origin(o) == origin(&url));
                return Ok(Discovered { ews: url, oab });
            }
            Err(e) => {
                if matches!(e, AppError::BadRequest(_)) {
                    auth_failed = true;
                }
                last_err = Some(e);
            }
        }
    }
    if auth_failed {
        return Err(last_err.unwrap_or_else(|| AppError::bad("Exchange rejected the sign-in")));
    }
    Err(AppError::bad(format!(
        "Couldn't find the Exchange server automatically{}. Enter its EWS URL under Advanced (e.g. https://mail.example.com/EWS/Exchange.asmx).",
        last_err.map(|e| format!(" ({e})")).unwrap_or_default()
    )))
}

/// Proves URL + credentials work by reading the calendar folder.
pub async fn verify(c: &Creds) -> AppResult<()> {
    verify_folder(c, "calendar").await
}

pub async fn verify_inbox(c: &Creds) -> AppResult<()> {
    verify_folder(c, "inbox").await
}

async fn verify_folder(c: &Creds, folder: &str) -> AppResult<()> {
    let body = call(c, &format!(
        r#"<m:GetFolder><m:FolderShape><t:BaseShape>IdOnly</t:BaseShape></m:FolderShape><m:FolderIds><t:DistinguishedFolderId Id="{}"/></m:FolderIds></m:GetFolder>"#, x(folder)
    )).await?;
    first_message(&body)?;
    Ok(())
}

// ------------------------------------------------------------------ helpers

fn fmt_utc(ts: i64) -> String {
    Utc.timestamp_opt(ts, 0)
        .single()
        .unwrap_or_else(Utc::now)
        .format("%Y-%m-%dT%H:%M:%SZ")
        .to_string()
}

fn parse_utc(s: &str) -> Option<i64> {
    let s = s.trim();
    chrono::DateTime::parse_from_rfc3339(s)
        .map(|d| d.timestamp())
        .ok()
        .or_else(|| {
            chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%.f")
                .ok()
                .map(|n| n.and_utc().timestamp())
        })
}

/// All-day items come back as local midnight in the organiser's zone, expressed in UTC.
/// Snap to the nearest UTC midnight so the date matches what Outlook shows.
fn snap_to_day(ts: i64) -> i64 {
    let day = 86_400;
    (ts + day / 2).div_euclid(day) * day
}

/// Exchange item ids are long base64 strings; locally minted ids are UUIDs or iCal UIDs.
pub fn is_item_id(id: &str) -> bool {
    let id = id.trim();
    id.len() > 40 && !id.contains('@') && uuid::Uuid::parse_str(id).is_err()
}

fn item_id_xml(id: &str) -> String {
    format!(r#"<t:ItemId Id="{}"/>"#, x(id))
}

fn chunks<T: Clone>(v: &[T], n: usize) -> impl Iterator<Item = Vec<T>> + '_ {
    v.chunks(n).map(<[T]>::to_vec)
}

// ------------------------------------------------------------------ calendar

#[derive(Debug, Clone)]
pub struct Event {
    pub id: String,
    pub summary: String,
    pub description: Option<String>,
    pub location: Option<String>,
    pub start_at: i64,
    pub end_at: i64,
    pub all_day: bool,
    pub organizer: Option<Attendee>,
    pub attendees: Vec<Attendee>,
}

fn mailbox(n: &Node) -> Option<(String, Option<String>)> {
    let mb = n.find("Mailbox")?;
    let email = mb.text_of("EmailAddress")?;
    Some((email, mb.text_of("Name")))
}

fn response_status(s: Option<&str>) -> &'static str {
    match s {
        Some("Accept") | Some("Organizer") => "ACCEPTED",
        Some("Decline") => "DECLINED",
        Some("Tentative") => "TENTATIVE",
        _ => "NEEDS-ACTION",
    }
}

fn parse_calendar_item(item: &Node) -> Option<Event> {
    let id = item.child("ItemId")?.attr("Id")?.to_string();
    let all_day = item.text_of("IsAllDayEvent").as_deref() == Some("true");
    let mut start_at = parse_utc(&item.text_of("Start")?)?;
    let mut end_at = item
        .text_of("End")
        .and_then(|e| parse_utc(&e))
        .unwrap_or(start_at + 3600);
    if all_day {
        start_at = snap_to_day(start_at);
        end_at = snap_to_day(end_at).max(start_at + 86_400);
    }
    let organizer = item
        .child("Organizer")
        .and_then(mailbox)
        .map(|(email, name)| Attendee {
            email,
            name,
            status: "ACCEPTED".into(),
        });
    let mut attendees = vec![];
    for list in ["RequiredAttendees", "OptionalAttendees"] {
        if let Some(l) = item.child(list) {
            for a in l.children_named("Attendee") {
                if let Some((email, name)) = mailbox(a) {
                    attendees.push(Attendee {
                        email,
                        name,
                        status: response_status(a.text_of("ResponseType").as_deref()).into(),
                    });
                }
            }
        }
    }
    Some(Event {
        id,
        summary: item
            .text_of("Subject")
            .unwrap_or_else(|| "(no title)".into()),
        description: item.text_of("Body"),
        location: item.text_of("Location"),
        start_at,
        end_at,
        all_day,
        organizer,
        attendees,
    })
}

const CAL_FIELDS: &str = concat!(
    r#"<t:FieldURI FieldURI="item:Subject"/>"#,
    r#"<t:FieldURI FieldURI="calendar:Start"/>"#,
    r#"<t:FieldURI FieldURI="calendar:End"/>"#,
    r#"<t:FieldURI FieldURI="calendar:IsAllDayEvent"/>"#,
    r#"<t:FieldURI FieldURI="calendar:Location"/>"#,
);

/// Events from 30 days ago to 180 days ahead, recurring series expanded into occurrences.
/// Returns the events and the window (from, to) that was read.
pub async fn fetch_events(c: &Creds) -> AppResult<(Vec<Event>, i64, i64)> {
    let now = Utc::now().timestamp();
    let (from, to) = (now - 30 * 86_400, now + 180 * 86_400);
    let mut seen = HashSet::new();
    let mut ids = vec![];
    let mut by_id: HashMap<String, Event> = HashMap::new();
    // CalendarView refuses windows with too many items, so walk it a month at a time.
    let mut start = from;
    while start < to {
        let end = (start + 31 * 86_400).min(to);
        let body = call(
            c,
            &format!(
                concat!(
                    r#"<m:FindItem Traversal="Shallow"><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape>"#,
                    r#"<t:AdditionalProperties>{fields}</t:AdditionalProperties></m:ItemShape>"#,
                    r#"<m:CalendarView StartDate="{s}" EndDate="{e}"/>"#,
                    r#"<m:ParentFolderIds><t:DistinguishedFolderId Id="calendar"/></m:ParentFolderIds></m:FindItem>"#
                ),
                fields = CAL_FIELDS,
                s = fmt_utc(start),
                e = fmt_utc(end),
            ),
        )
        .await?;
        let msg = first_message(&body)?;
        let mut items = vec![];
        msg.find_all("CalendarItem", &mut items);
        for it in items {
            if let Some(ev) = parse_calendar_item(it)
                && seen.insert(ev.id.clone())
            {
                ids.push(ev.id.clone());
                by_id.insert(ev.id.clone(), ev);
            }
        }
        start = end;
    }
    // Bodies and attendees are only available through GetItem.
    for batch in chunks(&ids, 50) {
        let id_xml: String = batch.iter().map(|i| item_id_xml(i)).collect();
        let body = call(
            c,
            &format!(
                concat!(
                    r#"<m:GetItem><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape><t:BodyType>Text</t:BodyType>"#,
                    r#"<t:AdditionalProperties>{fields}<t:FieldURI FieldURI="item:Body"/>"#,
                    r#"<t:FieldURI FieldURI="calendar:Organizer"/><t:FieldURI FieldURI="calendar:RequiredAttendees"/>"#,
                    r#"<t:FieldURI FieldURI="calendar:OptionalAttendees"/></t:AdditionalProperties></m:ItemShape>"#,
                    r#"<m:ItemIds>{ids}</m:ItemIds></m:GetItem>"#
                ),
                fields = CAL_FIELDS,
                ids = id_xml,
            ),
        )
        .await?;
        for m in messages(&body).into_iter().flatten() {
            if let Some(ev) = m.find("CalendarItem").and_then(parse_calendar_item) {
                by_id.insert(ev.id.clone(), ev);
            }
        }
    }
    Ok((
        ids.into_iter().filter_map(|i| by_id.remove(&i)).collect(),
        from,
        to,
    ))
}

fn calendar_item_xml(e: &event::Model) -> String {
    let mut s = format!("<t:Subject>{}</t:Subject>", x(&e.summary));
    s.push_str(&format!(
        r#"<t:Body BodyType="Text">{}</t:Body>"#,
        x(e.description.as_deref().unwrap_or(""))
    ));
    let end = if e.all_day {
        e.end_at.max(e.start_at + 86_400)
    } else {
        e.end_at
    };
    s.push_str(&format!(
        "<t:Start>{}</t:Start><t:End>{}</t:End><t:IsAllDayEvent>{}</t:IsAllDayEvent>",
        fmt_utc(e.start_at),
        fmt_utc(end),
        e.all_day
    ));
    if let Some(l) = e.location.as_deref().filter(|l| !l.trim().is_empty()) {
        s.push_str(&format!("<t:Location>{}</t:Location>", x(l)));
    }
    s
}

fn calendar_updates_xml(e: &event::Model) -> String {
    let set = |uri: &str, inner: String| {
        format!(
            r#"<t:SetItemField><t:FieldURI FieldURI="{uri}"/><t:CalendarItem>{inner}</t:CalendarItem></t:SetItemField>"#
        )
    };
    let end = if e.all_day {
        e.end_at.max(e.start_at + 86_400)
    } else {
        e.end_at
    };
    let mut u = String::new();
    u.push_str(&set(
        "item:Subject",
        format!("<t:Subject>{}</t:Subject>", x(&e.summary)),
    ));
    u.push_str(&set(
        "item:Body",
        format!(
            r#"<t:Body BodyType="Text">{}</t:Body>"#,
            x(e.description.as_deref().unwrap_or(""))
        ),
    ));
    u.push_str(&set(
        "calendar:IsAllDayEvent",
        format!("<t:IsAllDayEvent>{}</t:IsAllDayEvent>", e.all_day),
    ));
    u.push_str(&set(
        "calendar:Start",
        format!("<t:Start>{}</t:Start>", fmt_utc(e.start_at)),
    ));
    u.push_str(&set(
        "calendar:End",
        format!("<t:End>{}</t:End>", fmt_utc(end)),
    ));
    match e.location.as_deref().filter(|l| !l.trim().is_empty()) {
        Some(l) => u.push_str(&set(
            "calendar:Location",
            format!("<t:Location>{}</t:Location>", x(l)),
        )),
        None => u.push_str(
            r#"<t:DeleteItemField><t:FieldURI FieldURI="calendar:Location"/></t:DeleteItemField>"#,
        ),
    }
    u
}

fn returned_item_id(msg: &Node) -> Option<String> {
    msg.find("ItemId")?.attr("Id").map(str::to_string)
}

/// Creates or updates the event in the mailbox calendar. Returns the Exchange item id.
/// Invitations are never sent from here: PeltyMail's own invite flow handles that.
pub async fn upsert_event(c: &Creds, e: &event::Model) -> AppResult<String> {
    if is_item_id(&e.uid) {
        let body = call(
            c,
            &format!(
                concat!(
                    r#"<m:UpdateItem ConflictResolution="AlwaysOverwrite" "#,
                    r#"SendMeetingInvitationsOrCancellations="SendToNone">"#,
                    r#"<m:ItemChanges><t:ItemChange>{id}<t:Updates>{u}</t:Updates></t:ItemChange></m:ItemChanges></m:UpdateItem>"#
                ),
                id = item_id_xml(&e.uid),
                u = calendar_updates_xml(e),
            ),
        )
        .await?;
        match messages(&body).into_iter().next() {
            Some(Ok(m)) => return Ok(returned_item_id(m).unwrap_or_else(|| e.uid.clone())),
            // Deleted in Outlook meanwhile: recreate it below.
            Some(Err(err)) if err.code == "ErrorItemNotFound" => {}
            Some(Err(err)) => return Err(err.into()),
            None => return Err(AppError::upstream("Exchange: empty response")),
        }
    }
    let body = call(
        c,
        &format!(
            concat!(
                r#"<m:CreateItem SendMeetingInvitations="SendToNone">"#,
                r#"<m:SavedItemFolderId><t:DistinguishedFolderId Id="calendar"/></m:SavedItemFolderId>"#,
                r#"<m:Items><t:CalendarItem>{item}</t:CalendarItem></m:Items></m:CreateItem>"#
            ),
            item = calendar_item_xml(e),
        ),
    )
    .await?;
    returned_item_id(first_message(&body)?)
        .ok_or_else(|| AppError::upstream("Exchange created the event but returned no id"))
}

async fn delete_item(c: &Creds, id: &str, extra: &str) -> AppResult<()> {
    if !is_item_id(id) {
        return Ok(());
    }
    let body = call(
        c,
        &format!(
            r#"<m:DeleteItem DeleteType="MoveToDeletedItems"{extra}><m:ItemIds>{}</m:ItemIds></m:DeleteItem>"#,
            item_id_xml(id)
        ),
    )
    .await?;
    match messages(&body).into_iter().next() {
        Some(Err(e)) if e.code != "ErrorItemNotFound" => Err(e.into()),
        _ => Ok(()),
    }
}

pub async fn delete_event(c: &Creds, id: &str) -> AppResult<()> {
    delete_item(c, id, r#" SendMeetingCancellations="SendToNone""#).await
}

// ------------------------------------------------------------------ contacts

#[derive(Debug, Clone)]
pub struct Contact {
    pub id: String,
    pub email: String,
    pub name: Option<String>,
    pub phone: Option<String>,
    pub org: Option<String>,
    pub notes: Option<String>,
}

fn entry(n: &Node, list: &str, key: &str) -> Option<String> {
    n.child(list)?
        .children_named("Entry")
        .find(|e| e.attr("Key") == Some(key))
        .map(|e| e.text.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn smtp(addr: String) -> Option<String> {
    let a = addr
        .strip_prefix("SMTP:")
        .or_else(|| addr.strip_prefix("smtp:"))
        .unwrap_or(&addr)
        .trim()
        .to_string();
    a.contains('@').then_some(a)
}

fn parse_contact(item: &Node) -> Option<Contact> {
    let id = item.child("ItemId")?.attr("Id")?.to_string();
    let email = ["EmailAddress1", "EmailAddress2", "EmailAddress3"]
        .iter()
        .find_map(|k| entry(item, "EmailAddresses", k).and_then(smtp))?;
    let phone = [
        "MobilePhone",
        "BusinessPhone",
        "HomePhone",
        "PrimaryPhone",
        "OtherTelephone",
    ]
    .iter()
    .find_map(|k| entry(item, "PhoneNumbers", k));
    let name = item.text_of("DisplayName").or_else(|| {
        let full = [item.text_of("GivenName"), item.text_of("Surname")]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ");
        (!full.is_empty()).then_some(full)
    });
    Some(Contact {
        id,
        email,
        name,
        phone,
        org: item.text_of("CompanyName"),
        notes: item.text_of("Body"),
    })
}

/// Every item id in a distinguished folder (`contacts`, `tasks`, `notes`), paged.
async fn find_ids(c: &Creds, folder: &str) -> AppResult<Vec<String>> {
    let mut ids = vec![];
    let mut offset = 0usize;
    for _page in 0..50 {
        let body = call(
            c,
            &format!(
                concat!(
                    r#"<m:FindItem Traversal="Shallow"><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape></m:ItemShape>"#,
                    r#"<m:IndexedPageItemView MaxEntriesReturned="200" Offset="{o}" BasePoint="Beginning"/>"#,
                    r#"<m:ParentFolderIds><t:DistinguishedFolderId Id="{f}"/></m:ParentFolderIds></m:FindItem>"#
                ),
                o = offset,
                f = folder,
            ),
        )
        .await?;
        let msg = first_message(&body)?;
        if let Some(items) = msg.find("Items") {
            for it in &items.children {
                if let Some(id) = it.child("ItemId").and_then(|i| i.attr("Id")) {
                    ids.push(id.to_string());
                }
            }
        }
        let root = msg.find("RootFolder");
        let last = root
            .and_then(|r| r.attr("IncludesLastItemInRange"))
            .is_none_or(|v| v == "true");
        let next = root
            .and_then(|r| r.attr("IndexedPagingOffset"))
            .and_then(|v| v.parse::<usize>().ok());
        match next {
            Some(n) if !last && n > offset => offset = n,
            _ => break,
        }
    }
    Ok(ids)
}

pub async fn fetch_contacts(c: &Creds) -> AppResult<Vec<Contact>> {
    let ids = find_ids(c, "contacts").await?;
    let mut out = vec![];
    for batch in chunks(&ids, 100) {
        let id_xml: String = batch.iter().map(|i| item_id_xml(i)).collect();
        let body = call(
            c,
            &format!(
                concat!(
                    r#"<m:GetItem><m:ItemShape><t:BaseShape>AllProperties</t:BaseShape><t:BodyType>Text</t:BodyType>"#,
                    r#"<t:AdditionalProperties><t:FieldURI FieldURI="item:Body"/></t:AdditionalProperties></m:ItemShape>"#,
                    r#"<m:ItemIds>{ids}</m:ItemIds></m:GetItem>"#
                ),
                ids = id_xml,
            ),
        )
        .await?;
        for m in messages(&body).into_iter().flatten() {
            if let Some(ct) = m.find("Contact").and_then(parse_contact) {
                out.push(ct);
            }
        }
    }
    Ok(out)
}

fn split_name(name: &str) -> (String, Option<String>) {
    let name = name.trim();
    match name.rsplit_once(' ') {
        Some((given, sur)) if !given.trim().is_empty() => {
            (given.trim().to_string(), Some(sur.trim().to_string()))
        }
        _ => (name.to_string(), None),
    }
}

fn contact_item_xml(ct: &contact::Model) -> String {
    let name = ct.name.as_deref().map(str::trim).filter(|n| !n.is_empty());
    // Element order follows the ContactItemType schema sequence.
    let mut s = format!(
        r#"<t:Body BodyType="Text">{}</t:Body>"#,
        x(ct.notes.as_deref().unwrap_or(""))
    );
    let display = name.unwrap_or(&ct.email);
    s.push_str(&format!("<t:FileAs>{}</t:FileAs>", x(display)));
    s.push_str(&format!("<t:DisplayName>{}</t:DisplayName>", x(display)));
    let (given, surname) = name.map(split_name).unwrap_or_default();
    if !given.is_empty() {
        s.push_str(&format!("<t:GivenName>{}</t:GivenName>", x(&given)));
    }
    if let Some(o) = ct.org.as_deref().filter(|o| !o.trim().is_empty()) {
        s.push_str(&format!("<t:CompanyName>{}</t:CompanyName>", x(o)));
    }
    s.push_str(&format!(
        r#"<t:EmailAddresses><t:Entry Key="EmailAddress1">{}</t:Entry></t:EmailAddresses>"#,
        x(&ct.email)
    ));
    if let Some(p) = ct.phone.as_deref().filter(|p| !p.trim().is_empty()) {
        s.push_str(&format!(
            r#"<t:PhoneNumbers><t:Entry Key="MobilePhone">{}</t:Entry></t:PhoneNumbers>"#,
            x(p)
        ));
    }
    if let Some(sur) = surname {
        s.push_str(&format!("<t:Surname>{}</t:Surname>", x(&sur)));
    }
    s
}

fn contact_updates_xml(ct: &contact::Model) -> String {
    let set = |uri: &str, inner: String| {
        format!(
            r#"<t:SetItemField><t:FieldURI FieldURI="{uri}"/><t:Contact>{inner}</t:Contact></t:SetItemField>"#
        )
    };
    let set_indexed = |uri: &str, idx: &str, inner: String| {
        format!(
            r#"<t:SetItemField><t:IndexedFieldURI FieldURI="{uri}" FieldIndex="{idx}"/><t:Contact>{inner}</t:Contact></t:SetItemField>"#
        )
    };
    let del = |uri: &str| {
        format!(r#"<t:DeleteItemField><t:FieldURI FieldURI="{uri}"/></t:DeleteItemField>"#)
    };
    let name = ct.name.as_deref().map(str::trim).filter(|n| !n.is_empty());
    let display = name.unwrap_or(&ct.email);
    let (given, surname) = name.map(split_name).unwrap_or_default();

    let mut u = String::new();
    u.push_str(&set(
        "item:Body",
        format!(
            r#"<t:Body BodyType="Text">{}</t:Body>"#,
            x(ct.notes.as_deref().unwrap_or(""))
        ),
    ));
    u.push_str(&set(
        "contacts:FileAs",
        format!("<t:FileAs>{}</t:FileAs>", x(display)),
    ));
    u.push_str(&set(
        "contacts:DisplayName",
        format!("<t:DisplayName>{}</t:DisplayName>", x(display)),
    ));
    if given.is_empty() {
        u.push_str(&del("contacts:GivenName"));
    } else {
        u.push_str(&set(
            "contacts:GivenName",
            format!("<t:GivenName>{}</t:GivenName>", x(&given)),
        ));
    }
    match surname {
        Some(s) => u.push_str(&set(
            "contacts:Surname",
            format!("<t:Surname>{}</t:Surname>", x(&s)),
        )),
        None => u.push_str(&del("contacts:Surname")),
    }
    match ct.org.as_deref().filter(|o| !o.trim().is_empty()) {
        Some(o) => u.push_str(&set(
            "contacts:CompanyName",
            format!("<t:CompanyName>{}</t:CompanyName>", x(o)),
        )),
        None => u.push_str(&del("contacts:CompanyName")),
    }
    u.push_str(&set_indexed(
        "contacts:EmailAddress",
        "EmailAddress1",
        format!(
            r#"<t:EmailAddresses><t:Entry Key="EmailAddress1">{}</t:Entry></t:EmailAddresses>"#,
            x(&ct.email)
        ),
    ));
    match ct.phone.as_deref().filter(|p| !p.trim().is_empty()) {
        Some(p) => u.push_str(&set_indexed(
            "contacts:PhoneNumber",
            "MobilePhone",
            format!(r#"<t:PhoneNumbers><t:Entry Key="MobilePhone">{}</t:Entry></t:PhoneNumbers>"#, x(p)),
        )),
        None => u.push_str(
            r#"<t:DeleteItemField><t:IndexedFieldURI FieldURI="contacts:PhoneNumber" FieldIndex="MobilePhone"/></t:DeleteItemField>"#,
        ),
    }
    u
}

/// Creates or updates the contact in the mailbox's Contacts folder. Returns its item id.
pub async fn upsert_contact(c: &Creds, ct: &contact::Model) -> AppResult<String> {
    if let Some(id) = ct.external_id.as_deref().filter(|i| is_item_id(i)) {
        let body = call(
            c,
            &format!(
                concat!(
                    r#"<m:UpdateItem ConflictResolution="AlwaysOverwrite">"#,
                    r#"<m:ItemChanges><t:ItemChange>{id}<t:Updates>{u}</t:Updates></t:ItemChange></m:ItemChanges></m:UpdateItem>"#
                ),
                id = item_id_xml(id),
                u = contact_updates_xml(ct),
            ),
        )
        .await?;
        match messages(&body).into_iter().next() {
            Some(Ok(m)) => return Ok(returned_item_id(m).unwrap_or_else(|| id.to_string())),
            Some(Err(err)) if err.code == "ErrorItemNotFound" => {}
            Some(Err(err)) => return Err(err.into()),
            None => return Err(AppError::upstream("Exchange: empty response")),
        }
    }
    let body = call(
        c,
        &format!(
            concat!(
                r#"<m:CreateItem><m:SavedItemFolderId><t:DistinguishedFolderId Id="contacts"/></m:SavedItemFolderId>"#,
                r#"<m:Items><t:Contact>{item}</t:Contact></m:Items></m:CreateItem>"#
            ),
            item = contact_item_xml(ct),
        ),
    )
    .await?;
    returned_item_id(first_message(&body)?)
        .ok_or_else(|| AppError::upstream("Exchange created the contact but returned no id"))
}

pub async fn delete_contact(c: &Creds, id: &str) -> AppResult<()> {
    delete_item(c, id, "").await
}

// ------------------------------------------------------------------ tasks + notes

use crate::{
    entities::{memo, task},
    todo::{RemoteMemo, RemoteTask, first_line},
};

fn importance_to_priority(v: Option<&str>) -> i32 {
    match v {
        Some("High") => 1,
        Some("Low") => 9,
        _ => 0,
    }
}

fn priority_to_importance(p: i32) -> &'static str {
    match p {
        1..=4 => "High",
        6..=9 => "Low",
        _ => "Normal",
    }
}

fn parse_task(item: &Node) -> Option<RemoteTask> {
    let id = item.child("ItemId")?.attr("Id")?.to_string();
    let completed = item.text_of("Status").as_deref() == Some("Completed")
        || item.text_of("IsComplete").as_deref() == Some("true");
    Some(RemoteTask {
        uid: id.clone(),
        title: item
            .text_of("Subject")
            .unwrap_or_else(|| "(untitled)".into()),
        notes: item.text_of("Body"),
        // Due dates are whole days at local midnight.
        due_at: item
            .text_of("DueDate")
            .and_then(|d| parse_utc(&d))
            .map(snap_to_day),
        completed,
        completed_at: item.text_of("CompleteDate").and_then(|d| parse_utc(&d)),
        priority: importance_to_priority(item.text_of("Importance").as_deref()),
        href: Some(id),
        raw: None,
    })
}

/// Sticky notes come back as generic items (`IPM.StickyNote`); Outlook shows the body only,
/// whose first line is the title.
fn parse_note(item: &Node) -> Option<RemoteMemo> {
    let id = item.child("ItemId")?.attr("Id")?.to_string();
    let body = item.text_of("Body").unwrap_or_default();
    let title = item.text_of("Subject").unwrap_or_else(|| first_line(&body));
    let rest = match body.trim_start().strip_prefix(title.as_str()) {
        Some(r) => r.trim().to_string(),
        None => body.trim().to_string(),
    };
    Some(RemoteMemo {
        uid: id.clone(),
        title,
        body: (!rest.is_empty()).then_some(rest),
        href: Some(id),
        raw: None,
    })
}

async fn get_items<T>(
    c: &Creds,
    ids: &[String],
    fields: &str,
    parse: impl Fn(&Node) -> Option<T>,
) -> AppResult<Vec<T>> {
    let mut out = vec![];
    for batch in chunks(ids, 100) {
        let id_xml: String = batch.iter().map(|i| item_id_xml(i)).collect();
        let body = call(
            c,
            &format!(
                concat!(
                    r#"<m:GetItem><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape><t:BodyType>Text</t:BodyType>"#,
                    r#"<t:AdditionalProperties>{fields}</t:AdditionalProperties></m:ItemShape>"#,
                    r#"<m:ItemIds>{ids}</m:ItemIds></m:GetItem>"#
                ),
                fields = fields,
                ids = id_xml,
            ),
        )
        .await?;
        for m in messages(&body).into_iter().flatten() {
            if let Some(item) = m.find("Items").and_then(|i| i.children.first()) {
                out.extend(parse(item));
            }
        }
    }
    Ok(out)
}

pub async fn fetch_tasks(c: &Creds) -> AppResult<Vec<RemoteTask>> {
    let ids = find_ids(c, "tasks").await?;
    get_items(
        c,
        &ids,
        concat!(
            r#"<t:FieldURI FieldURI="item:Subject"/><t:FieldURI FieldURI="item:Body"/>"#,
            r#"<t:FieldURI FieldURI="item:Importance"/><t:FieldURI FieldURI="task:DueDate"/>"#,
            r#"<t:FieldURI FieldURI="task:Status"/><t:FieldURI FieldURI="task:CompleteDate"/>"#
        ),
        parse_task,
    )
    .await
}

pub async fn fetch_notes(c: &Creds) -> AppResult<Vec<RemoteMemo>> {
    let ids = find_ids(c, "notes").await?;
    get_items(
        c,
        &ids,
        r#"<t:FieldURI FieldURI="item:Subject"/><t:FieldURI FieldURI="item:Body"/>"#,
        parse_note,
    )
    .await
}

fn task_item_xml(t: &task::Model) -> String {
    // ItemType fields (Subject, Body, Importance) come before TaskType fields.
    let mut s = format!(
        r#"<t:Subject>{}</t:Subject><t:Body BodyType="Text">{}</t:Body><t:Importance>{}</t:Importance>"#,
        x(&t.title),
        x(t.notes.as_deref().unwrap_or("")),
        priority_to_importance(t.priority)
    );
    if let Some(d) = t.due_at {
        s.push_str(&format!("<t:DueDate>{}</t:DueDate>", fmt_utc(d)));
    }
    s.push_str(&format!(
        "<t:Status>{}</t:Status>",
        if t.completed {
            "Completed"
        } else {
            "NotStarted"
        }
    ));
    s
}

fn task_updates_xml(t: &task::Model) -> String {
    let set = |uri: &str, inner: String| {
        format!(
            r#"<t:SetItemField><t:FieldURI FieldURI="{uri}"/><t:Task>{inner}</t:Task></t:SetItemField>"#
        )
    };
    let mut u = String::new();
    u.push_str(&set(
        "item:Subject",
        format!("<t:Subject>{}</t:Subject>", x(&t.title)),
    ));
    u.push_str(&set(
        "item:Body",
        format!(
            r#"<t:Body BodyType="Text">{}</t:Body>"#,
            x(t.notes.as_deref().unwrap_or(""))
        ),
    ));
    u.push_str(&set(
        "item:Importance",
        format!(
            "<t:Importance>{}</t:Importance>",
            priority_to_importance(t.priority)
        ),
    ));
    match t.due_at {
        Some(d) => u.push_str(&set(
            "task:DueDate",
            format!("<t:DueDate>{}</t:DueDate>", fmt_utc(d)),
        )),
        None => u.push_str(
            r#"<t:DeleteItemField><t:FieldURI FieldURI="task:DueDate"/></t:DeleteItemField>"#,
        ),
    }
    u.push_str(&set(
        "task:Status",
        format!(
            "<t:Status>{}</t:Status>",
            if t.completed {
                "Completed"
            } else {
                "NotStarted"
            }
        ),
    ));
    u
}

/// Full note body as Outlook expects it: the title is the first line.
fn note_body(m: &memo::Model) -> String {
    match m.body.as_deref().map(str::trim).filter(|b| !b.is_empty()) {
        Some(b) if b.starts_with(m.title.trim()) => b.to_string(),
        Some(b) => format!("{}\n\n{}", m.title.trim(), b),
        None => m.title.trim().to_string(),
    }
}

fn note_item_xml(m: &memo::Model) -> String {
    format!(
        r#"<t:ItemClass>IPM.StickyNote</t:ItemClass><t:Subject>{}</t:Subject><t:Body BodyType="Text">{}</t:Body>"#,
        x(&m.title),
        x(&note_body(m))
    )
}

fn note_updates_xml(m: &memo::Model) -> String {
    format!(
        concat!(
            r#"<t:SetItemField><t:FieldURI FieldURI="item:Subject"/><t:Message><t:Subject>{s}</t:Subject></t:Message></t:SetItemField>"#,
            r#"<t:SetItemField><t:FieldURI FieldURI="item:Body"/><t:Message><t:Body BodyType="Text">{b}</t:Body></t:Message></t:SetItemField>"#
        ),
        s = x(&m.title),
        b = x(&note_body(m)),
    )
}

/// UpdateItem when `id` is set (recreating the item if it was deleted remotely), else
/// CreateItem in `folder`. Returns the item id.
async fn save_item(
    c: &Creds,
    id: Option<&str>,
    folder: &str,
    element: &str,
    create_xml: String,
    updates_xml: String,
    create_attrs: &str,
) -> AppResult<String> {
    if let Some(id) = id.filter(|i| is_item_id(i)) {
        let body = call(
            c,
            &format!(
                concat!(
                    r#"<m:UpdateItem ConflictResolution="AlwaysOverwrite" MessageDisposition="SaveOnly">"#,
                    r#"<m:ItemChanges><t:ItemChange>{id}<t:Updates>{u}</t:Updates></t:ItemChange></m:ItemChanges></m:UpdateItem>"#
                ),
                id = item_id_xml(id),
                u = updates_xml,
            ),
        )
        .await?;
        match messages(&body).into_iter().next() {
            Some(Ok(m)) => return Ok(returned_item_id(m).unwrap_or_else(|| id.to_string())),
            Some(Err(err)) if err.code == "ErrorItemNotFound" => {}
            Some(Err(err)) => return Err(err.into()),
            None => return Err(AppError::upstream("Exchange: empty response")),
        }
    }
    let body = call(
        c,
        &format!(
            concat!(
                r#"<m:CreateItem{attrs}><m:SavedItemFolderId><t:DistinguishedFolderId Id="{folder}"/></m:SavedItemFolderId>"#,
                r#"<m:Items><t:{el}>{item}</t:{el}></m:Items></m:CreateItem>"#
            ),
            attrs = create_attrs,
            folder = folder,
            el = element,
            item = create_xml,
        ),
    )
    .await?;
    returned_item_id(first_message(&body)?)
        .ok_or_else(|| AppError::upstream("Exchange saved the item but returned no id"))
}

pub async fn upsert_task(c: &Creds, t: &task::Model) -> AppResult<String> {
    save_item(
        c,
        t.remote_href.as_deref(),
        "tasks",
        "Task",
        task_item_xml(t),
        task_updates_xml(t),
        "",
    )
    .await
}

pub async fn delete_task(c: &Creds, id: &str) -> AppResult<()> {
    delete_item(c, id, r#" AffectedTaskOccurrences="AllOccurrences""#).await
}

pub async fn upsert_note(c: &Creds, m: &memo::Model) -> AppResult<String> {
    save_item(
        c,
        m.remote_href.as_deref(),
        "notes",
        "Message",
        note_item_xml(m),
        note_updates_xml(m),
        r#" MessageDisposition="SaveOnly""#,
    )
    .await
}

pub async fn delete_note(c: &Creds, id: &str) -> AppResult<()> {
    delete_item(c, id, "").await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tasks_and_notes() {
        let xml = r#"<s:Envelope><s:Body><m:GetItemResponse><m:ResponseMessages>
<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items>
<t:Task><t:ItemId Id="AAMkTASKTASKTASKTASKTASKTASKTASKTASKTASK0001=" ChangeKey="x"/><t:Subject>File taxes</t:Subject>
<t:Body BodyType="Text">Receipts in the blue folder</t:Body><t:Importance>High</t:Importance>
<t:DueDate>2026-04-14T22:00:00Z</t:DueDate><t:Status>Completed</t:Status><t:CompleteDate>2026-04-10T09:00:00Z</t:CompleteDate></t:Task>
</m:Items></m:GetItemResponseMessage>
<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items>
<t:Message><t:ItemId Id="AAMkNOTENOTENOTENOTENOTENOTENOTENOTENOTE0001=" ChangeKey="y"/><t:Subject>Wifi</t:Subject>
<t:Body BodyType="Text">Wifi
guest / hunter2</t:Body></t:Message>
</m:Items></m:GetItemResponseMessage></m:ResponseMessages></m:GetItemResponse></s:Body></s:Envelope>"#;
        let doc = parse_xml(xml).unwrap();
        let msgs: Vec<&Node> = messages(doc.find("Body").unwrap())
            .into_iter()
            .flatten()
            .collect();
        let t = parse_task(msgs[0].find("Items").unwrap().children.first().unwrap()).unwrap();
        assert_eq!(t.title, "File taxes");
        assert!(t.completed);
        assert_eq!(t.priority, 1);
        // 22:00Z the day before (local midnight east of UTC) snaps to the 15th
        assert_eq!(fmt_utc(t.due_at.unwrap()), "2026-04-15T00:00:00Z");
        let n = parse_note(msgs[1].find("Items").unwrap().children.first().unwrap()).unwrap();
        assert_eq!(n.title, "Wifi");
        assert_eq!(n.body.as_deref(), Some("guest / hunter2"));

        let m = memo::Model {
            id: 1,
            list_id: 1,
            uid: "u".into(),
            title: "Wifi".into(),
            body: Some("guest".into()),
            raw_ics: None,
            remote_href: None,
            created_at: 0,
            updated_at: 0,
        };
        assert!(note_item_xml(&m).contains("<t:Body BodyType=\"Text\">Wifi\n\nguest</t:Body>"));
        let tm = task::Model {
            id: 1,
            list_id: 1,
            uid: "u".into(),
            title: "A & B".into(),
            notes: None,
            due_at: None,
            completed: false,
            completed_at: None,
            priority: 0,
            raw_ics: None,
            remote_href: None,
            created_at: 0,
            updated_at: 0,
        };
        assert!(parse_xml(&format!("<r>{}</r>", task_item_xml(&tm))).is_some());
        assert!(task_updates_xml(&tm).contains("DeleteItemField"));
    }

    #[test]
    fn normalizes_urls() {
        assert_eq!(
            normalize_url("mail.example.com").as_deref(),
            Some("https://mail.example.com/EWS/Exchange.asmx")
        );
        assert_eq!(
            normalize_url("https://mail.example.com/ews/").as_deref(),
            Some("https://mail.example.com/EWS/Exchange.asmx")
        );
        assert_eq!(
            normalize_url("https://ex.corp.local:8443/EWS/Exchange.asmx").as_deref(),
            Some("https://ex.corp.local:8443/EWS/Exchange.asmx")
        );
        assert_eq!(normalize_url("ftp://x"), None);
        assert_eq!(normalize_url("  "), None);
    }

    #[test]
    fn parses_soap_with_entities() {
        let xml = r#"<?xml version="1.0"?><s:Envelope xmlns:s="x"><s:Body><m:R a="1 &amp; 2"><t:Subject>Q&amp;A &lt;b&gt; &#233;</t:Subject></m:R></s:Body></s:Envelope>"#;
        let doc = parse_xml(xml).unwrap();
        let r = doc.find("R").unwrap();
        assert_eq!(r.attr("a"), Some("1 & 2"));
        assert_eq!(r.text_of("Subject").as_deref(), Some("Q&A <b> é"));
    }

    const FIND_CAL: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body>
<m:FindItemResponse xmlns:m="http://schemas.microsoft.com/exchange/services/2006/messages" xmlns:t="http://schemas.microsoft.com/exchange/services/2006/types">
<m:ResponseMessages><m:FindItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode>
<m:RootFolder TotalItemsInView="2" IncludesLastItemInRange="true"><t:Items>
<t:CalendarItem><t:ItemId Id="AAMkAGI2TG93AAA=AAMkAGI2TG93AAA=AAMkAGI2TG93AAA=" ChangeKey="DwAAAB"/>
<t:Subject>Standup</t:Subject><t:Start>2026-01-05T09:00:00Z</t:Start><t:End>2026-01-05T09:15:00Z</t:End>
<t:IsAllDayEvent>false</t:IsAllDayEvent><t:Location>Room 4</t:Location></t:CalendarItem>
<t:CalendarItem><t:ItemId Id="AAMkAGI2TG94AAA=AAMkAGI2TG94AAA=AAMkAGI2TG94AAA=" ChangeKey="DwAAAC"/>
<t:Subject>Holiday</t:Subject><t:Start>2026-01-05T23:00:00Z</t:Start><t:End>2026-01-06T23:00:00Z</t:End>
<t:IsAllDayEvent>true</t:IsAllDayEvent></t:CalendarItem>
</t:Items></m:RootFolder></m:FindItemResponseMessage></m:ResponseMessages></m:FindItemResponse></s:Body></s:Envelope>"#;

    #[test]
    fn parses_calendar_view() {
        let doc = parse_xml(FIND_CAL).unwrap();
        let body = doc.find("Body").unwrap();
        let msg = first_message(body).unwrap();
        let mut items = vec![];
        msg.find_all("CalendarItem", &mut items);
        let evs: Vec<Event> = items.into_iter().filter_map(parse_calendar_item).collect();
        assert_eq!(evs.len(), 2);
        assert_eq!(evs[0].summary, "Standup");
        assert_eq!(evs[0].location.as_deref(), Some("Room 4"));
        assert_eq!(evs[0].end_at - evs[0].start_at, 900);
        assert!(!evs[0].all_day);
        // 23:00Z (midnight CET) snaps to the 6th, as Outlook shows it
        assert!(evs[1].all_day);
        assert_eq!(fmt_utc(evs[1].start_at), "2026-01-06T00:00:00Z");
        assert_eq!(evs[1].end_at - evs[1].start_at, 86_400);
        assert!(is_item_id(&evs[0].id));
    }

    #[test]
    fn parses_errors_and_contacts() {
        let xml = r#"<s:Envelope><s:Body><m:GetItemResponse><m:ResponseMessages>
<m:GetItemResponseMessage ResponseClass="Error"><m:MessageText>The specified object was not found in the store.</m:MessageText><m:ResponseCode>ErrorItemNotFound</m:ResponseCode></m:GetItemResponseMessage>
<m:GetItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items>
<t:Contact><t:ItemId Id="AAMkADc3MWUyMGQ4LTc2ZTktNDY0MC1hNmY1LWQ3NmY2" ChangeKey="EQ"/>
<t:Body BodyType="Text">Met at the conference</t:Body><t:DisplayName>Ana Popescu</t:DisplayName>
<t:CompanyName>Contoso</t:CompanyName>
<t:EmailAddresses><t:Entry Key="EmailAddress1">/o=Contoso/ou=Exchange/cn=Recipients/cn=ana</t:Entry><t:Entry Key="EmailAddress2">SMTP:ana@contoso.com</t:Entry></t:EmailAddresses>
<t:PhoneNumbers><t:Entry Key="BusinessPhone">+40 21 000</t:Entry><t:Entry Key="HomePhone"/></t:PhoneNumbers>
</t:Contact></m:Items></m:GetItemResponseMessage></m:ResponseMessages></m:GetItemResponse></s:Body></s:Envelope>"#;
        let doc = parse_xml(xml).unwrap();
        let msgs = messages(doc.find("Body").unwrap());
        assert_eq!(msgs.len(), 2);
        assert!(matches!(&msgs[0], Err(e) if e.code == "ErrorItemNotFound"));
        let ct = parse_contact(msgs[1].as_ref().unwrap().find("Contact").unwrap()).unwrap();
        assert_eq!(ct.email, "ana@contoso.com");
        assert_eq!(ct.name.as_deref(), Some("Ana Popescu"));
        assert_eq!(ct.phone.as_deref(), Some("+40 21 000"));
        assert_eq!(ct.org.as_deref(), Some("Contoso"));
        assert_eq!(ct.notes.as_deref(), Some("Met at the conference"));
    }

    #[test]
    fn own_address_needs_an_unambiguous_mailbox() {
        let set = |items: &[(&str, &str)]| {
            let rs: String = items
                .iter()
                .map(|(e, kind)| format!("<t:Resolution><t:Mailbox><t:Name>x</t:Name><t:EmailAddress>{e}</t:EmailAddress><t:RoutingType>SMTP</t:RoutingType><t:MailboxType>{kind}</t:MailboxType></t:Mailbox></t:Resolution>"))
                .collect();
            let xml = format!(r#"<s:Envelope><s:Body><m:ResolveNamesResponse><m:ResponseMessages><m:ResolveNamesResponseMessage ResponseClass="Warning"><m:ResponseCode>ErrorNameResolutionMultipleResults</m:ResponseCode><m:ResolutionSet>{rs}</m:ResolutionSet></m:ResolveNamesResponseMessage></m:ResponseMessages></m:ResolveNamesResponse></s:Body></s:Envelope>"#);
            let doc = parse_xml(&xml).unwrap();
            let body = doc.find("Body").unwrap().clone();
            let m = first_message(&body).unwrap();
            pick_own_address(m, "cassian.gherman")
        };
        assert_eq!(set(&[("C.Gherman@example.at", "Mailbox")]).as_deref(), Some("C.Gherman@example.at"));
        assert_eq!(
            set(&[("cassian.gherman.ext@example.at", "Mailbox"), ("Cassian.Gherman@example.at", "Mailbox")]).as_deref(),
            Some("Cassian.Gherman@example.at")
        );
        assert_eq!(set(&[("a@example.at", "Mailbox"), ("b@example.at", "Mailbox")]), None);
        assert_eq!(set(&[("team@example.at", "PublicDL")]), None);
        assert_eq!(set(&[]), None);
    }

    #[test]
    fn webmail_host_is_tried_before_domain_guesses() {
        let hints = vec!["webmail.example.at".to_string()];
        let none = ews_candidates(&[], &hints, "ana@example.at");
        assert_eq!(none[0], "https://webmail.example.at/EWS/Exchange.asmx");
        assert_eq!(none[1], "https://mail.example.at/EWS/Exchange.asmx");
        let auto = vec![
            "https://WEBMAIL.example.at/EWS/Exchange.asmx".to_string(),
            "https://ex01.local/EWS/Exchange.asmx".to_string(),
            "https://ex02.local/EWS/Exchange.asmx".to_string(),
        ];
        let c = ews_candidates(&auto, &hints, "ana@example.at");
        assert_eq!(&c[..3], &[auto[0].clone(), auto[1].clone(), auto[2].clone()]);
        assert_eq!(c.iter().filter(|u| u.to_ascii_lowercase().contains("webmail")).count(), 1);
        assert!(ews_candidates(&[], &[], "DOMAIN\\user").is_empty());
    }

    #[test]
    fn parses_autodiscover() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<Autodiscover xmlns="http://schemas.microsoft.com/exchange/autodiscover/responseschema/2006">
<Response xmlns="http://schemas.microsoft.com/exchange/autodiscover/outlook/responseschema/2006a">
<Account><AccountType>email</AccountType><Action>settings</Action>
<Protocol><Type>EXCH</Type><EwsUrl>https://ex01.corp.local/EWS/Exchange.asmx</EwsUrl></Protocol>
<Protocol><Type>EXPR</Type><EwsUrl>https://mail.contoso.com/EWS/Exchange.asmx</EwsUrl><OABUrl>https://mail.contoso.com/OAB/3f2a/</OABUrl></Protocol>
<Protocol><Type>WEB</Type><OABUrl>http://insecure.contoso.com/OAB/</OABUrl></Protocol>
</Account></Response></Autodiscover>"#;
        match parse_autodiscover(xml) {
            Some(Pox::Ews(urls, oabs)) => {
                assert_eq!(
                    urls,
                    vec![
                        "https://mail.contoso.com/EWS/Exchange.asmx".to_string(),
                        "https://ex01.corp.local/EWS/Exchange.asmx".to_string()
                    ]
                );
                assert_eq!(oabs, vec!["https://mail.contoso.com/OAB/3f2a/".to_string()]);
            }
            _ => panic!("expected EWS urls"),
        }
        let redirect = r#"<Autodiscover><Response><Account><Action>redirectAddr</Action><RedirectAddr>ana@contoso.mail.onmicrosoft.com</RedirectAddr></Account></Response></Autodiscover>"#;
        assert!(
            matches!(parse_autodiscover(redirect), Some(Pox::RedirectAddr(a)) if a.starts_with("ana@"))
        );
    }

    /// Minimal HTTP/1.1 server that only accepts NTLM, and only when the challenge and the
    /// authenticate legs share one TCP connection (like IIS).
    async fn mock_exchange() -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let authed_calls = Arc::new(AtomicUsize::new(0));
        let counter = authed_calls.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    return;
                };
                let counter = counter.clone();
                tokio::spawn(async move {
                    let mut challenged = false;
                    let mut buf = Vec::new();
                    loop {
                        // read one request
                        let head_end = loop {
                            if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                break i + 4;
                            }
                            let mut chunk = [0u8; 4096];
                            match sock.read(&mut chunk).await {
                                Ok(0) | Err(_) => return,
                                Ok(n) => buf.extend_from_slice(&chunk[..n]),
                            }
                        };
                        let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
                        let len = head
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                            })
                            .unwrap_or(0);
                        while buf.len() < head_end + len {
                            let mut chunk = [0u8; 4096];
                            match sock.read(&mut chunk).await {
                                Ok(0) | Err(_) => return,
                                Ok(n) => buf.extend_from_slice(&chunk[..n]),
                            }
                        }
                        let body =
                            String::from_utf8_lossy(&buf[head_end..head_end + len]).to_string();
                        buf.drain(..head_end + len);
                        let auth = head
                            .lines()
                            .find_map(|l| {
                                l.strip_prefix("authorization: ")
                                    .or_else(|| l.strip_prefix("Authorization: "))
                            })
                            .unwrap_or("")
                            .to_string();
                        let (status, extra, payload) = if let Some(tok) = auth.strip_prefix("NTLM ")
                        {
                            use base64::{Engine, engine::general_purpose::STANDARD};
                            let raw = STANDARD.decode(tok).unwrap();
                            match raw[8] {
                                1 => {
                                    challenged = true;
                                    let mut m = SIGNATURE_FOR_TEST.to_vec();
                                    m.extend(2u32.to_le_bytes());
                                    m.extend([0, 0, 0, 0, 48, 0, 0, 0]);
                                    m.extend(0xA088_8205u32.to_le_bytes());
                                    m.extend([7u8; 8]);
                                    m.extend([0u8; 8]);
                                    m.extend([4, 0, 4, 0, 48, 0, 0, 0]);
                                    m.extend([0, 0, 0, 0]);
                                    (
                                        401,
                                        format!(
                                            "WWW-Authenticate: NTLM {}\r\n",
                                            STANDARD.encode(m)
                                        ),
                                        String::new(),
                                    )
                                }
                                3 if challenged => {
                                    counter.fetch_add(1, Ordering::SeqCst);
                                    let reply = if body.contains("<m:GetFolder>") {
                                        r#"<s:Envelope><s:Body><m:GetFolderResponse><m:ResponseMessages><m:GetFolderResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode></m:GetFolderResponseMessage></m:ResponseMessages></m:GetFolderResponse></s:Body></s:Envelope>"#.to_string()
                                    } else if body.contains("<m:CreateItem") {
                                        r#"<s:Envelope><s:Body><m:CreateItemResponse><m:ResponseMessages><m:CreateItemResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:CalendarItem><t:ItemId Id="AAMkNEWITEMNEWITEMNEWITEMNEWITEMNEWITEM00000=" ChangeKey="x"/></t:CalendarItem></m:Items></m:CreateItemResponseMessage></m:ResponseMessages></m:CreateItemResponse></s:Body></s:Envelope>"#.to_string()
                                    } else if body.contains("CalendarView") {
                                        FIND_CAL.to_string()
                                    } else {
                                        // GetItem: no extra details
                                        r#"<s:Envelope><s:Body><m:GetItemResponse><m:ResponseMessages></m:ResponseMessages></m:GetItemResponse></s:Body></s:Envelope>"#.to_string()
                                    };
                                    (200, "Content-Type: text/xml\r\n".to_string(), reply)
                                }
                                _ => (401, String::new(), String::new()),
                            }
                        } else {
                            (
                                401,
                                "WWW-Authenticate: Negotiate\r\nWWW-Authenticate: NTLM\r\n"
                                    .to_string(),
                                String::new(),
                            )
                        };
                        let res = format!(
                            "HTTP/1.1 {status} X\r\n{extra}Content-Length: {}\r\nConnection: keep-alive\r\n\r\n{payload}",
                            payload.len()
                        );
                        if sock.write_all(res.as_bytes()).await.is_err() {
                            return;
                        }
                    }
                });
            }
        });
        (format!("http://{addr}/EWS/Exchange.asmx"), authed_calls)
    }

    const SIGNATURE_FOR_TEST: &[u8; 8] = b"NTLMSSP\0";

    #[tokio::test]
    async fn ntlm_handshake_and_calendar_roundtrip() {
        let (url, authed) = mock_exchange().await;
        let c = Creds {
            url,
            login: "CORP\\alice".into(),
            password: "secret".into(),
            accept_invalid_certs: false,
        };
        verify(&c).await.unwrap();
        let (events, from, to) = fetch_events(&c).await.unwrap();
        // the same two items appear in every monthly window; they are de-duplicated
        assert_eq!(events.len(), 2);
        assert!(from < to);
        let id = upsert_event(&c, &ev("5f0c3c1e-8c1a-4a57-9a4e-0d8f3a9a1f00", false))
            .await
            .unwrap();
        assert!(id.starts_with("AAMkNEWITEM"));
        assert!(authed.load(std::sync::atomic::Ordering::SeqCst) >= 4);
    }

    fn ev(uid: &str, all_day: bool) -> event::Model {
        event::Model {
            id: 1,
            calendar_id: 1,
            uid: uid.into(),
            summary: "Lunch & learn <Q4>".into(),
            description: None,
            location: Some("Cafe".into()),
            start_at: 1_767_225_600,
            end_at: 1_767_225_600,
            all_day,
            tzid: None,
            rrule: None,
            attendees: "[]".into(),
            raw_ics: None,
            updated_at: 0,
        }
    }

    #[test]
    fn builds_items() {
        let xml = calendar_item_xml(&ev("x", true));
        assert!(xml.contains("<t:Subject>Lunch &amp; learn &lt;Q4&gt;</t:Subject>"));
        assert!(xml.contains(
            "<t:Start>2026-01-01T00:00:00Z</t:Start><t:End>2026-01-02T00:00:00Z</t:End>"
        ));
        // The request must be well-formed XML.
        assert!(
            parse_xml(&envelope(&format!(
                "<t:CalendarItem>{xml}</t:CalendarItem>"
            )))
            .is_some()
        );
        assert!(parse_xml(&calendar_updates_xml(&ev("x", false))).is_some());
        assert!(!is_item_id("5f0c3c1e-8c1a-4a57-9a4e-0d8f3a9a1f00"));
        assert!(!is_item_id("040000008200E00074C5B7101A82E008@example.com"));

        let ct = contact::Model {
            id: 1,
            user_id: 1,
            email: "ana@contoso.com".into(),
            name: Some("Ana Maria Popescu".into()),
            times: 0,
            last_used: 0,
            phone: None,
            org: Some("Contoso".into()),
            notes: None,
            avatar_url: None,
            source: "exchange".into(),
            external_id: None,
            source_id: None,
        };
        let c = contact_item_xml(&ct);
        assert!(c.contains("<t:GivenName>Ana Maria</t:GivenName>"));
        assert!(c.ends_with("<t:Surname>Popescu</t:Surname>"));
        assert!(parse_xml(&format!("<r>{c}</r>")).is_some());
        assert!(parse_xml(&format!("<r>{}</r>", contact_updates_xml(&ct))).is_some());
    }
}
