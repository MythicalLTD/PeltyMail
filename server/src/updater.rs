//! Self-updater for the prebuilt release archives.
//!
//! Checks GitHub Releases on the selected channel (`stable` = latest `v*` release,
//! `nightly` = the rolling `nightly` pre-release), downloads the archive for the
//! platform this binary was built for, verifies it against `SHA256SUMS.txt`, swaps the
//! binary and the bundled `web/` folder (keeping the previous version as `*.bak` for
//! rollback) and restarts in place.
//!
//! Environment:
//!   PELTYMAIL_UPDATES=false           no background checks (manual checks still work)
//!   PELTYMAIL_UPDATE_CHANNEL=stable   default channel until changed in the admin UI
//!   PELTYMAIL_AUTO_UPDATE=false       default for "install updates automatically"
//!   PELTYMAIL_UPDATE_CHECK_HOURS=6    default check interval
//!   PELTYMAIL_UPDATE_HOUR=            only auto-install during this UTC hour (0-23)
//!   PELTYMAIL_UPDATE_RESTART=exec     exec = restart in place, exit = exit(75) and let
//!                                     the service manager (systemd, NSSM…) restart us
//!   PELTYMAIL_UPDATE_REPO=mythicalltd/peltymail
//!   PELTYMAIL_UPDATE_API=https://api.github.com   (GitHub-compatible API / mirror)
//!   PELTYMAIL_GITHUB_TOKEN=           optional, raises the GitHub API rate limit
//!   PELTYMAIL_SELF_UPDATE=false       forbid installing updates (e.g. distro packages)

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    sync::{
        LazyLock, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::{Context, Result, anyhow, bail};
use chrono::{DateTime, Timelike, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::watch;

use crate::{config::Config, state::AppState};

pub const VERSION: &str = env!("PELTYMAIL_VERSION");
pub const CHANNEL: &str = env!("PELTYMAIL_CHANNEL");
pub const COMMIT: &str = env!("PELTYMAIL_COMMIT");
pub const TARGET: &str = env!("PELTYMAIL_TARGET");

const EXE_NAME: &str = if cfg!(windows) {
    "peltymail.exe"
} else {
    "peltymail"
};
const BAK_EXE_NAME: &str = if cfg!(windows) {
    "peltymail.bak.exe"
} else {
    "peltymail.bak"
};
const SETTINGS_KEY: &str = "update_settings";
/// Exit code used with PELTYMAIL_UPDATE_RESTART=exit (EX_TEMPFAIL).
const RESTART_EXIT_CODE: i32 = 75;

static EXE: OnceLock<PathBuf> = OnceLock::new();
static RESTART: AtomicBool = AtomicBool::new(false);
static RESTART_TX: LazyLock<watch::Sender<bool>> = LazyLock::new(|| watch::channel(false).0);

fn env(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.trim().is_empty())
}

fn env_bool(key: &str, default: bool) -> bool {
    env(key).map_or(default, |v| {
        matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on")
    })
}

pub fn short_commit() -> &'static str {
    &COMMIT[..COMMIT.len().min(7)]
}

pub fn version_line() -> String {
    format!(
        "PeltyMail {VERSION} ({CHANNEL}, {}, {TARGET})",
        short_commit()
    )
}

pub fn repo() -> String {
    env("PELTYMAIL_UPDATE_REPO").unwrap_or_else(|| "mythicalltd/peltymail".into())
}

pub fn background_checks_enabled() -> bool {
    env_bool("PELTYMAIL_UPDATES", true)
}

/// Remember where we were started from. On Linux `current_exe()` turns into
/// "… (deleted)" once the file is replaced, so this must run before any update.
pub fn init() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = EXE.set(exe.canonicalize().unwrap_or(exe));
    }
}

fn exe_path() -> Result<PathBuf> {
    EXE.get()
        .cloned()
        .or_else(|| std::env::current_exe().ok())
        .ok_or_else(|| anyhow!("cannot determine the path of the running executable"))
}

