//! Notifications of the operating system. Clicking one calls `on_click` with its page.

use peltymail::desktop::Notice;

pub type OnClick = std::sync::Arc<dyn Fn(String) + Send + Sync>;

#[cfg(target_os = "macos")]
mod imp {
    use std::sync::OnceLock;

    use block2::{DynBlock, RcBlock};
    use objc2::{
        define_class, msg_send,
        rc::Retained,
        runtime::{Bool, ProtocolObject},
        AnyThread,
    };
    use objc2_foundation::{NSBundle, NSError, NSObject, NSObjectProtocol, NSString};
    use objc2_user_notifications::*;

    use super::{Notice, OnClick};

    static CLICK: OnceLock<OnClick> = OnceLock::new();

    define_class!(
        #[unsafe(super(NSObject))]
        #[name = "PeltyMailNotifications"]
        struct Delegate;

        unsafe impl NSObjectProtocol for Delegate {}

        unsafe impl UNUserNotificationCenterDelegate for Delegate {
            // show them while the app is in front, too
            #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
            fn will_present(
                &self,
                _center: &UNUserNotificationCenter,
                _notification: &UNNotification,
                done: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
            ) {
                done.call((UNNotificationPresentationOptions::Banner
                    | UNNotificationPresentationOptions::List
                    | UNNotificationPresentationOptions::Sound,));
            }

            #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
            fn did_receive(
                &self,
                _center: &UNUserNotificationCenter,
                response: &UNNotificationResponse,
                done: &DynBlock<dyn Fn()>,
            ) {
                let id = response.notification().request().identifier().to_string();
                if let (Some(click), Some((_, url))) = (CLICK.get(), id.split_once('\n')) {
                    click(url.to_string());
                }
                done.call(());
            }
        }
    );

    /// The notification center only exists for an installed app, not for a bare binary.
    fn center() -> Option<Retained<UNUserNotificationCenter>> {
        NSBundle::mainBundle().bundleIdentifier()?;
        Some(UNUserNotificationCenter::currentNotificationCenter())
    }

    pub fn init(click: OnClick) {
        let _ = CLICK.set(click);
        let Some(center) = center() else { return };
        let delegate: Retained<Delegate> = unsafe { msg_send![Delegate::alloc(), init] };
        center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        // the center does not keep it alive
        std::mem::forget(delegate);
        let answer = RcBlock::new(|ok: Bool, err: *mut NSError| {
            let why = unsafe { err.as_ref() }.map(|e| e.localizedDescription().to_string());
            tracing::info!("notifications allowed: {} {}", ok.as_bool(), why.unwrap_or_default());
        });
        center.requestAuthorizationWithOptions_completionHandler(
            UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound | UNAuthorizationOptions::Badge,
            &answer,
        );
    }

    pub fn show(n: Notice) {
        let Some(center) = center() else {
            tracing::info!("notification (not running as an app): {}", n.title);
            return;
        };
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(&n.title));
        content.setBody(&NSString::from_str(&n.body));
        if n.sound {
            content.setSound(Some(&UNNotificationSound::defaultSound()));
        }
        // the page travels in the identifier, so a click still works after a restart
        let id = NSString::from_str(&format!("{}\n{}", n.tag, n.url));
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(&id, &content, None);
        let done = RcBlock::new(|err: *mut NSError| {
            if let Some(e) = unsafe { err.as_ref() } {
                tracing::warn!("notification not shown: {}", e.localizedDescription());
            }
        });
        center.addNotificationRequest_withCompletionHandler(&request, Some(&done));
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use std::{collections::HashMap, sync::{Mutex, OnceLock}};

    use notify_rust::{Hint, Notification};

    use super::{Notice, OnClick};

    static CLICK: OnceLock<OnClick> = OnceLock::new();
    /// Tag → id, to replace an older notification about the same thing.
    static IDS: Mutex<Option<HashMap<String, u32>>> = Mutex::new(None);

    pub fn init(click: OnClick) {
        let _ = CLICK.set(click);
    }

    pub fn show(n: Notice) {
        // the desktop may read the text as markup
        let body = n.body.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        // waiting for the click blocks, so every notification gets a small thread
        std::thread::spawn(move || {
            let mut note = Notification::new();
            note.appname("PeltyMail")
                .summary(&n.title)
                .body(&body)
                .icon("peltymail-desktop")
                .hint(Hint::DesktopEntry("PeltyMail".into()))
                .hint(Hint::Category("email.arrived".into()))
                .action("default", "Open");
            note.hint(if n.sound { Hint::SoundName("message-new-email".into()) } else { Hint::SuppressSound(true) });
            if let Some(id) = IDS.lock().unwrap().get_or_insert_default().get(&n.tag) {
                note.id(*id);
            }
            match note.show() {
                Ok(shown) => {
                    let id = shown.id();
                    IDS.lock().unwrap().get_or_insert_default().insert(n.tag.clone(), id);
                    shown.wait_for_action(|action| {
                        if action == "default"
                            && let Some(click) = CLICK.get()
                        {
                            click(n.url.clone());
                        }
                    });
                    let mut ids = IDS.lock().unwrap();
                    let ids = ids.get_or_insert_default();
                    if ids.get(&n.tag) == Some(&id) {
                        ids.remove(&n.tag);
                    }
                }
                Err(e) => tracing::warn!("notification not shown: {e}"),
            }
        });
    }
}

#[cfg(windows)]
mod imp {
    use std::sync::OnceLock;

    use tauri_winrt_notification::{Sound, Toast};

    use super::{Notice, OnClick};

    static CLICK: OnceLock<OnClick> = OnceLock::new();
    /// Set on the start menu entry by the installer; Windows shows nothing for unknown ids.
    const APP_ID: &str = "org.mythicalsystems.peltymail";

    pub fn init(click: OnClick) {
        let _ = CLICK.set(click);
    }

    pub fn show(n: Notice) {
        let app = if cfg!(debug_assertions) { Toast::POWERSHELL_APP_ID } else { APP_ID };
        let url = n.url;
        let shown = Toast::new(app)
            .title(&n.title)
            .text1(&n.body)
            .sound(n.sound.then_some(Sound::Mail))
            .on_activated(move |_| {
                if let Some(click) = CLICK.get() {
                    click(url.clone());
                }
                Ok(())
            })
            .show();
        if let Err(e) = shown {
            tracing::warn!("notification not shown: {e}");
        }
    }
}

pub use imp::{init, show};
