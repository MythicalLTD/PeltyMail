use std::{fmt::Debug, sync::Arc, time::Duration};

use async_imap::{
    Client, Session,
    types::{Name, NameAttribute},
};
use base64::{Engine, engine::general_purpose::STANDARD_NO_PAD};
use futures::TryStreamExt;
use serde::Serialize;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
    time::timeout,
};
use tokio_rustls::{
    TlsConnector,
    rustls::{
        self, ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme,
        client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
        crypto::CryptoProvider,
        pki_types::{CertificateDer, ServerName, UnixTime},
    },
};

use crate::error::{AppError, AppResult};

pub trait ImapIo: AsyncRead + AsyncWrite + Unpin + Send + Debug {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send + Debug> ImapIo for T {}

pub type ImapSession = Session<Box<dyn ImapIo>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Security {
    Tls,
    StartTls,
    None,
}

impl Security {
    pub fn parse(s: &str) -> AppResult<Self> {
        match s {
            "tls" | "ssl" => Ok(Self::Tls),
            "starttls" => Ok(Self::StartTls),
            "none" => Ok(Self::None),
            other => Err(AppError::bad(format!(
                "unknown security mode '{other}' (use tls, starttls or none)"
            ))),
        }
    }
}

#[derive(Clone, Debug)]
pub struct ServerSettings {
    pub host: String,
    pub port: u16,
    pub security: Security,
    pub username: String,
    pub password: String,
    /// OAuth access token: when set, authenticate with SASL XOAUTH2 instead of a password.
    pub oauth_token: Option<String>,
    pub accept_invalid_certs: bool,
}

struct XOAuth2(String);

impl async_imap::Authenticator for XOAuth2 {
    type Response = String;
    fn process(&mut self, _challenge: &[u8]) -> String {
        // first round: the initial response; a later round carries the server's error JSON,
        // which XOAUTH2 answers with an empty response so the server can finish with NO.
        std::mem::take(&mut self.0)
    }
}

pub fn tls_config(accept_invalid_certs: bool) -> Arc<ClientConfig> {
    #[allow(deprecated)] // ring provider; aws-lc-rs is heavier for cross builds
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let builder = ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .expect("ring supports default TLS versions");
    let config = if accept_invalid_certs {
        builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AcceptAnyCert(provider)))
            .with_no_client_auth()
    } else {
        let mut roots = RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        builder.with_root_certificates(roots).with_no_client_auth()
    };
    Arc::new(config)
}

async fn tls_wrap(
    tcp: TcpStream,
    s: &ServerSettings,
) -> AppResult<tokio_rustls::client::TlsStream<TcpStream>> {
    let name = ServerName::try_from(s.host.clone())
        .map_err(|_| AppError::bad(format!("invalid server name '{}'", s.host)))?;
    TlsConnector::from(tls_config(s.accept_invalid_certs))
        .connect(name, tcp)
        .await
        .map_err(|e| {
            AppError::upstream(format!(
                "TLS handshake with {} failed: {e}. If the server uses a self-signed certificate, enable \"Accept invalid certificates\".",
                s.host
            ))
        })
}

pub async fn connect(s: &ServerSettings) -> AppResult<ImapSession> {
    let fut = async {
        let tcp = TcpStream::connect((s.host.as_str(), s.port))
            .await
            .map_err(|e| AppError::upstream(format!("cannot reach {}:{}: {e}", s.host, s.port)))?;
        let _ = tcp.set_nodelay(true);

        let stream: Box<dyn ImapIo> = match s.security {
            Security::Tls => Box::new(tls_wrap(tcp, s).await?),
            Security::None => Box::new(tcp),
            Security::StartTls => {
                let mut plain = Client::new(tcp);
                read_greeting(&mut plain).await?;
                plain
                    .run_command_and_check_ok("STARTTLS", None)
                    .await
                    .map_err(|e| AppError::upstream(format!("STARTTLS failed: {e}")))?;
                Box::new(tls_wrap(plain.into_inner(), s).await?)
            }
        };
        let mut client = Client::new(stream);
        if s.security != Security::StartTls {
            read_greeting(&mut client).await?;
        }
        match &s.oauth_token {
            Some(token) => client
                .authenticate(
                    "XOAUTH2",
                    XOAuth2(crate::oauth::xoauth2(&s.username, token)),
                )
                .await
                .map_err(|(e, _)| {
                    AppError::upstream(format!(
                        "IMAP sign-in failed: {e}. Try reconnecting the account."
                    ))
                }),
            None => client
                .login(&s.username, &s.password)
                .await
                .map_err(|(e, _)| AppError::upstream(format!("IMAP login failed: {e}"))),
        }
    };
    timeout(Duration::from_secs(25), fut)
        .await
        .map_err(|_| AppError::upstream(format!("IMAP connection to {} timed out", s.host)))?
}

