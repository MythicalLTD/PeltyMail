//! Secret handling: encryption of stored mail credentials, session tokens, passwords,
//! and local mail metadata (outbox labels, templates, snoozes, signatures).

use aes_gcm::{
    Aes256Gcm, Key, Nonce,
    aead::{Aead, KeyInit},
};
use anyhow::{Context, Result, anyhow, bail};
use argon2::{
    Argon2, PasswordHash, PasswordHasher, PasswordVerifier,
    password_hash::{SaltString, rand_core::OsRng},
};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use rand::RngCore;
use sea_orm::{ActiveModelTrait, DatabaseConnection, EntityTrait, IntoActiveModel, Set};
use sha2::{Digest, Sha256};

use crate::{
    config::Config,
    entities::{Identity, Outbox, Snooze, Template},
};

#[derive(Clone)]
pub struct Cipher {
    cipher: Aes256Gcm,
}

impl Cipher {
    /// Loads the master key from `PELTYMAIL_SECRET_KEY`, or from `<data_dir>/secret.key`,
    /// generating the file on first run so self-hosters don't need to configure anything.
    pub fn load(cfg: &Config) -> Result<Self> {
        let raw = match &cfg.secret_key {
            Some(k) => STANDARD.decode(k.trim()).context(
                "PELTYMAIL_SECRET_KEY must be base64 (generate one with `openssl rand -base64 32`)",
            )?,
            None => {
                let path = cfg.data_dir.join("secret.key");
                if path.exists() {
                    STANDARD
                        .decode(std::fs::read_to_string(&path)?.trim())
                        .context("data/secret.key is not valid base64")?
                } else {
                    let mut key = [0u8; 32];
                    rand::thread_rng().fill_bytes(&mut key);
                    std::fs::write(&path, STANDARD.encode(key))?;
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
                    }
                    tracing::info!("generated new secret key at {}", path.display());
                    key.to_vec()
                }
            }
        };
        if raw.len() != 32 {
            bail!("secret key must be exactly 32 bytes (got {})", raw.len());
        }
        Ok(Self {
            cipher: Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&raw)),
        })
    }

    pub fn encrypt(&self, plain: &str) -> Result<String> {
        let mut nonce = [0u8; 12];
        rand::thread_rng().fill_bytes(&mut nonce);
        let ct = self
            .cipher
            .encrypt(Nonce::from_slice(&nonce), plain.as_bytes())
            .map_err(|_| anyhow!("encryption failed"))?;
        let mut out = nonce.to_vec();
        out.extend(ct);
        Ok(format!("v1:{}", STANDARD.encode(out)))
    }

    pub fn decrypt(&self, stored: &str) -> Result<String> {
        let data = stored
            .strip_prefix("v1:")
            .ok_or_else(|| anyhow!("unknown secret format"))?;
        let data = STANDARD.decode(data)?;
        if data.len() < 13 {
            bail!("secret too short");
        }
        let (nonce, ct) = data.split_at(12);
        let plain = self
            .cipher
            .decrypt(Nonce::from_slice(nonce), ct)
            .map_err(|_| anyhow!("cannot decrypt secret (was the secret key changed?)"))?;
        Ok(String::from_utf8(plain)?)
    }

    pub fn is_sealed(stored: &str) -> bool {
        stored.starts_with("v1:")
    }

    /// Encrypt a field for at-rest storage. Empty strings stay empty.
    pub fn seal(&self, plain: &str) -> Result<String> {
        if plain.is_empty() {
            return Ok(String::new());
        }
        if Self::is_sealed(plain) {
            return Ok(plain.to_string());
        }
        self.encrypt(plain)
    }

    /// Decrypt a sealed field, or return legacy plaintext unchanged.
    pub fn open(&self, stored: &str) -> Result<String> {
        if stored.is_empty() {
            return Ok(String::new());
        }
        if Self::is_sealed(stored) {
            self.decrypt(stored)
        } else {
            Ok(stored.to_string())
        }
    }
}

/// Re-encrypts any leftover plaintext mail metadata so older installs become encrypted by default.
pub async fn seal_legacy_fields(db: &DatabaseConnection, cipher: &Cipher) -> Result<()> {
    let mut n = 0usize;

    for row in Outbox::find().all(db).await? {
        let subject = if Cipher::is_sealed(&row.subject) {
            None
        } else {
            Some(cipher.seal(&row.subject)?)
        };
        let recipients = if Cipher::is_sealed(&row.recipients) {
            None
        } else {
            Some(cipher.seal(&row.recipients)?)
        };
        if subject.is_none() && recipients.is_none() {
            continue;
        }
        let mut am = row.into_active_model();
        if let Some(s) = subject {
            am.subject = Set(s);
        }
        if let Some(r) = recipients {
            am.recipients = Set(r);
        }
        am.update(db).await?;
        n += 1;
    }

    for row in Snooze::find().all(db).await? {
        let subject = if Cipher::is_sealed(&row.subject) {
            None
        } else {
            Some(cipher.seal(&row.subject)?)
        };
        let sender = if Cipher::is_sealed(&row.sender) {
            None
        } else {
            Some(cipher.seal(&row.sender)?)
        };
        if subject.is_none() && sender.is_none() {
            continue;
        }
        let mut am = row.into_active_model();
        if let Some(s) = subject {
            am.subject = Set(s);
        }
        if let Some(s) = sender {
            am.sender = Set(s);
        }
        am.update(db).await?;
        n += 1;
    }

    for row in Template::find().all(db).await? {
        let subject = if Cipher::is_sealed(&row.subject) {
            None
        } else {
            Some(cipher.seal(&row.subject)?)
        };
        let body = if Cipher::is_sealed(&row.body) {
            None
        } else {
            Some(cipher.seal(&row.body)?)
        };
        if subject.is_none() && body.is_none() {
            continue;
        }
        let mut am = row.into_active_model();
        if let Some(s) = subject {
            am.subject = Set(s);
        }
        if let Some(b) = body {
            am.body = Set(b);
        }
        am.update(db).await?;
        n += 1;
    }

    for row in Identity::find().all(db).await? {
        let Some(sig) = row.signature.clone() else {
            continue;
        };
        if Cipher::is_sealed(&sig) || sig.is_empty() {
            continue;
        }
        let mut am = row.into_active_model();
        am.signature = Set(Some(cipher.seal(&sig)?));
        am.update(db).await?;
        n += 1;
    }

    if n > 0 {
        tracing::info!("sealed {n} legacy plaintext mail fields at rest");
    }
    Ok(())
}

pub fn random_token() -> String {
    let mut b = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut b);
    URL_SAFE_NO_PAD.encode(b)
}

pub fn sha256_hex(input: &str) -> String {
    hex::encode(Sha256::digest(input.as_bytes()))
}

pub fn hash_password(password: &str) -> Result<String> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| anyhow!("hash failed: {e}"))
}

pub fn verify_password(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash)
        .map(|h| {
            Argon2::default()
                .verify_password(password.as_bytes(), &h)
                .is_ok()
        })
        .unwrap_or(false)
}
