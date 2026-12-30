//! PeltyMail: a self-hosted web mail client with catch-all identities, passkeys and Web Push.
//!
//! Copyright (C) 2026 the PeltyMail contributors. Licensed under the GNU AGPL v3.

mod ai;
mod auth;
mod automation;
mod branding;
mod calendar;
mod config;
mod crypto;
mod entities;
mod error;
mod events;
mod ews;
mod dav;
pub mod desktop;
mod followup;
mod http;
mod jmap;
mod mail;
mod media;
mod migration;
mod notices;
mod oauth;
mod provider_sync;
mod outbox;
mod push;
mod remote;
mod rbac;
mod routes;
mod smime;
mod state;
mod system_mail;
mod todo;
mod updater;
pub mod vault;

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

/// The `peltymail` command: runs the server, or one of its sub-commands.
pub async fn cli() -> Result<()> {
    updater::init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--version" | "-V" | "version") => {
            println!("{}", updater::version_line());
            return Ok(());
        }
        Some("--help" | "-h" | "help") => {
            println!(
                "{}\n\nUsage:\n  peltymail                 start the server\n  peltymail --version       print version, channel, commit and target\n  peltymail update [--check] [--channel stable|nightly]\n                            check for / install the latest release\n  peltymail update --rollback\n                            go back to the version before the last update",
                updater::version_line()
            );
            return Ok(());
        }
        _ => {}
    }
    let _ = dotenvy::dotenv();
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "peltymail=info,tower_http=warn".into()),
        )
        .init();
    #[allow(deprecated)] // ring provider; aws-lc-rs is heavier for cross builds
    let _ = rustls::crypto::ring::default_provider().install_default();

    if args.first().map(String::as_str) == Some("update") {
        return updater::cli(&args[1..]).await;
    }

    let cfg = Config::from_env()?;
    tracing::info!(
        "{} starting, public URL {}",
        updater::version_line(),
        cfg.public_url
    );

    let state = boot(cfg.clone(), None).await?;
    let app = routes::router(state);
    let listener = tokio::net::TcpListener::bind(&cfg.bind)
        .await
        .with_context(|| format!("cannot bind {}", cfg.bind))?;
    tracing::info!("listening on http://{}", cfg.bind);
    let server = axum::serve(listener, app).with_graceful_shutdown(shutdown());
    tokio::select! {
        r = server => r?,
        // Long-lived connections (live event streams) would hold a restart forever.
        _ = async {
            updater::restart_signal().await;
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        } => tracing::info!("closing remaining connections for restart"),
    }
    if updater::restart_requested() {
        updater::restart()?;
    }
    Ok(())
}

/// Opens the database and starts every background task. `desktop` is set when we run inside the desktop app.
async fn boot(cfg: Config, desktop: Option<desktop::Native>) -> Result<AppState> {
    let mut opts = ConnectOptions::new(cfg.database_url.clone());
    #[cfg(feature = "cipher")]
    if cfg.desktop {
        opts.sqlcipher_key(desktop::prepare_db(&cfg).await?);
    }
    opts.sqlx_logging(false)
        .max_connections(10)
        // SQLite only (ignored for Postgres). The default rollback journal makes every
        // reader block every writer, which under IDLE + sync + outbox + web traffic
        // surfaced as "database is locked". WAL lets reads run alongside the single
        // writer, and a longer busy timeout lets writers queue instead of failing.
        .map_sqlx_sqlite_opts(|o| {
            use sea_orm::sqlx::sqlite::{SqliteJournalMode, SqliteSynchronous};
            o.journal_mode(SqliteJournalMode::Wal)
                .synchronous(SqliteSynchronous::Normal)
                .busy_timeout(std::time::Duration::from_secs(30))
        });
    let db = Database::connect(opts)
        .await
        .context("cannot connect to the database")?;
    migration::Migrator::up(&db, None)
        .await
        .context("database migration failed")?;

    media::init(&cfg.data_dir);
    let cipher = Cipher::load(&cfg)?;
    if let Some(key) = cfg.secret_key.as_ref().filter(|_| cfg.desktop) {
        media::seal_files(cipher.clone(), key.clone());
    }
    crypto::seal_legacy_fields(&db, &cipher)
        .await
        .context("failed to encrypt legacy plaintext fields")?;
    let mut push = Push::load(&db, &cfg).await?;
    let (sender, notices) = notices::channel();
    push.native = desktop.is_some().then_some(sender);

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
        updater: updater::Updater::default(),
        desktop,
        remote: Default::default(),
    });

    if let Some(shell) = state.desktop.clone() {
        notices::spawn(state.clone(), shell, notices);
        // mail that arrived before we were started
        state.push.tell(notices::Msg::CatchUp);
        remote::load(&state).await;
    }
    state.idle.start_all(&state).await;
    #[cfg(debug_assertions)]
    if state.cfg.data_dir.join(desktop::COPIED).exists() {
        // the app this was copied from sends them
        <entities::Outbox as sea_orm::EntityTrait>::delete_many().exec(&state.db).await?;
        std::fs::remove_file(state.cfg.data_dir.join(desktop::COPIED))?;
    }
    outbox::spawn_scheduler(state.clone());
    ai::index::spawn(state.clone());
    if state.desktop.is_none() {
        updater::spawn(state.clone());
    }
    Ok(state)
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
    tokio::select! { _ = ctrl_c => {}, _ = term => {}, _ = updater::restart_signal() => {} }
    tracing::info!("shutting down");
}
