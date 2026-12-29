//! Decides which notifications the desktop app shows, and when: quiet hours, important people,
//! and one summary instead of a pile after the computer was asleep.

use std::{
    collections::{BTreeMap, HashSet, VecDeque},
    time::Duration,
};

use chrono::{Datelike, Local, Timelike, Utc, Weekday};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::{
    sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
    time::Instant,
};

use crate::{
    desktop::{self, Native, Notice, Place, Prefs},
    entities::{MessageIndex, message_index},
    error::AppResult,
    state::AppState,
};

/// How far the server's notifications were seen, see [`crate::events::Notices`].
pub const SEEN_KEY: &str = "desktop_notices_seen";
const IMPORTANT_KEY: &str = "desktop_important";
/// More mails than this at once become one notification.
const SEPARATE: usize = 3;
const MAX_HELD: usize = 300;

pub enum Msg {
    Show(Value),
    /// We were away: whatever arrives in the next moments arrived meanwhile.
    CatchUp,
    /// Another server or none: what came from the last one does not count.
    Reset,
}

pub type Sender = UnboundedSender<Msg>;

pub fn channel() -> (Sender, UnboundedReceiver<Msg>) {
    unbounded_channel()
}

/// Where a mail is, for the buttons of its notification.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MailRef {
    pub account_id: i32,
    pub folder: String,
    pub uid: u32,
    /// The server the mail is on; none for the mailboxes on this computer.
    #[serde(default)]
    pub server: Option<String>,
}

fn is_mail(v: &Value) -> bool {
    v["from"].is_string()
}

// ------------------------------------------------------------------ rules

pub(crate) fn is_quiet(p: &Prefs, day: Weekday, minute: u16) -> bool {
    if p.quiet_weekend && matches!(day, Weekday::Sat | Weekday::Sun) {
        return true;
    }
    let (from, to) = (p.quiet_from, p.quiet_to);
    p.quiet && if from <= to { (from..to).contains(&minute) } else { minute >= from || minute < to }
}

fn quiet_now(p: &Prefs) -> bool {
    let now = Local::now();
    is_quiet(p, now.weekday(), (now.hour() * 60 + now.minute()) as u16)
}

/// `list` has addresses and `@domains`, in lower case.
fn is_important(list: &[String], from: &str) -> bool {
    let from = from.trim().to_lowercase();
    list.iter().any(|a| if a.starts_with('@') { from.ends_with(a.as_str()) } else { *a == from })
}

pub async fn important(state: &AppState) -> Vec<String> {
    let stored = state.get_setting(IMPORTANT_KEY).await.unwrap_or_default();
    serde_json::from_str(&stored).unwrap_or_default()
}

/// Takes "Ana <ana@example.org>", "ana@example.org" and "@example.org".
pub async fn set_important(state: &AppState, list: &[String]) -> Result<(), String> {
    let mut out: Vec<String> = Vec::new();
    for text in list {
        let a = text.rsplit_once('<').map_or(text.as_str(), |(_, a)| a);
        let a = a.trim().trim_end_matches('>').trim().trim_start_matches('*').to_lowercase();
        let ok = a.rsplit_once('@').is_some_and(|(_, d)| !d.is_empty()) && !a.contains(char::is_whitespace);
        if !ok {
            return Err(format!("\"{}\" is not an email address", text.trim()));
        }
        if !out.contains(&a) {
            out.push(a);
        }
    }
    let text = serde_json::to_string(&out).map_err(|e| e.to_string())?;
    state.set_setting(IMPORTANT_KEY, &text).await.map_err(|e| e.to_string())
}

#[derive(PartialEq, Debug)]
enum Fate {
    Drop,
    /// Until the quiet hours end.
    Hold,
    /// With others that arrive at the same time.
    Gather,
    Now,
}

fn fate(p: &Prefs, important: &[String], quiet: bool, v: &Value) -> Fate {
    if v["tag"] == "pm-test" {
        return Fate::Now;
    }
    let mail = is_mail(v);
    let vip = mail && is_important(important, v["from"].as_str().unwrap_or_default());
    if mail && p.only_important && !vip {
        Fate::Drop
    } else if quiet && !(vip && p.quiet_important) {
        Fate::Hold
    } else if mail {
        Fate::Gather
    } else {
        Fate::Now
    }
}

// ------------------------------------------------------------------ the task

