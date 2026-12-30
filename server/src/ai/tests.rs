//! Against a pretend AI server that notes what it is asked.

use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
};

use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    routing::post,
};
use sea_orm::{ActiveModelTrait, ActiveValue::Set, EntityTrait, IntoActiveModel};
use serde_json::{Value, json};

use super::*;
use crate::{
    entities::{AiVector, Event, MessageIndex, message_index, note},
    mail::ews_mail::tests::setup,
};

#[derive(Default)]
struct Seen {
    answers: VecDeque<(u16, &'static str, String)>,
    asked: Vec<Value>,
    keys: Vec<String>,
}
type Ai = Arc<Mutex<Seen>>;

async fn answer(State(ai): State<Ai>, headers: HeaderMap, Json(body): Json<Value>) -> impl IntoResponse {
    let mut ai = ai.lock().unwrap();
    ai.asked.push(body);
    let key = headers.get("authorization").or(headers.get("x-api-key")).map(|k| k.to_str().unwrap().to_string());
    ai.keys.push(key.unwrap_or_default());
    let (status, kind, text) = ai.answers.pop_front().expect("one more request than expected");
    (StatusCode::from_u16(status).unwrap(), [("content-type", kind)], text)
}

/// "car" and "vehicle" mean the same here, everything else something different.
async fn embeddings(Json(body): Json<Value>) -> Json<Value> {
    let data: Vec<Value> = body["input"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let t = t.as_str().unwrap();
            let v = if t.contains("car") || t.contains("vehicle") { [1.0, 0.1, 0.0] } else { [0.0, 0.1, 1.0] };
            json!({"index": i, "embedding": v})
        })
        .collect();
    Json(json!({"data": data}))
}

async fn server() -> (Ai, String) {
    let ai = Ai::default();
    let app = Router::new()
        .route("/v1/chat/completions", post(answer))
        .route("/v1/messages", post(answer))
        .route("/v1/embeddings", post(embeddings))
        .with_state(ai.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (ai, url)
}

fn sse(events: &[Value]) -> (u16, &'static str, String) {
    (200, "text/event-stream", events.iter().map(|e| format!("data: {e}\n\n")).collect::<String>() + "data: [DONE]\n\n")
}

fn delta(d: Value, stop: Option<&str>) -> Value {
    json!({"choices": [{"index": 0, "delta": d, "finish_reason": stop}]})
}

fn says(ai: &Ai, text: &str) {
    ai.lock().unwrap().answers.push_back(sse(&[delta(json!({"content": text}), None), delta(json!({}), Some("stop"))]));
}

fn calls(ai: &Ai, id: &str, name: &str, args: Value) {
    let args = args.to_string();
    let (a, b) = args.split_at(args.len() / 2);
    ai.lock().unwrap().answers.push_back(sse(&[
        delta(json!({"tool_calls": [{"index": 0, "id": id, "type": "function", "function": {"name": name, "arguments": a}}]}), None),
        delta(json!({"tool_calls": [{"index": 0, "function": {"arguments": b}}]}), None),
        delta(json!({}), Some("tool_calls")),
    ]));
}

struct Person {
    state: AppState,
    user: user::Model,
    account: i32,
    a: Active,
    prefs: AiPrefs,
}

impl Person {
    async fn new(kind: &str, url: &str) -> Self {
        let (state, user, acc, _) = setup("http://127.0.0.1:1".into()).await;
        let provider = Provider { kind: kind.into(), base_url: url.into(), model: "m".into(), api_key: "k".into(), ..Default::default() };
        Self { state, user, account: acc.id, a: Active { provider, private_ok: true, own: true }, prefs: AiPrefs::default() }
    }

    fn ctx(&self) -> tools::Ctx<'_> {
        tools::Ctx { state: &self.state, user: &self.user, active: &self.a, prefs: &self.prefs }
    }

    async fn chat(&self) -> i32 {
        chat::create(&self.state, &self.user, &self.a, &self.prefs, "hello").await.unwrap().0
    }

    async fn say(&self, id: i32, text: &str) -> Vec<Value> {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let data = chat::find(&self.state, self.user.id, id).await.unwrap().1;
        let input = chat::Input { text: text.into(), now: "Wed 30 Dec 2026 12:00 GMT+1".into(), mail: None };
        chat::send(&self.ctx(), id, data, input, &tx).await.unwrap();
        drop(tx);
        std::iter::from_fn(|| rx.try_recv().ok()).collect()
    }

    async fn decide(&self, id: i32, call: &str, yes: bool) {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let data = chat::find(&self.state, self.user.id, id).await.unwrap().1;
        chat::decide(&self.ctx(), id, data, HashMap::from([(call.to_string(), yes)]), &tx).await.unwrap();
    }

    async fn view(&self, id: i32) -> Vec<Value> {
        chat::view(&chat::find(&self.state, self.user.id, id).await.unwrap().1)
    }

    async fn mail(&self, uid: i64, text: &str) {
        let summary = json!({
            "uid": uid, "subject": text, "from": {"name": "Bob", "address": "bob@example.org"}, "to": [], "cc": [], "date": 1_800_000_000 + uid,
            "seen": false, "flagged": false, "answered": false, "draft": false, "size": 1, "has_attachments": false, "identity": null,
            "preview": text, "message_id": null, "thread_root": null,
        });
        message_index::ActiveModel {
            account_id: Set(self.account),
            folder: Set("INBOX".into()),
            uid: Set(uid),
            seen: Set(false),
            flagged: Set(false),
            data: Set(self.state.cipher.seal(&summary.to_string()).unwrap()),
            search_text: Set(Some(text.into())),
            msg_date: Set(Some(1_800_000_000 + uid)),
            has_attachment: Set(false),
            from_addr: Set(Some("bob@example.org".into())),
            ..Default::default()
        }
        .insert(&self.state.db)
        .await
        .unwrap();
        crate::mail::fts::reindex_folder(&self.state.db, self.account, "INBOX").await.unwrap();
    }
}

