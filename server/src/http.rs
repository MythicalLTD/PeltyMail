//! Shared HTTPS client using embedded Mozilla CA roots (`webpki-roots`).
//!
//! reqwest 0.13's default rustls backend loads system CAs via
//! `rustls-platform-verifier`, which fails on minimal images (e.g.
//! `debian:bookworm-slim` without `ca-certificates`). IMAP already uses
//! webpki roots; outbound HTTP should too.

use std::time::Duration;

use rustls::ClientConfig;

fn tls_config() -> ClientConfig {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth()
}

/// Builder with embedded CA roots. Callers add timeouts / user-agent as needed.
pub fn builder() -> reqwest::ClientBuilder {
    reqwest::Client::builder().use_preconfigured_tls(tls_config())
}

/// Default client (20s timeout). Panics only if TLS wiring is broken at build time.
pub fn client() -> reqwest::Client {
    builder()
        .timeout(Duration::from_secs(20))
        .build()
        .expect("http client")
}
