//! Avatars (yours, per address, and senders') and custom backgrounds.
//!
//! Uploaded images are decoded and re-encoded, which strips metadata and anything that
//! isn't pixels. Sender avatars come from Gravatar / Libravatar or the sender domain's icon;
//! they are fetched by the server and cached on disk, so senders never see the reader's IP.

use std::{
    io::Cursor,
    path::{Path, PathBuf},
    sync::OnceLock,
    time::{Duration, SystemTime},
};

use image::{DynamicImage, ImageFormat, imageops::FilterType};
use sha2::{Digest, Sha256};

use crate::{
    crypto::Cipher,
    error::{AppError, AppResult},
};

static DIR: OnceLock<PathBuf> = OnceLock::new();
/// Desktop app only: files here are encrypted, and their names don't tell whose picture it is.
static SEAL: OnceLock<(Cipher, String)> = OnceLock::new();

pub fn seal_files(cipher: Cipher, name_key: String) {
    let _ = SEAL.set((cipher, name_key));
}

pub fn init(data_dir: &Path) {
    let d = data_dir.join("media");
    let _ = std::fs::create_dir_all(d.join("senders-v2"));
    let _ = std::fs::create_dir_all(d.join("brand"));
    // v1 cache (before ICO support) is no longer read
    let _ = std::fs::remove_dir_all(d.join("senders"));
    let _ = DIR.set(d);
}

fn dir() -> &'static Path {
    DIR.get()
        .map(|p| p.as_path())
        .unwrap_or(Path::new("./data/media"))
}

pub fn user_avatar(user_id: i32) -> PathBuf {
    dir().join(format!("user-{user_id}.png"))
}
pub fn identity_avatar(identity_id: i32) -> PathBuf {
    dir().join(format!("identity-{identity_id}.png"))
}
pub fn background(user_id: i32) -> PathBuf {
    dir().join(format!("background-{user_id}.jpg"))
}

pub fn brand_logo_light() -> PathBuf {
    dir().join("brand/logo-light.png")
}
pub fn brand_logo_dark() -> PathBuf {
    dir().join("brand/logo-dark.png")
}
pub fn brand_favicon() -> PathBuf {
    dir().join("brand/favicon.png")
}
pub fn brand_icon() -> PathBuf {
    dir().join("brand/icon.png")
}

/// Fit logo into `max_edge`×`max_edge`, keep aspect ratio, PNG (alpha preserved).
pub fn brand_logo_png(bytes: &[u8], max_edge: u32) -> AppResult<Vec<u8>> {
    let img = decode(bytes)?;
    let img = if img.width() > max_edge || img.height() > max_edge {
        img.resize(max_edge, max_edge, FilterType::Lanczos3)
    } else {
        img
    };
    let mut out = Vec::new();
    img.to_rgba8()
        .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .map_err(|e| AppError::Internal(e.into()))?;
    Ok(out)
}

/// Modification time in seconds, used by the UI as a cache-busting version.
pub fn version(p: &Path) -> Option<i64> {
    let m = std::fs::metadata(p).ok()?.modified().ok()?;
    Some(m.duration_since(SystemTime::UNIX_EPOCH).ok()?.as_secs() as i64)
}

fn decode(bytes: &[u8]) -> AppResult<DynamicImage> {
    if bytes.len() > 15 * 1024 * 1024 {
        return Err(AppError::BadRequest(
            "that image is too large (max 15 MB)".into(),
        ));
    }
    let fmt = image::guess_format(bytes)
        .map_err(|_| AppError::BadRequest("use a PNG, JPEG, WebP or GIF image".into()))?;
    if !matches!(
        fmt,
        ImageFormat::Png
            | ImageFormat::Jpeg
            | ImageFormat::WebP
            | ImageFormat::Gif
            | ImageFormat::Ico
    ) {
        return Err(AppError::BadRequest(
            "use a PNG, JPEG, WebP or GIF image".into(),
        ));
    }
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), fmt);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(12_000);
    limits.max_image_height = Some(12_000);
    limits.max_alloc = Some(512 * 1024 * 1024);
    reader.limits(limits);
    reader
        .decode()
        .map_err(|_| AppError::BadRequest("couldn't read that image".into()))
}

