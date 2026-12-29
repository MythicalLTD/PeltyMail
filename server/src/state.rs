use std::{
    collections::HashMap,
    ops::Deref,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use sea_orm::{ActiveValue::Set, DatabaseConnection, EntityTrait, sea_query::OnConflict};
use webauthn_rs::prelude::{DiscoverableAuthentication, PasskeyRegistration, Webauthn};

use crate::{
    config::Config,
    crypto::Cipher,
    entities::{Setting, setting},
    events::Events,
    mail::idle::IdleManager,
    push::Push,
};

#[derive(Clone)]
pub struct AppState(Arc<Inner>);

pub struct Inner {
    pub cfg: Config,
    pub db: DatabaseConnection,
    pub cipher: Cipher,
    pub events: Events,
    pub push: Push,
    pub idle: IdleManager,
    pub webauthn: Webauthn,
    pub ceremonies: Mutex<HashMap<String, (Instant, Ceremony)>>,
    pub limiter: Mutex<HashMap<String, (Instant, u32)>>,
    pub updater: crate::updater::Updater,
    /// The desktop app around us, if there is one.
    pub desktop: Option<crate::desktop::Native>,
    /// The server the desktop app is connected to, if any.
    pub remote: crate::remote::Remote,
}

pub enum Ceremony {
    Register {
        user_id: i32,
        state: PasskeyRegistration,
    },
    Login(DiscoverableAuthentication),
    OAuth(crate::oauth::Pending),
    /// One-time key the desktop app opens its own window with.
    DesktopEnter { user_id: i32, to: String },
    /// A page waiting to be printed by the desktop app.
    DesktopPrint { user_id: i32, html: String },
    /// The desktop app waits for the browser to come back from its server.
    DesktopServer { origin: String, app_name: String, verifier: String },
    /// A signed-in user let an app in; it still has to prove that it asked.
    AppCode { user_id: i32, challenge: String },
    /// Pending authenticator enrollment (secret not yet confirmed).
    TotpSetup {
        user_id: i32,
        secret: String,
    },
    /// Password verified; waiting for TOTP or backup code.
    TotpLogin {
        user_id: i32,
    },
}

impl AppState {
    pub fn new(inner: Inner) -> Self {
        Self(Arc::new(inner))
    }

    pub fn put_ceremony(&self, c: Ceremony) -> String {
        let id = crate::crypto::random_token();
        self.put_ceremony_id(&id, c);
        id
    }

    pub fn put_ceremony_id(&self, id: &str, c: Ceremony) {
        let mut map = self.ceremonies.lock().unwrap();
        map.retain(|_, (t, _)| t.elapsed() < Duration::from_secs(600));
        map.insert(id.to_string(), (Instant::now(), c));
    }

    pub fn take_ceremony(&self, id: &str) -> Option<Ceremony> {
        let mut map = self.ceremonies.lock().unwrap();
        map.remove(id)
            .filter(|(t, _)| t.elapsed() < Duration::from_secs(600))
            .map(|(_, c)| c)
    }

    /// Simple fixed-window limiter: max `limit` hits per `window` for a key.
    /// In-memory and per-process only, not shared across replicas (single-tenant deploy).
    pub fn rate_limited(&self, key: &str, limit: u32, window: Duration) -> bool {
        let mut map = self.limiter.lock().unwrap();
        if map.len() > 10_000 {
            map.retain(|_, (t, _)| t.elapsed() < window);
        }
        let entry = map.entry(key.to_string()).or_insert((Instant::now(), 0));
        if entry.0.elapsed() > window {
            *entry = (Instant::now(), 0);
        }
        entry.1 += 1;
        entry.1 > limit
    }

    pub async fn get_setting(&self, key: &str) -> Option<String> {
        Setting::find_by_id(key.to_string())
            .one(&self.db)
            .await
            .ok()
            .flatten()
            .map(|s| s.value)
    }

    pub async fn set_setting(&self, key: &str, value: &str) -> Result<(), sea_orm::DbErr> {
        set_setting(&self.db, key, value).await
    }

    pub async fn delete_setting(&self, key: &str) -> Result<(), sea_orm::DbErr> {
        Setting::delete_by_id(key.to_string()).exec(&self.db).await?;
        Ok(())
    }
}

pub async fn set_setting(
    db: &DatabaseConnection,
    key: &str,
    value: &str,
) -> Result<(), sea_orm::DbErr> {
    Setting::insert(setting::ActiveModel {
        key: Set(key.to_string()),
        value: Set(value.to_string()),
    })
    .on_conflict(
        OnConflict::column(setting::Column::Key)
            .update_column(setting::Column::Value)
            .to_owned(),
    )
    .exec(db)
    .await?;
    Ok(())
}

impl Deref for AppState {
    type Target = Inner;
    fn deref(&self) -> &Inner {
        &self.0
    }
}
