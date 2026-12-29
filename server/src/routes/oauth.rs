use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, header::USER_AGENT},
    response::{Html, IntoResponse, Redirect, Response},
};
use axum_extra::extract::CookieJar;
use chrono::Utc;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, IntoActiveModel, PaginatorTrait,
    QueryFilter, QueryOrder,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;

use crate::{
    auth::{self, AuthUser},
    crypto,
    entities::{
        Account, Identity, Passkey, User, UserLogin, account, identity, passkey, user, user_login,
    },
    error::{AppError, AppResult},
    mail::{self, imap},
    oauth::{self, Pending, ProviderId, Purpose},
    state::{AppState, Ceremony},
};

// --------------------------------------------------------------- discovery

#[derive(Serialize)]
pub struct LoginProvider {
    id: &'static str,
    name: String,
}

pub async fn providers(State(state): State<AppState>) -> AppResult<Json<Value>> {
    let c = &state.cfg;
    let mut link = vec![];
    if c.google.is_some() {
        link.push("google");
    }
    if c.microsoft.is_some() {
        link.push("microsoft");
    }
    let mut login = vec![];
    if c.desktop {
        return Ok(Json(json!({ "link": link, "login": [] })));
    }
    if c.google.is_some() {
        login.push(LoginProvider {
            id: "google",
            name: "Google".into(),
        });
    }
    if c.microsoft.is_some() {
        login.push(LoginProvider {
            id: "microsoft",
            name: "Microsoft".into(),
        });
    }
    if c.github.is_some() {
        login.push(LoginProvider {
            id: "github",
            name: "GitHub".into(),
        });
    }
    if let Some(o) = &c.oidc {
        login.push(LoginProvider {
            id: "oidc",
            name: o.name.clone(),
        });
    }
    let policy = super::enterprise::policy(&state).await?;
    login.retain(|p| policy.enabled.iter().any(|id| id == p.id));
    Ok(Json(json!({ "link": link, "login": login })))
}

// ------------------------------------------------------------------- start

#[derive(Deserialize)]
pub struct StartQuery {
    purpose: Purpose,
    /// Where to land afterwards (must be a local path).
    #[serde(rename = "return")]
    return_to: Option<String>,
}

fn safe_return(r: Option<String>, default: &str) -> String {
    match r {
        Some(p)
            if p.starts_with('/') && !p.starts_with("//") && !p.contains('\\') && p.len() < 300 =>
        {
            p
        }
        _ => default.to_string(),
    }
}

pub async fn start(
    State(state): State<AppState>,
    Path(provider): Path<String>,
    Query(q): Query<StartQuery>,
    user: Option<AuthUser>,
) -> AppResult<Response> {
    if state.rate_limited("oauth-start", 60, Duration::from_secs(60)) {
        return Err(AppError::TooManyRequests);
    }
    let provider = ProviderId::parse(&provider)?;
    if state.cfg.desktop && q.purpose != Purpose::Link {
        return Err(AppError::bad("the desktop app has no sign-in"));
    }
    super::enterprise::check_provider(&state, provider, &q.purpose).await?;
    let user_id = match q.purpose {
        Purpose::Login => None,
        Purpose::Link | Purpose::Connect => Some(user.ok_or(AppError::Unauthorized)?.user.id),
    };
    if q.purpose == Purpose::Link && !provider.is_mail() {
        return Err(AppError::bad("this provider cannot host a mailbox"));
    }
    let default_return = match q.purpose {
        Purpose::Link => "/settings/accounts",
        Purpose::Connect => "/settings/security",
        Purpose::Login => "/",
    };
    let pending = Pending {
        provider,
        purpose: q.purpose,
        user_id,
        verifier: oauth::pkce_verifier(),
        nonce: crypto::random_token(),
        return_to: safe_return(q.return_to, default_return),
    };
    let token = state.put_ceremony(Ceremony::OAuth(pending.clone()));
    let url = oauth::authorize_url(&state, &pending, &token).await?;
    if let Some(native) = &state.desktop {
        // providers refuse to sign in inside an app window: use the real browser
        native.open_url(&url);
        return Ok(axum::http::StatusCode::NO_CONTENT.into_response());
    }
    Ok(Redirect::to(&url).into_response())
}

// ---------------------------------------------------------------- callback

#[derive(Deserialize)]
pub struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

fn with_param(path: &str, key: &str, value: &str) -> String {
    let enc: String = url::form_urlencoded::byte_serialize(value.as_bytes()).collect();
    format!(
        "{path}{}{key}={enc}",
        if path.contains('?') { '&' } else { '?' }
    )
}