/// Square crop from the centre, `size` px, PNG.
pub fn square_png(bytes: &[u8], size: u32) -> AppResult<Vec<u8>> {
    let img = decode(bytes)?;
    let side = img.width().min(img.height());
    let x = (img.width() - side) / 2;
    let y = (img.height() - side) / 2;
    let img = img
        .crop_imm(x, y, side, side)
        .resize_exact(size, size, FilterType::Lanczos3);
    let mut out = Vec::new();
    img.to_rgba8()
        .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .map_err(|e| AppError::Internal(e.into()))?;
    Ok(out)
}

/// Brand icon tile: the logo centred on white with some padding. Favicons are often a
/// dark glyph on transparency (GitHub's octocat), which would vanish on a dark avatar.
pub fn logo_png(bytes: &[u8], size: u32) -> AppResult<Vec<u8>> {
    let img = decode(bytes)?;
    let side = img.width().min(img.height());
    let x = (img.width() - side) / 2;
    let y = (img.height() - side) / 2;
    let inner = (size as f32 * 0.72).round() as u32;
    let logo = img
        .crop_imm(x, y, side, side)
        .resize_exact(inner, inner, FilterType::Lanczos3)
        .to_rgba8();
    let mut canvas = image::RgbaImage::from_pixel(size, size, image::Rgba([255, 255, 255, 255]));
    let off = ((size - inner) / 2) as i64;
    image::imageops::overlay(&mut canvas, &logo, off, off);
    let mut out = Vec::new();
    canvas
        .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .map_err(|e| AppError::Internal(e.into()))?;
    Ok(out)
}

/// Fits into 2560×2560, JPEG.
pub fn background_jpeg(bytes: &[u8]) -> AppResult<Vec<u8>> {
    let img = decode(bytes)?;
    let img = if img.width() > 2560 || img.height() > 2560 {
        img.resize(2560, 2560, FilterType::Lanczos3)
    } else {
        img
    };
    let mut out = Vec::new();
    let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 84);
    img.to_rgb8()
        .write_with_encoder(enc)
        .map_err(|e| AppError::Internal(e.into()))?;
    Ok(out)
}

pub async fn read(path: &Path) -> std::io::Result<Vec<u8>> {
    let bytes = tokio::fs::read(path).await?;
    match SEAL.get() {
        Some((cipher, _)) => cipher.decrypt_bytes(&bytes).map_err(std::io::Error::other),
        None => Ok(bytes),
    }
}

pub async fn save(path: &Path, bytes: &[u8]) -> AppResult<()> {
    let tmp = path.with_extension("tmp");
    let sealed = match SEAL.get() {
        Some((cipher, _)) => Some(cipher.encrypt_bytes(bytes)?),
        None => None,
    };
    tokio::fs::write(&tmp, sealed.as_deref().unwrap_or(bytes))
        .await
        .map_err(|e| AppError::Internal(e.into()))?;
    tokio::fs::rename(&tmp, path)
        .await
        .map_err(|e| AppError::Internal(e.into()))?;
    Ok(())
}

pub async fn remove(path: &Path) {
    let _ = tokio::fs::remove_file(path).await;
}

// ------------------------------------------------------------------ senders

/// Personal-address domains: their icon says nothing about the sender.
const FREEMAIL: &[&str] = &[
    "gmail.com",
    "googlemail.com",
    "outlook.com",
    "hotmail.com",
    "live.com",
    "msn.com",
    "yahoo.com",
    "ymail.com",
    "icloud.com",
    "me.com",
    "mac.com",
    "aol.com",
    "proton.me",
    "protonmail.com",
    "pm.me",
    "gmx.com",
    "gmx.de",
    "gmx.net",
    "web.de",
    "mail.com",
    "yandex.com",
    "yandex.ru",
    "zoho.com",
    "tutanota.com",
    "tuta.io",
    "fastmail.com",
    "hey.com",
    "qq.com",
    "163.com",
    "mail.ru",
    "yahoo.ro",
    "outlook.de",
    "hotmail.de",
];

