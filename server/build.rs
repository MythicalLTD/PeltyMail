//! Embeds build metadata used by `peltymail --version` and the self-updater.
//!
//! CI sets PELTYMAIL_BUILD_CHANNEL (stable | nightly) and PELTYMAIL_BUILD_VERSION;
//! local builds default to the "dev" channel and the Cargo version.

use std::{env, process::Command};

fn main() {
    println!("cargo:rerun-if-env-changed=PELTYMAIL_BUILD_CHANNEL");
    println!("cargo:rerun-if-env-changed=PELTYMAIL_BUILD_VERSION");
    println!("cargo:rerun-if-env-changed=GITHUB_SHA");

    let target = env::var("TARGET").unwrap_or_default();
    let channel = env::var("PELTYMAIL_BUILD_CHANNEL").unwrap_or_else(|_| "dev".into());
    let version = env::var("PELTYMAIL_BUILD_VERSION")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| env::var("CARGO_PKG_VERSION").unwrap());
    let commit = env::var("GITHUB_SHA")
        .ok()
        .or_else(|| {
            Command::new("git")
                .args(["rev-parse", "HEAD"])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        })
        .unwrap_or_else(|| "unknown".into());

    println!("cargo:rustc-env=PELTYMAIL_TARGET={target}");
    println!("cargo:rustc-env=PELTYMAIL_CHANNEL={channel}");
    println!("cargo:rustc-env=PELTYMAIL_VERSION={version}");
    println!("cargo:rustc-env=PELTYMAIL_COMMIT={commit}");
}