struct Desk {
    state: AppState,
    shell: Native,
    waiting: Vec<Value>,
    first: Option<Instant>,
    flush_at: Option<Instant>,
    held: VecDeque<Value>,
    catching_up: Option<Instant>,
    seen: i64,
    saved: i64,
    /// The last mails, with where they were announced from.
    recent: VecDeque<(String, bool)>,
}

pub fn spawn(state: AppState, shell: Native, mut rx: UnboundedReceiver<Msg>) {
    let mut desk = Desk {
        state,
        shell,
        waiting: vec![],
        first: None,
        flush_at: None,
        held: VecDeque::new(),
        catching_up: None,
        seen: 0,
        saved: 0,
        recent: VecDeque::new(),
    };
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(20));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            let flush_at = desk.flush_at;
            tokio::select! {
                msg = rx.recv() => match msg {
                    Some(m) => desk.take(m).await,
                    None => return,
                },
                _ = async { tokio::time::sleep_until(flush_at.unwrap()).await }, if flush_at.is_some() => {
                    desk.flush_at = None;
                    desk.first = None;
                    let list = std::mem::take(&mut desk.waiting);
                    desk.show(list).await;
                }
                _ = tick.tick() => desk.quiet_over().await,
            }
            desk.save().await;
        }
    });
}

impl Desk {
    async fn take(&mut self, msg: Msg) {
        let v = match msg {
            Msg::Show(v) => v,
            Msg::CatchUp => {
                self.catching_up = Some(Instant::now() + Duration::from_secs(60));
                return;
            }
            Msg::Reset => {
                self.waiting.retain(|v| !v["server"].is_string());
                self.held.retain(|v| !v["server"].is_string());
                (self.seen, self.saved) = (0, 0);
                let _ = self.state.delete_setting(SEEN_KEY).await;
                return;
            }
        };
        self.seen = self.seen.max(v["seq"].as_i64().unwrap_or(0));
        if !v["title"].is_string() || !desktop::notifications_on(&self.state.db).await {
            return;
        }
        if self.is_twin(&v) {
            return;
        }
        let p = self.shell.prefs();
        match fate(&p, &important(&self.state).await, quiet_now(&p), &v) {
            Fate::Drop => {}
            Fate::Hold => {
                if self.held.len() == MAX_HELD {
                    self.held.pop_front();
                }
                self.held.push_back(v);
            }
            Fate::Now => self.one(&v),
            Fate::Gather => {
                let now = Instant::now();
                // accounts reconnect one after the other
                let away = self.catching_up.is_some_and(|t| t > now);
                let wait = Duration::from_millis(if away { 5000 } else { 800 });
                let limit = *self.first.get_or_insert(now) + Duration::from_secs(15);
                self.flush_at = Some((now + wait).min(limit));
                self.waiting.push(v);
            }
        }
    }

    /// The same mailbox may be both on this computer and on the server: tell each mail once.
    fn is_twin(&mut self, v: &Value) -> bool {
        if !is_mail(v) {
            return false;
        }
        let key = format!("{}\n{}\n{}", v["from"], v["to"], v["body"]);
        let server = v["server"].is_string();
        if let Some(i) = self.recent.iter().position(|(k, s)| *k == key && *s != server) {
            self.recent.remove(i);
            return true;
        }
        self.recent.push_back((key, server));
        if self.recent.len() > MAX_HELD {
            self.recent.pop_front();
        }
        false
    }

    async fn quiet_over(&mut self) {
        if self.held.is_empty() || quiet_now(&self.shell.prefs()) {
            return;
        }
        let mut list: Vec<Value> = std::mem::take(&mut self.held).into();
        if desktop::notifications_on(&self.state.db).await {
            for v in &mut list {
                v["missed"] = true.into();
            }
            self.show(list).await;
        }
    }

    async fn show(&self, list: Vec<Value>) {
        let list = self.still_new(list).await;
        let (mails, rest): (Vec<_>, Vec<_>) = list.into_iter().partition(is_mail);
        for v in &rest {
            self.one(v);
        }
        if mails.len() > SEPARATE {
            self.display(summary(&mails));
        } else {
            for v in &mails {
                self.one(v);
            }
        }
    }