pub async fn callback(
    State(state): State<AppState>,
    provider: Path<String>,
    q: Query<CallbackQuery>,
    headers: HeaderMap,
    jar: CookieJar,
) -> Response {
    let ours = q
        .state
        .as_deref()
        .is_some_and(|s| state.ceremonies.lock().unwrap().contains_key(s));
    let done = finish(state.clone(), provider, q, headers, jar).await.into_response();
    let Some(native) = &state.desktop else {
        return done;
    };
    // This page is open in the normal browser, which is not signed in here: the app takes over.
    let to = done
        .headers()
        .get(axum::http::header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("/");
    // only for a sign-in the app started, so that no website can bring the window to the front
    let text = if ours {
        native.show(Some(to));
        "You can close this tab and go back to PeltyMail."
    } else {
        "This sign-in link expired. Please try again from PeltyMail."
    };
    Html(crate::desktop::page(text)).into_response()
}

async fn finish(
    state: AppState,
    Path(provider): Path<String>,
    Query(q): Query<CallbackQuery>,
    headers: HeaderMap,
    jar: CookieJar,
) -> (CookieJar, Redirect) {
    let pending = match q.state.as_deref().and_then(|s| state.take_ceremony(s)) {
        Some(Ceremony::OAuth(p)) if Some(p.provider) == ProviderId::parse(&provider).ok() => p,
        _ => {
            return (
                jar,
                Redirect::to(&with_param(
                    "/",
                    "oauth_error",
                    "This sign-in link expired. Please try again.",
                )),
            );
        }
    };
    let fail = |msg: String| Redirect::to(&with_param(&pending.return_to, "oauth_error", &msg));

    if let Some(err) = q.error {
        let msg = if err == "access_denied" {
            "Access was cancelled.".to_string()
        } else {
            q.error_description.unwrap_or(err)
        };
        return (jar, fail(msg));
    }
    let Some(code) = q.code else {
        return (jar, fail("The provider did not return a code.".into()));
    };

    let result = async {
        super::enterprise::check_provider(&state, pending.provider, &pending.purpose).await?;
        let tokens = oauth::exchange_code(&state, &pending, &code).await?;
        let who = oauth::identity(&state, &pending, &tokens).await?;
        if pending.purpose != Purpose::Link {
            let policy = super::enterprise::policy(&state).await?;
            if !super::enterprise::domain_allowed(&policy.allowed_domains, who.email.as_deref(), who.email_verified) {
                return Err(AppError::Forbidden("your verified email domain is not allowed by the SSO policy".into()));
            }
        }
        match pending.purpose {
            Purpose::Link => link_mailbox(&state, &pending, tokens, who)
                .await
                .map(Outcome::Linked),
            Purpose::Connect => connect_login(&state, &pending, who)
                .await
                .map(|_| Outcome::Connected),
            Purpose::Login => login(&state, &pending, who).await.map(Outcome::LoggedIn),
        }
    }
    .await;

    match result {
        Ok(Outcome::Linked(id)) => (
            jar,
            Redirect::to(&with_param(&pending.return_to, "linked", &id.to_string())),
        ),
        Ok(Outcome::Connected) => (
            jar,
            Redirect::to(&with_param(
                &pending.return_to,
                "connected",
                pending.provider.as_str(),
            )),
        ),
        Ok(Outcome::LoggedIn(user_id)) => {
            let ua = headers
                .get(USER_AGENT)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string);
            match auth::start_session(&state, user_id, ua, auth::client_ip(&headers)).await {
                Ok(cookie) => (jar.add(cookie), Redirect::to(&pending.return_to)),
                Err(e) => (jar, fail(e.to_string())),
            }
        }
        Err(e) => {
            tracing::warn!(
                "oauth {} {:?} failed: {e}",
                pending.provider.as_str(),
                pending.purpose
            );
            let msg = match e {
                AppError::Internal(_) => "Something went wrong on the server.".to_string(),
                other => other.to_string(),
            };
            (jar, fail(msg))
        }
    }
}

enum Outcome {
    Linked(i32),
    Connected,
    LoggedIn(i32),
}

