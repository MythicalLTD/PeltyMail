//! OAuth 2.0 / OpenID Connect: linking Gmail and Outlook mailboxes (IMAP/SMTP via XOAUTH2)
//! and single sign-on into PeltyMail (Google, Microsoft, GitHub, any OIDC provider).

use std::time::Duration;

use anyhow::{Context, anyhow};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::Utc;
use sea_orm::{ActiveModelTrait, ActiveValue::Set, EntityTrait, IntoActiveModel};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::sync::{Mutex, OnceCell};

use crate::{
    config::{Config, OAuthClient},
    crypto,
    entities::{Account, account},
    error::{AppError, AppResult},
    mail::imap::Security,
    state::AppState,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProviderId {
    Google,
    Microsoft,
    Github,
    Oidc,
}

impl ProviderId {
    pub fn parse(s: &str) -> AppResult<Self> {
        match s {
            "google" => Ok(Self::Google),
            "microsoft" => Ok(Self::Microsoft),
            "github" => Ok(Self::Github),
            "oidc" => Ok(Self::Oidc),
            _ => Err(AppError::NotFound),
        }
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Google => "google",
            Self::Microsoft => "microsoft",
            Self::Github => "github",
            Self::Oidc => "oidc",
        }
    }
    /// Can this provider host a mailbox (IMAP/SMTP via XOAUTH2)?
    pub fn is_mail(&self) -> bool {
        matches!(self, Self::Google | Self::Microsoft)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Purpose {
    /// Connect a mailbox
    Link,
    /// Sign in to PeltyMail
    Login,
    /// Attach this SSO identity to the signed-in user
    Connect,
}

/// Everything we need to remember between redirecting to the provider and the callback.
#[derive(Clone, Debug)]
pub struct Pending {
    pub provider: ProviderId,
    pub purpose: Purpose,
    pub user_id: Option<i32>,
    pub verifier: String,
    pub nonce: String,
    pub return_to: String,
}

pub struct Endpoints {
    pub auth_url: String,
    pub token_url: String,
    pub client: OAuthClient,
    pub issuer: Option<String>,
}

pub struct MailServers {
    pub imap: (String, u16, Security),
    pub smtp: (String, u16, Security),
}

fn parse_server(s: &str) -> Option<(String, u16, Security)> {
    let mut it = s.split(':');
    let host = it.next()?.to_string();
    let port = it.next()?.parse().ok()?;
    let sec = Security::parse(it.next().unwrap_or("tls")).ok()?;
    Some((host, port, sec))
}

pub fn mail_servers(cfg: &Config, p: ProviderId) -> MailServers {
    match p {
        ProviderId::Microsoft => MailServers {
            imap: ("outlook.office365.com".into(), 993, Security::Tls),
            smtp: ("smtp.office365.com".into(), 587, Security::StartTls),
        },
        _ => MailServers {
            imap: cfg
                .google_overrides
                .imap
                .as_deref()
                .and_then(parse_server)
                .unwrap_or(("imap.gmail.com".into(), 993, Security::Tls)),
            smtp: cfg
                .google_overrides
                .smtp
                .as_deref()
                .and_then(parse_server)
                .unwrap_or(("smtp.gmail.com".into(), 465, Security::Tls)),
        },
    }
}

/// Microsoft Graph delegated scopes for calendar + contacts (separate audience from IMAP).
pub const MS_GRAPH_SCOPES: &str =
    "offline_access https://graph.microsoft.com/Calendars.ReadWrite https://graph.microsoft.com/Contacts.ReadWrite";

/// Microsoft To Do, refreshed separately so mailboxes linked before task sync existed keep
/// their calendar/contacts access until they reconnect.
pub const MS_TODO_SCOPES: &str = "offline_access https://graph.microsoft.com/Tasks.ReadWrite";

fn scopes(p: ProviderId, purpose: &Purpose, cfg: &Config) -> String {
    let link = *purpose == Purpose::Link;
    match p {
        // Mail + Calendar + People write so one mailbox link powers suite sync and push-back
        // (re-consent once for accounts that linked under the older read-only scopes).
        ProviderId::Google if link => {
            "openid email profile https://mail.google.com/ https://www.googleapis.com/auth/calendar https://www.googleapis.com/auth/contacts https://www.googleapis.com/auth/tasks".into()
        }
        ProviderId::Microsoft if link => {
            format!(
                "openid email profile offline_access https://outlook.office.com/IMAP.AccessAsUser.All https://outlook.office.com/SMTP.Send {} https://graph.microsoft.com/Tasks.ReadWrite",
                MS_GRAPH_SCOPES
            )
        }
        ProviderId::Google | ProviderId::Microsoft => "openid email profile".into(),
        ProviderId::Github => "read:user user:email".into(),
        ProviderId::Oidc => cfg.oidc.as_ref().map(|o| o.scopes.clone()).unwrap_or_else(|| "openid email profile".into()),
    }
}

static OIDC_DISCOVERY: OnceCell<(String, String)> = OnceCell::const_new();

async fn discover(http: &reqwest::Client, issuer: &str) -> AppResult<(String, String)> {
    OIDC_DISCOVERY
        .get_or_try_init(|| async {
            let doc: Value = http
                .get(format!("{issuer}/.well-known/openid-configuration"))
                .send()
                .await
                .map_err(|e| AppError::upstream(format!("OIDC discovery failed: {e}")))?
                .json()
                .await
                .map_err(|e| {
                    AppError::upstream(format!("OIDC discovery returned invalid JSON: {e}"))
                })?;
            let auth = doc["authorization_endpoint"]
                .as_str()
                .ok_or_else(|| AppError::upstream("OIDC discovery: no authorization_endpoint"))?;
            let token = doc["token_endpoint"]
                .as_str()
                .ok_or_else(|| AppError::upstream("OIDC discovery: no token_endpoint"))?;
            Ok::<_, AppError>((auth.to_string(), token.to_string()))
        })
        .await
        .cloned()
}

pub async fn endpoints(state: &AppState, p: ProviderId) -> AppResult<Endpoints> {
    let cfg = &state.cfg;
    let missing = || {
        AppError::bad(format!(
            "{} sign-in is not configured on this server",
            p.as_str()
        ))
    };
    Ok(match p {
        ProviderId::Google => Endpoints {
            auth_url: cfg
                .google_overrides
                .auth_url
                .clone()
                .unwrap_or_else(|| "https://accounts.google.com/o/oauth2/v2/auth".into()),
            token_url: cfg
                .google_overrides
                .token_url
                .clone()
                .unwrap_or_else(|| "https://oauth2.googleapis.com/token".into()),
            client: cfg.google.clone().ok_or_else(missing)?,
            issuer: Some("https://accounts.google.com".into()),
        },
        ProviderId::Microsoft => {
            let t = &cfg.microsoft_tenant;
            Endpoints {
                auth_url: format!("https://login.microsoftonline.com/{t}/oauth2/v2.0/authorize"),
                token_url: format!("https://login.microsoftonline.com/{t}/oauth2/v2.0/token"),
                client: cfg.microsoft.clone().ok_or_else(missing)?,
                issuer: None, // multi-tenant issuer varies per tenant
            }
        }
        ProviderId::Github => Endpoints {
            auth_url: "https://github.com/login/oauth/authorize".into(),
            token_url: "https://github.com/login/oauth/access_token".into(),
            client: cfg.github.clone().ok_or_else(missing)?,
            issuer: None,
        },
        ProviderId::Oidc => {
            let o = cfg.oidc.as_ref().ok_or_else(missing)?;
            let (auth_url, token_url) = discover(&http(), &o.issuer).await?;
            Endpoints {
                auth_url,
                token_url,
                client: o.client.clone(),
                issuer: Some(o.issuer.clone()),
            }
        }
    })
}

pub fn http() -> reqwest::Client {
    crate::http::builder()
        .timeout(Duration::from_secs(20))
        .user_agent(concat!("PeltyMail/", env!("CARGO_PKG_VERSION")))
        .build()
        .expect("http client")
}

/// A fresh PKCE code verifier (the S256 challenge is derived in `authorize_url`).
pub fn pkce_verifier() -> String {
    crypto::random_token()
}

/// Builds the provider's authorization URL.
pub async fn authorize_url(
    state: &AppState,
    pending: &Pending,
    state_token: &str,
) -> AppResult<String> {
    let ep = endpoints(state, pending.provider).await?;
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(pending.verifier.as_bytes()));
    let mut url = url::Url::parse(&ep.auth_url).context("bad authorization URL")?;
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("response_type", "code")
            .append_pair("client_id", &ep.client.client_id)
            .append_pair(
                "redirect_uri",
                &state.cfg.oauth_redirect(pending.provider.as_str()),
            )
            .append_pair(
                "scope",
                &scopes(pending.provider, &pending.purpose, &state.cfg),
            )
            .append_pair("state", state_token)
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256");
        if pending.provider != ProviderId::Github {
            q.append_pair("nonce", &pending.nonce);
        }
        match (pending.provider, &pending.purpose) {
            (ProviderId::Google, Purpose::Link) => {
                // offline + consent guarantees a refresh token every time
                q.append_pair("access_type", "offline")
                    .append_pair("prompt", "consent");
            }
            (ProviderId::Google | ProviderId::Microsoft | ProviderId::Oidc, _) => {
                q.append_pair("prompt", "select_account");
            }
            _ => {}
        }
    }
    Ok(url.to_string())
}

