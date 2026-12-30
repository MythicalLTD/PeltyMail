//! Where the key to everything on this computer lives. With a PIN: in `vault.json`, encrypted
//! with it. Otherwise in the system's password store, or in a file only this user can read.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use peltymail::vault;

/// Set on the start of a "forgot my PIN": the next start begins from nothing.
const ERASE: &str = "erase-on-start";
/// Present when the key is in the password store. Without it, a store that is locked or
/// missing for once would look like a first start, and a new key opens nothing.
const MARKER: &str = "key-in-keychain";

/// Present when the PIN is six digits, so that the lock screen can open after the last one.
const SIX_DIGITS: &str = "pin-six-digits";

pub struct Keys {
    dir: PathBuf,
    /// Name in the password store.
    service: String,
}

impl Keys {
    pub fn new(dir: &Path, service: &str) -> Self {
        Self { dir: dir.into(), service: service.into() }
    }

    fn file(&self) -> PathBuf {
        self.dir.join("secret.key")
    }
    fn vault(&self) -> PathBuf {
        self.dir.join("vault.json")
    }
    fn marker(&self) -> PathBuf {
        self.dir.join(MARKER)
    }

    pub fn has_pin(&self) -> bool {
        self.vault().exists()
    }

    /// The key when there is no PIN. Makes one on the first start.
    pub fn load(&self) -> Result<String> {
        if self.marker().exists() {
            return self
                .entry()
                .and_then(|e| e.get_password())
                .context("The password store of this computer did not give PeltyMail its key. Unlock it and open PeltyMail again.");
        }
        if self.file().exists() {
            return Ok(std::fs::read_to_string(self.file())?.trim().to_string());
        }
        ensure!(!self.dir.join("peltymail.db").exists(), "The key to your data is missing (secret.key).");
        let key = STANDARD.encode(rand::random::<[u8; 32]>());
        self.store(&key)?;
        Ok(key)
    }

    /// `None` when the PIN is wrong.
    pub fn open(&self, pin: &str) -> Result<Option<String>> {
        let key = vault::open(pin, &std::fs::read_to_string(self.vault())?)?;
        if key.is_some() {
            self.remember_kind(pin);
        }
        Ok(key)
    }

    pub fn six_digits(&self) -> bool {
        self.dir.join(SIX_DIGITS).exists()
    }

    fn remember_kind(&self, pin: &str) {
        let six = pin.len() == 6 && pin.bytes().all(|b| b.is_ascii_digit());
        let file = self.dir.join(SIX_DIGITS);
        // only a convenience
        let _ = if six { std::fs::write(file, "") } else { std::fs::remove_file(file) };
    }

    /// From now on the key only comes out with this PIN.
    pub fn set_pin(&self, pin: &str, key: &str) -> Result<()> {
        write_private(&self.vault(), &vault::seal(pin, key)?)?;
        // before the other copy goes away
        if self.open(pin)?.as_deref() != Some(key) {
            let _ = std::fs::remove_file(self.vault());
            anyhow::bail!("could not save the PIN");
        }
        self.forget_plain_key()
    }

    pub fn remove_pin(&self, key: &str) -> Result<()> {
        self.store(key)?;
        ensure!(self.load()? == key, "could not save the key");
        std::fs::remove_file(self.vault())?;
        let _ = std::fs::remove_file(self.dir.join(SIX_DIGITS));
        Ok(())
    }

    pub fn store(&self, key: &str) -> Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let kept = store_usable()
            && self
                .entry()
                .and_then(|e| {
                    e.set_password(key)?;
                    e.get_password()
                })
                .is_ok_and(|back| back == key);
        if kept {
            std::fs::write(self.marker(), "")?;
        } else {
            tracing::info!("keeping the key in a file");
            write_private(&self.file(), key)?;
        }
        Ok(())
    }

    fn forget_plain_key(&self) -> Result<()> {
        if self.marker().exists() {
            self.entry().and_then(|e| e.delete_credential())?;
            std::fs::remove_file(self.marker())?;
        }
        if self.file().exists() {
            std::fs::remove_file(self.file())?;
        }
        Ok(())
    }

    fn entry(&self) -> keyring::Result<keyring::Entry> {
        keyring::Entry::new(&self.service, "mail-passwords")
    }

    pub fn erase_on_next_start(&self) -> Result<()> {
        Ok(std::fs::write(self.dir.join(ERASE), "")?)
    }

    /// Only our own files, by name.
    pub fn erase_if_asked(&self) -> Result<()> {
        if !self.dir.join(ERASE).exists() {
            return Ok(());
        }
        let _ = self.forget_plain_key();
        for name in ["peltymail.db", "peltymail.db-wal", "peltymail.db-shm", "peltymail.db.new", "vault.json", SIX_DIGITS] {
            match std::fs::remove_file(self.dir.join(name)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        }
        let media = self.dir.join("media");
        if media.exists() {
            std::fs::remove_dir_all(media)?;
        }
        std::fs::remove_file(self.dir.join(ERASE))?;
        Ok(())
    }
}

/// macOS asks for the login password whenever an app without a developer signature changes,
/// so there the keychain is only used by signed builds (PELTYMAIL_SIGNED=1 when compiling).
fn store_usable() -> bool {
    !cfg!(test) && (!cfg!(target_os = "macos") || option_env!("PELTYMAIL_SIGNED") == Some("1"))
}

/// Never leaves half a file behind.
fn write_private(path: &Path, text: &str) -> Result<()> {
    use std::io::Write;
    let tmp = path.with_extension("tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut open = std::fs::OpenOptions::new();
    open.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open.mode(0o600);
    }
    let mut f = open.open(&tmp)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn with_a_pin_no_readable_key_is_left() {
        let dir = std::env::temp_dir().join(format!("pm-keys-{}", std::process::id()));
        let keys = Keys::new(&dir, "org.mythicalsystems.peltymail.unit-test");
        let key = keys.load().unwrap();
        assert_eq!(keys.load().unwrap(), key);
        assert!(!keys.has_pin());

        keys.set_pin("482913", &key).unwrap();
        assert!(keys.has_pin());
        for f in std::fs::read_dir(&dir).unwrap().flatten() {
            assert!(!std::fs::read_to_string(f.path()).unwrap().contains(&key));
        }
        assert_eq!(keys.open("000000").unwrap(), None);
        assert_eq!(keys.open("482913").unwrap().as_deref(), Some(key.as_str()));

        assert!(keys.six_digits());
        keys.set_pin("4829135", &key).unwrap();
        assert!(!keys.six_digits());

        keys.remove_pin(&key).unwrap();
        assert!(!keys.has_pin() && !keys.six_digits());
        assert_eq!(keys.load().unwrap(), key);

        std::fs::write(dir.join("something-else"), "").unwrap();
        keys.erase_on_next_start().unwrap();
        keys.erase_if_asked().unwrap();
        assert!(dir.join("something-else").exists());
        assert_ne!(keys.load().unwrap(), key);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
