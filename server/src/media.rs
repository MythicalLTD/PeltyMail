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

use crate::error::{AppError, AppResult};

static DIR: OnceLock<PathBuf> = OnceLock::new();

pub fn init(data_dir: &Path) {
    let d = data_dir.join("media");
    let _ = std::fs::create_dir_all(d.join("senders"));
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

pub async fn save(path: &Path, bytes: &[u8]) -> AppResult<()> {
    let tmp = path.with_extension("tmp");
    tokio::fs::write(&tmp, bytes)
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

pub fn sender_key(email: &str) -> String {
    hex::encode(Sha256::digest(email.trim().to_lowercase().as_bytes()))
}

fn cache_paths(key: &str) -> (PathBuf, PathBuf) {
    let base = dir().join("senders");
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
        return tokio::fs::read(&hit).await.ok();
    }
    if fresh(&miss, Duration::from_secs(3 * 86400)) {
        return None;
    }

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::limited(3))
        .user_agent(concat!("PeltyMail/", env!("CARGO_PKG_VERSION")))
        .build()
        .ok()?;
    let mut urls = vec![
        format!("https://gravatar.com/avatar/{key}?s=160&d=404"),
        format!("https://seccdn.libravatar.org/avatar/{key}?s=160&d=404"),
    ];
    if !FREEMAIL.contains(&domain) {
        // the organisational domain: mail.github.com -> github.com
        let parts: Vec<&str> = domain.split('.').collect();
        let org = if parts.len() > 2 {
            parts[parts.len() - 2..].join(".")
        } else {
            domain.to_string()
        };
        urls.push(format!("https://icons.duckduckgo.com/ip3/{org}.ico"));
    }
    let mut out = None;
    for u in urls {
        if let Some(bytes) = get(&client, &u).await {
            // tiny favicons look bad scaled up
            if let Ok(img) = decode(&bytes) {
                if img.width() >= 32 {
                    if let Ok(png) = square_png(&bytes, 160) {
                        out = Some(png);
                        break;
                    }
                }
            }
        }
    }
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