#[derive(Deserialize, Debug)]
pub struct TokenResponse {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_in: Option<i64>,
    pub id_token: Option<String>,
}

async fn token_request(ep: &Endpoints, form: &[(&str, &str)]) -> AppResult<TokenResponse> {
    let mut body: Vec<(&str, &str)> = form.to_vec();
    body.push(("client_id", &ep.client.client_id));
    // desktop apps are public clients: PKCE protects the code, Microsoft refuses a secret
    if !ep.client.client_secret.is_empty() {
        body.push(("client_secret", &ep.client.client_secret));
    }
    let res = http()
        .post(&ep.token_url)
        .header("Accept", "application/json")
        .form(&body)
        .send()
        .await
        .map_err(|e| AppError::upstream(format!("token request failed: {e}")))?;
    let status = res.status();
    let v: Value = res
        .json()
        .await
        .map_err(|e| AppError::upstream(format!("token endpoint returned invalid JSON: {e}")))?;
    if !status.is_success() || v.get("error").is_some() {
        let msg = v["error_description"]
            .as_str()
            .or(v["error"].as_str())
            .unwrap_or("unknown error");
        return Err(AppError::upstream(format!(
            "the provider rejected the request: {msg}"
        )));
    }
    serde_json::from_value(v)
        .map_err(|e| AppError::upstream(format!("unexpected token response: {e}")))
}