fn install_dir() -> Result<PathBuf> {
    exe_path()?
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| anyhow!("executable has no parent directory"))
}

// ------------------------------------------------------------------ settings

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Stable,
    Nightly,
}

impl Channel {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "stable" | "release" | "latest" => Some(Self::Stable),
            "nightly" | "dev" | "main" => Some(Self::Nightly),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Nightly => "nightly",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Settings {
    pub channel: Channel,
    /// Install updates automatically (and restart) when one is found.
    pub auto_apply: bool,
    /// How often to look for updates, in hours.
    pub check_hours: u32,
    /// Only auto-install during this UTC hour, `None` = any time.
    pub window_hour: Option<u8>,
}

impl Settings {
    pub fn from_env() -> Self {
        let build_default = if CHANNEL == "nightly" {
            Channel::Nightly
        } else {
            Channel::Stable
        };
        Self {
            channel: env("PELTYMAIL_UPDATE_CHANNEL")
                .and_then(|c| Channel::parse(&c))
                .unwrap_or(build_default),
            auto_apply: env_bool("PELTYMAIL_AUTO_UPDATE", false),
            check_hours: env("PELTYMAIL_UPDATE_CHECK_HOURS")
                .and_then(|h| h.parse().ok())
                .unwrap_or(6),
            window_hour: env("PELTYMAIL_UPDATE_HOUR").and_then(|h| h.parse().ok()),
        }
        .sanitized()
    }

    pub fn sanitized(mut self) -> Self {
        self.check_hours = self.check_hours.clamp(1, 168);
        self.window_hour = self.window_hour.filter(|h| *h < 24);
        self
    }

    fn in_window(&self, now: DateTime<Utc>) -> bool {
        self.window_hour.is_none_or(|h| now.hour() == u32::from(h))
    }
}

pub async fn load_settings(state: &AppState) -> Settings {
    state
        .get_setting(SETTINGS_KEY)
        .await
        .and_then(|raw| serde_json::from_str::<Settings>(&raw).ok())
        .map(Settings::sanitized)
        .unwrap_or_else(Settings::from_env)
}

pub async fn save_settings(state: &AppState, settings: &Settings) -> Result<()> {
    state
        .set_setting(SETTINGS_KEY, &serde_json::to_string(settings)?)
        .await?;
    Ok(())
}

// ------------------------------------------------------------------ releases

#[derive(Clone, Debug, Serialize)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Release {
    pub channel: Channel,
    pub tag: String,
    pub version: String,
    /// Commit the release was built from (nightly only).
    pub commit: Option<String>,
    pub name: String,
    pub notes: String,
    pub url: String,
    pub published_at: Option<String>,
    /// Archive for this platform, if the release has one.
    pub asset: Option<Asset>,
    #[serde(skip)]
    checksums_url: Option<String>,
}

impl Release {
    /// Identifies a release for "already tried this one" bookkeeping.
    fn key(&self) -> String {
        format!(
            "{}:{}",
            self.tag,
            self.commit.as_deref().unwrap_or(&self.version)
        )
    }

    /// Whether installing this release would change what is running.
    pub fn is_update(&self) -> bool {
        // Switching from one channel to the other always counts (that is how you move
        // from nightly back to stable, even if it is a "downgrade").
        if matches!(CHANNEL, "stable" | "nightly") && CHANNEL != self.channel.as_str() {
            return true;
        }
        match self.channel {
            Channel::Nightly => self.commit.as_deref().is_none_or(|c| c != COMMIT),
            Channel::Stable => match (
                semver::Version::parse(&self.version),
                semver::Version::parse(VERSION),
            ) {
                (Ok(latest), Ok(current)) => latest > current,
                _ => self.version != VERSION,
            },
        }
    }
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    size: u64,
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    name: Option<String>,
    body: Option<String>,
    html_url: String,
    published_at: Option<String>,
    target_commitish: String,
    assets: Vec<GhAsset>,
}