/// Creates (or refreshes) a Gmail / Outlook mailbox for the signed-in user.
async fn link_mailbox(
    state: &AppState,
    p: &Pending,
    tokens: oauth::TokenResponse,
    who: oauth::Identity,
) -> AppResult<i32> {
    let user_id = p.user_id.ok_or(AppError::Unauthorized)?;
    let email = who
        .email
        .clone()
        .ok_or_else(|| AppError::upstream("the provider did not share your email address"))?;
    if tokens.refresh_token.is_none() {
        return Err(AppError::upstream(
            "the provider did not grant offline access; remove PeltyMail from your account's connected apps and try again",
        ));
    }
    let servers = oauth::mail_servers(&state.cfg, p.provider);

    // prove it works before saving anything
    let settings = imap::ServerSettings {
        host: servers.imap.0.clone(),
        port: servers.imap.1,
        security: servers.imap.2,
        username: email.clone(),
        password: String::new(),
        oauth_token: Some(tokens.access_token.clone()),
        accept_invalid_certs: false,
    };
    let sess = imap::connect(&settings).await?;
    imap::logout(sess).await;

    let existing = Account::find()
        .filter(account::Column::UserId.eq(user_id))
        .filter(account::Column::Email.eq(&email))
        .filter(account::Column::AuthType.eq(p.provider.as_str()))
        .one(&state.db)
        .await?;
    let acc = match existing {
        Some(a) => a,
        None => {
            let sec = |s: imap::Security| match s {
                imap::Security::Tls => "tls",
                imap::Security::StartTls => "starttls",
                imap::Security::None => "none",
            };
            let empty = state.cipher.encrypt("")?;
            let last = Account::find()
                .filter(account::Column::UserId.eq(user_id))
                .order_by_desc(account::Column::Position)
                .one(&state.db)
                .await?;
            let position = last.map(|a| a.position + 1).unwrap_or(0);
            let acc = account::ActiveModel {
                user_id: Set(user_id),
                name: Set(email.clone()),
                email: Set(email.clone()),
                color: Set("gray".into()),
                imap_host: Set(servers.imap.0),
                imap_port: Set(servers.imap.1 as i32),
                imap_security: Set(sec(servers.imap.2).into()),
                imap_username: Set(email.clone()),
                imap_password: Set(empty.clone()),
                smtp_host: Set(servers.smtp.0),
                smtp_port: Set(servers.smtp.1 as i32),
                smtp_security: Set(sec(servers.smtp.2).into()),
                smtp_username: Set(email.clone()),
                smtp_password: Set(empty),
                accept_invalid_certs: Set(false),
                notify: Set(true),
                last_uid: Set(0),
                uid_validity: Set(0),
                created_at: Set(Utc::now()),
                auth_type: Set(p.provider.as_str().into()),
                oauth_refresh: Set(None),
                oauth_access: Set(None),
                oauth_expires: Set(None),
                position: Set(position),
                ..Default::default()
            }
            .insert(&state.db)
            .await?;
            let has_default = Identity::find()
                .filter(identity::Column::UserId.eq(user_id))
                .filter(identity::Column::IsDefault.eq(true))
                .count(&state.db)
                .await?
                > 0;
            let display = match who.name.clone() {
                Some(n) => n,
                None => User::find_by_id(user_id)
                    .one(&state.db)
                    .await?
                    .map(|u| u.name)
                    .unwrap_or_default(),
            };
            identity::ActiveModel {
                user_id: Set(user_id),
                account_id: Set(acc.id),
                name: Set(display),
                email: Set(email.clone()),
                reply_to: Set(None),
                signature: Set(None),
                color: Set("gray".into()),
                is_default: Set(!has_default),
                created_at: Set(Utc::now()),
                notify: Set(true),
                can_send: Set(true),
                ..Default::default()
            }
            .insert(&state.db)
            .await?;
            acc
        }
    };
    let acc = oauth::store_tokens(state, acc, &tokens).await?;
    state.idle.start(state, acc.id);
    Ok(acc.id)
}

async fn find_login(
    state: &AppState,
    provider: ProviderId,
    subject: &str,
) -> AppResult<Option<user_login::Model>> {
    Ok(UserLogin::find()
        .filter(user_login::Column::Provider.eq(provider.as_str()))
        .filter(user_login::Column::Subject.eq(subject))
        .one(&state.db)
        .await?)
}

