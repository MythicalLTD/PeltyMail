//! PeltyMail as a desktop app: the normal server and web page, running inside one window,
//! for this computer only. Everything that needs the operating system is in here.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(debug_assertions)]
mod copy;
mod mailapp;
mod notify;
mod secret;
mod update;

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, SystemTime},
};

use anyhow::{Context, Result};
use notify::{Button, Click};
use peltymail::desktop::{Handle, MailAction, Notice, Options, Place, Prefs, Shell};
use secret::Keys;
use tauri::{
    AppHandle, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder, Wry,
    menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem},
    tray::TrayIconBuilder,
    webview::{DownloadEvent, NewWindowResponse, PageLoadEvent},
};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_deep_link::DeepLinkExt;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};
use tauri_plugin_opener::OpenerExt;
use url::Url;

const OS: &str = if cfg!(target_os = "macos") {
    "macos"
} else if cfg!(windows) {
    "windows"
} else {
    "linux"
};

/// Passed when the system starts us at login: stay in the background.
const HIDDEN: &str = "--hidden";

struct Desktop {
    app: AppHandle,
    server: OnceLock<Handle>,
    /// Checkboxes in the tray menu: notifications, start at login.
    checks: OnceLock<(CheckMenuItem<Wry>, CheckMenuItem<Wry>)>,
    lock_item: OnceLock<MenuItem<Wry>>,
    update_item: OnceLock<MenuItem<Wry>>,
    updates: update::Updates,
    /// There when the app restarts itself after an update.
    restart_file: PathBuf,
    downloads: Mutex<HashMap<String, PathBuf>>,
    last_download: Mutex<Option<PathBuf>>,
    windows: AtomicUsize,
    keys: Keys,
    /// In memory while the server runs.
    key: Mutex<Option<String>>,
    prefs: Mutex<Prefs>,
    prefs_file: PathBuf,
    locked: AtomicBool,
    last_use: Mutex<SystemTime>,
    /// Wrong PINs in a row. Held while one is checked, so there is only one try at a time.
    wrong_pins: Mutex<u32>,
    /// Page for the next main window: after unlocking, or once the old one is gone.
    next_page: Mutex<Option<String>>,
    reopen: AtomicBool,
}

impl Desktop {
    fn origin(&self) -> String {
        self.server.get().map(Handle::origin).unwrap_or_default()
    }

    fn enter_url(&self, page: &str) -> String {
        self.server.get().map(|s| s.enter_url(page)).unwrap_or_default()
    }

    fn prefs(&self) -> Prefs {
        self.prefs.lock().unwrap().clone()
    }

    fn is_ours(&self, url: &Url) -> bool {
        url.origin().ascii_serialization() == self.origin()
    }

    fn eval(&self, js: String) {
        if let Some(w) = self.app.get_webview_window("main") {
            let _ = w.eval(js);
        }
    }

    /// A link that leaves the app.
    fn follow(self: &Arc<Self>, url: &Url) {
        match url.scheme() {
            "mailto" => self.show(Some(&mailto_page(url.as_str()))),
            "http" | "https" | "tel" => self.open_url(url.as_str()),
            other => tracing::info!("ignored a {other}: link"),
        }
    }