fn http() -> &'static reqwest::Client {
    static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
        crate::http::builder()
            .user_agent(concat!("peltymail-updater/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(600))
            .build()
            .expect("http client")
    });
    &CLIENT
}

pub async fn fetch_release(channel: Channel) -> Result<Release> {
    let repo = repo();
    let api = env("PELTYMAIL_UPDATE_API").unwrap_or_else(|| "https://api.github.com".into());
    let api = api.trim_end_matches('/');
    let url = match channel {
        Channel::Stable => format!("{api}/repos/{repo}/releases/latest"),
        Channel::Nightly => format!("{api}/repos/{repo}/releases/tags/nightly"),
    };
    let mut req = http()
        .get(&url)
        .header("accept", "application/vnd.github+json");
    if let Some(token) = env("PELTYMAIL_GITHUB_TOKEN") {
        req = req.bearer_auth(token);
    }
    let resp = req.send().await.context("cannot reach GitHub")?;
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        bail!("no {} release has been published yet", channel.as_str());
    }
    if resp.status() == reqwest::StatusCode::FORBIDDEN
        || resp.status() == reqwest::StatusCode::TOO_MANY_REQUESTS
    {
        bail!("GitHub API rate limit reached, try again later (or set PELTYMAIL_GITHUB_TOKEN)");
    }
    let gh: GhRelease = resp
        .error_for_status()
        .context("GitHub returned an error")?
        .json()
        .await
        .context("unexpected response from GitHub")?;

    let suffixes = [format!("-{TARGET}.tar.gz"), format!("-{TARGET}.zip")];
    let asset = gh
        .assets
        .iter()
        .find(|a| suffixes.iter().any(|s| a.name.ends_with(s)))
        .map(|a| Asset {
            name: a.name.clone(),
            url: a.browser_download_url.clone(),
            size: a.size,
        });
    let checksums_url = gh
        .assets
        .iter()
        .find(|a| a.name == "SHA256SUMS.txt")
        .map(|a| a.browser_download_url.clone());

    let looks_like_sha = gh.target_commitish.len() == 40
        && gh.target_commitish.chars().all(|c| c.is_ascii_hexdigit());
    let version = match channel {
        Channel::Stable => gh.tag_name.trim_start_matches('v').to_string(),
        Channel::Nightly => format!(
            "nightly-{}",
            &gh.target_commitish[..gh.target_commitish.len().min(7)]
        ),
    };
    Ok(Release {
        channel,
        name: gh.name.unwrap_or_else(|| gh.tag_name.clone()),
        tag: gh.tag_name,
        version,
        commit: looks_like_sha.then_some(gh.target_commitish),
        notes: gh.body.unwrap_or_default(),
        url: gh.html_url,
        published_at: gh.published_at,
        asset,
        checksums_url,
    })
}

// ------------------------------------------------------------------ install

/// The .deb/.rpm packages install to /usr/bin; those are updated by apt/dnf.
fn package_upgrade_command() -> Option<String> {
    let exe = exe_path().ok()?;
    if !exe.starts_with("/usr/bin") || !Path::new("/usr/share/peltymail/web").is_dir() {
        return None;
    }
    let pkg = if CHANNEL == "nightly" {
        "peltymail-dev"
    } else {
        "peltymail"
    };
    let has = |p: &str| Path::new(p).exists();
    Some(if has("/usr/bin/apt-get") {
        format!("sudo apt update && sudo apt install --only-upgrade {pkg}")
    } else if has("/usr/bin/dnf") {
        format!("sudo dnf upgrade {pkg}")
    } else if has("/usr/bin/zypper") {
        format!("sudo zypper update {pkg}")
    } else {
        format!("your package manager (package {pkg})")
    })
}

