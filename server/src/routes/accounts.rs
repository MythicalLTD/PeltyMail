use axum::{
    Json,
    extract::{Path, Query, State},
};
use chrono::Utc;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, IntoActiveModel, QueryFilter,
    QueryOrder,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    auth::AuthUser,
    entities::{Account, Identity, SharedMailbox, account, identity, shared_mailbox},
    error::{AppError, AppResult},
    mail::{
        imap::{self, Security, ServerSettings},
        smtp,
    },
    state::AppState,
};

#[derive(Serialize)]
pub struct AccountOut {
    id: i32,
    webmail_url: Option<String>,
    name: String,
    email: String,
    color: String,
    imap_host: String,
    imap_port: i32,
    imap_security: String,
    imap_username: String,
    smtp_host: String,
    smtp_port: i32,
    smtp_security: String,
    smtp_username: String,
    accept_invalid_certs: bool,
    notify: bool,
    /// "password" | "google" | "microsoft" | "jmap" | "ews"
    auth_type: String,
    position: i32,
    /// True when this mailbox is shared to the caller (not owned).
    shared: bool,
    can_write: bool,
    can_send: bool,
}

impl From<account::Model> for AccountOut {
    fn from(a: account::Model) -> Self {
        Self {
            id: a.id,
            webmail_url: a.webmail_url,
            name: a.name,
            email: a.email,
            color: a.color,
            imap_host: a.imap_host,
            imap_port: a.imap_port,
            imap_security: a.imap_security,
            imap_username: a.imap_username,
            smtp_host: a.smtp_host,
            smtp_port: a.smtp_port,
            smtp_security: a.smtp_security,
            smtp_username: a.smtp_username,
            accept_invalid_certs: a.accept_invalid_certs,
            notify: a.notify,
            auth_type: a.auth_type,
            position: a.position,
            shared: false,
            can_write: true,
            can_send: true,
        }
    }
}

/// Access to an account for the current user (owner or shared membership).
pub struct AccountAccess {
    pub account: account::Model,
    pub shared: bool,
    pub can_write: bool,
    pub can_send: bool,
}

impl AccountAccess {
    pub fn require_write(&self) -> AppResult<()> {
        if self.can_write {
            Ok(())
        } else {
            Err(AppError::bad("this shared mailbox is read-only"))
        }
    }

    pub fn require_send(&self) -> AppResult<()> {
        if self.can_send {
            Ok(())
        } else {
            Err(AppError::bad("you cannot send from this shared mailbox"))
        }
    }
}

async fn feature_shared_mail(state: &AppState) -> bool {
    state.get_setting("feature_shared_mail").await.as_deref() == Some("true")
}

/// Owner always has full access; otherwise check shared_mailbox membership.
pub async fn accessible_account(
    state: &AppState,
    user_id: i32,
    id: i32,
) -> AppResult<AccountAccess> {
    if let Ok(account) = owned_account(state, user_id, id).await {
        return Ok(AccountAccess {
            account,
            shared: false,
            can_write: true,
            can_send: true,
        });
    }
    if !feature_shared_mail(state).await {
        return Err(AppError::NotFound);
    }
    let Some(s) = SharedMailbox::find()
        .filter(shared_mailbox::Column::AccountId.eq(id))
        .filter(shared_mailbox::Column::UserId.eq(user_id))
        .one(&state.db)
        .await?
    else {
        return Err(AppError::NotFound);
    };
    let account = Account::find_by_id(id)
        .one(&state.db)
        .await?
        .ok_or(AppError::NotFound)?;
    Ok(AccountAccess {
        account,
        shared: true,
        can_write: s.can_write,
        can_send: s.can_send,
    })
}

async fn next_position(state: &AppState, user_id: i32) -> AppResult<i32> {
    let last = Account::find()
        .filter(account::Column::UserId.eq(user_id))
        .order_by_desc(account::Column::Position)
        .one(&state.db)
        .await?;
    Ok(last.map(|a| a.position + 1).unwrap_or(0))
}

