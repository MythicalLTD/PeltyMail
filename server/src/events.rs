//! Per-user live event hub, streamed to open browser tabs via Server-Sent Events.

use std::{
    collections::{HashMap, VecDeque},
    sync::Mutex,
};

use serde_json::Value;
use tokio::sync::broadcast;

#[derive(Default)]
pub struct Events {
    channels: Mutex<HashMap<i32, broadcast::Sender<String>>>,
}

impl Events {
    pub fn subscribe(&self, user_id: i32) -> broadcast::Receiver<String> {
        let mut map = self.channels.lock().unwrap();
        map.entry(user_id)
            .or_insert_with(|| broadcast::channel(64).0)
            .subscribe()
    }

    /// Returns how many were listening.
    pub fn send(&self, user_id: i32, event: Value) -> usize {
        let mut map = self.channels.lock().unwrap();
        if let Some(tx) = map.get(&user_id) {
            match tx.send(event.to_string()) {
                Ok(n) => return n,
                // nobody listening any more
                Err(_) => {
                    map.remove(&user_id);
                }
            }
        }
        0
    }
}

/// How many notifications an app can catch up on, and for how long.
const KEPT: usize = 200;
const KEPT_MICROS: i64 = 3 * 24 * 3600 * 1_000_000;

struct Feed {
    tx: broadcast::Sender<(i64, String)>,
    last: VecDeque<(i64, Value)>,
}

/// Notifications for connected desktop apps. Remembers the last ones, for an app that was asleep.
/// Each has a number that only grows (the time, so also across a restart of the server).
#[derive(Default)]
pub struct Notices {
    feeds: Mutex<HashMap<i32, Feed>>,
}

pub struct Subscription {
    pub missed: Vec<String>,
    /// Number of the newest notification, whoever has seen it.
    pub seq: i64,
    pub live: broadcast::Receiver<(i64, String)>,
}

impl Notices {
    fn with<T>(&self, user_id: i32, f: impl FnOnce(&mut Feed) -> T) -> T {
        let mut map = self.feeds.lock().unwrap();
        f(map.entry(user_id).or_insert_with(|| Feed { tx: broadcast::channel(256).0, last: VecDeque::new() }))
    }

    /// `after` is the last number the app has seen, 0 if it never saw any.
    pub fn subscribe(&self, user_id: i32, after: i64) -> Subscription {
        let now = chrono::Utc::now().timestamp_micros();
        self.with(user_id, |f| Subscription {
            missed: f
                .last
                .iter()
                .filter(|(seq, _)| after > 0 && *seq > after && now - *seq < KEPT_MICROS)
                .map(|(_, v)| {
                    let mut v = v.clone();
                    v["missed"] = true.into();
                    v.to_string()
                })
                .collect(),
            seq: f.last.back().map_or(now, |(seq, _)| *seq),
            live: f.tx.subscribe(),
        })
    }

    /// Returns how many apps were listening.
    pub fn send(&self, user_id: i32, mut notice: Value) -> usize {
        self.with(user_id, |f| {
            let seq = chrono::Utc::now().timestamp_micros().max(f.last.back().map_or(0, |(s, _)| s + 1));
            notice["seq"] = seq.into();
            let text = notice.to_string();
            f.last.push_back((seq, notice));
            if f.last.len() > KEPT {
                f.last.pop_front();
            }
            f.tx.send((seq, text)).unwrap_or(0)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_app_catches_up_once() {
        let n = Notices::default();
        let first = n.subscribe(1, 0);
        assert!(first.missed.is_empty());
        n.send(1, json!({"title": "a"}));
        n.send(1, json!({"title": "b"}));
        n.send(2, json!({"title": "someone else's"}));
        let back = n.subscribe(1, first.seq);
        assert_eq!(back.missed.len(), 2);
        assert!(back.missed[0].contains(r#""title":"a""#) && back.missed[0].contains(r#""missed":true"#));
        assert!(n.subscribe(1, back.seq).missed.is_empty());
        // a new app starts from now
        assert!(n.subscribe(1, 0).missed.is_empty());
    }
}