/// Why this installation cannot update itself, if it cannot.
pub fn blocked_reason(cfg: &Config) -> Option<String> {
    if cfg.desktop {
        return Some("The desktop app is updated by installing a newer version.".into());
    }
    if let Some(cmd) = package_upgrade_command() {
        return Some(format!(
            "Installed from a system package: update with `{cmd}`. \
             Switch channels by installing peltymail (stable) or peltymail-dev (nightly)."
        ));
    }
    if !env_bool("PELTYMAIL_SELF_UPDATE", true) {
        return Some("Self-update is disabled (PELTYMAIL_SELF_UPDATE=false).".into());
    }
    if Path::new("/.dockerenv").exists() || Path::new("/run/.containerenv").exists() {
        return Some(
            "Running in a container: update by pulling the new image \
             (docker compose pull && docker compose up -d)."
                .into(),
        );
    }
    if CHANNEL == "dev" {
        return Some(
            "This is a development build from source: update with git pull and rebuild, \
             or switch to a prebuilt release."
                .into(),
        );
    }
    let dir = match install_dir() {
        Ok(d) => d,
        Err(e) => return Some(e.to_string()),
    };
    let expected_web = dir.join("web");
    let same_web = match (expected_web.canonicalize(), cfg.web_dir.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    };
    if !same_web {
        return Some(format!(
            "The web UI is not served from {} (PELTYMAIL_WEB_DIR is set elsewhere), \
             so it cannot be updated together with the server.",
            expected_web.display()
        ));
    }
    let probe = dir.join(".peltymail-write-test");
    if std::fs::write(&probe, b"").is_err() {
        return Some(format!(
            "No write permission for {}; run PeltyMail as the user that owns it.",
            dir.display()
        ));
    }
    let _ = std::fs::remove_file(probe);
    None
}

async fn download(url: &str, mut progress: impl FnMut(u64, Option<u64>)) -> Result<Vec<u8>> {
    let mut resp = http()
        .get(url)
        .send()
        .await
        .with_context(|| format!("download failed: {url}"))?
        .error_for_status()
        .with_context(|| format!("download failed: {url}"))?;
    let total = resp.content_length();
    let mut buf = Vec::with_capacity(total.unwrap_or(0) as usize);
    while let Some(chunk) = resp.chunk().await.context("download interrupted")? {
        buf.extend_from_slice(&chunk);
        progress(buf.len() as u64, total);
    }
    Ok(buf)
}

fn extract(data: &[u8], name: &str, dest: &Path) -> Result<PathBuf> {
    if name.ends_with(".zip") {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(data)).context("bad zip")?;
        zip.extract(dest).context("cannot extract zip")?;
    } else {
        let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(data));
        tar.unpack(dest).context("cannot extract tar.gz")?;
    }
    if dest.join(EXE_NAME).is_file() {
        return Ok(dest.to_path_buf());
    }
    for entry in std::fs::read_dir(dest)? {
        let path = entry?.path();
        if path.is_dir() && path.join(EXE_NAME).is_file() {
            return Ok(path);
        }
    }
    bail!("archive does not contain {EXE_NAME}")
}

/// Swap in a staged release folder. Keeps the current version as `*.bak`.
fn install(staged: &Path) -> Result<()> {
    let dir = install_dir()?;
    let exe = exe_path()?;
    let new_exe = staged.join(EXE_NAME);
    let new_web = staged.join("web");
    if !new_web.join("index.html").is_file() {
        bail!("archive does not contain web/index.html");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&new_exe, std::fs::Permissions::from_mode(0o755))?;
    }

    // Make sure the new binary actually runs on this machine before touching anything.
    let out = std::process::Command::new(&new_exe)
        .arg("--version")
        .output()
        .context("the downloaded binary does not run on this system")?;
    if !out.status.success() {
        bail!("the downloaded binary does not run on this system");
    }

    let web = dir.join("web");
    let web_bak = dir.join("web.bak");
    let exe_bak = dir.join(BAK_EXE_NAME);

    if web_bak.exists() {
        std::fs::remove_dir_all(&web_bak).context("cannot remove old web.bak")?;
    }
    std::fs::copy(&exe, &exe_bak).context("cannot back up the current binary")?;
    std::fs::rename(&web, &web_bak).context("cannot move the current web/ folder aside")?;
    if let Err(e) = std::fs::rename(&new_web, &web) {
        let _ = std::fs::rename(&web_bak, &web);
        return Err(e).context("cannot install the new web/ folder");
    }
    if let Err(e) = self_replace::self_replace(&new_exe) {
        let _ = std::fs::remove_dir_all(&web);
        let _ = std::fs::rename(&web_bak, &web);
        return Err(e).context("cannot replace the server binary");
    }
    Ok(())
}

