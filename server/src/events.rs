//! Per-user live event hub, streamed to open browser tabs via Server-Sent Events.

use std::{collections::HashMap, sync::Mutex};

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

    pub fn send(&self, user_id: i32, event: Value) {
        let mut map = self.channels.lock().unwrap();
        if let Some(tx) = map.get(&user_id) {
            if tx.send(event.to_string()).is_err() {
                // nobody listening any more
                map.remove(&user_id);
            }
        }
    }
}