#[derive(Deserialize, Clone)]
pub struct AccountInput {
    name: String,
    email: String,
    color: Option<String>,
    imap_host: String,
    imap_port: u16,
    imap_security: String,
    imap_username: String,
    /// Empty / missing on update = keep the stored password.
    imap_password: Option<String>,
    smtp_host: String,
    smtp_port: u16,
    smtp_security: String,
    smtp_username: Option<String>,
    smtp_password: Option<String>,
    #[serde(default)]
    accept_invalid_certs: bool,
    notify: Option<bool>,
    /// Skip the live connection test (not recommended).
    #[serde(default)]
    skip_test: bool,
}

pub async fn owned_account(state: &AppState, user_id: i32, id: i32) -> AppResult<account::Model> {
    Account::find_by_id(id)
        .one(&state.db)
        .await?
        .filter(|a| a.user_id == user_id)
        .ok_or(AppError::NotFound)
}

fn non_empty(s: &Option<String>) -> Option<String> {
    s.as_ref().filter(|v| !v.is_empty()).cloned()
}

fn settings_from_input(
    input: &AccountInput,
    existing: Option<(&account::Model, &crate::crypto::Cipher)>,
) -> AppResult<(ServerSettings, ServerSettings)> {
    let host = |h: &str| -> AppResult<String> {
        let h = h.trim().to_lowercase();
        if h.is_empty() || h.contains(['/', ' ', ':']) {
            return Err(AppError::bad(format!("invalid server host '{h}'")));
        }
        Ok(h)
    };
    let imap_pw = match (non_empty(&input.imap_password), existing) {
        (Some(p), _) => p,
        (None, Some((a, c))) => c.decrypt(&a.imap_password)?,
        (None, None) => return Err(AppError::bad("IMAP password is required")),
    };
    let smtp_user =
        non_empty(&input.smtp_username).unwrap_or_else(|| input.imap_username.trim().to_string());
    let smtp_pw = match (non_empty(&input.smtp_password), existing) {
        (Some(p), _) => p,
        (None, Some((a, c))) => c.decrypt(&a.smtp_password)?,
        (None, None) => imap_pw.clone(),
    };
    Ok((
        ServerSettings {
            host: host(&input.imap_host)?,
            port: input.imap_port,
            security: Security::parse(&input.imap_security)?,
            username: input.imap_username.trim().to_string(),
            password: imap_pw,
            oauth_token: None,
            accept_invalid_certs: input.accept_invalid_certs,
        },
        ServerSettings {
            host: host(&input.smtp_host)?,
            port: input.smtp_port,
            security: Security::parse(&input.smtp_security)?,
            username: smtp_user,
            password: smtp_pw,
            oauth_token: None,
            accept_invalid_certs: input.accept_invalid_certs,
        },
    ))
}

async fn test_settings(imap_s: &ServerSettings, smtp_s: &ServerSettings) -> AppResult<()> {
    let sess = imap::connect(imap_s).await?;
    imap::logout(sess).await;
    smtp::test(smtp_s).await
}

pub async fn list(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
) -> AppResult<Json<Vec<AccountOut>>> {
    let rows = Account::find()
        .filter(account::Column::UserId.eq(user.id))
        .order_by_asc(account::Column::Position)
        .order_by_asc(account::Column::Id)
        .all(&state.db)
        .await?;
    let mut out: Vec<AccountOut> = rows.into_iter().map(Into::into).collect();
    if feature_shared_mail(&state).await {
        let shares = SharedMailbox::find()
            .filter(shared_mailbox::Column::UserId.eq(user.id))
            .all(&state.db)
            .await?;
        for s in shares {
            if out.iter().any(|a| a.id == s.account_id) {
                continue;
            }
            if let Some(acc) = Account::find_by_id(s.account_id).one(&state.db).await? {
                let mut row = AccountOut::from(acc);
                row.shared = true;
                row.can_write = s.can_write;
                row.can_send = s.can_send;
                out.push(row);
            }
        }
    }
    Ok(Json(out))
}

