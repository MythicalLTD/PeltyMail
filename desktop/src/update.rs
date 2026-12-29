//! Keeps the app up to date: looks for a newer build, downloads it in the background and
//! installs it when the user restarts.
//!
//! A build only follows its own channel. The files are signed with a key that is not on GitHub's
//! release page, and the signature also covers the version, so whoever changes a release cannot
//! hand out another program or an older one.

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail};
use peltymail::desktop::{CHANNEL, VERSION};
use semver::Version;
use serde::Serialize;
use tauri_plugin_updater::{Error, Update, UpdaterExt};

use crate::Desktop;

/// Both can be set for a build that tries the updater out.
const PUBKEY: &str = match option_env!("PELTYMAIL_UPDATE_KEY") {
    Some(k) => k,
    None => include_str!("../updater.pub"),
};
const URL: Option<&str> = option_env!("PELTYMAIL_UPDATE_URL");
const RELEASES: &str = "https://github.com/mythicalltd/peltymail/releases";

const EVERY: Duration = Duration::from_secs(4 * 3600);

#[derive(Clone, Copy, Default, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    /// Built by hand: there is nothing to follow.
    Off,
    #[default]
    Idle,
    Checking,
    Downloading,
    /// Downloaded and checked, waits for a restart.
    Ready,
    /// There is a newer version that this package cannot install by itself (.deb, .rpm).
    Manual,
    Installing,
}

#[derive(Clone, Default, Serialize)]
pub struct Status {
    phase: Phase,
    current: &'static str,
    /// The newer one.
    version: Option<String>,
    /// Percent.
    progress: Option<u64>,
    error: Option<String>,
    /// Unix time of the last look that worked.
    checked: Option<u64>,
    /// Page with the files, for [`Phase::Manual`].
    page: String,
}

#[derive(Default)]
pub struct Updates {
    status: Mutex<Status>,
    ready: Mutex<Option<(Update, Vec<u8>)>>,
    busy: AtomicBool,
}

fn endpoint() -> Option<String> {
    if PUBKEY.trim().is_empty() {
        return None;
    }
    if let Some(url) = URL {
        return Some(url.into());
    }
    match CHANNEL {
        "stable" => Some(format!("{RELEASES}/latest/download/desktop-latest.json")),
        "nightly" => Some(format!("{RELEASES}/download/nightly/desktop-latest.json")),
        _ => None,
    }
}

fn newer(theirs: &Version, ours: &str) -> bool {
    Version::parse(ours).is_ok_and(|ours| *theirs > ours)
}

impl Updates {
    pub fn status(&self) -> Status {
        let mut s = self.status.lock().unwrap().clone();
        s.current = VERSION;
        s.page = match CHANNEL {
            "nightly" => format!("{RELEASES}/tag/nightly"),
            _ => format!("{RELEASES}/latest"),
        };
        if endpoint().is_none() {
            s.phase = Phase::Off;
        }
        s
    }

    fn set(&self, f: impl FnOnce(&mut Status)) {
        f(&mut self.status.lock().unwrap());
    }

    fn is_ready(&self) -> bool {
        self.ready.lock().unwrap().is_some()
    }
}

/// Looks now and then, unless the user switched that off.
pub fn watch(d: &Arc<Desktop>) {
    if endpoint().is_none() {
        return;
    }
    let d = d.clone();
    std::thread::spawn(move || {
        // not while the app is still opening
        std::thread::sleep(Duration::from_secs(45));
        let mut last: Option<SystemTime> = None;
        loop {
            // by the clock on the wall: a sleeping computer does not count
            let due = last.is_none_or(|t| t.elapsed().unwrap_or(EVERY) >= EVERY);
            if due && d.prefs().auto_update {
                last = Some(SystemTime::now());
                check(&d);
            }
            std::thread::sleep(Duration::from_secs(60));
        }
    });
}

/// Looks for a newer version and downloads it, in the background.
pub fn check(d: &Arc<Desktop>) {
    if endpoint().is_none() || d.updates.busy.swap(true, Ordering::SeqCst) {
        return;
    }
    let d = d.clone();
    tauri::async_runtime::spawn(async move {
        let result = fetch(&d).await;
        d.updates.set(|s| {
            s.progress = None;
            match &result {
                Ok(phase) => {
                    s.phase = *phase;
                    s.error = None;
                    s.checked = SystemTime::now().duration_since(UNIX_EPOCH).ok().map(|t| t.as_secs());
                }
                Err(e) => {
                    tracing::warn!("cannot update: {e:#}");
                    s.phase = Phase::Idle;
                    s.error = Some("Could not get the update. PeltyMail tries again later.".into());
                }
            }
            // an earlier download is still good
            if s.phase == Phase::Idle && d.updates.is_ready() {
                s.phase = Phase::Ready;
            }
        });
        d.updates.busy.store(false, Ordering::SeqCst);
        d.sync_update_item();
    });
}