pub(crate) fn valid_domain(d: &str) -> bool {
    d.len() <= 253
        && d.contains('.')
        && d.split('.').all(|l| {
            !l.is_empty()
                && l.len() <= 63
                && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
}

/// The organisation's own domain: `mail.github.com` -> `github.com`,
/// `email.bbc.co.uk` -> `bbc.co.uk` (two-letter country TLD with a generic second level).
fn org_domain(domain: &str) -> String {
    let parts: Vec<&str> = domain.split('.').collect();
    if parts.len() <= 2 {
        return domain.to_string();
    }
    let tld = parts[parts.len() - 1];
    let sld = parts[parts.len() - 2];
    let generic = ["co", "com", "net", "org", "ac", "gov", "edu", "or", "ne", "go"];
    let take = if tld.len() == 2 && generic.contains(&sld) { 3 } else { 2 };
    parts[parts.len() - take.min(parts.len())..].join(".")
}

pub fn sender_key(email: &str) -> String {
    hex::encode(Sha256::digest(email.trim().to_lowercase().as_bytes()))
}

fn cache_paths(key: &str) -> (PathBuf, PathBuf) {
    // v2: ICO support + more icon sources; a new folder retries everything v1 missed
    let base = dir().join("senders-v2");
    let hidden = SEAL.get().map(|(_, name_key)| sender_key(&format!("{name_key}{key}")));
    let key = hidden.as_deref().unwrap_or(key);
    (
        base.join(format!("{key}.png")),
        base.join(format!("{key}.miss")),
    )
}

fn fresh(p: &Path, max: Duration) -> bool {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .map(|t| t.elapsed().unwrap_or_default() < max)
        .unwrap_or(false)
}

async fn get(client: &reqwest::Client, url: &str) -> Option<Vec<u8>> {
    let res = client.get(url).send().await.ok()?;
    if !res.status().is_success() {
        return None;
    }
    if res.content_length().is_some_and(|l| l > 2 * 1024 * 1024) {
        return None;
    }
    let b = res.bytes().await.ok()?;
    (b.len() <= 2 * 1024 * 1024).then(|| b.to_vec())
}

/// GET from an address chosen by whoever sent the mail: every hop is resolved and refused
/// if it points into a private network, and redirects are followed by hand (max 3).
async fn get_untrusted(url: &str) -> Option<Vec<u8>> {
    let mut url = url.to_string();
    for _ in 0..4 {
        if !url.starts_with("https://") {
            return None;
        }
        let client = crate::automation::safe_client(&url, false).await.ok()?;
        let res = client.get(&url).timeout(Duration::from_secs(5)).send().await.ok()?;
        if res.status().is_redirection() {
            let next = res.headers().get(reqwest::header::LOCATION)?.to_str().ok()?;
            url = url::Url::parse(&url).ok()?.join(next).ok()?.to_string();
            continue;
        }
        if !res.status().is_success() || res.content_length().is_some_and(|l| l > 2 * 1024 * 1024) {
            return None;
        }
        let b = res.bytes().await.ok()?;
        return (b.len() <= 2 * 1024 * 1024).then(|| b.to_vec());
    }
    None
}

enum Source {
    /// a picture of the person (Gravatar / Libravatar): fill the circle
    Photo(String),
    /// a brand icon from a fixed, trusted service
    Logo(String),
    /// a brand icon from the sender's own website
    SiteLogo(String),
}

/// Returns a cached / freshly fetched avatar for a sender, or None.
pub async fn sender_avatar(email: &str) -> Option<Vec<u8>> {
    let email = email.trim().to_lowercase();
    let (_, domain) = email.rsplit_once('@')?;
    if !valid_domain(domain) {
        return None;
    }
    let key = sender_key(&email);
    let (hit, miss) = cache_paths(&key);
    if fresh(&hit, Duration::from_secs(14 * 86400)) {
        return read(&hit).await.ok();
    }
    if fresh(&miss, Duration::from_secs(3 * 86400)) {
        return None;
    }

    let client = crate::http::builder()
        .timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::limited(3))
        .user_agent(concat!("PeltyMail/", env!("CARGO_PKG_VERSION")))
        .build()
        .ok()?;
    let mut sources = vec![
        Source::Photo(format!("https://gravatar.com/avatar/{key}?s=160&d=404")),
        Source::Photo(format!("https://seccdn.libravatar.org/avatar/{key}?s=160&d=404")),
    ];
    if !FREEMAIL.contains(&domain) {
        let org = org_domain(domain);
        // sharpest first: the site's own touch icon (usually 180 px), then favicon services
        sources.push(Source::SiteLogo(format!("https://{org}/apple-touch-icon.png")));
        sources.push(Source::Logo(format!("https://www.google.com/s2/favicons?domain={org}&sz=128")));
        sources.push(Source::Logo(format!("https://icons.duckduckgo.com/ip3/{org}.ico")));
    }
    // A sharp icon wins straight away; a small one (32–63 px) is kept as a fallback in case
    // nothing better turns up. Below 32 px it looks too blurry scaled up.
    let mut out = None;
    let mut fallback = None;
    for src in sources {
        let (bytes, logo) = match &src {
            Source::Photo(u) => (get(&client, u).await, false),
            Source::Logo(u) => (get(&client, u).await, true),
            Source::SiteLogo(u) => (get_untrusted(u).await, true),
        };
        let Some(bytes) = bytes else { continue };
        let Ok(img) = decode(&bytes) else { continue };
        let side = img.width().min(img.height());
        if side < 32 {
            continue;
        }
        let png = if logo { logo_png(&bytes, 160) } else { square_png(&bytes, 160) };
        let Ok(png) = png else { continue };
        if side >= 64 || !logo {
            out = Some(png);
            break;
        }
        if fallback.is_none() {
            fallback = Some(png);
        }
    }
    let out = out.or(fallback);
    match &out {
        Some(png) => {
            let _ = save(&hit, png).await;
            remove(&miss).await;
        }
        None => {
            let _ = tokio::fs::write(&miss, b"").await;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domains() {
        assert!(valid_domain("veyriumlabs.com"));
        assert!(!valid_domain("evil.com/../x"));
        assert!(!valid_domain("localhost"));
        assert!(!valid_domain("a..b"));
    }

    /// Hits the network: `cargo test live_sender_icons -- --ignored`
    #[tokio::test]
    #[ignore]
    async fn live_sender_icons() {
        let tmp = std::env::temp_dir().join(format!("pm-avatar-test-{}", std::process::id()));
        init(&tmp);
        for email in ["notifications@github.com", "no-reply@accounts.google.com", "noreply@jetbrains.com"] {
            let png = sender_avatar(email).await;
            println!("{email}: {}", png.as_ref().map(|b| format!("{} bytes", b.len())).unwrap_or("none".into()));
            assert!(png.is_some(), "{email} has no icon");
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn org_domains() {
        assert_eq!(org_domain("github.com"), "github.com");
        assert_eq!(org_domain("mail.github.com"), "github.com");
        assert_eq!(org_domain("email.bbc.co.uk"), "bbc.co.uk");
        assert_eq!(org_domain("noreply.example.de"), "example.de");
    }

    #[test]
    fn logo_tile_is_white_padded_and_decodes_ico() {
        // a 64x64 fully transparent icon, written as ICO
        let img = DynamicImage::new_rgba8(64, 64);
        let mut ico = Vec::new();
        img.write_to(&mut Cursor::new(&mut ico), ImageFormat::Ico).unwrap();
        let out = logo_png(&ico, 160).unwrap();
        let back = image::load_from_memory(&out).unwrap().to_rgba8();
        assert_eq!(back.dimensions(), (160, 160));
        // corners are the white tile, the transparent logo shows white through it too
        assert_eq!(back.get_pixel(0, 0).0, [255, 255, 255, 255]);
        assert_eq!(back.get_pixel(80, 80).0, [255, 255, 255, 255]);
    }

    #[test]
    fn reencode() {
        let img = DynamicImage::new_rgb8(300, 200);
        let mut png = Vec::new();
        img.write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
            .unwrap();
        let out = square_png(&png, 128).unwrap();
        let back = image::load_from_memory(&out).unwrap();
        assert_eq!((back.width(), back.height()), (128, 128));
        assert!(square_png(b"<svg onload=alert(1)>", 64).is_err());
        assert!(background_jpeg(&png).is_ok());
    }
}
