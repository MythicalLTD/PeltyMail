fn main() {
    // only the lock screen may call these (see capabilities in tauri.conf.json)
    let manifest = tauri_build::AppManifest::new().commands(&["unlock", "erase"]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest)).expect("tauri build");
}
