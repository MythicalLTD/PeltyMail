//! PeltyMail — a self-hosted web mail client with catch-all identities, passkeys and Web Push.
//!
//! Copyright (C) 2026 the PeltyMail contributors. Licensed under the GNU AGPL v3.

mod auth;
mod automation;
mod branding;
mod calendar;
mod config;
mod crypto;
mod entities;
mod error;
mod events;
mod jmap;
mod mail;
mod media;
mod migration;
mod oauth;
mod outbox;
mod push;
mod routes;
mod state;
mod system_mail;

use std::collections::HashMap;
use std::sync::Mutex;

use anyhow::{Context, Result};
use sea_orm::{ConnectOptions, Database};
use sea_orm_migration::MigratorTrait;
use tracing_subscriber::EnvFilter;
use webauthn_rs::WebauthnBuilder;

use crate::{
    config::Config,
    crypto::Cipher,
    events::Events,
    mail::idle::IdleManager,
    push::Push,
    state::{AppState, Inner},
};

#[tokio::main]
async fn main() -> Result<()> {
    let _ = dotenvy::dotenv();
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "peltymail=info,tower_http=warn".into()),
        )
        .init();
    let _ = rustls::crypto::ring::default_provider().install_default();

    let cfg = Config::from_env()?;
    tracing::info!(
        "PeltyMail {} starting, public URL {}",
        env!("CARGO_PKG_VERSION"),
        cfg.public_url
    );

    let mut opts = ConnectOptions::new(cfg.database_url.clone());
    opts.sqlx_logging(false).max_connections(10);
    let db = Database::connect(opts)
        .await
        .context("cannot connect to the database")?;
    migration::Migrator::up(&db, None)
        .await
        .context("database migration failed")?;

    media::init(&cfg.data_dir);
    let cipher = Cipher::load(&cfg)?;
    crypto::seal_legacy_fields(&db, &cipher)
        .await
        .context("failed to encrypt legacy plaintext fields")?;
    let push = Push::load(&db, &cfg).await?;

    let rp_name = branding::resolve_app_name(&db, &cfg).await;
    let rp_id = cfg.rp_id();
    let webauthn = WebauthnBuilder::new(&rp_id, &cfg.public_url)
        .context("PELTYMAIL_PUBLIC_URL is not usable for passkeys")?
        .rp_name(&rp_name)
        .build()?;

    let state = AppState::new(Inner {
        cfg: cfg.clone(),
        db,
        cipher,
        events: Events::default(),
        push,
        idle: IdleManager::default(),
        webauthn,
        ceremonies: Mutex::new(HashMap::new()),
        limiter: Mutex::new(HashMap::new()),
    });

    state.idle.start_all(&state).await;
    outbox::spawn_scheduler(state.clone());

    let app = routes::router(state);
    let listener = tokio::net::TcpListener::bind(&cfg.bind)
        .await
        .with_context(|| format!("cannot bind {}", cfg.bind))?;
    tracing::info!("listening on http://{}", cfg.bind);
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown())
        .await?;
    Ok(())
}

async fn shutdown() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            s.recv().await;
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! { _ = ctrl_c => {}, _ = term => {} }
    tracing::info!("shutting down");
}
