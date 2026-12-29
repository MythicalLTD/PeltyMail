//! Web Push (RFC 8030 + VAPID RFC 8292). Works on Android, desktop browsers and
//! iOS/iPadOS 16.4+ when the app is added to the Home Screen.

use anyhow::{Context, Result, anyhow};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, ModelTrait, QueryFilter};
use serde_json::Value;
use web_push_native::{
    Auth, WebPushBuilder,
    jwt_simple::algorithms::{ECDSAP256PublicKeyLike, ES256KeyPair},
    p256::PublicKey,
};

use crate::{
    config::Config,
    entities::{PushSubscription, push_subscription},
    notices::Msg,
    state::set_setting,
};

pub struct Push {
    key_pair: ES256KeyPair,
    pub public_key: String,
    subject: String,
    http: reqwest::Client,
    /// Set inside the desktop app, which shows notifications itself.
    pub native: Option<crate::notices::Sender>,
    /// Desktop apps connected to this server show their notifications themselves.
    pub apps: crate::events::Notices,
}

impl Push {
    pub async fn load(db: &DatabaseConnection, cfg: &Config) -> Result<Self> {
        use crate::entities::Setting;
        let stored = Setting::find_by_id("vapid_private_key".to_string())
            .one(db)
            .await?;
        let key_pair = match stored {
            Some(s) => ES256KeyPair::from_bytes(&URL_SAFE_NO_PAD.decode(s.value.trim())?)
                .map_err(|e| anyhow!("invalid stored VAPID key: {e}"))?,
            None => {
                let kp = ES256KeyPair::generate();
                set_setting(
                    db,
                    "vapid_private_key",
                    &URL_SAFE_NO_PAD.encode(kp.to_bytes()),
                )
                .await?;
                tracing::info!("generated VAPID keys for web push");
                kp
            }
        };
        let public_key =
            URL_SAFE_NO_PAD.encode(key_pair.public_key().public_key().to_bytes_uncompressed());

        let subject = cfg.vapid_subject.clone().unwrap_or_else(|| {
            if cfg.public_url.scheme() == "https" {
                cfg.public_url.to_string()
            } else {
                "mailto:admin@localhost".to_string()
            }
        });

        Ok(Self {
            key_pair,
            public_key,
            subject,
            http: crate::http::builder()
                .timeout(std::time::Duration::from_secs(15))
                .build()?,
            native: None,
            apps: Default::default(),
        })
    }

    /// Only inside the desktop app.
    pub fn tell(&self, msg: Msg) {
        if let Some(native) = &self.native {
            let _ = native.send(msg);
        }
    }

    /// Only to desktop apps. They make one summary of many, a phone would show each.
    pub fn notify_apps(&self, user_id: i32, payload: &Value) {
        if self.native.is_some() {
            self.tell(Msg::Show(payload.clone()));
        } else {
            self.apps.send(user_id, payload.clone());
        }
    }

    /// Sends `payload` to every device the user has registered. Dead subscriptions are removed.
    pub async fn notify_user(
        &self,
        db: &DatabaseConnection,
        user_id: i32,
        payload: &Value,
    ) -> usize {
        if let Some(native) = &self.native {
            let on = crate::desktop::notifications_on(db).await;
            return (on && native.send(Msg::Show(payload.clone())).is_ok()) as usize;
        }
        let mut delivered = self.apps.send(user_id, payload.clone());
        let subs = match PushSubscription::find()
            .filter(push_subscription::Column::UserId.eq(user_id))
            .all(db)
            .await
        {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!("cannot load push subscriptions: {e}");
                return delivered;
            }
        };
        let body = payload.to_string();
        for sub in subs {
            match self.send_one(&sub, &body).await {
                Ok(true) => delivered += 1,
                Ok(false) => {
                    tracing::info!("removing expired push subscription {}", sub.id);
                    let _ = sub.delete(db).await;
                }
                Err(e) => tracing::warn!("push to subscription {} failed: {e:#}", sub.id),
            }
        }
        delivered
    }

    /// Builds the encrypted, VAPID-signed HTTP request for one subscription.
    fn build_request(
        &self,
        sub: &push_subscription::Model,
        body: &str,
    ) -> Result<Option<http::Request<Vec<u8>>>> {
        let p256dh = URL_SAFE_NO_PAD.decode(sub.p256dh.trim_end_matches('='))?;
        let auth = URL_SAFE_NO_PAD.decode(sub.auth.trim_end_matches('='))?;
        if auth.len() != 16 {
            return Ok(None);
        }
        let builder = WebPushBuilder::new(
            sub.endpoint.parse().context("bad endpoint")?,
            PublicKey::from_sec1_bytes(&p256dh).map_err(|_| anyhow!("bad p256dh key"))?,
            Auth::try_from(auth.as_slice()).map_err(|_| anyhow!("bad auth key"))?,
        )
        .with_valid_duration(std::time::Duration::from_secs(24 * 3600))
        .with_vapid(&self.key_pair, &self.subject);

        let mut req = builder
            .build(body.as_bytes().to_vec())
            .map_err(|e| anyhow!("cannot build push request: {e}"))?;
        req.headers_mut().insert("Urgency", "high".parse()?);
        Ok(Some(req))
    }

    /// Returns Ok(false) if the subscription is gone (404/410) and should be deleted.
    async fn send_one(&self, sub: &push_subscription::Model, body: &str) -> Result<bool> {
        let Some(req) = self.build_request(sub, body)? else {
            return Ok(false);
        };
        let req = reqwest::Request::try_from(req)?;
        let res = self.http.execute(req).await?;
        let status = res.status().as_u16();
        match status {
            200..=299 => Ok(true),
            404 | 410 => Ok(false),
            _ => Err(anyhow!(
                "push service answered {status}: {}",
                res.text().await.unwrap_or_default()
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use web_push_native::p256::{SecretKey, elliptic_curve::sec1::ToSec1Point};

    #[test]
    fn push_payload_decrypts_like_a_browser_would() {
        let push = Push {
            key_pair: ES256KeyPair::generate(),
            public_key: String::new(),
            subject: "mailto:admin@example.com".into(),
            http: crate::http::client(),
            native: None,
            apps: Default::default(),
        };
        // the "browser" side
        let ua_secret = SecretKey::from_slice(&rand::random::<[u8; 32]>()).unwrap();
        let ua_public = ua_secret.public_key().to_sec1_point(false);
        let auth: Auth = rand::random();
        let sub = push_subscription::Model {
            id: 1,
            user_id: 1,
            endpoint: "https://fcm.googleapis.com/fcm/send/abc".into(),
            endpoint_hash: String::new(),
            p256dh: URL_SAFE_NO_PAD.encode(ua_public.as_bytes()),
            auth: URL_SAFE_NO_PAD.encode(auth),
            device_name: "test".into(),
            created_at: chrono::Utc::now(),
        };
        let req = push
            .build_request(&sub, r#"{"title":"Hi"}"#)
            .unwrap()
            .unwrap();
        assert_eq!(req.headers()["content-encoding"], "aes128gcm");
        assert_eq!(req.headers()["urgency"], "high");
        assert!(
            req.headers()["authorization"]
                .to_str()
                .unwrap()
                .starts_with("vapid t=")
        );
        let plain = web_push_native::decrypt(req.into_body(), &ua_secret, &auth).unwrap();
        assert_eq!(plain, br#"{"title":"Hi"}"#);
    }
}