    fn builder<'a>(self: &'a Arc<Self>, label: &str, url: &str) -> Result<WebviewWindowBuilder<'a, Wry, AppHandle>> {
        let (nav, new, down) = (self.clone(), self.clone(), self.clone());
        Ok(WebviewWindowBuilder::new(&self.app, label, WebviewUrl::External(url.parse()?))
            .title("PeltyMail")
            .initialization_script(format!(
                "window.__PELTYMAIL_DESKTOP__={};",
                serde_json::json!({"os": OS, "server": self.server.get().and_then(Handle::server), "private": self.keys.has_pin()})
            ))
            // the web view keeps its own copy of mails on disk, which the PIN does not cover;
            // `private` tells the page to keep it in our encrypted database instead
            .incognito(self.keys.has_pin())
            // mails are dragged onto folders and files into the editor by the page itself
            .disable_drag_drop_handler()
            .on_navigation(move |url| {
                if nav.is_ours(url) || matches!(url.scheme(), "about" | "blob" | "data") {
                    return true;
                }
                nav.follow(url);
                false
            })
            .on_new_window(move |url, _| {
                if new.is_ours(&url) {
                    new.preview(&url);
                } else {
                    new.follow(&url);
                }
                NewWindowResponse::Deny
            })
            .on_download(move |_, event| {
                match event {
                    DownloadEvent::Requested { url, destination } => {
                        let Ok(dir) = down.app.path().download_dir() else { return false };
                        let name = destination.file_name().map(PathBuf::from).unwrap_or_else(|| "download".into());
                        *destination = free_path(&dir, &name);
                        down.downloads.lock().unwrap().insert(url.to_string(), destination.clone());
                    }
                    DownloadEvent::Finished { url, success, .. } => {
                        let path = down.downloads.lock().unwrap().remove(url.as_str());
                        let name = path
                            .as_ref()
                            .and_then(|p| p.file_name())
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        if success {
                            *down.last_download.lock().unwrap() = path;
                        }
                        down.eval(format!(
                            "window.__pmDownloaded&&window.__pmDownloaded({},{success})",
                            serde_json::json!(name)
                        ));
                    }
                    _ => {}
                }
                true
            }))
    }

    fn label(&self, kind: &str) -> String {
        format!("{kind}-{}", self.windows.fetch_add(1, Ordering::Relaxed))
    }

    /// A picture or PDF, in a window of its own.
    fn preview(self: &Arc<Self>, url: &Url) {
        let page = match url.query() {
            Some(q) => format!("{}?{q}", url.path()),
            None => url.path().to_string(),
        };
        // signed in on its own, since private windows share no cookies
        let (me, url) = (self.clone(), self.enter_url(&page));
        self.on_main(move || {
            let label = me.label("preview");
            let made = me.builder(&label, &url).and_then(|b| Ok(b.inner_size(900.0, 760.0).build()?));
            if let Err(e) = made {
                tracing::warn!("cannot open the preview: {e:#}");
            }
        });
    }

    fn on_main(&self, f: impl FnOnce() + Send + 'static) {
        let _ = self.app.run_on_main_thread(f);
    }

    fn main_window(self: &Arc<Self>, page: &str, hidden: bool) -> Result<()> {
        let server = self.server.get().context("not started")?;
        self.builder("main", &server.enter_url(page))?
            .inner_size(1240.0, 820.0)
            .min_inner_size(360.0, 480.0)
            .visible(!hidden)
            .build()?;
        Ok(())
    }

    fn lock_window(self: &Arc<Self>) -> Result<()> {
        if let Some(w) = self.app.get_webview_window("lock") {
            w.show()?;
            w.set_focus()?;
            return Ok(());
        }
        WebviewWindowBuilder::new(&self.app, "lock", WebviewUrl::App("lock.html".into()))
            .title("PeltyMail")
            .initialization_script(format!("window.__PELTYMAIL_SIX_DIGITS__={};", self.keys.six_digits()))
            .inner_size(420.0, 520.0)
            .resizable(false)
            .maximizable(false)
            .center()
            .build()?;
        Ok(())
    }

    /// Hides everything behind the PIN. The key stays in memory, so mail keeps arriving.
    fn lock(self: &Arc<Self>) {
        let Some(server) = self.server.get().cloned() else { return };
        if !self.keys.has_pin() || self.locked.swap(true, Ordering::SeqCst) {
            return;
        }
        tauri::async_runtime::spawn(async move {
            if let Err(e) = server.sign_out_windows().await {
                tracing::warn!("cannot sign the windows out: {e:#}");
            }
        });
        let me = self.clone();
        self.on_main(move || {
            if let Err(e) = me.lock_window() {
                tracing::error!("cannot show the lock screen: {e:#}");
            }
            for (label, w) in me.app.webview_windows() {
                if label != "lock" {
                    let _ = w.destroy();
                }
            }
        });
    }

    /// Blocks for a moment.
    fn unlock(self: &Arc<Self>, pin: &str) -> Result<(), String> {
        let mut wrong = self.wrong_pins.lock().unwrap();
        if *wrong >= 5 {
            std::thread::sleep(Duration::from_secs(1 << (*wrong - 4).min(5)));
        }
        let start = std::time::Instant::now();
        let Some(key) = self.keys.open(pin).map_err(|e| format!("{e:#}"))? else {
            *wrong += 1;
            return Err("That PIN is not right".into());
        };
        *wrong = 0;
        if let Some(w) = self.app.get_webview_window("lock") {
            let _ = w.eval(format!("window.__decrypted?.({})", start.elapsed().as_millis()));
        }
        if self.server.get().is_none() {
            self.start_server(key).map_err(|e| format!("{e:#}"))?;
        }
        self.locked.store(false, Ordering::SeqCst);
        self.active();
        let me = self.clone();
        self.on_main(move || {
            let page = me.next_page.lock().unwrap().take().unwrap_or_else(|| "/".into());
            if let Err(e) = me.main_window(&page, false) {
                tracing::error!("cannot open the window: {e:#}");
                return;
            }
            me.tray_once();
            if let Some(w) = me.app.get_webview_window("lock") {
                let _ = w.destroy();
            }
        });
        Ok(())
    }

    fn active(&self) {
        *self.last_use.lock().unwrap() = SystemTime::now();
    }

    /// Replaces the main window. The new one opens when the old one is gone.
    fn reopen_on(self: &Arc<Self>, page: &str) {
        *self.next_page.lock().unwrap() = Some(page.to_string());
        self.reopen.store(true, Ordering::SeqCst);
        let me = self.clone();
        self.on_main(move || match me.app.get_webview_window("main") {
            Some(w) => {
                if me.keys.has_pin()
                    && let Err(e) = w.clear_all_browsing_data()
                {
                    tracing::warn!("cannot clear the web view's data: {e}");
                }
                let _ = w.destroy();
            }
            None => me.main_window_gone(),
        });
    }

    fn main_window_gone(self: &Arc<Self>) {
        if self.reopen.swap(false, Ordering::SeqCst) {
            let page = self.next_page.lock().unwrap().take().unwrap_or_else(|| "/".into());
            if let Err(e) = self.main_window(&page, false) {
                tracing::error!("cannot open the window: {e:#}");
                return;
            }
            self.show(None);
        }
    }

    fn start_server(self: &Arc<Self>, key: String) -> Result<()> {
        let options = Options {
            data_dir: self.app.path().app_data_dir()?,
            web_dir: self.app.path().resource_dir()?.join("web"),
            user_name: whoami::realname().unwrap_or_default(),
            secret_key: Some(key.clone()),
            shell: Arc::new(Bridge(self.clone())),
        };
        let server = tauri::async_runtime::block_on(peltymail::desktop::start(options))?;
        let _ = self.server.set(server);
        *self.key.lock().unwrap() = Some(key);
        Ok(())
    }

    fn tray_once(self: &Arc<Self>) {
        if self.checks.get().is_none()
            && let Err(e) = tray(self)
        {
            // some Linux desktops have none; the app still works
            tracing::warn!("no tray icon: {e:#}");
        }
    }

    fn sync_lock_item(&self) {
        if let Some(i) = self.lock_item.get() {
            let _ = i.set_enabled(self.keys.has_pin());
        }
    }

    fn sync_checks(&self, notifications: Option<bool>, autostart: Option<bool>) {
        if let Some((n, a)) = self.checks.get() {
            if let Some(on) = notifications {
                let _ = n.set_checked(on);
            }
            if let Some(on) = autostart {
                let _ = a.set_checked(on);
            }
        }
    }
}