async fn fetch(d: &Arc<Desktop>) -> Result<Phase> {
    let url = endpoint().context("no updates for this build")?;
    d.updates.set(|s| {
        s.phase = Phase::Checking;
        s.error = None;
    });
    // the package always says 0.2.0, also for a nightly: compare with the build's own version,
    // or with what is downloaded already
    let have = d.updates.ready.lock().unwrap().as_ref().map_or(VERSION.to_string(), |(u, _)| u.version.clone());
    let found = Arc::new(Mutex::new(None));
    let seen = found.clone();
    let updater = d
        .app
        .updater_builder()
        .pubkey(PUBKEY.trim())
        .endpoints(vec![url.parse()?])?
        .timeout(Duration::from_secs(30))
        .version_comparator(move |_, release| {
            let yes = newer(&release.version, &have);
            if yes {
                *seen.lock().unwrap() = Some(release.version.to_string());
            }
            yes
        })
        .build()?;
    let update = match updater.check().await {
        Ok(Some(u)) => u,
        Ok(None) => return Ok(Phase::Idle),
        // there is a newer one, but not for this kind of package
        Err(Error::TargetNotFound(_) | Error::TargetsNotFound(_)) => {
            d.updates.set(|s| s.version = found.lock().unwrap().take());
            return Ok(Phase::Manual);
        }
        Err(e) => return Err(e.into()),
    };
    tracing::info!("downloading {}", update.version);
    d.updates.set(|s| {
        s.phase = Phase::Downloading;
        s.version = Some(update.version.clone());
        s.progress = Some(0);
    });
    let mut got = 0u64;
    let bytes = update
        .download(
            |n, total| {
                got += n as u64;
                if let Some(total) = total.filter(|t| *t > 0) {
                    d.updates.set(|s| s.progress = Some((got * 100 / total).min(100)));
                }
            },
            || {},
        )
        .await?;
    *d.updates.ready.lock().unwrap() = Some((update, bytes));
    Ok(Phase::Ready)
}

/// Replaces the app and starts the new one. Blocks; on Windows it does not come back.
pub fn install(d: &Arc<Desktop>) -> Result<()> {
    if d.updates.busy.swap(true, Ordering::SeqCst) {
        bail!("Still busy with the update");
    }
    let done = (|| {
        let ready = d.updates.ready.lock().unwrap();
        let (update, bytes) = ready.as_ref().context("There is no update to install")?;
        d.updates.set(|s| s.phase = Phase::Installing);
        // the user is here: show the window, whatever the app was started with
        let _ = std::fs::write(&d.restart_file, "");
        update.install(bytes).context("The update could not be installed")
    })();
    if let Err(e) = done {
        let _ = std::fs::remove_file(&d.restart_file);
        tracing::error!("{e:#}");
        d.updates.set(|s| s.phase = if d.updates.is_ready() { Phase::Ready } else { Phase::Idle });
        d.updates.busy.store(false, Ordering::SeqCst);
        bail!("{e}");
    }
    tracing::info!("updated, starting again");
    d.app.request_restart();
    Ok(())
}

impl Desktop {
    /// The tray menu entry: look for updates, or restart into the one that is there.
    pub fn sync_update_item(&self) {
        if let Some(i) = self.update_item.get() {
            let ready = self.updates.is_ready();
            let _ = i.set_text(if ready { "Restart to update" } else { "Check for updates" });
        }
    }

    pub fn update_item_clicked(self: &Arc<Self>) {
        if self.updates.is_ready() {
            let me = self.clone();
            std::thread::spawn(move || {
                if install(&me).is_err() {
                    me.show(Some("/settings/computer"));
                }
            });
        } else {
            check(self);
            self.show(Some("/settings/computer"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_go_up() {
        let v = |s: &str| Version::parse(s).unwrap();
        assert!(newer(&v("0.2.0-nightly.202612300200"), "0.2.0-nightly.202612290919"));
        assert!(!newer(&v("0.2.0-nightly.202612290919"), "0.2.0-nightly.202612290919"));
        assert!(!newer(&v("0.2.0-nightly.202612280200"), "0.2.0-nightly.202612290919"));
        assert!(newer(&v("0.2.1"), "0.2.0"));
        assert!(newer(&v("0.3.0-nightly.202701010200"), "0.2.0-nightly.202612290919"));
    }
}