    /// Without what was read or moved on another device while we were not looking.
    async fn still_new(&self, list: Vec<Value>) -> Vec<Value> {
        let asked: Vec<usize> =
            (0..list.len()).filter(|i| list[*i]["missed"] == true && list[*i]["mail"].is_object()).collect();
        if asked.is_empty() {
            return list;
        }
        let mut gone = HashSet::new();
        for server in [true, false] {
            let part: Vec<usize> =
                asked.iter().copied().filter(|i| list[*i]["server"].is_string() == server).collect();
            if !part.is_empty() {
                gone.extend(self.gone(&list, part, server).await);
            }
        }
        list.into_iter().enumerate().filter(|(i, _)| !gone.contains(i)).map(|(_, v)| v).collect()
    }

    async fn gone(&self, list: &[Value], asked: Vec<usize>, server: bool) -> Vec<usize> {
        let ask: Vec<Check> = asked
            .iter()
            .filter_map(|i| {
                let mut c = list[*i]["mail"].clone();
                c["at"] = list[*i]["at"].clone();
                serde_json::from_value(c).ok()
            })
            .collect();
        if ask.len() != asked.len() {
            return vec![];
        }
        let answer = match self.state.remote.link().filter(|_| server) {
            Some(link) => link.still_new(&ask).await.map_err(|e| format!("{e:#}")),
            None => still_new(&self.state, None, &ask).await.map_err(|e| e.to_string()),
        };
        let fresh = match answer {
            Ok(a) if a.len() == asked.len() => a,
            Ok(_) => return vec![],
            Err(e) => {
                tracing::info!("cannot tell which mails are still new: {e}");
                return vec![];
            }
        };
        asked.into_iter().zip(fresh).filter(|(_, new)| !new).map(|(i, _)| i).collect()
    }

    fn one(&self, v: &Value) {
        let mut n = desktop::notice(v);
        n.mail = serde_json::from_value::<MailRef>(v["mail"].clone())
            .ok()
            .map(|m| MailRef { server: v["server"].as_str().map(str::to_string), ..m });
        self.display(n);
    }

    fn display(&self, mut n: Notice) {
        let prefs = self.shell.prefs();
        n.sound = prefs.sound;
        if !prefs.preview {
            n.hide_content();
        }
        self.shell.notify(n);
    }

    /// Only once nothing waits any more: what is lost on exit comes again from the server.
    async fn save(&mut self) {
        if self.seen > self.saved && self.held.is_empty() && self.waiting.is_empty() {
            self.saved = self.seen;
            if let Err(e) = self.state.set_setting(SEEN_KEY, &self.seen.to_string()).await {
                tracing::warn!("cannot remember the last notification: {e}");
            }
        }
    }
}

fn summary(mails: &[Value]) -> Notice {
    // each notification of a batch says how many more there were than anyone looked at
    let mut more: BTreeMap<String, u64> = BTreeMap::new();
    let mut people: Vec<&str> = vec![];
    let mut accounts = HashSet::new();
    let mut places = HashSet::new();
    for v in mails {
        let account = v["mail"]["account_id"].as_i64();
        accounts.insert(account);
        places.insert(v["server"].is_string());
        let m = more.entry(v["to"].as_str().unwrap_or_default().to_string()).or_default();
        *m = (*m).max(v["more"].as_u64().unwrap_or(0));
        let who = v["title"].as_str().unwrap_or_default();
        if !people.contains(&who) {
            people.push(who);
        }
    }
    let count = mails.len() as u64 + more.values().max().copied().unwrap_or(0);
    let names = |n: usize| people[..n].join(", ");
    let body = match people.len() {
        0..=1 => format!("From {}", names(people.len())),
        n @ 2..=3 => format!("From {} and {}", names(n - 1), people[n - 1]),
        n => format!("From {} and {} others", names(3), n - 3),
    };
    let url = match accounts.into_iter().collect::<Vec<_>>()[..] {
        [Some(id)] => format!("/mail/{id}/INBOX"),
        _ => "/mail/all/INBOX".into(),
    };
    let (url, place) = match places.into_iter().collect::<Vec<_>>()[..] {
        [true] => (url, Place::Server),
        [false] => (url, Place::Here),
        _ => ("/mail/all/INBOX".into(), Place::Any),
    };
    Notice { title: format!("{count} new messages"), body, tag: "pm-summary".into(), url, sound: true, mail: None, place }
}