/// What the server part may ask of us. A thin wrapper, because windows need an `Arc<Desktop>`.
struct Bridge(Arc<Desktop>);

impl Shell for Bridge {
    fn notify(&self, mut notice: Notice) {
        if self.0.locked.load(Ordering::SeqCst) {
            notice.hide_content();
        }
        notify::show(notice);
    }
    fn open_url(&self, url: &str) {
        self.0.open_url(url);
    }
    fn show(&self, path: Option<&str>) {
        self.0.show(path);
    }
    fn print(&self, path: &str) {
        let (me, url) = (self.0.clone(), self.0.enter_url(path));
        self.0.on_main(move || {
            let label = me.label("print");
            let made = me.builder(&label, &url).and_then(|b| {
                Ok(b.inner_size(820.0, 900.0)
                    .on_page_load(|w, p| {
                        if p.event() == PageLoadEvent::Finished
                            && let Err(e) = w.print()
                        {
                            tracing::warn!("cannot print: {e}");
                        }
                    })
                    .build()?)
            });
            if let Err(e) = made {
                tracing::warn!("cannot print: {e:#}");
            }
        });
    }
    fn badge(&self, count: u32) {
        let app = self.0.app.clone();
        let count = if self.0.prefs().badge { count } else { 0 };
        self.0.on_main(move || {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.set_badge_count((count > 0).then_some(count as i64));
            }
            if let Some(t) = app.tray_by_id("tray") {
                let _ = t.set_tooltip(Some(if count > 0 { format!("PeltyMail ({count} unread)") } else { "PeltyMail".into() }));
            }
        });
    }
    fn autostart(&self) -> bool {
        self.0.app.autolaunch().is_enabled().unwrap_or(false)
    }
    fn set_autostart(&self, on: bool) -> Result<(), String> {
        let auto = self.0.app.autolaunch();
        if on != self.autostart() {
            if on { auto.enable() } else { auto.disable() }.map_err(|e| e.to_string())?;
        }
        self.0.sync_checks(None, Some(on));
        Ok(())
    }
    fn notifications_changed(&self, on: bool) {
        self.0.sync_checks(Some(on), None);
    }
    fn reveal_download(&self) {
        if let Some(p) = self.0.last_download.lock().unwrap().clone()
            && let Err(e) = self.0.app.opener().reveal_item_in_dir(p)
        {
            tracing::warn!("cannot show the download: {e}");
        }
    }
    fn prefs(&self) -> Prefs {
        self.0.prefs()
    }
    fn save_prefs(&self, prefs: Prefs) -> Result<(), String> {
        let before = self.0.prefs().compose_shortcut;
        if prefs.compose_shortcut != before
            && let Err(e) = self.0.set_shortcut(&prefs.compose_shortcut)
        {
            tracing::warn!("cannot use the shortcut {}: {e:#}", prefs.compose_shortcut);
            let _ = self.0.set_shortcut(&before);
            return Err("Another program uses these keys, or your system does not allow this".into());
        }
        let text = serde_json::to_string_pretty(&prefs).map_err(|e| e.to_string())?;
        std::fs::write(&self.0.prefs_file, text).map_err(|e| e.to_string())?;
        if !prefs.badge {
            self.badge(0);
        }
        *self.0.prefs.lock().unwrap() = prefs;
        self.0.active();
        Ok(())
    }
    fn has_pin(&self) -> bool {
        self.0.keys.has_pin()
    }
    fn set_pin(&self, current: Option<&str>, new: Option<&str>, page: &str) -> Result<(), String> {
        let d = &self.0;
        // one at a time, and as slow to guess as on the lock screen
        let mut wrong = d.wrong_pins.lock().unwrap();
        if d.keys.has_pin() {
            if *wrong >= 5 {
                std::thread::sleep(Duration::from_secs(1 << (*wrong - 4).min(5)));
            }
            if d.keys.open(current.unwrap_or_default()).map_err(|e| format!("{e:#}"))?.is_none() {
                *wrong += 1;
                return Err("Your current PIN is not right".into());
            }
            *wrong = 0;
        }
        let had = d.keys.has_pin();
        let key = d.key.lock().unwrap().clone().ok_or("not started")?;
        match new {
            Some(pin) => d.keys.set_pin(pin, &key),
            None if had => d.keys.remove_pin(&key),
            None => return Ok(()),
        }
        .map_err(|e| format!("{e:#}"))?;
        d.active();
        d.sync_lock_item();
        if had != new.is_some() {
            // the window changes between keeping data on disk and not; let the answer through first
            let (d, page) = (d.clone(), page.to_string());
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(500));
                d.reopen_on(&page);
            });
        }
        Ok(())
    }
    fn lock(&self) {
        self.0.lock();
    }
    fn reopen(&self, page: &str) {
        let d = &self.0;
        if d.locked.load(Ordering::SeqCst) {
            // the window opens in the right place after the PIN
            return;
        }
        let me = d.clone();
        d.on_main(move || {
            for (label, w) in me.app.webview_windows() {
                if label != "main" && label != "lock" {
                    let _ = w.destroy();
                }
            }
        });
        d.reopen_on(page);
    }
    fn active(&self) {
        self.0.active();
    }
    fn mail_app(&self) -> Option<bool> {
        mailapp::is_default(&self.0.app)
    }
    fn make_mail_app(&self) -> Result<(), String> {
        mailapp::make_default(&self.0.app).map_err(|e| format!("{e:#}"))
    }
    fn updates(&self) -> serde_json::Value {
        serde_json::json!(self.0.updates.status())
    }
    fn check_updates(&self) {
        update::check(&self.0);
    }
    fn install_update(&self) -> Result<(), String> {
        update::install(&self.0).map_err(|e| e.to_string())
    }
}