pub async fn exchange_code(
    state: &AppState,
    pending: &Pending,
    code: &str,
) -> AppResult<TokenResponse> {
    let ep = endpoints(state, pending.provider).await?;
    let redirect = state.cfg.oauth_redirect(pending.provider.as_str());
    token_request(
        &ep,
        &[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", &redirect),
            ("code_verifier", &pending.verifier),
        ],
    )
    .await
}

/// The person behind a login, as reported by the provider.
#[derive(Debug, Clone)]
pub struct Identity {
    pub subject: String,
    pub email: Option<String>,
    /// Whether the provider vouches that `email` belongs to this person.
    pub email_verified: bool,
    pub name: Option<String>,
}

/// Reads the claims of an ID token received directly from the token endpoint over TLS
/// (OIDC Core §3.1.3.7: TLS server validation may stand in for signature checks here),
/// then checks audience, nonce, issuer and expiry.
pub fn id_token_claims(
    id_token: &str,
    client_id: &str,
    nonce: &str,
    issuer: Option<&str>,
) -> AppResult<Value> {
    let payload = id_token
        .split('.')
        .nth(1)
        .ok_or_else(|| AppError::upstream("malformed ID token"))?;
    let bytes = URL_SAFE_NO_PAD
        .decode(payload.trim_end_matches('='))
        .map_err(|_| AppError::upstream("malformed ID token"))?;
    let claims: Value =
        serde_json::from_slice(&bytes).map_err(|_| AppError::upstream("malformed ID token"))?;
    let aud_ok = match &claims["aud"] {
        Value::String(a) => a == client_id,
        Value::Array(list) => list.iter().any(|a| a.as_str() == Some(client_id)),
        _ => false,
    };
    if !aud_ok {
        return Err(AppError::upstream(
            "ID token was issued for a different application",
        ));
    }
    if claims["nonce"].as_str() != Some(nonce) {
        return Err(AppError::upstream(
            "ID token nonce mismatch, please try again",
        ));
    }
    if let Some(iss) = issuer {
        let got = claims["iss"].as_str().unwrap_or("");
        if got.trim_end_matches('/') != iss.trim_end_matches('/') {
            return Err(AppError::upstream("ID token issuer mismatch"));
        }
    }
    if let Some(exp) = claims["exp"].as_i64() {
        if exp + 300 < Utc::now().timestamp() {
            return Err(AppError::upstream("ID token expired"));
        }
    }
    Ok(claims)
}

