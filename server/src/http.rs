//! Shared HTTPS client using embedded Mozilla CA roots (`webpki-roots`).
//!
//! reqwest 0.13's default rustls backend loads system CAs via
//! `rustls-platform-verifier`, which fails on minimal images (e.g.
//! `debian:bookworm-slim` without `ca-certificates`). IMAP already uses
//! webpki roots; outbound HTTP should too.
//!
//! Provider is pinned to `ring` explicitly: reqwest also enables aws-lc-rs, so
//! rustls cannot auto-pick a process default (breaks unit tests and some hosts).

use std::sync::Arc;
use std::time::Duration;

use rustls::ClientConfig;

fn tls_config() -> ClientConfig {
    #[allow(deprecated)] // ring; aws-lc-rs is heavier for cross builds
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("ring supports default TLS versions")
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
