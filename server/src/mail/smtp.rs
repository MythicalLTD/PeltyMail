use std::time::Duration;

use lettre::{
    AsyncSmtpTransport, AsyncTransport, Tokio1Executor,
    transport::smtp::{
        authentication::{Credentials, Mechanism},
        client::{Tls, TlsParameters},
    },
};

use super::imap::{Security, ServerSettings};
use crate::error::{AppError, AppResult};

fn transport(s: &ServerSettings) -> AppResult<AsyncSmtpTransport<Tokio1Executor>> {
    let params = || {
        TlsParameters::builder(s.host.clone())
            .dangerous_accept_invalid_certs(s.accept_invalid_certs)
            .dangerous_accept_invalid_hostnames(s.accept_invalid_certs)
            .build_rustls()
            .map_err(|e| AppError::upstream(format!("SMTP TLS setup failed: {e}")))
    };
    let tls = match s.security {
        Security::Tls => Tls::Wrapper(params()?),
        Security::StartTls => Tls::Required(params()?),
        Security::None => Tls::None,
    };
    let mut b = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&s.host)
        .port(s.port)
        .tls(tls)
        .timeout(Some(Duration::from_secs(30)));
    if let Some(token) = &s.oauth_token {
        b = b
            .credentials(Credentials::new(s.username.clone(), token.clone()))
            .authentication(vec![Mechanism::Xoauth2]);
    } else if !s.username.is_empty() {
        b = b.credentials(Credentials::new(s.username.clone(), s.password.clone()));
    }
    Ok(b.build())
}

pub async fn test(s: &ServerSettings) -> AppResult<()> {
    let t = transport(s)?;
    match t.test_connection().await {
        Ok(true) => Ok(()),
        Ok(false) => Err(AppError::upstream(
            "SMTP server did not accept the connection",
        )),
        Err(e) => Err(AppError::upstream(format!("SMTP: {e}"))),
    }
}

/// Send a pre-formatted RFC 5322 body (used when we inject extra headers like MDN).
pub async fn send_raw(
    s: &ServerSettings,
    envelope: &lettre::address::Envelope,
    raw: &[u8],
) -> AppResult<()> {
    let t = transport(s)?;
    t.send_raw(envelope, raw)
        .await
        .map(|_| ())
        .map_err(|e| AppError::upstream(format!("SMTP send failed: {e}")))
}
