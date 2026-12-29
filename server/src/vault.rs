//! The desktop app's PIN. The key that encrypts everything on this computer is itself
//! encrypted with the PIN, so without it the files are of no use to anyone.

use anyhow::{Context, Result, anyhow};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};

use crate::crypto::Cipher;

/// A PIN is short, so each guess has to be expensive: 256 MB of memory, about half a second.
const MEMORY_KIB: u32 = 256 * 1024;
const ROUNDS: u32 = 3;

pub const MIN_LENGTH: usize = 6;

#[derive(Serialize, Deserialize)]
struct Sealed {
    version: u8,
    salt: String,
    memory_kib: u32,
    rounds: u32,
    key: String,
}

fn cipher(pin: &str, salt: &[u8], memory_kib: u32, rounds: u32) -> Result<Cipher> {
    let params = Params::new(memory_kib, rounds, 1, Some(32)).map_err(|e| anyhow!("{e}"))?;
    let mut key = [0u8; 32];
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(pin.as_bytes(), salt, &mut key)
        .map_err(|e| anyhow!("{e}"))?;
    Cipher::from_key(&key)
}

/// Encrypts `key` with the PIN. The result is the content of the vault file.
pub fn seal(pin: &str, key: &str) -> Result<String> {
    seal_with(pin, key, MEMORY_KIB)
}

fn seal_with(pin: &str, key: &str, memory_kib: u32) -> Result<String> {
    let salt = rand::random::<[u8; 16]>();
    Ok(serde_json::to_string_pretty(&Sealed {
        version: 1,
        salt: STANDARD.encode(salt),
        memory_kib,
        rounds: ROUNDS,
        key: cipher(pin, &salt, memory_kib, ROUNDS)?.encrypt(key)?,
    })?)
}

/// The key, or `None` when the PIN is wrong.
pub fn open(pin: &str, vault: &str) -> Result<Option<String>> {
    let v: Sealed = serde_json::from_str(vault).context("the vault file is damaged")?;
    let salt = STANDARD.decode(&v.salt).context("the vault file is damaged")?;
    Ok(cipher(pin, &salt, v.memory_kib, v.rounds)?.decrypt(&v.key).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_right_pin_opens_it() {
        let v = seal_with("482913", "the key", 1024).unwrap();
        assert!(!v.contains("the key") && !v.contains("482913"));
        assert_eq!(open("482913", &v).unwrap().as_deref(), Some("the key"));
        assert_eq!(open("482914", &v).unwrap(), None);
        assert_ne!(v, seal_with("482913", "the key", 1024).unwrap());
        assert!(open("482913", "{}").is_err());
    }
}