/// Download, verify and install `release`. Does not restart.
pub async fn install_release(
    cfg: &Config,
    release: &Release,
    mut progress: impl FnMut(Phase, Option<u8>),
) -> Result<()> {
    if let Some(reason) = blocked_reason(cfg) {
        bail!(reason);
    }
    let asset = release
        .asset
        .clone()
        .ok_or_else(|| anyhow!("release {} has no build for {TARGET}", release.tag))?;
    let checksums_url = release
        .checksums_url
        .clone()
        .ok_or_else(|| anyhow!("release {} has no SHA256SUMS.txt", release.tag))?;

    progress(Phase::Downloading, Some(0));
    let sums = String::from_utf8(download(&checksums_url, |_, _| {}).await?)
        .context("SHA256SUMS.txt is not text")?;
    let expected = sums
        .lines()
        .filter_map(|l| l.split_once(char::is_whitespace))
        .find(|(_, file)| file.trim().trim_start_matches('*') == asset.name)
        .map(|(hash, _)| hash.to_ascii_lowercase())
        .ok_or_else(|| anyhow!("{} is missing from SHA256SUMS.txt", asset.name))?;

    let data = download(&asset.url, |done, total| {
        let total = total.unwrap_or(asset.size).max(1);
        progress(
            Phase::Downloading,
            Some((done * 100 / total).min(100) as u8),
        );
    })
    .await?;
    if hex::encode(Sha256::digest(&data)) != expected {
        bail!("checksum mismatch for {}, refusing to install", asset.name);
    }

    progress(Phase::Installing, None);
    let staging = install_dir()?.join(".update");
    let name = asset.name.clone();
    tokio::task::spawn_blocking(move || -> Result<()> {
        if staging.exists() {
            std::fs::remove_dir_all(&staging)?;
        }
        std::fs::create_dir_all(&staging)?;
        let result = extract(&data, &name, &staging).and_then(|root| install(&root));
        let _ = std::fs::remove_dir_all(&staging);
        result
    })
    .await??;
    tracing::info!("installed PeltyMail {} ({})", release.version, release.tag);
    Ok(())
}

/// Swap the current install with the `*.bak` copy kept by the last update.
pub fn rollback() -> Result<()> {
    let dir = install_dir()?;
    let exe = exe_path()?;
    let exe_bak = dir.join(BAK_EXE_NAME);
    let web = dir.join("web");
    let web_bak = dir.join("web.bak");
    if !exe_bak.is_file() || !web_bak.join("index.html").is_file() {
        bail!("there is no previous version to roll back to");
    }
    let tmp_exe = dir.join(format!("{EXE_NAME}.rollback"));
    let tmp_web = dir.join("web.rollback");
    let _ = std::fs::remove_dir_all(&tmp_web);
    std::fs::copy(&exe, &tmp_exe)?;
    std::fs::rename(&web, &tmp_web)?;
    if let Err(e) = std::fs::rename(&web_bak, &web) {
        let _ = std::fs::rename(&tmp_web, &web);
        return Err(e.into());
    }
    if let Err(e) = self_replace::self_replace(&exe_bak) {
        let _ = std::fs::rename(&web, &web_bak);
        let _ = std::fs::rename(&tmp_web, &web);
        let _ = std::fs::remove_file(&tmp_exe);
        return Err(e).context("cannot restore the previous binary");
    }
    // What was running becomes the new backup, so a rollback can be undone.
    std::fs::rename(&tmp_exe, &exe_bak)?;
    std::fs::rename(&tmp_web, &web_bak)?;
    Ok(())
}