#[tokio::test]
async fn reads_with_a_tool_and_answers() {
    let (ai, url) = server().await;
    let p = Person::new("openai", &url).await;
    note::ActiveModel {
        user_id: Set(p.user.id),
        key: Set("note-0001".into()),
        title: Set(p.state.cipher.seal("Wifi").unwrap()),
        folder: Set(String::new()),
        body: Set(p.state.cipher.seal("The password is tulip").unwrap()),
        pinned: Set(false),
        state: Set(0),
        rev: Set(1),
        seq: Set(1),
        public_theme: Set(String::new()),
        created_at: Set(1),
        updated_at: Set(1),
        ..Default::default()
    }
    .insert(&p.state.db)
    .await
    .unwrap();
    calls(&ai, "c1", "search_notes", json!({"query": "wifi"}));
    says(&ai, "It is **tulip**.");
    let id = p.chat().await;
    let events = p.say(id, "What is the wifi password?").await;
    assert_eq!(events.iter().map(|e| e["type"].as_str().unwrap()).collect::<Vec<_>>(), ["tool", "tool_done", "text"]);

    let v = p.view(id).await;
    assert_eq!(v[0]["text"], "What is the wifi password?", "our own addition is not shown");
    assert_eq!((v[1]["name"].as_str(), v[1]["status"].as_str()), (Some("search_notes"), Some("done")));
    assert_eq!(v[2]["text"], "It is **tulip**.");
    // someone else's chat
    assert!(chat::find(&p.state, p.user.id + 1, id).await.is_err());
    let seen = ai.lock().unwrap();
    assert_eq!(seen.keys, ["Bearer k", "Bearer k"]);
    let last = seen.asked[1]["messages"].as_array().unwrap();
    assert!(last[1]["content"].as_str().unwrap().contains("GMT+1"));
    assert!(last[3]["role"] == "tool" && last[3]["tool_call_id"] == "c1" && last[3]["content"].as_str().unwrap().contains("tulip"));
}

#[tokio::test]
async fn changes_wait_for_consent() {
    let (ai, url) = server().await;
    let p = Person::new("openai", &url).await;
    let args = json!({"title": "Lunch", "start": "2027-01-04T12:00:00+01:00", "end": "2027-01-04T13:00:00+01:00"});
    let events = || async { Event::find().all(&p.state.db).await.unwrap().len() };

    calls(&ai, "c1", "create_event", args.clone());
    let id = p.chat().await;
    let e = p.say(id, "Lunch on Monday").await;
    assert_eq!(e.last().unwrap()["title"], "Add “Lunch” to your calendar?");
    assert_eq!(events().await, 0);
    assert_eq!(p.view(id).await[1]["status"], "ask");

    says(&ai, "Fine, I left it.");
    p.decide(id, "c1", false).await;
    assert_eq!(events().await, 0);
    assert_eq!(p.view(id).await[1]["status"], "declined");

    calls(&ai, "c2", "create_event", args.clone());
    p.say(id, "Do it after all").await;
    says(&ai, "Done.");
    p.decide(id, "c2", true).await;
    assert_eq!(events().await, 1);

    // writing something else is not a yes
    calls(&ai, "c3", "create_event", args);
    p.say(id, "Again").await;
    says(&ai, "Hello.");
    p.say(id, "Something else").await;
    assert_eq!(events().await, 1);
}