pub async fn identity(
    state: &AppState,
    pending: &Pending,
    tokens: &TokenResponse,
) -> AppResult<Identity> {
    let ep = endpoints(state, pending.provider).await?;
    if pending.provider == ProviderId::Github {
        let client = http();
        let auth = format!("Bearer {}", tokens.access_token);
        let user: Value = client
            .get("https://api.github.com/user")
            .header("Authorization", &auth)
            .send()
            .await
            .map_err(|e| AppError::upstream(format!("GitHub: {e}")))?
            .json()
            .await
            .map_err(|e| AppError::upstream(format!("GitHub: {e}")))?;
        let emails: Value = client
            .get("https://api.github.com/user/emails")
            .header("Authorization", &auth)
            .send()
            .await
            .map_err(|e| AppError::upstream(format!("GitHub: {e}")))?
            .json()
            .await
            .unwrap_or(Value::Null);
        let primary = emails
            .as_array()
            .and_then(|l| {
                l.iter().find(|e| {
                    e["primary"].as_bool() == Some(true) && e["verified"].as_bool() == Some(true)
                })
            })
            .and_then(|e| e["email"].as_str())
            .map(str::to_lowercase);
        return Ok(Identity {
            subject: user["id"]
                .as_i64()
                .map(|i| i.to_string())
                .ok_or_else(|| AppError::upstream("GitHub did not return a user id"))?,
            email_verified: primary.is_some(),
            email: primary,
            name: user["name"]
                .as_str()
                .or(user["login"].as_str())
                .map(str::to_string),
        });
    }

    let id_token = tokens
        .id_token
        .as_deref()
        .ok_or_else(|| AppError::upstream("the provider did not return an ID token"))?;
    let c = id_token_claims(
        id_token,
        &ep.client.client_id,
        &pending.nonce,
        ep.issuer.as_deref(),
    )?;
    let email = c["email"]
        .as_str()
        .or(c["preferred_username"].as_str())
        .map(|e| e.trim().to_lowercase())
        .filter(|e| e.contains('@'));
    // Microsoft does not assert email ownership; never treat its email claim as verified (nOAuth).
    let email_verified = pending.provider != ProviderId::Microsoft
        && (c["email_verified"].as_bool() == Some(true)
            || c["email_verified"].as_str() == Some("true"));
    let subject = match pending.provider {
        // "oid" is stable across apps in a tenant, "sub" is per-app; both are fine, prefer tid:oid
        ProviderId::Microsoft => match (c["tid"].as_str(), c["oid"].as_str()) {
            (Some(t), Some(o)) => format!("{t}:{o}"),
            _ => c["sub"].as_str().unwrap_or_default().to_string(),
        },
        _ => c["sub"].as_str().unwrap_or_default().to_string(),
    };
    if subject.is_empty() {
        return Err(AppError::upstream("the provider did not return a user id"));
    }
    Ok(Identity {
        subject,
        email,
        email_verified,
        name: c["name"].as_str().map(str::to_string),
    })
}

// ------------------------------------------------------------------ refresh

static REFRESH_LOCK: Mutex<()> = Mutex::const_new(());

/// Returns a valid access token for an OAuth mailbox, refreshing it when it is about to expire.
pub async fn access_token(state: &AppState, acc: &account::Model) -> AppResult<String> {
    refresh_access(state, acc, None).await
}

/// Access token for Microsoft Graph (calendar/contacts). Google reuses the mailbox token.
pub async fn graph_access_token(state: &AppState, acc: &account::Model) -> AppResult<String> {
    match ProviderId::parse(&acc.auth_type) {
        Ok(ProviderId::Microsoft) => refresh_access(state, acc, Some(MS_GRAPH_SCOPES)).await,
        Ok(ProviderId::Google) => access_token(state, acc).await,
        _ => Err(AppError::bad("link a Google or Microsoft mailbox first")),
    }
}

/// Access token for Google Tasks / Microsoft To Do.
pub async fn todo_access_token(state: &AppState, acc: &account::Model) -> AppResult<String> {
    match ProviderId::parse(&acc.auth_type) {
        Ok(ProviderId::Microsoft) => refresh_access(state, acc, Some(MS_TODO_SCOPES)).await,
        Ok(ProviderId::Google) => access_token(state, acc).await,
        _ => Err(AppError::bad("link a Google or Microsoft mailbox first")),
    }
}