pub fn has_backup() -> bool {
    install_dir()
        .map(|d| d.join(BAK_EXE_NAME).is_file() && d.join("web.bak").is_dir())
        .unwrap_or(false)
}

// ------------------------------------------------------------------ restart

/// Ask the server to shut down gracefully and start the (new) binary again.
pub fn request_restart() {
    RESTART.store(true, Ordering::SeqCst);
    RESTART_TX.send_replace(true);
}

/// Resolves once a restart was requested (any number of waiters).
pub async fn restart_signal() {
    let mut rx = RESTART_TX.subscribe();
    let _ = rx.wait_for(|r| *r).await;
}

pub fn restart_requested() -> bool {
    RESTART.load(Ordering::SeqCst)
}

/// Called after the HTTP server has stopped.
pub fn restart() -> Result<()> {
    if env("PELTYMAIL_UPDATE_RESTART").as_deref() == Some("exit") {
        tracing::info!(
            "exiting with code {RESTART_EXIT_CODE} so the service manager restarts PeltyMail"
        );
        std::process::exit(RESTART_EXIT_CODE);
    }
    let exe = exe_path()?;
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    tracing::info!("restarting {}", exe.display());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Replaces this process (same PID), so systemd & co. don't notice.
        let err = std::process::Command::new(&exe).args(&args).exec();
        Err(err).context("cannot restart PeltyMail")
    }
    #[cfg(not(unix))]
    {
        std::process::Command::new(&exe)
            .args(&args)
            .spawn()
            .context("cannot restart PeltyMail")?;
        std::process::exit(0);
    }
}

// ------------------------------------------------------------------ runtime state

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    #[default]
    Idle,
    Checking,
    Downloading,
    Installing,
    Restarting,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Status {
    pub phase: Phase,
    pub progress: Option<u8>,
    pub last_check: Option<DateTime<Utc>>,
    pub latest: Option<Release>,
    pub available: bool,
    pub error: Option<String>,
    /// Release that failed to install automatically; not retried until a newer one.
    #[serde(skip)]
    failed: Option<String>,
}

#[derive(Default)]
pub struct Updater {
    status: Mutex<Status>,
    busy: AtomicBool,
}

impl Updater {
    pub fn snapshot(&self) -> Status {
        self.status.lock().unwrap().clone()
    }

    fn set(&self, f: impl FnOnce(&mut Status)) {
        f(&mut self.status.lock().unwrap());
    }

    pub fn busy(&self) -> bool {
        self.busy.load(Ordering::SeqCst)
    }

    pub async fn check(&self, channel: Channel) -> Result<Release> {
        if self.busy.swap(true, Ordering::SeqCst) {
            bail!("an update is already in progress");
        }
        self.set(|s| s.phase = Phase::Checking);
        let result = fetch_release(channel).await;
        self.set(|s| {
            s.phase = Phase::Idle;
            s.last_check = Some(Utc::now());
            match &result {
                Ok(r) => {
                    s.available = r.is_update();
                    s.latest = Some(r.clone());
                    s.error = None;
                }
                Err(e) => s.error = Some(format!("{e:#}")),
            }
        });
        self.busy.store(false, Ordering::SeqCst);
        if let Ok(r) = &result
            && r.is_update()
        {
            tracing::info!(
                "PeltyMail update available on the {} channel: {}",
                channel.as_str(),
                r.version
            );
        }
        result
    }

