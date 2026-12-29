//! PeltyMail as the program that opens mailto: links.

use anyhow::Result;
use tauri::AppHandle;

#[cfg(target_os = "macos")]
mod imp {
    use anyhow::{Context, bail};
    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::{NSBundle, NSError, NSString, NSURL};

    use super::*;

    pub fn is_default(_: &AppHandle) -> Option<bool> {
        let ours = NSBundle::mainBundle().bundleIdentifier()?;
        let link = NSURL::URLWithString(&NSString::from_str("mailto:a@example.org"))?;
        let Some(app) = NSWorkspace::sharedWorkspace().URLForApplicationToOpenURL(&link) else {
            return Some(false);
        };
        Some(NSBundle::bundleWithURL(&app).and_then(|b| b.bundleIdentifier()).is_some_and(|id| id == ours))
    }

    pub fn make_default(_: &AppHandle) -> Result<()> {
        NSBundle::mainBundle().bundleIdentifier().context("PeltyMail is not installed as an app")?;
        if !objc2::available!(macos = 12.0) {
            bail!("Open Apple Mail and choose PeltyMail in its settings, under General");
        }
        let done = block2::RcBlock::new(|err: *mut NSError| {
            if let Some(e) = unsafe { err.as_ref() } {
                tracing::info!("not the default mail app: {}", e.localizedDescription());
            }
        });
        // macOS asks the person itself
        NSWorkspace::sharedWorkspace().setDefaultApplicationAtURL_toOpenURLsWithScheme_completionHandler(
            &NSBundle::mainBundle().bundleURL(),
            &NSString::from_str("mailto"),
            Some(&done),
        );
        Ok(())
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use tauri_plugin_deep_link::DeepLinkExt;

    use super::*;

    pub fn is_default(_: &AppHandle) -> Option<bool> {
        let out = std::process::Command::new("xdg-mime")
            .args(["query", "default", "x-scheme-handler/mailto"])
            .output()
            .ok()?;
        let name = String::from_utf8_lossy(&out.stdout).trim().to_lowercase();
        // from the package, or written by `register` below
        Some(name.starts_with("peltymail") && name.ends_with(".desktop"))
    }

    pub fn make_default(app: &AppHandle) -> Result<()> {
        app.deep_link().register("mailto")?;
        Ok(())
    }
}

#[cfg(windows)]
mod imp {
    use anyhow::Context;
    use windows_registry::CURRENT_USER;

    use super::*;

    const PROG_ID: &str = "PeltyMail.mailto";

    pub fn is_default(_: &AppHandle) -> Option<bool> {
        let key = r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\mailto\UserChoice";
        Some(CURRENT_USER.open(key).and_then(|k| k.get_string("ProgId")).is_ok_and(|id| id == PROG_ID))
    }

    /// Only the person may choose, in the settings of Windows. We make sure we are in the list.
    pub fn make_default(app: &AppHandle) -> Result<()> {
        use tauri_plugin_opener::OpenerExt;
        let exe = std::env::current_exe()?;
        let exe = exe.to_str().context("strange path")?.trim_start_matches(r"\\?\");
        let set = |key: &str, name: &str, value: &str| CURRENT_USER.create(key)?.set_string(name, value);
        set(&format!(r"Software\Classes\{PROG_ID}"), "", "Mail link")?;
        set(&format!(r"Software\Classes\{PROG_ID}\DefaultIcon"), "", &format!("{exe},0"))?;
        set(&format!(r"Software\Classes\{PROG_ID}\shell\open\command"), "", &format!("\"{exe}\" \"%1\""))?;
        let about = r"Software\Clients\Mail\PeltyMail\Capabilities";
        set(about, "ApplicationName", "PeltyMail")?;
        set(about, "ApplicationDescription", "Mail client")?;
        set(&format!(r"{about}\URLAssociations"), "mailto", PROG_ID)?;
        set(r"Software\RegisteredApplications", "PeltyMail", about)?;
        app.opener().open_url("ms-settings:defaultapps?registeredAppUser=PeltyMail", None::<&str>)?;
        Ok(())
    }
}

pub use imp::{is_default, make_default};