async fn read_greeting<T: ImapIoAny>(client: &mut Client<T>) -> AppResult<()> {
    match client.read_response().await {
        Ok(Some(_)) => Ok(()),
        Ok(None) => Err(AppError::upstream("IMAP server closed the connection")),
        Err(e) => Err(AppError::upstream(format!("IMAP greeting failed: {e}"))),
    }
}

pub trait ImapIoAny: AsyncRead + AsyncWrite + Unpin + Send + Debug {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send + Debug> ImapIoAny for T {}

/// An IMAP session that may hold one of its account's connection slots
/// (see `mail::connect_imap`); the slot is released when this is dropped.
pub struct Conn {
    sess: ImapSession,
    _permit: Option<tokio::sync::OwnedSemaphorePermit>,
}

impl Conn {
    pub fn new(sess: ImapSession, permit: Option<tokio::sync::OwnedSemaphorePermit>) -> Self {
        Self { sess, _permit: permit }
    }
}

impl From<ImapSession> for Conn {
    fn from(sess: ImapSession) -> Self {
        Self::new(sess, None)
    }
}

impl std::ops::Deref for Conn {
    type Target = ImapSession;
    fn deref(&self) -> &ImapSession {
        &self.sess
    }
}

impl std::ops::DerefMut for Conn {
    fn deref_mut(&mut self) -> &mut ImapSession {
        &mut self.sess
    }
}

pub async fn logout(s: impl Into<Conn>) {
    let mut s = s.into();
    let _ = timeout(Duration::from_secs(3), s.sess.logout()).await;
}

// ---------------------------------------------------------------- folders

#[derive(Serialize, Clone, Debug)]
pub struct Folder {
    /// Raw IMAP path, used in API calls.
    pub path: String,
    /// Human readable (decoded) name of the last segment.
    pub name: String,
    pub delimiter: Option<String>,
    pub special: Option<&'static str>,
    pub selectable: bool,
    pub unread: Option<u32>,
    pub total: Option<u32>,
    /// Parent folder `path`, for servers without path delimiters (EWS). IMAP and JMAP
    /// nest by `delimiter` instead.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
}

pub async fn list_folders(sess: &mut ImapSession) -> AppResult<Vec<Folder>> {
    let names: Vec<Name> = sess.list(Some(""), Some("*")).await?.try_collect().await?;
    let mut folders: Vec<Folder> = names
        .iter()
        .map(|n| {
            let path = n.name().to_string();
            let delimiter = n.delimiter().map(str::to_string);
            let last = match &delimiter {
                Some(d) if !d.is_empty() => path.rsplit(d.as_str()).next().unwrap_or(&path),
                _ => path.as_str(),
            };
            let name = decode_mutf7(last);
            let selectable = !n
                .attributes()
                .iter()
                .any(|a| matches!(a, NameAttribute::NoSelect));
            let special = special_use(n.attributes(), &path, &name);
            Folder {
                path,
                name,
                delimiter,
                special,
                selectable,
                unread: None,
                total: None,
                parent: None,
            }
        })
        .collect();
    // Only one folder per special use (first wins, attribute-based beats name-based ordering).
    let mut seen = std::collections::HashSet::new();
    for f in folders.iter_mut() {
        if let Some(sp) = f.special {
            if !seen.insert(sp) {
                f.special = None;
            }
        }
    }
    folders.sort_by_key(|f| (rank(f.special), f.path.to_lowercase()));
    Ok(folders)
}

pub(crate) fn rank(special: Option<&str>) -> u8 {
    match special {
        Some("inbox") => 0,
        Some("drafts") => 1,
        Some("sent") => 2,
        Some("archive") => 3,
        Some("junk") => 4,
        Some("trash") => 5,
        Some("all") => 6,
        Some(_) => 7,
        None => 8,
    }
}

fn special_use(attrs: &[NameAttribute<'_>], path: &str, name: &str) -> Option<&'static str> {
    if path.eq_ignore_ascii_case("INBOX") {
        return Some("inbox");
    }
    for a in attrs {
        let sp = match a {
            NameAttribute::Sent => Some("sent"),
            NameAttribute::Drafts => Some("drafts"),
            NameAttribute::Trash => Some("trash"),
            NameAttribute::Junk => Some("junk"),
            NameAttribute::Archive => Some("archive"),
            NameAttribute::All => Some("all"),
            _ => None,
        };
        if sp.is_some() {
            return sp;
        }
    }
    let n = name.to_lowercase();
    match n.as_str() {
        "sent" | "sent items" | "sent messages" | "sent mail" | "gesendet"
        | "gesendete objekte" | "gesendete elemente" | "trimise" | "elemente trimise"
        | "envoyés" | "enviados" => Some("sent"),
        "drafts" | "draft" | "entwürfe" | "ciorne" | "brouillons" | "borradores" => Some("drafts"),
        "trash"
        | "deleted"
        | "deleted items"
        | "deleted messages"
        | "papierkorb"
        | "gelöscht"
        | "gelöschte elemente"
        | "coș de gunoi"
        | "corbeille"
        | "papelera"
        | "bin" => Some("trash"),
        "junk" | "spam" | "junk e-mail" | "junk email" | "bulk mail" => Some("junk"),
        "archive" | "archiv" | "arhivă" | "archives" => Some("archive"),
        _ => None,
    }
}

pub async fn find_special(sess: &mut ImapSession, special: &str) -> AppResult<Option<String>> {
    Ok(list_folders(sess)
        .await?
        .into_iter()
        .find(|f| f.special == Some(special) && f.selectable)
        .map(|f| f.path))
}

/// Encodes a folder name for the wire, e.g. `Entwürfe` -> `Entw&APw-rfe`.
pub fn encode_mutf7(s: &str) -> String {
    let mut out = String::new();
    let mut wide: Vec<u8> = vec![];
    let flush = |wide: &mut Vec<u8>, out: &mut String| {
        if !wide.is_empty() {
            out.push('&');
            out.push_str(&STANDARD_NO_PAD.encode(&wide).replace('/', ","));
            out.push('-');
            wide.clear();
        }
    };
    for c in s.chars() {
        if matches!(c, ' '..='~') {
            flush(&mut wide, &mut out);
            out.push(c);
            if c == '&' {
                out.push('-');
            }
        } else {
            let mut units = [0u16; 2];
            wide.extend(c.encode_utf16(&mut units).iter().flat_map(|u| u.to_be_bytes()));
        }
    }
    flush(&mut wide, &mut out);
    out
}

/// Decodes IMAP modified UTF-7 (RFC 3501 §5.1.3), e.g. `Entw&APw-rfe` -> `Entwürfe`.
pub fn decode_mutf7(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('-') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let chunk = &after[..end];
        if chunk.is_empty() {
            out.push('&');
        } else {
            let b64 = chunk.replace(',', "/");
            match STANDARD_NO_PAD.decode(b64.as_bytes()) {
                Ok(bytes) if bytes.len() % 2 == 0 => {
                    let units: Vec<u16> = bytes
                        .chunks(2)
                        .map(|c| u16::from_be_bytes([c[0], c[1]]))
                        .collect();
                    out.push_str(&String::from_utf16_lossy(&units));
                }
                _ => {
                    out.push('&');
                    out.push_str(chunk);
                    out.push('-');
                }
            }
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Escapes a user-provided string for use inside an IMAP quoted string.
pub fn quote(s: &str) -> String {
    let cleaned: String = s.chars().filter(|c| *c != '\r' && *c != '\n').collect();
    format!("\"{}\"", cleaned.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Selects a folder, mapping "no such mailbox" to a 404.
pub async fn select(sess: &mut ImapSession, folder: &str) -> AppResult<async_imap::types::Mailbox> {
    sess.select(folder).await.map_err(|e| match e {
        async_imap::error::Error::No(_) | async_imap::error::Error::Bad(_) => {
            AppError::bad(format!("cannot open folder '{folder}'"))
        }
        other => other.into(),
    })
}

// ------------------------------------------------- self-signed certificates

#[derive(Debug)]
struct AcceptAnyCert(Arc<CryptoProvider>);

impl ServerCertVerifier for AcceptAnyCert {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mutf7() {
        assert_eq!(decode_mutf7("Entw&APw-rfe"), "Entwürfe");
        assert_eq!(decode_mutf7("Gel&APY-scht"), "Gelöscht");
        assert_eq!(decode_mutf7("A&-B"), "A&B");
        assert_eq!(decode_mutf7("INBOX"), "INBOX");
        assert_eq!(encode_mutf7("Entwürfe"), "Entw&APw-rfe");
        for s in ["A&B", "Coș de gunoi", "日本 📬 mail", "x"] {
            assert_eq!(decode_mutf7(&encode_mutf7(s)), s);
        }
    }

    #[test]
    fn quoting() {
        assert_eq!(quote(r#"a"b\c"#), r#""a\"b\\c""#);
        assert_eq!(quote("x\r\ny"), "\"xy\"");
    }
}
