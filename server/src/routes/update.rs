//! Admin endpoints for the self-updater (Settings → Server → Updates).

use axum::{Json, extract::State};
use serde_json::{Value, json};

use crate::{
    auth::AdminUser,
    error::{AppError, AppResult},
    state::AppState,
    updater::{self, Settings},
};

async fn status_json(state: &AppState) -> Value {
    json!({
        "current": {
            "version": updater::VERSION,
            "channel": updater::CHANNEL,
            "commit": updater::COMMIT,
            "target": updater::TARGET,
        },
        "repo": updater::repo(),
        "settings": updater::load_settings(state).await,
        "status": state.updater.snapshot(),
        "blocked_reason": updater::blocked_reason(&state.cfg),
        "can_rollback": updater::has_backup() && updater::blocked_reason(&state.cfg).is_none(),
        "background_checks": updater::background_checks_enabled(),
    })
}

pub async fn status(State(state): State<AppState>, _a: AdminUser) -> AppResult<Json<Value>> {
    Ok(Json(status_json(&state).await))
}

pub async fn put_settings(
    State(state): State<AppState>,
    _a: AdminUser,
    Json(input): Json<Settings>,
) -> AppResult<Json<Value>> {
    let before = updater::load_settings(&state).await;
    let settings = input.sanitized();
    updater::save_settings(&state, &settings).await?;
    if before.channel != settings.channel {
        // Look at the new channel right away so the UI shows what it would install.
        let _ = state.updater.check(settings.channel).await;
    }
    Ok(Json(status_json(&state).await))
}

pub async fn check(State(state): State<AppState>, _a: AdminUser) -> AppResult<Json<Value>> {
    let settings = updater::load_settings(&state).await;
    state
        .updater
        .check(settings.channel)
        .await
        .map_err(|e| AppError::upstream(format!("{e:#}")))?;
    Ok(Json(status_json(&state).await))
}

/// Starts the install in the background; poll GET /admin/update for progress.
pub async fn apply(State(state): State<AppState>, _a: AdminUser) -> AppResult<Json<Value>> {
    if let Some(reason) = updater::blocked_reason(&state.cfg) {
        return Err(AppError::bad(reason));
    }
    if state.updater.busy() {
        return Err(AppError::Conflict(
            "an update is already in progress".into(),
        ));
    }
    let snapshot = state.updater.snapshot();
    if snapshot.latest.as_ref().is_none_or(|r| r.asset.is_none()) {
        return Err(AppError::bad(format!(
            "no release for this platform ({}) found, check for updates first",
            updater::TARGET
        )));
    }
    let bg = state.clone();
    tokio::spawn(async move {
        match bg.updater.apply(&bg.cfg).await {
            Ok(()) => {
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                updater::request_restart();
            }
            Err(e) => tracing::error!("update failed: {e:#}"),
        }
    });
    Ok(Json(status_json(&state).await))
}

pub async fn rollback(State(state): State<AppState>, _a: AdminUser) -> AppResult<Json<Value>> {
    if let Some(reason) = updater::blocked_reason(&state.cfg) {
        return Err(AppError::bad(reason));
    }
    if state.updater.busy() {
        return Err(AppError::Conflict(
            "an update is already in progress".into(),
        ));
    }
    tokio::task::spawn_blocking(updater::rollback)
        .await
        .map_err(|e| AppError::Internal(e.into()))??;
    state.updater.mark_restarting();
    tokio::spawn(async {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        updater::request_restart();
    });
    Ok(Json(status_json(&state).await))
}

/// Restart without updating (e.g. after changing .env).
pub async fn restart(State(state): State<AppState>, _a: AdminUser) -> AppResult<Json<Value>> {
    state.updater.mark_restarting();
    tokio::spawn(async {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        updater::request_restart();
    });
    Ok(Json(status_json(&state).await))
}