impl Desktop {
    /// Someone clicked a notification or a button on it. Blocks until that is done.
    fn clicked(self: &Arc<Self>, click: Click) {
        // the click may be what started us
        for _ in 0..150 {
            if self.server.get().is_some() || self.keys.has_pin() {
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        let action = match click.button {
            Button::Open => return self.show_in(click.place, &click.url),
            Button::Reply(None) => return self.show_in(click.place, &format!("{}#reply", click.url)),
            Button::Reply(Some(text)) => MailAction::Reply(text),
            Button::Archive => MailAction::Archive,
            Button::Read => MailAction::Read,
        };
        match (self.server.get(), click.mail) {
            // the notification is from before it was locked
            (Some(server), Some(mail)) if !self.locked.load(Ordering::SeqCst) => {
                tauri::async_runtime::block_on(server.act(&mail, action));
            }
            _ => {
                let typed = match action {
                    MailAction::Reply(text) => {
                        let text: String = url::form_urlencoded::byte_serialize(text.as_bytes()).collect();
                        format!("#reply={}", text.replace('+', "%20"))
                    }
                    _ => String::new(),
                };
                self.show_in(click.place, &format!("{}{typed}", click.url));
            }
        }
    }

    /// Shows a page of the mailboxes on this computer or of the server. Blocks.
    fn show_in(self: &Arc<Self>, place: Place, page: &str) {
        let changed = self
            .server
            .get()
            .is_some_and(|s| tauri::async_runtime::block_on(s.look_at(place, page)));
        // while locked, the page waits for the PIN; otherwise a new window opens on it
        if !changed || self.locked.load(Ordering::SeqCst) {
            self.show(Some(page));
        }
    }

    /// Registers the keys that open a new message from any program.
    fn set_shortcut(self: &Arc<Self>, keys: &str) -> Result<()> {
        let shortcuts = self.app.global_shortcut();
        shortcuts.unregister_all()?;
        if !keys.is_empty() {
            let me = self.clone();
            shortcuts.on_shortcut(keys, move |_, _, e| {
                if e.state() == ShortcutState::Pressed {
                    me.show(Some("/?compose=1"));
                }
            })?;
        }
        Ok(())
    }

    fn open_url(&self, url: &str) {
        if let Err(e) = self.app.opener().open_url(url, None::<&str>) {
            tracing::warn!("cannot open the browser: {e}");
        }
    }

    fn show(self: &Arc<Self>, path: Option<&str>) {
        let app = self.app.clone();
        let path = path.map(str::to_string);
        let me = self.clone();
        self.on_main(move || {
            let Some(w) = app.get_webview_window("main") else {
                if me.keys.has_pin() {
                    if path.is_some() {
                        *me.next_page.lock().unwrap() = path;
                    }
                    if let Err(e) = me.lock_window() {
                        tracing::error!("cannot show the lock screen: {e:#}");
                    }
                }
                return;
            };
            #[cfg(target_os = "macos")]
            let _ = app.show();
            let _ = w.unminimize();
            let _ = w.show();
            let _ = w.set_focus();
            if let Some(p) = path {
                let p = serde_json::json!(p);
                let _ = w.eval(format!("window.__pmNavigate?window.__pmNavigate({p}):location.assign({p})"));
            }
        });
    }
}

fn mailto_page(link: &str) -> String {
    let q: String = url::form_urlencoded::byte_serialize(link.as_bytes()).collect();
    format!("/?mailto={q}")
}

/// `name` in `dir`, or "name (1).pdf" and so on when it is taken.
fn free_path(dir: &Path, name: &Path) -> PathBuf {
    let full = dir.join(name);
    if !full.exists() {
        return full;
    }
    let stem = name.file_stem().unwrap_or_default().to_string_lossy();
    let ext = name.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (1..)
        .map(|n| dir.join(format!("{stem} ({n}){ext}")))
        .find(|p| !p.exists())
        .unwrap_or(full)
}

fn tray(d: &Arc<Desktop>) -> Result<()> {
    let app = &d.app;
    let server = d.server.get().context("not started")?;
    let item = |id: &str, text: &str| MenuItem::with_id(app, id, text, true, None::<&str>);
    let label = match OS {
        "windows" => "Start with Windows",
        _ => "Open at login",
    };
    let on = tauri::async_runtime::block_on(server.notifications_on());
    let auto = app.autolaunch().is_enabled().unwrap_or(false);
    let notifications = CheckMenuItem::with_id(app, "notifications", "Notifications", true, on, None::<&str>)?;
    let autostart = CheckMenuItem::with_id(app, "autostart", label, true, auto, None::<&str>)?;
    let lock = MenuItem::with_id(app, "lock", "Lock", d.keys.has_pin(), None::<&str>)?;
    let update = item("update", "Check for updates")?;
    let line = || PredefinedMenuItem::separator(app);
    let menu = Menu::with_items(
        app,
        &[
            &item("open", "Open PeltyMail")?,
            &item("compose", "New message")?,
            &lock,
            &line()?,
            &notifications,
            &autostart,
            &update,
            &line()?,
            &item("quit", "Quit PeltyMail")?,
        ],
    )?;
    let _ = d.checks.set((notifications, autostart));
    let _ = d.lock_item.set(lock);
    let _ = d.update_item.set(update);
    d.sync_update_item();

    let icon = if cfg!(target_os = "macos") {
        tauri::include_image!("icons/tray-mac.png")
    } else {
        tauri::include_image!("icons/tray.png")
    };
    let me = d.clone();
    let click = d.clone();
    let mut builder = TrayIconBuilder::with_id("tray")
        .tooltip("PeltyMail")
        .menu(&menu)
        .on_menu_event(move |app, e| match e.id().as_ref() {
            "open" => me.show(None),
            "compose" => me.show(Some("/?compose=1")),
            "notifications" => {
                let me = me.clone();
                tauri::async_runtime::spawn(async move {
                    let Some(s) = me.server.get() else { return };
                    let on = !s.notifications_on().await;
                    if s.set_notifications(on).await.is_ok() {
                        me.sync_checks(Some(on), None);
                    }
                });
            }
            "autostart" => {
                let bridge = Bridge(me.clone());
                let on = !bridge.autostart();
                if let Err(e) = bridge.set_autostart(on) {
                    tracing::warn!("start at login: {e}");
                    me.sync_checks(None, Some(!on));
                }
            }
            "lock" => me.lock(),
            "update" => me.update_item_clicked(),
            "quit" => app.exit(0),
            _ => {}
        });
    builder = if cfg!(target_os = "macos") { builder.icon_templated(icon) } else { builder.icon(icon) };
    // elsewhere a click on the icon opens the menu
    if cfg!(windows) {
        builder = builder.show_menu_on_left_click(false).on_tray_icon_event(move |_, e| {
            use tauri::tray::{MouseButton, MouseButtonState, TrayIconEvent};
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                click.show(None);
            }
        });
    }
    builder.build(app)?;
    Ok(())
}

fn start(d: &Arc<Desktop>) -> Result<()> {
    let app = &d.app;
    d.keys.erase_if_asked()?;
    let updated = std::fs::remove_file(&d.restart_file).is_ok();
    update::watch(d);

    let click = d.clone();
    notify::init(Arc::new(move |c| {
        // the system waits for our answer
        let me = click.clone();
        std::thread::spawn(move || me.clicked(c));
    }));

    let links = app.deep_link().get_current().ok().flatten().unwrap_or_default();
    let page = links.first().map(|u| mailto_page(u.as_str()));
    let opened = d.clone();
    app.deep_link().on_open_url(move |e| {
        for url in e.urls() {
            opened.follow(&url);
        }
    });
    let keys = d.prefs().compose_shortcut;
    if let Err(e) = d.set_shortcut(&keys) {
        tracing::warn!("cannot use the shortcut {keys}: {e:#}");
    }
    let idle = d.clone();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_secs(10));
            let after = idle.prefs().lock_after as u64 * 60;
            let unused = idle.last_use.lock().unwrap().elapsed().unwrap_or_default();
            if after > 0 && unused.as_secs() >= after {
                idle.lock();
            }
        }
    });

    if d.keys.has_pin() {
        // also when started at login: without the PIN there is no mail and no notification
        *d.next_page.lock().unwrap() = page;
        return d.lock_window();
    }
    d.start_server(d.keys.load()?)?;
    let hidden = !updated && d.prefs().start_hidden && std::env::args().any(|a| a == HIDDEN);
    d.main_window(page.as_deref().unwrap_or("/"), hidden)?;
    d.tray_once();
    Ok(())
}

