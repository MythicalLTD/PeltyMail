//! `make dev-app COPY=1`: the app under development starts with a copy of the installed app's
//! data. Never the data itself, because a newer database does not open in an older app.

use std::{
    net::{Ipv4Addr, TcpStream},
    path::Path,
};

use anyhow::{Context, Result, ensure};

use crate::secret::Keys;

const DATABASE: [&str; 3] = ["peltymail.db", "peltymail.db-wal", "peltymail.db-shm"];
const KEYS: [&str; 3] = ["vault.json", "secret.key", "key-in-keychain"];
/// `tauri dev` starts us again after every change, but one command means one copy.
const DONE: &str = "copy-id";

pub fn installed(to: &Path, identifier: &str) -> Result<()> {
    let Ok(id) = std::env::var("PELTYMAIL_DEV_COPY") else { return Ok(()) };
    if std::fs::read_to_string(to.join(DONE)).is_ok_and(|last| last == id) {
        return Ok(());
    }
    let service = identifier.strip_suffix(".dev").context("this is not the app for development")?;
    let from = to.with_file_name(service);
    ensure!(from.join(DATABASE[0]).exists(), "there is no installed app with data in {}", from.display());
    let port = std::fs::read_to_string(from.join("port")).ok().and_then(|p| p.trim().parse::<u16>().ok());
    ensure!(
        !port.is_some_and(|p| TcpStream::connect((Ipv4Addr::LOCALHOST, p)).is_ok()),
        "quit the installed PeltyMail first (in the tray: Quit)"
    );
    copy(&from, to, service, identifier)?;
    std::fs::write(to.join(DONE), id)?;
    Ok(())
}

fn copy(from: &Path, to: &Path, service: &str, identifier: &str) -> Result<()> {
    // before anything is replaced: without a PIN the key may have to come from the password store
    let old = Keys::new(from, service);
    let key = if old.has_pin() { None } else { Some(old.load()?) };
    // makes sure that mails in the outbox are not sent twice; there before the database is
    std::fs::write(to.join(peltymail::desktop::COPIED), "")?;
    for name in DATABASE.iter().chain(&KEYS) {
        remove(&to.join(name))?;
    }
    if to.join("media").exists() {
        std::fs::remove_dir_all(to.join("media"))?;
    }
    for name in DATABASE.iter().chain(&["vault.json", "desktop.json"]) {
        if from.join(name).exists() {
            std::fs::copy(from.join(name), to.join(name)).with_context(|| format!("cannot copy {name}"))?;
        }
    }
    if from.join("media").exists() {
        copy_dir(&from.join("media"), &to.join("media"))?;
    }
    match key {
        Some(key) => Keys::new(to, identifier).store(&key),
        None => Ok(()),
    }
}

fn remove(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let target = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_dir(&e.path(), &target)?;
        } else {
            std::fs::copy(e.path(), target)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_the_vault_along_and_leaves_the_original() {
        let dir = std::env::temp_dir().join(format!("pm-copy-{}", std::process::id()));
        let (from, to) = (dir.join("app"), dir.join("app.dev"));
        std::fs::create_dir_all(from.join("media/1")).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        for (name, text) in [("peltymail.db", "db"), ("vault.json", "v"), ("media/1/a", "a"), ("port", "1")] {
            std::fs::write(from.join(name), text).unwrap();
        }
        // left from earlier, must not be mixed in
        for name in ["peltymail.db", "peltymail.db-wal", "secret.key"] {
            std::fs::write(to.join(name), "old").unwrap();
        }
        copy(&from, &to, "app", "app.dev").unwrap();
        assert_eq!(std::fs::read_to_string(to.join("peltymail.db")).unwrap(), "db");
        assert_eq!(std::fs::read_to_string(to.join("vault.json")).unwrap(), "v");
        assert_eq!(std::fs::read_to_string(to.join("media/1/a")).unwrap(), "a");
        assert!(!to.join("peltymail.db-wal").exists() && !to.join("secret.key").exists() && !to.join("port").exists());
        assert!(to.join(peltymail::desktop::COPIED).exists());
        assert_eq!(std::fs::read_to_string(from.join("peltymail.db")).unwrap(), "db");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