// ------------------------------------------------------------------ still new?

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Check {
    pub account_id: i32,
    pub folder: String,
    pub uid: u32,
    /// When it was announced, by the clock of whoever answers.
    #[serde(default)]
    pub at: Option<i64>,
}

/// Whether each mail is still unread where it was. `user_id: None` is the app's own user.
pub async fn still_new(state: &AppState, user_id: Option<i32>, list: &[Check]) -> AppResult<Vec<bool>> {
    let mut out = Vec::with_capacity(list.len());
    let now = Utc::now().timestamp();
    for c in list {
        if let Some(user) = user_id
            && crate::routes::accounts::accessible_account(state, user, c.account_id).await.is_err()
        {
            out.push(false);
            continue;
        }
        let here = || {
            MessageIndex::find()
                .filter(message_index::Column::AccountId.eq(c.account_id))
                .filter(message_index::Column::Folder.eq(&c.folder))
        };
        let row = here().filter(message_index::Column::Uid.eq(c.uid as i64)).one(&state.db).await?;
        out.push(match row {
            Some(m) => !m.seen,
            // not in the list yet, or the list is not kept for this mailbox
            None => c.at.is_none_or(|t| now - t < 120) || here().one(&state.db).await?.is_none(),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn quiet_hours_go_over_midnight() {
        let p = Prefs { quiet: true, quiet_from: 22 * 60, quiet_to: 7 * 60, ..Default::default() };
        let at = |h: u16, m: u16| is_quiet(&p, Weekday::Mon, h * 60 + m);
        assert!(at(22, 0) && at(23, 59) && at(0, 0) && at(6, 59));
        assert!(!at(21, 59) && !at(7, 0) && !at(12, 0));
        let day = Prefs { quiet_from: 9 * 60, quiet_to: 17 * 60, ..p.clone() };
        assert!(is_quiet(&day, Weekday::Mon, 600) && !is_quiet(&day, Weekday::Mon, 1200));
        let off = Prefs { quiet: false, ..p.clone() };
        assert!(!is_quiet(&off, Weekday::Sat, 0));
        let weekend = Prefs { quiet_weekend: true, ..off };
        assert!(is_quiet(&weekend, Weekday::Sun, 720) && !is_quiet(&weekend, Weekday::Fri, 720));
    }

    #[test]
    fn who_gets_through() {
        let list = ["ana@example.test".to_string(), "@work.test".to_string()];
        let mail = |from: &str| json!({"title": "x", "from": from});
        let p = Prefs::default();
        assert_eq!(fate(&p, &list, false, &mail("bo@example.test")), Fate::Gather);
        assert_eq!(fate(&p, &list, true, &mail("bo@example.test")), Fate::Hold);
        assert_eq!(fate(&p, &list, true, &mail("Ana@Example.test")), Fate::Gather);
        assert_eq!(fate(&p, &list, true, &mail("x@work.test")), Fate::Gather);
        assert_eq!(fate(&p, &list, true, &mail("x@notwork.test")), Fate::Hold);
        assert_eq!(fate(&p, &list, true, &json!({"title": "Message not sent"})), Fate::Hold);
        assert_eq!(fate(&p, &list, true, &json!({"title": "x", "tag": "pm-test"})), Fate::Now);
        let strict = Prefs { quiet_important: false, only_important: true, ..p };
        assert_eq!(fate(&strict, &list, false, &mail("bo@example.test")), Fate::Drop);
        assert_eq!(fate(&strict, &list, true, &mail("ana@example.test")), Fate::Hold);
        assert_eq!(fate(&strict, &list, false, &json!({"title": "Message not sent"})), Fate::Now);
    }

    #[test]
    fn many_become_one() {
        let mail = |who: &str, account: i32| json!({"title": who, "from": "x@y.test", "to": "me@y.test", "mail": {"account_id": account}});
        let n = summary(&[mail("Ana", 1), mail("Bo", 1), mail("Ana", 1), mail("Cy", 1)]);
        assert_eq!((n.title.as_str(), n.body.as_str(), n.url.as_str()), ("4 new messages", "From Ana, Bo and Cy", "/mail/1/INBOX"));
        let n = summary(&[mail("Ana", 1), mail("Bo", 2), mail("Cy", 1), mail("Di", 1), mail("Ed", 1)]);
        assert_eq!((n.body.as_str(), n.url.as_str()), ("From Ana, Bo, Cy and 2 others", "/mail/all/INBOX"));
    }
}
