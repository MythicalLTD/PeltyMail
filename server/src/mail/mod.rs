pub mod discover;
pub mod fts;
pub mod identity;
pub mod idle;
pub mod imap;
pub mod parse;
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

async fn token(state: &AppState, a: &account::Model) -> AppResult<Option<String>> {
    if is_oauth(a) {
        Ok(Some(crate::oauth::access_token(state, a).await?))
    } else {
        Ok(None)
    }
}

pub async fn imap_settings(state: &AppState, a: &account::Model) -> AppResult<ServerSettings> {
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

/// Opens an IMAP session. For OAuth accounts a rejected token is refreshed once and retried
/// (tokens can be revoked or rotated before their expiry time).
pub async fn connect_imap(state: &AppState, a: &account::Model) -> AppResult<imap::ImapSession> {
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
