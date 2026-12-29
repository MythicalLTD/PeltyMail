use std::time::Duration;

use axum::{
    Json,
    extract::{Path, State},
    http::header,
    response::IntoResponse,
};
use serde::Serialize;
use url::Url;

use super::accounts::owned_account;
use crate::{
    auth::AuthUser,
    error::{AppError, AppResult},
    ews::Creds,
    state::AppState,
};

fn trusted_endpoint(ews: &str, oab: &str) -> AppResult<Url> {
    let parse = |s: &str| {
        Url::parse(s).ok().filter(|u| {
            u.scheme() == "https"
                && u.host().is_some()
                && u.username().is_empty()
                && u.password().is_none()
                && u.fragment().is_none()
        })
    };
    let target =
        parse(oab).ok_or_else(|| AppError::bad("Configure a valid HTTPS OAB URL first"))?;
    if !parse(ews).is_some_and(|u| u.origin() == target.origin()) {
        return Err(AppError::bad(
            "The OAB must use the same HTTPS host and port as EWS",
        ));
    }
    Ok(target)
}

#[derive(Serialize)]
struct Directory {
    user_id: i32,
    account_id: i32,
    entries: Vec<(String, String)>,
}

pub async fn sync(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
) -> AppResult<impl IntoResponse> {
    let acc = owned_account(&state, user.id, id).await?;
    if acc.auth_type != "ews" {
        return Err(AppError::bad("Only Exchange mailboxes have an OAB"));
    }
    let endpoint = trusted_endpoint(&acc.imap_host, &acc.smtp_host)?;
    if state.rate_limited(&format!("oab:{}:{id}", user.id), 1, Duration::from_secs(60)) {
        return Err(AppError::TooManyRequests);
    }
    let creds = Creds {
        url: acc.imap_host,
        login: acc.imap_username,
        password: state.cipher.decrypt(&acc.imap_password)?,
        accept_invalid_certs: false,
    };
    let entries = crate::ews::oab::download(&creds, endpoint.as_str()).await?;
    Ok((
        [(header::CACHE_CONTROL, "private, no-store")],
        Json(Directory {
            user_id: user.id,
            account_id: id,
            entries,
        }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confines_credentials_to_https_origin() {
        let ews = "https://MAIL.example/EWS";
        assert!(trusted_endpoint(ews, "https://mail.example:443/OAB/").is_ok());
        for other in [
            "",
            "/OAB",
            "http://mail.example/OAB",
            "https://mail.example:444/OAB",
            "https://mail.example.other/OAB",
            "https://mail.example@other/OAB",
            "https://user@mail.example/OAB",
        ] {
            assert!(trusted_endpoint(ews, other).is_err());
        }
    }
}