#[tokio::test]
async fn a_tool_that_is_off_cannot_be_used() {
    let (ai, url) = server().await;
    let mut p = Person::new("openai", &url).await;
    p.prefs.tools = vec!["mail".into()];
    let names: Vec<Value> = tools::defs(&p.prefs).iter().map(|d| d["name"].clone()).collect();
    assert!(names.contains(&json!("search_mail")) && !names.contains(&json!("mail_action")) && !names.contains(&json!("search_notes")));
    calls(&ai, "c1", "mail_action", json!({"account_id": p.account, "folder": "INBOX", "uids": [1], "action": "delete"}));
    says(&ai, "I cannot.");
    let id = p.chat().await;
    p.say(id, "Delete it").await;
    assert_eq!(p.view(id).await[1]["status"], "error");
}

#[tokio::test]
async fn claude_gets_its_conversation_back_unchanged() {
    let (ai, url) = server().await;
    let mut p = Person::new("anthropic", &url).await;
    let block = |i: u32, b: Value| json!({"type": "content_block_start", "index": i, "content_block": b});
    let part = |i: u32, d: Value| json!({"type": "content_block_delta", "index": i, "delta": d});
    {
        let mut ai = ai.lock().unwrap();
        ai.answers.push_back(sse(&[
            block(0, json!({"type": "thinking", "thinking": "", "signature": ""})),
            part(0, json!({"type": "thinking_delta", "thinking": ""})),
            part(0, json!({"type": "signature_delta", "signature": "sig=="})),
            block(1, json!({"type": "text", "text": ""})),
            part(1, json!({"type": "text_delta", "text": "Let me look."})),
            block(2, json!({"type": "tool_use", "id": "t1", "name": "search_notes", "input": {}})),
            part(2, json!({"type": "input_json_delta", "partial_json": "{\"query\":"})),
            part(2, json!({"type": "input_json_delta", "partial_json": "\"x\"}"})),
            json!({"type": "message_delta", "delta": {"stop_reason": "tool_use"}}),
            json!({"type": "message_stop"}),
        ]));
        for t in ["Nothing.", "Still nothing."] {
            ai.answers.push_back(sse(&[
                block(0, json!({"type": "text", "text": ""})),
                part(0, json!({"type": "text_delta", "text": t})),
                json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}}),
                json!({"type": "message_stop"}),
            ]));
        }
    }
    let id = p.chat().await;
    p.say(id, "Any notes on x?").await;
    // other wishes meanwhile must not change the chat that is going on
    p.prefs = AiPrefs { instructions: "Rhyme".into(), tools: vec![], ..Default::default() };
    p.say(id, "Look again").await;

    let seen = ai.lock().unwrap();
    let (a, b, c) = (&seen.asked[0], &seen.asked[1], &seen.asked[2]);
    assert_eq!(b["messages"][1]["content"][0], json!({"type": "thinking", "thinking": "", "signature": "sig=="}));
    assert_eq!(b["messages"][1]["content"][2]["input"], json!({"query": "x"}));
    assert_eq!(b["messages"][2]["content"][0]["tool_use_id"], "t1");
    assert!(a["system"] == c["system"] && a["tools"] == c["tools"]);
    let before = b["messages"].as_array().unwrap();
    assert_eq!(&c["messages"].as_array().unwrap()[..before.len()], before);
    assert_eq!(seen.keys[0], "k");
}

#[tokio::test]
async fn models_without_tools_get_the_mails_instead() {
    let (ai, url) = server().await;
    let p = Person::new("openai", &url).await;
    p.mail(1, "invoice for the bicycle").await;
    ai.lock().unwrap().answers.push_back((400, "application/json", json!({"error": {"message": "m does not support tools"}}).to_string()));
    // and it cannot stream either, and thinks aloud
    let whole = json!({"choices": [{"message": {"role": "assistant", "content": "<think>hm</think>Bob sent it."}, "finish_reason": "stop"}]});
    ai.lock().unwrap().answers.push_back((200, "application/json", whole.to_string()));
    let id = p.chat().await;
    p.say(id, "Who sent the invoice?").await;
    {
        let seen = ai.lock().unwrap();
        assert!(seen.asked[1]["tools"].is_null());
        let m = seen.asked[1]["messages"].as_array().unwrap();
        assert!(m.len() == 2 && m[1]["content"].as_str().unwrap().contains("invoice for the bicycle"));
    }
    let v = p.view(id).await;
    assert!(v.len() == 2 && v[1]["text"] == "Bob sent it.");
}