#[derive(Deserialize)]
pub struct Order {
    ids: Vec<i32>,
}

pub async fn reorder(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Json(o): Json<Order>,
) -> AppResult<Json<Value>> {
    for (pos, id) in o.ids.iter().enumerate() {
        if let Ok(a) = owned_account(&state, user.id, *id).await {
            let mut am = a.into_active_model();
            am.position = Set(pos as i32);
            am.update(&state.db).await?;
        }
    }
    Ok(Json(json!({"ok": true})))
}

pub async fn test(
    State(_state): State<AppState>,
    AuthUser { .. }: AuthUser,
    Json(input): Json<AccountInput>,
) -> AppResult<Json<Value>> {
    let (i, s) = settings_from_input(&input, None)?;
    test_settings(&i, &s).await?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
pub struct DiscoverQuery {
    email: String,
}

/// Looks up the IMAP/SMTP servers for an address (autoconfig, ISPDB, DNS SRV/MX, port probe).
pub async fn discover(
    State(state): State<AppState>,
    AuthUser { .. }: AuthUser,
    Query(q): Query<DiscoverQuery>,
) -> AppResult<Json<crate::mail::discover::Discovered>> {
    let email = super::auth::validate_email(&q.email)?;
    Ok(Json(
        crate::mail::discover::discover(&email, state.cfg.webhook_allow_private).await,
    ))
}

pub async fn create(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Json(input): Json<AccountInput>,
) -> AppResult<Json<AccountOut>> {
    let email = super::auth::validate_email(&input.email)?;
    let (imap_s, smtp_s) = settings_from_input(&input, None)?;
    if !input.skip_test {
        test_settings(&imap_s, &smtp_s).await?;
    }
    let now = Utc::now();
    let position = next_position(&state, user.id).await?;
    let acc = account::ActiveModel {
        user_id: Set(user.id),
        name: Set(if input.name.trim().is_empty() {
            email.clone()
        } else {
            input.name.trim().to_string()
        }),
        email: Set(email.clone()),
        color: Set(input.color.clone().unwrap_or_else(|| "violet".into())),
        imap_host: Set(imap_s.host.clone()),
        imap_port: Set(imap_s.port as i32),
        imap_security: Set(input.imap_security.clone()),
        imap_username: Set(imap_s.username.clone()),
        imap_password: Set(state.cipher.encrypt(&imap_s.password)?),
        smtp_host: Set(smtp_s.host.clone()),
        smtp_port: Set(smtp_s.port as i32),
        smtp_security: Set(input.smtp_security.clone()),
        smtp_username: Set(smtp_s.username.clone()),
        smtp_password: Set(state.cipher.encrypt(&smtp_s.password)?),
        accept_invalid_certs: Set(input.accept_invalid_certs),
        notify: Set(input.notify.unwrap_or(true)),
        last_uid: Set(0),
        uid_validity: Set(0),
        created_at: Set(now),
        auth_type: Set("password".into()),
        oauth_refresh: Set(None),
        oauth_access: Set(None),
        oauth_expires: Set(None),
        position: Set(position),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;

    // every account gets an identity for its own address
    let has_default = Identity::find()
        .filter(identity::Column::UserId.eq(user.id))
        .filter(identity::Column::IsDefault.eq(true))
        .one(&state.db)
        .await?
        .is_some();
    identity::ActiveModel {
        user_id: Set(user.id),
        account_id: Set(acc.id),
        name: Set(user.name.clone()),
        email: Set(email),
        reply_to: Set(None),
        signature: Set(None),
        color: Set(acc.color.clone()),
        is_default: Set(!has_default),
        created_at: Set(now),
        notify: Set(true),
        can_send: Set(true),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;

    state.idle.start(&state, acc.id);
    Ok(Json(acc.into()))
}

pub async fn update(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
    Json(input): Json<AccountInput>,
) -> AppResult<Json<AccountOut>> {
    let existing = owned_account(&state, user.id, id).await?;
    if super::oauth::is_oauth(&existing)
        || crate::mail::is_jmap(&existing)
        || existing.auth_type == "ews"
    {
        // Only IMAP accounts take server settings from this form.
        let acc =
            super::oauth::update_oauth_account(&state, existing, &input.name, input.notify).await?;
        return Ok(Json(acc.into()));
    }
    let email = super::auth::validate_email(&input.email)?;
    let (imap_s, smtp_s) = settings_from_input(&input, Some((&existing, &state.cipher)))?;
    if !input.skip_test {
        test_settings(&imap_s, &smtp_s).await?;
    }
    let server_changed =
        existing.imap_host != imap_s.host || existing.imap_username != imap_s.username;
    let mut am = existing.into_active_model();
    am.name = Set(input.name.trim().to_string());
    am.email = Set(email);
    if let Some(c) = &input.color {
        am.color = Set(c.clone());
    }
    am.imap_host = Set(imap_s.host.clone());
    am.imap_port = Set(imap_s.port as i32);
    am.imap_security = Set(input.imap_security.clone());
    am.imap_username = Set(imap_s.username.clone());
    am.imap_password = Set(state.cipher.encrypt(&imap_s.password)?);
    am.smtp_host = Set(smtp_s.host.clone());
    am.smtp_port = Set(smtp_s.port as i32);
    am.smtp_security = Set(input.smtp_security.clone());
    am.smtp_username = Set(smtp_s.username.clone());
    am.smtp_password = Set(state.cipher.encrypt(&smtp_s.password)?);
    am.accept_invalid_certs = Set(input.accept_invalid_certs);
    if let Some(n) = input.notify {
        am.notify = Set(n);
    }
    if server_changed {
        am.last_uid = Set(0);
        am.uid_validity = Set(0);
    }
    let acc = am.update(&state.db).await?;
    state.idle.start(&state, acc.id);
    Ok(Json(acc.into()))
}

pub async fn delete(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    let acc = owned_account(&state, user.id, id).await?;
    state.idle.stop(acc.id);
    Identity::delete_many()
        .filter(identity::Column::AccountId.eq(acc.id))
        .exec(&state.db)
        .await?;
    Account::delete_by_id(acc.id).exec(&state.db).await?;
    Ok(Json(json!({"ok": true})))
}

// ------------------------------------------------------------------- JMAP

#[derive(Deserialize)]
pub struct JmapInput {
    name: Option<String>,
    /// optional: taken from the server's identities when empty
    email: Option<String>,
    /// session URL or just the server, e.g. https://api.fastmail.com/jmap/session
    url: String,
    #[serde(default)]
    username: String,
    /// password, app password or API token
    secret: String,
    /// true: send the secret as a Bearer token (Fastmail API tokens)
    #[serde(default)]
    bearer: bool,
}

pub async fn create_jmap(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Json(input): Json<JmapInput>,
) -> AppResult<Json<AccountOut>> {
    let url = url::Url::parse(input.url.trim()).map_err(|_| {
        AppError::bad("enter the JMAP URL, e.g. https://api.fastmail.com/jmap/session")
    })?;
    if url.scheme() != "https" && !matches!(url.host_str(), Some("localhost" | "127.0.0.1")) {
        return Err(AppError::bad("JMAP needs an https:// URL"));
    }
    if input.secret.is_empty() || (!input.bearer && input.username.trim().is_empty()) {
        return Err(AppError::bad(
            "enter your username and password (or an API token)",
        ));
    }
    let c = crate::jmap::connect(
        url.as_str(),
        input.username.trim(),
        &input.secret,
        input.bearer,
    )
    .await?;
    let email = match input
        .email
        .as_deref()
        .map(str::trim)
        .filter(|e| !e.is_empty())
    {
        Some(e) => super::auth::validate_email(e)?,
        None => {
            let r = c
                .call(vec![(
                    "Identity/get",
                    json!({"accountId": c.account_id, "ids": null}),
                )])
                .await
                .unwrap_or_default();
            let found = r
                .first()
                .and_then(|v| v["list"][0]["email"].as_str())
                .map(str::to_string);
            let fallback = Some(input.username.trim().to_string()).filter(|u| u.contains('@'));
            super::auth::validate_email(
                &found
                    .or(fallback)
                    .ok_or_else(|| AppError::bad("couldn't find your address; enter it"))?,
            )?
        }
    };
    store_http_account(
        &state,
        &user,
        email,
        HttpAccount {
            protocol: "jmap",
            name: input.name,
            url,
            security: if input.bearer { "bearer" } else { "basic" },
            username: input.username,
            password: input.secret,
            webmail_url: None,
            oab_url: None,
        },
    )
    .await
}

#[derive(Deserialize)]
pub struct EwsInput {
    username: String,
    password: String,
    /// Left empty, it is found with Autodiscover.
    #[serde(default)]
    host_url: Option<String>,
    webmail_url: Option<String>,
    oab_url: Option<String>,
    email: Option<String>,
}

fn https_endpoint(value: &str, field: &str) -> AppResult<url::Url> {
    let value = value.trim();
    let invalid = || {
        AppError::bad(format!(
            "{field} must be an absolute HTTPS URL without embedded credentials or a fragment"
        ))
    };
    let url = url::Url::parse(value).map_err(|_| invalid())?;
    if !value
        .get(..8)
        .is_some_and(|p| p.eq_ignore_ascii_case("https://"))
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(invalid());
    }
    Ok(url)
}

pub async fn create_ews(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Json(input): Json<EwsInput>,
) -> AppResult<Json<AccountOut>> {
    let mut d = validate_ews(input)?;
    let hints: Vec<String> = [&d.webmail_url, &d.oab_url]
        .into_iter()
        .flatten()
        .filter_map(|u| u.host_str().map(str::to_owned))
        .fold(vec![], |mut v, h| {
            if !v.contains(&h) {
                v.push(h);
            }
            v
        });
    let (url, mut found_oab) = match d.host.take() {
        Some(url) => (url, None),
        None => {
            if d.email.is_none() && hints.is_empty() {
                return Err(AppError::bad(
                    "Enter your webmail address so the server can be found, or your email address",
                ));
            }
            let found = crate::ews::discover(
                d.email.as_deref().unwrap_or_default(),
                &d.login,
                &d.password,
                false,
                &hints,
            )
            .await?;
            (https_endpoint(&found.ews, "Discovered EWS URL")?, found.oab)
        }
    };
    let creds = crate::ews::Creds {
        url: url.to_string(),
        login: d.login.clone(),
        password: d.password.clone(),
        accept_invalid_certs: false,
    };
    crate::ews::verify_inbox(&creds).await?;
    let email = match d.email.take() {
        Some(e) => e,
        None => {
            let e = crate::ews::own_address(&creds, &d.login).await?.ok_or_else(|| {
                AppError::bad("Signed in, but Exchange didn't say which address is yours. Enter it under Advanced.")
            })?;
            if d.oab_url.is_none() && found_oab.is_none() {
                found_oab =
                    crate::ews::find_oab(&e, &d.login, &d.password, &hints, url.as_str()).await;
            }
            super::auth::validate_email(&e)?
        }
    };
    if d.oab_url.is_none() {
        d.oab_url = found_oab.as_deref().and_then(|u| https_endpoint(u, "OAB URL").ok());
    }
    store_http_account(&state, &user, email, d.into_account(url)).await
}

/// Validated EWS sign-in; `host` is `None` until Autodiscover finds it, and `email` is
/// `None` for a `DOMAIN\user` login until Exchange tells us the address.
struct EwsDraft {
    email: Option<String>,
    host: Option<url::Url>,
    login: String,
    password: String,
    webmail_url: Option<url::Url>,
    oab_url: Option<url::Url>,
}

impl EwsDraft {
    fn into_account(self, url: url::Url) -> HttpAccount {
        HttpAccount {
            protocol: "ews",
            name: None,
            url,
            security: "tls",
            username: self.login,
            password: self.password,
            webmail_url: self.webmail_url,
            oab_url: self.oab_url,
        }
    }
}

fn validate_ews(input: EwsInput) -> AppResult<EwsDraft> {
    let host = input
        .host_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| https_endpoint(s, "Host URL"))
        .transpose()?;
    let webmail_url = input.webmail_url.as_deref().map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            let url = https_endpoint(s, "Webmail URL")?;
            let authority = s[8..].split('/').next().unwrap_or_default();
            if authority.is_empty() || authority.contains('@') || s.contains('\\')
                || s.chars().any(|c| c.is_control() || c.is_whitespace()) || url.query().is_some() {
                return Err(AppError::bad("Enter a clean HTTPS Webmail URL without credentials, tokens, or a query string"));
            }
            Ok(url)
        }).transpose()?;
    let oab_url = input
        .oab_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| https_endpoint(s, "OAB URL"))
        .transpose()?;
    let email_in = input.email.as_deref().map(str::trim).filter(|s| !s.is_empty());
    // The username defaults to the email address, as in Outlook.
    let login = input.username.trim();
    let login = if login.is_empty() { email_in.unwrap_or_default() } else { login };
    if login.is_empty() || input.password.is_empty() {
        return Err(AppError::bad("enter your username or email address, and password"));
    }
    let email = match email_in.or_else(|| login.contains('@').then_some(login)) {
        Some(e) => Some(
            super::auth::validate_email(e)
                .map_err(|_| AppError::bad("enter a valid mailbox email address"))?,
        ),
        None => None,
    };
    Ok(EwsDraft {
        email,
        host,
        login: login.into(),
        password: input.password,
        webmail_url,
        oab_url,
    })
}

