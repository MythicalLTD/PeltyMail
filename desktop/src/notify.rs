//! Notifications of the operating system. Clicking one, or a button on it, calls `on_click`.

use peltymail::desktop::{MailRef, Notice, Place};

pub enum Button {
    /// The notification itself.
    Open,
    /// With the text, where the system lets people type into a notification.
    Reply(Option<String>),
    Archive,
    Read,
}

pub struct Click {
    pub url: String,
    pub place: Place,
    /// Always there for the buttons.
    pub mail: Option<MailRef>,
    pub button: Button,
}

pub type OnClick = std::sync::Arc<dyn Fn(Click) + Send + Sync>;

/// Ids of the buttons, in the order they are shown.
const BUTTONS: [(&str, &str); 3] = [("reply", "Reply"), ("archive", "Archive"), ("read", "Mark as read")];

fn button(id: &str, text: Option<String>) -> Option<Button> {
    match id {
        "reply" => Some(Button::Reply(text.filter(|t| !t.trim().is_empty()))),
        "archive" => Some(Button::Archive),
        "read" => Some(Button::Read),
        _ => None,
    }
}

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
    use objc2_foundation::{NSArray, NSBundle, NSError, NSObject, NSObjectProtocol, NSSet, NSString};
    use objc2_user_notifications::*;

    use super::{BUTTONS, Button, Click, Notice, OnClick, Place, button};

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
                let mut parts = id.splitn(4, '\n').skip(1);
                let action = response.actionIdentifier().to_string();
                let text = response.downcast_ref::<UNTextInputNotificationResponse>().map(|r| r.userText().to_string());
                if let (Some(click), Some(url)) = (CLICK.get(), parts.next()) {
                    let place = match parts.next() {
                        Some("here") => Place::Here,
                        Some("server") => Place::Server,
                        _ => Place::Any,
                    };
                    let mail = parts.next().and_then(|m| serde_json::from_str(m).ok());
                    let button = button(&action, text).filter(|_| mail.is_some()).unwrap_or(Button::Open);
                    click(Click { url: url.to_string(), place, mail, button });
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
        center.setNotificationCategories(&NSSet::from_retained_slice(&[mail_category()]));
        let answer = RcBlock::new(|ok: Bool, err: *mut NSError| {
            let why = unsafe { err.as_ref() }.map(|e| e.localizedDescription().to_string());
            tracing::info!("notifications allowed: {} {}", ok.as_bool(), why.unwrap_or_default());
        });
        center.requestAuthorizationWithOptions_completionHandler(
            UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound | UNAuthorizationOptions::Badge,
            &answer,
        );
    }

    /// The buttons of a notification about a mail.
    fn mail_category() -> Retained<UNNotificationCategory> {
        // not from a locked screen
        let options = UNNotificationActionOptions::AuthenticationRequired;
        let actions = BUTTONS.map(|(id, title)| {
            let (id, title) = (NSString::from_str(id), NSString::from_str(title));
            if id.to_string() == "reply" {
                UNTextInputNotificationAction::actionWithIdentifier_title_options_textInputButtonTitle_textInputPlaceholder(
                    &id,
                    &title,
                    options,
                    &NSString::from_str("Send"),
                    &NSString::from_str("Write a reply"),
                )
                .into_super()
            } else {
                UNNotificationAction::actionWithIdentifier_title_options(&id, &title, options)
            }
        });
        UNNotificationCategory::categoryWithIdentifier_actions_intentIdentifiers_options(
            &NSString::from_str("mail"),
            &NSArray::from_retained_slice(&actions),
            &NSArray::new(),
            UNNotificationCategoryOptions::empty(),
        )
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
        // page, place and mail travel in the identifier, so a click still works after a restart
        let place = match n.place {
            Place::Any => "any",
            Place::Here => "here",
            Place::Server => "server",
        };
        let mut id = format!("{}\n{}\n{place}", n.tag, n.url);
        if let Some(mail) = n.mail.as_ref().and_then(|m| serde_json::to_string(m).ok()) {
            content.setCategoryIdentifier(&NSString::from_str("mail"));
            id.push_str(&format!("\n{mail}"));
        }
        let id = NSString::from_str(&id);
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

    use super::{BUTTONS, Button, Click, Notice, OnClick, button};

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
            if n.mail.is_some() {
                for (id, title) in BUTTONS {
                    note.action(id, title);
                }
            }
            note.hint(if n.sound { Hint::SoundName("message-new-email".into()) } else { Hint::SuppressSound(true) });
            if let Some(id) = IDS.lock().unwrap().get_or_insert_default().get(&n.tag) {
                note.id(*id);
            }
            match note.show() {
                Ok(shown) => {
                    let id = shown.id();
                    IDS.lock().unwrap().get_or_insert_default().insert(n.tag.clone(), id);
                    shown.wait_for_action(|action| {
                        let button = if action == "default" { Some(Button::Open) } else { button(action, None) };
                        if let (Some(click), Some(button)) = (CLICK.get(), button) {
                            click(Click { url: n.url.clone(), place: n.place, mail: n.mail.clone(), button });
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
    use std::{fmt::Write, sync::OnceLock};

    use windows::{
        Data::Xml::Dom::XmlDocument,
        Foundation::{IPropertyValue, TypedEventHandler},
        UI::Notifications::{ToastActivatedEventArgs, ToastNotification, ToastNotificationManager},
        core::{HSTRING, IInspectable, Interface, Result},
    };

    use super::{BUTTONS, Button, Click, Notice, OnClick, button};

    static CLICK: OnceLock<OnClick> = OnceLock::new();
    /// Set on the start menu entry by the installer; Windows shows nothing for unknown ids.
    const APP_ID: &str = "org.mythicalsystems.peltymail";
    /// PowerShell's, to see something without installing.
    const DEBUG_APP_ID: &str =
        "{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\\WindowsPowerShell\\v1.0\\powershell.exe";

    pub fn init(click: OnClick) {
        let _ = CLICK.set(click);
    }

    pub fn show(n: Notice) {
        if let Err(e) = toast(n) {
            tracing::warn!("notification not shown: {e}");
        }
    }

    /// Characters XML does not allow at all would make Windows refuse the whole notification.
    fn escape(text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        for c in text.chars() {
            match c {
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                '"' => out.push_str("&quot;"),
                '\'' => out.push_str("&apos;"),
                '\n' | '\t' => out.push(c),
                c if c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}') => {}
                c => out.push(c),
            }
        }
        out
    }

    fn toast(n: Notice) -> Result<()> {
        let mut xml = format!(
            r#"<toast><visual><binding template="ToastGeneric"><text>{}</text><text>{}</text></binding></visual>"#,
            escape(&n.title),
            escape(&n.body)
        );
        xml.push_str(if n.sound { r#"<audio src="ms-winsoundevent:Notification.Mail"/>"# } else { r#"<audio silent="true"/>"# });
        if n.mail.is_some() {
            xml.push_str(r#"<actions><input id="text" type="text" placeHolderContent="Write a reply"/>"#);
            for (id, title) in BUTTONS {
                // next to the text field
                let place = if id == "reply" { r#" hint-inputId="text""# } else { "" };
                let _ = write!(xml, r#"<action content="{title}" arguments="{id}"{place}/>"#);
            }
            xml.push_str("</actions>");
        }
        xml.push_str("</toast>");

        let doc = XmlDocument::new()?;
        doc.LoadXml(&HSTRING::from(xml))?;
        let toast = ToastNotification::CreateToastNotification(&doc)?;
        // a newer one with the same tag replaces it
        toast.SetTag(&HSTRING::from(n.tag.chars().take(64).collect::<String>()))?;
        let (url, place, mail) = (n.url, n.place, n.mail);
        toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(move |_, args| {
            let args = args.as_ref().and_then(|a| a.cast::<ToastActivatedEventArgs>().ok());
            let id = args.as_ref().and_then(|a| a.Arguments().ok()).unwrap_or_default().to_string();
            let button = button(&id, args.as_ref().and_then(typed)).unwrap_or(Button::Open);
            if let Some(click) = CLICK.get() {
                click(Click { url: url.clone(), place, mail: mail.clone(), button });
            }
            Ok(())
        }))?;
        let app = if cfg!(debug_assertions) { DEBUG_APP_ID } else { APP_ID };
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(app))?.Show(&toast)
    }

    fn typed(args: &ToastActivatedEventArgs) -> Option<String> {
        let value = args.UserInput().ok()?.Lookup(&HSTRING::from("text")).ok()?;
        Some(value.cast::<IPropertyValue>().ok()?.GetString().ok()?.to_string())
    }
}

pub use imp::{init, show};
