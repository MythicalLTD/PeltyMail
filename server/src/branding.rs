//! Instance white-label branding (name, SEO, accent, logos).
//!
//! Text lives in the `settings` KV table under `brand:*` keys. Images live on disk
//! under `{data}/media/brand/`. Env `PELTYMAIL_APP_NAME` is the fallback when no
//! DB override is set.

use serde::Serialize;

use crate::{
    error::{AppError, AppResult},
    media,
    state::AppState,
};

pub const KEY_APP_NAME: &str = "brand:app_name";
pub const KEY_SHORT_NAME: &str = "brand:short_name";
pub const KEY_DESCRIPTION: &str = "brand:description";
pub const KEY_ACCENT: &str = "brand:accent";

pub const DEFAULT_DESCRIPTION: &str = "Your self-hosted inbox for every address.";
pub const DEFAULT_ACCENT: &str = "#0a84ff";

#[derive(Clone, Debug, Serialize)]
pub struct Branding {
    pub app_name: String,
    pub short_name: String,
    pub description: String,
    pub accent: String,
    pub logo_light: Option<i64>,
    pub logo_dark: Option<i64>,
    pub favicon: Option<i64>,
    pub icon: Option<i64>,
}

fn non_empty(s: Option<String>) -> Option<String> {
    s.map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn truncate(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

pub fn validate_accent(raw: &str) -> AppResult<String> {
    let s = raw.trim();
    let hex = s.strip_prefix('#').unwrap_or(s);
    let ok = matches!(hex.len(), 3 | 6)
        && hex.chars().all(|c| c.is_ascii_hexdigit());
    if !ok {
        return Err(AppError::bad("accent must be a hex color like #0a84ff"));
    }
    Ok(format!("#{}", hex.to_ascii_lowercase()))
}

pub fn validate_app_name(raw: &str) -> AppResult<String> {
    let s = raw.trim();
    if s.is_empty() {
        return Ok(String::new());
    }
    if s.chars().count() > 64 {
        return Err(AppError::bad("app name must be at most 64 characters"));
    }
    Ok(s.to_string())
}

pub fn validate_short_name(raw: &str) -> AppResult<String> {
    let s = raw.trim();
    if s.is_empty() {
        return Ok(String::new());
    }
    if s.chars().count() > 32 {
        return Err(AppError::bad("short name must be at most 32 characters"));
    }
    Ok(s.to_string())
}

pub fn validate_description(raw: &str) -> AppResult<String> {
    let s = raw.trim();
    if s.is_empty() {
        return Ok(String::new());
    }
    if s.chars().count() > 200 {
        return Err(AppError::bad("description must be at most 200 characters"));
    }
    Ok(s.to_string())
}

/// Resolve branding from DB + env. Used by status, manifest, push, and admin.
pub async fn resolve(state: &AppState) -> Branding {
    let app_name = non_empty(state.get_setting(KEY_APP_NAME).await).unwrap_or_else(|| {
        if state.cfg.app_name.trim().is_empty() {
            "PeltyMail".into()
        } else {
            state.cfg.app_name.clone()
        }
    });
    let short_name = non_empty(state.get_setting(KEY_SHORT_NAME).await)
        .unwrap_or_else(|| truncate(&app_name, 12));
    let description = non_empty(state.get_setting(KEY_DESCRIPTION).await)
        .unwrap_or_else(|| DEFAULT_DESCRIPTION.into());
    let accent = match non_empty(state.get_setting(KEY_ACCENT).await) {
        Some(a) => validate_accent(&a).unwrap_or_else(|_| DEFAULT_ACCENT.into()),
        None => DEFAULT_ACCENT.into(),
    };

    Branding {
        app_name,
        short_name,
        description,
        accent,
        logo_light: media::version(&media::brand_logo_light()),
        logo_dark: media::version(&media::brand_logo_dark()),
        favicon: media::version(&media::brand_favicon()),
        icon: media::version(&media::brand_icon()),
    }
}

/// App name only — for WebAuthn at startup (DB already migrated).
pub async fn resolve_app_name(db: &sea_orm::DatabaseConnection, cfg: &crate::config::Config) -> String {
    use sea_orm::EntityTrait;
    use crate::entities::Setting;

    let from_db = Setting::find_by_id(KEY_APP_NAME.to_string())
        .one(db)
        .await
        .ok()
        .flatten()
        .map(|s| s.value)
        .and_then(|v| {
            let t = v.trim().to_string();
            if t.is_empty() { None } else { Some(t) }
        });
    from_db.unwrap_or_else(|| {
        if cfg.app_name.trim().is_empty() {
            "PeltyMail".into()
        } else {
            cfg.app_name.clone()
        }
    })
}

/// Persist or clear a brand text setting. Empty clears the override.
pub async fn set_or_clear(state: &AppState, key: &str, value: &str) -> AppResult<()> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        state.delete_setting(key).await.map_err(|e| AppError::Internal(e.into()))?;
    } else {
        state
            .set_setting(key, trimmed)
            .await
            .map_err(|e| AppError::Internal(e.into()))?;
    }
    Ok(())
}

pub fn asset_path(kind: &str) -> AppResult<std::path::PathBuf> {
    Ok(match kind {
        "logo-light" => media::brand_logo_light(),
        "logo-dark" => media::brand_logo_dark(),
        "favicon" => media::brand_favicon(),
        "icon" => media::brand_icon(),
        _ => return Err(AppError::NotFound),
    })
}

pub fn encode_asset(kind: &str, bytes: &[u8]) -> AppResult<Vec<u8>> {
    match kind {
        "logo-light" | "logo-dark" => media::brand_logo_png(bytes, 512),
        "favicon" => media::square_png(bytes, 64),
        "icon" => media::square_png(bytes, 512),
        _ => Err(AppError::NotFound),
    }
}