#[cfg(test)]
mod ews_account_tests {
    use super::*;

    fn input() -> EwsInput {
        EwsInput {
            username: " person@example.org ".into(),
            password: " secret ".into(),
            host_url: Some("https://mail.example.org:8443/EWS/Exchange.asmx".into()),
            oab_url: None,
            webmail_url: None,
            email: None,
        }
    }

    #[test]
    fn validates_mailbox_identity_and_separate_endpoints() {
        let d = validate_ews(input()).unwrap();
        assert_eq!(d.email.as_deref(), Some("person@example.org"));
        assert_eq!(d.password, " secret ");
        assert!(d.oab_url.is_none() && d.webmail_url.is_none());
        let d = validate_ews(EwsInput {
            username: r"DOMAIN\user".into(),
            email: Some("person@example.org".into()),
            webmail_url: Some("  https://WEB.example.org/owa/  ".into()),
            oab_url: Some("https://directory.example.org/OAB/".into()),
            ..input()
        })
        .unwrap();
        assert_eq!(d.email.as_deref(), Some("person@example.org"));
        assert_eq!(d.login, r"DOMAIN\user");
        assert_eq!(d.host.as_ref().unwrap().as_str(), input().host_url.unwrap());
        assert_eq!(d.webmail_url.as_ref().unwrap().as_str(), "https://web.example.org/owa/");
        assert_eq!(d.oab_url.as_ref().unwrap().as_str(), "https://directory.example.org/OAB/");
        let a = d.into_account(url::Url::parse("https://mail.example.org/EWS/Exchange.asmx").unwrap());
        assert_eq!(a.protocol, "ews");
        assert_eq!(a.username, r"DOMAIN\user");
    }