async fn add_login(
    state: &AppState,
    user_id: i32,
    provider: ProviderId,
    who: &oauth::Identity,
) -> AppResult<()> {
    user_login::ActiveModel {
        user_id: Set(user_id),
        provider: Set(provider.as_str().into()),
        subject: Set(who.subject.clone()),
        email: Set(who.email.clone()),
        created_at: Set(Utc::now()),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;
    Ok(())
}

async fn connect_login(state: &AppState, p: &Pending, who: oauth::Identity) -> AppResult<()> {
    let user_id = p.user_id.ok_or(AppError::Unauthorized)?;
    match find_login(state, p.provider, &who.subject).await? {
        Some(l) if l.user_id == user_id => Ok(()),
        Some(_) => Err(AppError::Conflict(
            "this login is already connected to another PeltyMail user".into(),
        )),
        None => add_login(state, user_id, p.provider, &who).await,
    }
}

async fn login(state: &AppState, p: &Pending, who: oauth::Identity) -> AppResult<i32> {
    if let Some(l) = find_login(state, p.provider, &who.subject).await? {
        return Ok(l.user_id);
    }
    // First time with this login. Match an existing user only by an email the provider verified.
    if let (Some(email), true) = (&who.email, who.email_verified) {
        if let Some(u) = User::find()
            .filter(user::Column::Email.eq(email))
            .one(&state.db)
            .await?
        {
            add_login(state, u.id, p.provider, &who).await?;
            return Ok(u.id);
        }
    }
    let registration_open = state.get_setting("allow_registration").await.as_deref() == Some("true")
        && state.get_setting("invite_only").await.as_deref() != Some("true");
    if !(super::enterprise::policy(state).await?.auto_register || registration_open) {
        return Err(AppError::Forbidden(
            "No PeltyMail account is connected to this login. Sign in with your password or passkey and connect it in Settings → Security.".into(),
        ));
    }
    let email = who
        .email
        .clone()
        .filter(|_| who.email_verified)
        .ok_or_else(|| AppError::upstream("the provider did not share a verified email address"))?;
    if User::find()
        .filter(user::Column::Email.eq(&email))
        .one(&state.db)
        .await?
        .is_some()
    {
        return Err(AppError::Conflict(
            "a user with this email already exists".into(),
        ));
    }
    let now = Utc::now();
    let u = user::ActiveModel {
        email: Set(email.clone()),
        name: Set(who
            .name
            .clone()
            .unwrap_or_else(|| email.split('@').next().unwrap_or("User").to_string())),
        password_hash: Set(None),
        is_admin: Set(false),
        webauthn_id: Set(uuid::Uuid::new_v4().to_string()),
        created_at: Set(now),
        email_verified_at: Set(if who.email_verified { Some(now) } else { None }),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;
    add_login(state, u.id, p.provider, &who).await?;
    Ok(u.id)
}

// ------------------------------------------------------ connected logins

#[derive(Serialize)]
pub struct LoginOut {
    id: i32,
    provider: String,
    email: Option<String>,
    created_at: chrono::DateTime<Utc>,
}

pub async fn list_logins(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
) -> AppResult<Json<Vec<LoginOut>>> {
    let rows = UserLogin::find()
        .filter(user_login::Column::UserId.eq(user.id))
        .order_by_asc(user_login::Column::Id)
        .all(&state.db)
        .await?;
    Ok(Json(
        rows.into_iter()
            .map(|l| LoginOut {
                id: l.id,
                provider: l.provider,
                email: l.email,
                created_at: l.created_at,
            })
            .collect(),
    ))
}

pub async fn delete_login(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    let row = UserLogin::find_by_id(id)
        .one(&state.db)
        .await?
        .filter(|l| l.user_id == user.id)
        .ok_or(AppError::NotFound)?;
    let others = UserLogin::find()
        .filter(user_login::Column::UserId.eq(user.id))
        .filter(user_login::Column::Id.ne(row.id))
        .count(&state.db)
        .await?;
    let passkeys = Passkey::find()
        .filter(passkey::Column::UserId.eq(user.id))
        .count(&state.db)
        .await?;
    if user.password_hash.is_none() && passkeys == 0 && others == 0 {
        return Err(AppError::bad(
            "this is your only way to sign in; add a password or passkey first",
        ));
    }
    UserLogin::delete_by_id(row.id).exec(&state.db).await?;
    Ok(Json(json!({"ok": true})))
}

/// Used when editing an OAuth mailbox: only display settings can change.
pub async fn update_oauth_account(
    state: &AppState,
    acc: account::Model,
    name: &str,
    notify: Option<bool>,
) -> AppResult<account::Model> {
    let mut am = acc.into_active_model();
    if !name.trim().is_empty() {
        am.name = Set(name.trim().to_string());
    }
    if let Some(n) = notify {
        am.notify = Set(n);
    }
    Ok(am.update(&state.db).await?)
}

pub fn is_oauth(a: &account::Model) -> bool {
    mail::is_oauth(a)
}