async fn refresh_access(
    state: &AppState,
    acc: &account::Model,
    scope_override: Option<&str>,
) -> AppResult<String> {
    // Graph tokens must not reuse the cached IMAP access token (different audience).
    let use_cache = scope_override.is_none();
    let fresh = |a: &account::Model| {
        a.oauth_access.is_some() && a.oauth_expires.unwrap_or(0) > Utc::now().timestamp() + 90
    };
    if use_cache && fresh(acc) {
        return Ok(state
            .cipher
            .decrypt(acc.oauth_access.as_deref().unwrap_or_default())?);
    }
    let _guard = REFRESH_LOCK.lock().await;
    // another task may have refreshed while we waited
    let acc = Account::find_by_id(acc.id)
        .one(&state.db)
        .await?
        .ok_or(AppError::NotFound)?;
    if use_cache && fresh(&acc) {
        return Ok(state
            .cipher
            .decrypt(acc.oauth_access.as_deref().unwrap_or_default())?);
    }
    let provider = ProviderId::parse(&acc.auth_type)
        .map_err(|_| AppError::Internal(anyhow!("account {} is not an OAuth account", acc.id)))?;
    let refresh = acc
        .oauth_refresh
        .as_deref()
        .map(|r| state.cipher.decrypt(r))
        .transpose()?
        .ok_or_else(|| AppError::upstream("this account needs to be reconnected"))?;
    let ep = endpoints(state, provider).await?;
    let tokens = if let Some(scope) = scope_override {
        token_request(
            &ep,
            &[
                ("grant_type", "refresh_token"),
                ("refresh_token", &refresh),
                ("scope", scope),
            ],
        )
        .await
    } else {
        token_request(
            &ep,
            &[("grant_type", "refresh_token"), ("refresh_token", &refresh)],
        )
        .await
    }
    .map_err(|e| {
        AppError::upstream(format!(
            "{e}. Reconnect the account in Settings → Accounts (calendar/contacts need a fresh consent)."
        ))
    })?;
    // Only persist the mailbox token cache for the default (mail) refresh.
    if use_cache {
        store_tokens(state, acc, &tokens).await?;
    } else if let Some(r) = &tokens.refresh_token {
        // Provider may rotate the refresh token even on a scoped Graph refresh.
        let mut am = acc.into_active_model();
        am.oauth_refresh = Set(Some(state.cipher.encrypt(r)?));
        am.update(&state.db).await?;
    }
    Ok(tokens.access_token)
}

pub async fn store_tokens(
    state: &AppState,
    acc: account::Model,
    t: &TokenResponse,
) -> AppResult<account::Model> {
    let mut am = acc.into_active_model();
    am.oauth_access = Set(Some(state.cipher.encrypt(&t.access_token)?));
    am.oauth_expires = Set(Some(Utc::now().timestamp() + t.expires_in.unwrap_or(3600)));
    if let Some(r) = &t.refresh_token {
        am.oauth_refresh = Set(Some(state.cipher.encrypt(r)?));
    }
    Ok(am.update(&state.db).await?)
}

/// SASL XOAUTH2 initial response (Google and Microsoft both use it for IMAP and SMTP).
pub fn xoauth2(user: &str, token: &str) -> String {
    format!("user={user}\x01auth=Bearer {token}\x01\x01")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jwt(claims: Value) -> String {
        format!("x.{}.y", URL_SAFE_NO_PAD.encode(claims.to_string()))
    }

    #[test]
    fn xoauth2_format() {
        assert_eq!(
            xoauth2("a@b.c", "tok"),
            "user=a@b.c\x01auth=Bearer tok\x01\x01"
        );
    }

    #[test]
    fn id_token_checks() {
        let now = Utc::now().timestamp();
        let good = jwt(
            serde_json::json!({"aud": "cid", "nonce": "n1", "iss": "https://accounts.google.com", "exp": now + 600, "sub": "1"}),
        );
        assert!(id_token_claims(&good, "cid", "n1", Some("https://accounts.google.com")).is_ok());
        assert!(
            id_token_claims(&good, "other", "n1", None).is_err(),
            "wrong audience"
        );
        assert!(
            id_token_claims(&good, "cid", "n2", None).is_err(),
            "wrong nonce"
        );
        assert!(
            id_token_claims(&good, "cid", "n1", Some("https://evil.example")).is_err(),
            "wrong issuer"
        );
        let expired = jwt(serde_json::json!({"aud": ["cid"], "nonce": "n1", "exp": now - 3600}));
        assert!(
            id_token_claims(&expired, "cid", "n1", None).is_err(),
            "expired"
        );
    }

    #[test]
    fn pkce_challenge_matches_rfc7636() {
        // RFC 7636 Appendix B
        let v = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(
            URL_SAFE_NO_PAD.encode(Sha256::digest(v.as_bytes())),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }
}