    #[test]
    fn email_and_password_are_enough() {
        let d = validate_ews(EwsInput {
            username: " ".into(),
            email: Some(" person@example.org ".into()),
            host_url: Some("  ".into()),
            ..input()
        })
        .unwrap();
        assert!(d.host.is_none(), "an empty Host URL means Autodiscover");
        assert_eq!(d.login, "person@example.org");
        assert_eq!(d.email.as_deref(), Some("person@example.org"));
        // A domain login alone is fine: the address is resolved after signing in.
        let d = validate_ews(EwsInput { username: r"internal\cassian.gherman".into(), host_url: None, ..input() }).unwrap();
        assert_eq!(d.login, r"internal\cassian.gherman");
        assert!(d.email.is_none());
        assert!(validate_ews(EwsInput { email: Some("not-an-email".into()), ..input() }).is_err());
    }

    #[test]
    fn webmail_accepts_blank_but_not_credential_bearing_links() {
        let with_url = |s: &str| {
            validate_ews(EwsInput {
                webmail_url: Some(s.into()),
                ..input()
            })
        };
        assert!(with_url("  ").unwrap().webmail_url.is_none());
        for bad in [
            "/owa",
            "http://example.org",
            "https:///owa",
            "https://@example.org",
            "https://user:pass@example.org/",
            "https://example.org/?token=test",
            "https://example.org/#token=test",
            "javascript:void(0)",
        ] {
            assert!(with_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn rejects_invalid_credentials_and_urls() {
        for bad in [
            "http://localhost/ews",
            "example.org",
            "https://",
            "https://user:pass@example.org/",
            "https://example.org/#fragment",
        ] {
            assert!(validate_ews(EwsInput { host_url: Some(bad.into()), ..input() }).is_err());
            assert!(validate_ews(EwsInput { oab_url: Some(bad.into()), ..input() }).is_err());
        }
        assert!(validate_ews(EwsInput { password: String::new(), ..input() }).is_err());
        assert!(validate_ews(EwsInput { username: " ".into(), ..input() }).is_err());
    }
}

struct HttpAccount {
    protocol: &'static str,
    name: Option<String>,
    url: url::Url,
    security: &'static str,
    username: String,
    password: String,
    oab_url: Option<url::Url>,
    webmail_url: Option<url::Url>,
}

async fn store_http_account(
    state: &AppState,
    user: &crate::entities::user::Model,
    email: String,
    input: HttpAccount,
) -> AppResult<Json<AccountOut>> {
    let position = next_position(state, user.id).await?;
    let acc = account::ActiveModel {
        user_id: Set(user.id),
        name: Set(input
            .name
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .unwrap_or(&email)
            .to_string()),
        email: Set(email.clone()),
        color: Set("violet".into()),
        imap_host: Set(input.url.to_string()),
        webmail_url: Set(input.webmail_url.map(|url| url.to_string())),
        imap_port: Set(if input.protocol == "ews" {
            i32::from(input.url.port().unwrap_or(443))
        } else {
            443
        }),
        imap_security: Set(input.security.into()),
        imap_username: Set(input.username.trim().to_string()),
        imap_password: Set(state.cipher.encrypt(&input.password)?),
        // HTTP mailboxes do not use SMTP. EWS keeps its optional OAB endpoint here.
        smtp_host: Set(input.oab_url.map(|url| url.to_string()).unwrap_or_default()),
        smtp_port: Set(0),
        smtp_security: Set("none".into()),
        smtp_username: Set(String::new()),
        smtp_password: Set(state.cipher.encrypt("")?),
        accept_invalid_certs: Set(false),
        notify: Set(true),
        last_uid: Set(0),
        uid_validity: Set(0),
        created_at: Set(Utc::now()),
        auth_type: Set(input.protocol.into()),
        oauth_refresh: Set(None),
        oauth_access: Set(None),
        oauth_expires: Set(None),
        position: Set(position),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;
    let has_default = Identity::find()
        .filter(identity::Column::UserId.eq(user.id))
        .filter(identity::Column::IsDefault.eq(true))
        .one(&state.db)
        .await?
        .is_some();
    identity::ActiveModel {
        user_id: Set(user.id),
        account_id: Set(acc.id),
        name: Set(user.name.clone()),
        email: Set(email),
        reply_to: Set(None),
        signature: Set(None),
        color: Set(acc.color.clone()),
        is_default: Set(!has_default),
        notify: Set(true),
        can_send: Set(true),
        created_at: Set(Utc::now()),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;
    state.idle.start(&state, acc.id);
    Ok(Json(acc.into()))
}
