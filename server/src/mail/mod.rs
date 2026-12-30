pub mod category;
pub mod discover;
pub mod ews_mail;
pub mod fts;
pub mod identity;
pub mod idle;
pub mod imap;
pub mod parse;
pub mod sender_check;
pub mod smtp;
pub mod sync;

use crate::{entities::account, error::AppResult, state::AppState};
use imap::{Security, ServerSettings};
use sea_orm::EntityTrait;

pub fn is_oauth(a: &account::Model) -> bool {
    matches!(a.auth_type.as_str(), "google" | "microsoft")
}

pub fn is_jmap(a: &account::Model) -> bool {
    a.auth_type == "jmap"
}

pub fn is_ews(a: &account::Model) -> bool {
    a.auth_type == "ews"
}

async fn token(state: &AppState, a: &account::Model) -> AppResult<Option<String>> {
    if is_oauth(a) {
        Ok(Some(crate::oauth::access_token(state, a).await?))
    } else {
        Ok(None)
    }
}

pub async fn imap_settings(state: &AppState, a: &account::Model) -> AppResult<ServerSettings> {
    if is_ews(a) {
        return Err(crate::error::AppError::bad("this operation isn't supported for Exchange mail yet"));
    }
    let oauth_token = token(state, a).await?;
    Ok(ServerSettings {
        host: a.imap_host.clone(),
        port: a.imap_port as u16,
        security: Security::parse(&a.imap_security)?,
        username: a.imap_username.clone(),
        password: if oauth_token.is_some() {
            String::new()
        } else {
            state.cipher.decrypt(&a.imap_password)?
        },
        oauth_token,
        accept_invalid_certs: a.accept_invalid_certs,
    })
}

pub async fn smtp_settings(state: &AppState, a: &account::Model) -> AppResult<ServerSettings> {
    if is_ews(a) {
        return Err(crate::error::AppError::bad("this operation isn't supported for Exchange mail yet"));
    }
    let oauth_token = token(state, a).await?;
    Ok(ServerSettings {
        host: a.smtp_host.clone(),
        port: a.smtp_port as u16,
        security: Security::parse(&a.smtp_security)?,
        username: a.smtp_username.clone(),
        password: if oauth_token.is_some() {
            String::new()
        } else {
            state.cipher.decrypt(&a.smtp_password)?
        },
        oauth_token,
        accept_invalid_certs: a.accept_invalid_certs,
    })
}

/// Forces the next `imap_settings`/`smtp_settings` call to fetch a new access token.
pub async fn invalidate_token(state: &AppState, a: &account::Model) {
    use sea_orm::{ActiveModelTrait, ActiveValue::Set, IntoActiveModel};
    let mut am = a.clone().into_active_model();
    am.oauth_expires = Set(Some(0));
    let _ = am.update(&state.db).await;
}

/// Concurrent IMAP sessions per account, besides the long-lived IDLE watcher.
/// Servers cap connections per user (Dovecot often at 5 per user+IP, Gmail at 15),
/// and every web request opens its own session, so without a cap a burst of
/// requests gets "Too many simultaneous connections". Override with
/// `PELTYMAIL_IMAP_MAX_CONNECTIONS`.
fn imap_slots() -> usize {
    static N: std::sync::LazyLock<usize> = std::sync::LazyLock::new(|| {
        std::env::var("PELTYMAIL_IMAP_MAX_CONNECTIONS")
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .filter(|n| *n > 0)
            .unwrap_or(3)
    });
    *N
}

fn account_slots(id: i32) -> std::sync::Arc<tokio::sync::Semaphore> {
    use std::{
        collections::HashMap,
        sync::{Arc, LazyLock, Mutex},
    };
    static SLOTS: LazyLock<Mutex<HashMap<i32, Arc<tokio::sync::Semaphore>>>> =
        LazyLock::new(Default::default);
    SLOTS
        .lock()
        .unwrap()
        .entry(id)
        .or_insert_with(|| Arc::new(tokio::sync::Semaphore::new(imap_slots())))
        .clone()
}

/// Opens an IMAP session, waiting for one of the account's connection slots first.
pub async fn connect_imap(state: &AppState, a: &account::Model) -> AppResult<imap::Conn> {
    let permit = tokio::time::timeout(
        std::time::Duration::from_secs(60),
        account_slots(a.id).acquire_owned(),
    )
    .await
    .map_err(|_| {
        crate::error::AppError::upstream("the mail server is busy with other requests; try again")
    })?
    .expect("IMAP slot semaphore is never closed");
    Ok(imap::Conn::new(connect_imap_unlimited(state, a).await?, Some(permit)))
}

/// Opens an IMAP session without taking a connection slot: only for the one IDLE
/// watcher per account, which holds its connection for good.
/// For OAuth accounts a rejected token is refreshed once and retried
/// (tokens can be revoked or rotated before their expiry time).
pub async fn connect_imap_unlimited(
    state: &AppState,
    a: &account::Model,
) -> AppResult<imap::ImapSession> {
    match imap::connect(&imap_settings(state, a).await?).await {
        Ok(s) => Ok(s),
        Err(e) if is_oauth(a) => {
            tracing::info!(
                "account {}: OAuth IMAP sign-in failed ({e}); refreshing token",
                a.id
            );
            invalidate_token(state, a).await;
            let fresh = crate::entities::Account::find_by_id(a.id)
                .one(&state.db)
                .await?
                .ok_or(crate::error::AppError::NotFound)?;
            imap::connect(&imap_settings(state, &fresh).await?).await
        }
        Err(e) => Err(e),
    }
}
