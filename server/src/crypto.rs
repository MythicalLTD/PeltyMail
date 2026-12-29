//! Secret handling: encryption of stored mail credentials, session tokens, passwords,
//! and local mail metadata (outbox labels, templates, snoozes, signatures).

use aes_gcm::{
    Aes256Gcm, Key, Nonce,
    aead::{Aead, KeyInit},
};
use anyhow::{Context, Result, anyhow, bail};
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use rand::Rng;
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
                    rand::rng().fill_bytes(&mut key);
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
        Self::from_key(&raw)
    }

    pub fn from_key(raw: &[u8]) -> Result<Self> {
        if raw.len() != 32 {
            bail!("secret key must be exactly 32 bytes (got {})", raw.len());
        }
        Ok(Self {
            cipher: Aes256Gcm::new(&Key::<Aes256Gcm>::try_from(raw).context("bad key length")?),
        })
    }

    pub fn encrypt(&self, plain: &str) -> Result<String> {
        Ok(format!("v1:{}", STANDARD.encode(self.encrypt_bytes(plain.as_bytes())?)))
    }

    pub fn encrypt_bytes(&self, plain: &[u8]) -> Result<Vec<u8>> {
        let mut nonce = [0u8; 12];
        rand::rng().fill_bytes(&mut nonce);
        let ct = self
            .cipher
            .encrypt(&Nonce::from(nonce), plain)
            .map_err(|_| anyhow!("encryption failed"))?;
        let mut out = nonce.to_vec();
        out.extend(ct);
        Ok(out)
    }

    pub fn decrypt(&self, stored: &str) -> Result<String> {
        let data = stored
            .strip_prefix("v1:")
            .ok_or_else(|| anyhow!("unknown secret format"))?;
        Ok(String::from_utf8(self.decrypt_bytes(&STANDARD.decode(data)?)?)?)
    }

    pub fn decrypt_bytes(&self, data: &[u8]) -> Result<Vec<u8>> {
        if data.len() < 13 {
            bail!("secret too short");
        }
        let (nonce, ct) = data.split_at(12);
        self.cipher
            .decrypt(&Nonce::try_from(nonce).context("bad nonce")?, ct)
            .map_err(|_| anyhow!("cannot decrypt secret (was the secret key changed?)"))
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
    rand::rng().fill_bytes(&mut b);
    URL_SAFE_NO_PAD.encode(b)
}

/// Digests a high-entropy opaque secret (session token, API key, invite token, push
/// endpoint) for storage/lookup. **Not for passwords**: use [`hash_password`] (Argon2).
pub fn digest_token(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

/// Backward-compatible alias of [`digest_token`].
pub fn sha256_hex(input: &str) -> String {
    digest_token(input)
}

/// Password hash (Argon2id). Never use SHA-2/MD5 for passwords.
pub fn hash_password(password: &str) -> Result<String> {
    // A random salt is generated from the OS RNG.
    Argon2::default()
        .hash_password(password.as_bytes())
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

#[cfg(test)]
mod tests {
    use super::*;

    fn cipher(key: [u8; 32]) -> Cipher {
        Cipher {
            cipher: Aes256Gcm::new(&Key::<Aes256Gcm>::from(key)),
        }
    }

    /// Hash produced by argon2 0.5 (its own test vector for the password "password"):
    /// accounts created before the 0.6 upgrade must still be able to sign in.
    #[test]
    fn verifies_hashes_from_argon2_0_5() {
        let old = "$argon2id$v=19$m=65536,t=2,p=1$c29tZXNhbHQ$CTFhFdXPJO1aFaMaO6Mm5c8y7cJHAph8ArZWb2GRPPc";
        assert!(verify_password("password", old));
        assert!(!verify_password("wrong", old));
    }

    #[test]
    fn hashes_and_verifies_new_passwords() {
        let h = hash_password("correct horse").unwrap();
        assert!(h.starts_with("$argon2id$"));
        assert!(verify_password("correct horse", &h));
        assert!(!verify_password("battery staple", &h));
        assert_ne!(h, hash_password("correct horse").unwrap(), "salt must be random");
    }

    /// NIST GCM test case 14 (AES-256, zero key/IV, 16 zero bytes) in our `v1:` format:
    /// data sealed by earlier versions keeps decrypting.
    #[test]
    fn decrypts_known_vector() {
        let stored = "v1:AAAAAAAAAAAAAAAAzqdAPU1ga24HTsXTuvOdGNDRyKeZmWvwJluYtdSKuRk=";
        assert_eq!(cipher([0; 32]).decrypt(stored).unwrap(), "\0".repeat(16));
    }

    #[test]
    fn encrypt_roundtrip_uses_fresh_nonces() {
        let c = cipher([7; 32]);
        let a = c.encrypt("imap-password ț").unwrap();
        let b = c.encrypt("imap-password ț").unwrap();
        assert_ne!(a, b);
        assert_eq!(c.decrypt(&a).unwrap(), "imap-password ț");
        assert!(cipher([8; 32]).decrypt(&a).is_err());
    }

    #[test]
    fn tokens_are_random() {
        assert_ne!(random_token(), random_token());
        assert_eq!(random_token().len(), 43);
    }
}