#[tauri::command]
async fn unlock(window: tauri::WebviewWindow, d: tauri::State<'_, Arc<Desktop>>, pin: String) -> Result<(), String> {
    if window.label() != "lock" {
        return Err("not allowed".into());
    }
    let d = d.inner().clone();
    tauri::async_runtime::spawn_blocking(move || d.unlock(&pin)).await.map_err(|e| e.to_string())?
}

/// "Forgot your PIN": files are in use now, so they are removed on the way up again.
#[tauri::command]
fn erase(window: tauri::WebviewWindow, d: tauri::State<'_, Arc<Desktop>>) -> Result<(), String> {
    if window.label() != "lock" {
        return Err("not allowed".into());
    }
    d.keys.erase_on_next_start().map_err(|e| format!("{e:#}"))?;
    d.app.restart()
}

/// macOS slows hidden apps down until they miss mail; this says we are doing something.
#[cfg(target_os = "macos")]
fn stay_awake() {
    use objc2_foundation::{NSActivityOptions, NSProcessInfo, NSString};
    let token = NSProcessInfo::processInfo().beginActivityWithOptions_reason(
        NSActivityOptions::UserInitiatedAllowingIdleSystemSleep,
        &NSString::from_str("Waiting for new mail"),
    );
    std::mem::forget(token);
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "peltymail=info,peltymail_desktop=info,warn".into()),
        )
        .init();

    let running: Arc<OnceLock<Arc<Desktop>>> = Arc::default();
    let second = running.clone();
    let app = tauri::Builder::default()
        // must be the first plugin; mailto: links of a second start arrive through deep-link
        .plugin(tauri_plugin_single_instance::init(move |_, _, _| {
            if let Some(d) = second.get() {
                d.show(None);
            }
        }))
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec![HIDDEN]),
        ))
        .plugin(
            tauri_plugin_window_state::Builder::default()
                .with_state_flags(
                    tauri_plugin_window_state::StateFlags::all() - tauri_plugin_window_state::StateFlags::VISIBLE,
                )
                .with_filter(|label| label == "main")
                .build(),
        )
        .on_window_event(|w, e| {
            let Some(d) = w.try_state::<Arc<Desktop>>() else { return };
            match (w.label(), e) {
                // closing the window keeps the app, so that mail still arrives
                ("main" | "lock", tauri::WindowEvent::CloseRequested { api, .. }) => {
                    api.prevent_close();
                    if d.server.get().is_some() && d.prefs().keep_running {
                        let _ = w.hide();
                    } else {
                        w.app_handle().exit(0);
                    }
                }
                ("main", tauri::WindowEvent::Destroyed) => {
                    // its label is free only after this event
                    let me = d.inner().clone();
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_millis(100));
                        let d = me.clone();
                        me.on_main(move || d.main_window_gone());
                    });
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![unlock, erase])
        .setup(move |app| {
            #[cfg(target_os = "macos")]
            stay_awake();
            let data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data_dir)?;
            #[cfg(debug_assertions)]
            if let Err(e) = copy::installed(&data_dir, &app.config().identifier) {
                eprintln!("\nNothing was copied: {e:#}\n");
                std::process::exit(1);
            }
            let prefs_file = data_dir.join("desktop.json");
            let prefs = std::fs::read_to_string(&prefs_file)
                .ok()
                .and_then(|t| serde_json::from_str(&t).ok())
                .unwrap_or_default();
            let d = Arc::new(Desktop {
                app: app.handle().clone(),
                server: OnceLock::new(),
                checks: OnceLock::new(),
                downloads: Mutex::default(),
                last_download: Mutex::default(),
                windows: AtomicUsize::new(0),
                lock_item: OnceLock::new(),
                update_item: OnceLock::new(),
                updates: Default::default(),
                restart_file: data_dir.join("updated"),
                keys: Keys::new(&data_dir, &app.config().identifier),
                key: Mutex::default(),
                prefs: Mutex::new(prefs),
                prefs_file,
                locked: AtomicBool::new(false),
                last_use: Mutex::new(SystemTime::now()),
                wrong_pins: Mutex::default(),
                next_page: Mutex::default(),
                reopen: AtomicBool::new(false),
            });
            app.manage(d.clone());
            let _ = running.set(d.clone());
            if let Err(e) = start(&d) {
                tracing::error!("cannot start: {e:#}");
                WebviewWindowBuilder::new(app, "error", WebviewUrl::App("index.html".into()))
                    .title("PeltyMail")
                    .inner_size(560.0, 320.0)
                    .initialization_script(format!(
                        "window.__PELTYMAIL_ERROR__={};",
                        serde_json::json!(format!("{e:#}"))
                    ))
                    .build()?;
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("cannot start PeltyMail");

    app.run(|app, event| {
        match event {
            #[cfg(target_os = "macos")]
            RunEvent::Reopen { .. } => {
                if let Some(d) = app.try_state::<Arc<Desktop>>() {
                    d.show(None);
                }
            }
            // between two windows (locking, unlocking) there may be none for a moment
            RunEvent::ExitRequested { code: None, api, .. } => {
                if app.try_state::<Arc<Desktop>>().is_some_and(|d| d.server.get().is_some()) {
                    api.prevent_exit();
                }
            }
            _ => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downloads_never_overwrite() {
        let dir = std::env::temp_dir().join(format!("pm-dl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(free_path(&dir, Path::new("a.pdf")), dir.join("a.pdf"));
        std::fs::write(dir.join("a.pdf"), "").unwrap();
        std::fs::write(dir.join("a (1).pdf"), "").unwrap();
        assert_eq!(free_path(&dir, Path::new("a.pdf")), dir.join("a (2).pdf"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn mailto_links_become_a_page() {
        assert_eq!(mailto_page("mailto:a@b.test?subject=x&y"), "/?mailto=mailto%3Aa%40b.test%3Fsubject%3Dx%26y");
    }
}