#[tokio::test]
async fn finds_mail_by_its_meaning() {
    let (_, url) = server().await;
    let mut p = Person::new("openai", &url).await;
    p.a.provider.embed_model = "e".into();
    p.mail(1, "the car is ready").await;
    p.mail(2, "dinner on friday").await;
    assert!(!index::fill(&p.state, p.user.id, &p.a, 5).await.unwrap());
    let s = index::status(p.user.id);
    assert_eq!((s.done, s.total), (2, 2));
    let find = |semantic, q: &'static str| {
        let p = &p;
        async move { index::search(&p.state, &p.user, &p.a, semantic, q, 5).await.unwrap().iter().map(|h| h.uid).collect::<Vec<_>>() }
    };
    assert!(find(false, "vehicle").await.is_empty());
    assert_eq!(find(true, "vehicle").await, [1]);
    assert!(find(true, "vehicle from:alice").await.is_empty());
    // not every word has to be there
    assert_eq!(find(false, "friday restaurant").await, [2]);

    // a mail takes its vector along
    let row = MessageIndex::find().all(&p.state.db).await.unwrap().remove(0);
    row.into_active_model().delete(&p.state.db).await.unwrap();
    assert_eq!(AiVector::find().all(&p.state.db).await.unwrap().len(), 1);
}

#[tokio::test]
async fn the_network_inside_is_for_administrators() {
    let (_, url) = server().await;
    let mut p = Person::new("openai", &url).await;
    assert!(!private_allowed(&p.state, &p.user).await);
    p.a.private_ok = false;
    let e = provider::ask(&p.a, "", "hi").await.unwrap_err();
    assert!(e.to_string().contains("private network"), "{e}");
    p.user.is_admin = true;
    assert!(private_allowed(&p.state, &p.user).await);
}

#[test]
fn keys_stay_with_their_server() {
    let input = |url: &str, key: Option<&str>| ProviderInput { kind: "openai".into(), base_url: url.into(), api_key: key.map(Into::into), model: "m".into(), ..Default::default() };
    let mut p = Provider { kind: "openai".into(), ..Default::default() };
    p.update(input("", Some("secret"))).unwrap();
    p.update(input("https://api.openai.com/v1", None)).unwrap();
    assert_eq!((p.api_key.as_str(), p.embed_auth()), ("secret", "secret"));
    p.embed_url = "https://other.example/v1".into();
    assert_eq!(p.embed_auth(), "");
    p.update(input("http://localhost:11434", None)).unwrap();
    assert_eq!((p.api_key.as_str(), p.base().as_str()), ("", "http://localhost:11434/v1"));
    assert!(p.usable());
    assert!(p.update(input("file:///etc/passwd", None)).is_err());
}

#[tokio::test]
async fn a_mail_is_summarized_only_once() {
    let (ai, url) = server().await;
    let p = Person::new("openai", &url).await;
    let plain = |t: &str| (200, "application/json", json!({"choices": [{"message": {"content": t}, "finish_reason": "stop"}]}).to_string());
    ai.lock().unwrap().answers.extend([plain("First"), plain("Second")]);
    let get = |a: Active, again: bool| {
        let (state, id) = (p.state.clone(), p.user.id);
        async move { routes::summarize(&state, id, &a, "hash", "s", "t", again).await.unwrap() }
    };
    // two windows at once
    let (x, y) = tokio::join!(get(p.a.clone(), false), get(p.a.clone(), false));
    assert_eq!((x.as_str(), y.as_str()), ("First", "First"));
    // another model does not matter, only asking for a new one does
    let mut other = p.a.clone();
    other.provider.model = "other".into();
    assert_eq!(get(other, false).await, "First");
    assert_eq!(get(p.a.clone(), true).await, "Second");
    assert_eq!(get(p.a.clone(), false).await, "Second");
    assert_eq!(ai.lock().unwrap().asked.len(), 2);
}