    /// Install the release found by the last check, then restart.
    pub async fn apply(&self, cfg: &Config) -> Result<()> {
        let release = self
            .snapshot()
            .latest
            .ok_or_else(|| anyhow!("check for updates first"))?;
        if self.busy.swap(true, Ordering::SeqCst) {
            bail!("an update is already in progress");
        }
        let result = install_release(cfg, &release, |phase, progress| {
            self.set(|s| {
                s.phase = phase;
                s.progress = progress;
            })
        })
        .await;
        self.set(|s| {
            s.progress = None;
            match &result {
                Ok(()) => {
                    s.phase = Phase::Restarting;
                    s.error = None;
                }
                Err(e) => {
                    s.phase = Phase::Idle;
                    s.error = Some(format!("{e:#}"));
                    s.failed = Some(release.key());
                }
            }
        });
        if result.is_err() {
            self.busy.store(false, Ordering::SeqCst);
        }
        result
    }

    pub fn mark_restarting(&self) {
        self.busy.store(true, Ordering::SeqCst);
        self.set(|s| s.phase = Phase::Restarting);
    }
}

/// Periodic check (and optional auto-install) in the background.
pub fn spawn(state: AppState) {
    if !background_checks_enabled() {
        tracing::info!("background update checks disabled (PELTYMAIL_UPDATES=false)");
        return;
    }
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(60)).await;
        loop {
            let settings = load_settings(&state).await;
            let status = state.updater.snapshot();
            let due = status.last_check.is_none_or(|t| {
                Utc::now() - t >= chrono::Duration::hours(i64::from(settings.check_hours))
            }) || status
                .latest
                .as_ref()
                .is_some_and(|r| r.channel != settings.channel);
            if due
                && !state.updater.busy()
                && let Err(e) = state.updater.check(settings.channel).await
            {
                tracing::warn!("update check failed: {e:#}");
            }

            let status = state.updater.snapshot();
            if settings.auto_apply
                && status.available
                && settings.in_window(Utc::now())
                && !state.updater.busy()
                && blocked_reason(&state.cfg).is_none()
                && let Some(latest) = status.latest.as_ref()
                && latest.channel == settings.channel
                && status.failed.as_deref() != Some(&latest.key())
            {
                tracing::info!("auto-installing PeltyMail {}", latest.version);
                match state.updater.apply(&state.cfg).await {
                    Ok(()) => request_restart(),
                    Err(e) => tracing::error!("automatic update failed: {e:#}"),
                }
            }
            tokio::time::sleep(Duration::from_secs(600)).await;
        }
    });
}

// ------------------------------------------------------------------ CLI

/// `peltymail update [--check] [--channel stable|nightly] [--rollback]`
pub async fn cli(args: &[String]) -> Result<()> {
    let mut check_only = false;
    let mut channel = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--check" | "-c" => check_only = true,
            "--rollback" => {
                rollback()?;
                println!("Rolled back. Restart PeltyMail to run the previous version.");
                return Ok(());
            }
            "--channel" => {
                let v = it
                    .next()
                    .ok_or_else(|| anyhow!("--channel needs a value"))?;
                channel = Some(Channel::parse(v).ok_or_else(|| anyhow!("unknown channel {v}"))?);
            }
            other => bail!(
                "unknown option {other}\nusage: peltymail update [--check] [--channel stable|nightly] [--rollback]"
            ),
        }
    }
    let channel = channel.unwrap_or_else(|| Settings::from_env().channel);
    println!("Current: {}", version_line());
    let release = fetch_release(channel).await?;
    println!(
        "Latest {}: {} ({})",
        channel.as_str(),
        release.version,
        release.url
    );
    if !release.is_update() {
        println!("Already up to date.");
        return Ok(());
    }
    if check_only {
        println!("An update is available. Run `peltymail update` to install it.");
        return Ok(());
    }
    let cfg = Config::from_env()?;
    let mut last = None;
    install_release(&cfg, &release, |phase, progress| {
        if last != Some((phase, progress.map(|p| p / 10))) {
            last = Some((phase, progress.map(|p| p / 10)));
            match progress {
                Some(p) => println!("{phase:?} {p}%"),
                None => println!("{phase:?}"),
            }
        }
    })
    .await?;
    println!(
        "Updated to {}. Restart PeltyMail to run it.",
        release.version
    );
    Ok(())
}
