use super::*;
use crate::{
    auth::AuthUser,
    entities::{User, user},
    routes::{compose, mail},
    state::Inner,
};
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    routing::post,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use sea_orm::Database;
use sea_orm_migration::MigratorTrait;
use serde_json::json;

// Exercise the real route, mapping, cipher, MIME and SOAP code. Only Exchange is mocked.
#[tokio::test]
async fn exchange_mail_route_round_trip() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/ews", listener.local_addr().unwrap());
    let mock = Router::new().route("/ews",post(|headers:axum::http::HeaderMap, xml:String|async move {
        assert_eq!(headers["authorization"],format!("Basic {}",STANDARD.encode("DOMAIN\\alice:secret")));
        let msgid = "<ItemId Id=\"AQMk+/=\"/>";
        if xml.contains("<m:GetFolder>") {
            // One reply per well-known folder; only the inbox and outbox exist here.
            let replies: String = ["inbox", "", "", "", "", "outbox"].iter().map(|id| if id.is_empty() {
                "<GetFolderResponseMessage ResponseClass=\"Error\"><ResponseCode>ErrorFolderNotFound</ResponseCode></GetFolderResponseMessage>".to_string()
            } else {
                format!("<GetFolderResponseMessage ResponseClass=\"Success\"><ResponseCode>NoError</ResponseCode><Folders><Folder><FolderId Id=\"id-{id}\"/></Folder></Folders></GetFolderResponseMessage>")
            }).collect();
            return format!("<Envelope><Body><ResponseMessages>{replies}</ResponseMessages></Body></Envelope>");
        }
        let (op,body) = if xml.contains("<m:FindFolder ") {
            assert!(xml.contains("folder:UnreadCount") && xml.contains("Traversal=\"Deep\""));
            let folder = |id: &str, parent: &str, name: &str, unread: u32| format!("<Folder><FolderId Id=\"{id}\"/><ParentFolderId Id=\"{parent}\"/><FolderClass>IPF.Note</FolderClass><DisplayName>{name}</DisplayName><TotalCount>9</TotalCount><UnreadCount>{unread}</UnreadCount></Folder>");
            ("FindFolder",format!("<RootFolder IncludesLastItemInRange=\"true\"><Folders>{}{}</Folders></RootFolder>",
                folder("id-inbox","root","Posteingang",7), folder("id-sub","id-inbox","Projekte",3)))
        } else if xml.contains("<m:FindItem ") {
            ("FindItem",format!("<RootFolder TotalItemsInView=\"1\"><Items><Message>{msgid}</Message></Items></RootFolder>"))
        } else if xml.contains("<m:GetItem>") {
            assert!(xml.contains("AQMk+/="));
            let mime = STANDARD.encode("From: from@example.org\r\nTo: alice@example.org\r\nSubject: Hello\r\n\r\nTest message");
            ("GetItem",format!("<Items><Message>{msgid}<IsRead>false</IsRead><Subject>Hello</Subject><MimeContent>{mime}</MimeContent></Message></Items>"))
        } else if xml.contains("<m:UpdateItem ") {
            assert!(xml.contains("AQMk+/="));
            assert!(xml.contains("<t:IsRead>true</t:IsRead>") || xml.contains("<t:Value>2</t:Value>"));
            ("UpdateItem",String::new())
        } else {
            assert!(xml.contains("SendAndSaveCopy"));
            assert!(xml.contains("<t:EmailAddress>blind@example.org</t:EmailAddress>"));
            ("CreateItem",String::new())
        };
        format!("<Envelope><Body><ResponseMessages><{op}ResponseMessage ResponseClass=\"Success\"><ResponseCode>NoError</ResponseCode>{body}</{op}ResponseMessage></ResponseMessages></Body></Envelope>")
    }));
    let server = tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });
    let (state, user, acc, ident) = setup(url).await;
    let auth = || auth_of(&user);
    let folders = mail::folders(State(state.clone()), auth(), Path(acc.id))
        .await
        .unwrap()
        .0;
    assert_eq!(folders["folders"][0]["path"], "INBOX");
    assert_eq!(folders["folders"][0]["unread"], 7);
    assert_eq!(folders["folders"][1]["unread"], 3);
    assert_eq!(folders["folders"][1]["parent"], "INBOX");
    let list = || {
        mail::messages(
            State(state.clone()),
            auth(),
            Path(acc.id),
            Query(serde_json::from_value(json!({})).unwrap()),
        )
    };
    let uid = list().await.unwrap().0["messages"][0]["uid"]
        .as_u64()
        .unwrap() as u32;
    assert!(uid > 0);
    assert_eq!(list().await.unwrap().0["messages"][0]["uid"], uid);
    assert!(matches!(
        resolve(&state.db, acc.id + 1, &[uid]).await,
        Err(AppError::NotFound)
    ));
    let detail = mail::message(
        State(state.clone()),
        auth(),
        Path((acc.id, uid)),
        Query(serde_json::from_value(json!({})).unwrap()),
    )
    .await
    .unwrap()
    .0;
    assert!(detail.summary.seen);
    assert_eq!(detail.summary.subject, "Hello");
    let _ = mail::action(
        State(state.clone()),
        auth(),
        Path(acc.id),
        Json(
            serde_json::from_value(json!({"folder":"INBOX","uids":[uid],"action":"flag"})).unwrap(),
        ),
    )
    .await
    .unwrap();
    let sent = compose::send(
        State(state.clone()),
        auth(),
        Json(
            serde_json::from_value(
                json!({"identity_id":ident.id,"bcc":["Blind <blind@example.org>"],"text":"reply"}),
            )
            .unwrap(),
        ),
    )
    .await
    .unwrap();
    assert_eq!(sent.0["from"], user.email);
    // "remind me if nobody replies"
    let ask = async |days: u16| {
        let input = json!({"identity_id": ident.id, "bcc": ["Blind <blind@example.org>"], "subject": "Lunch?", "text": "x", "remind_days": days});
        let _ = compose::send(State(state.clone()), auth(), Json(serde_json::from_value(input).unwrap())).await.unwrap();
        crate::entities::Followup::find().all(&state.db).await.unwrap().pop()
    };
    let f = ask(3).await.unwrap();
    assert_eq!(f.due_at - f.sent_at, 3 * 86_400);
    assert_eq!(state.cipher.open(&f.recipients).unwrap(), "Bcc: Blind <blind@example.org>");
    let reply = |from: &str, extra: &str| {
        let head = format!("From: {from}\r\nSubject: Re: Lunch?\r\nMessage-ID: <r@x>\r\nIn-Reply-To: <{}>\r\n{extra}\r\n", f.message_id);
        super::super::parse::summary(
            super::super::parse::SummaryInput { uid: 1, raw_header: head.as_bytes(), flags: Flags { seen: false, flagged: false, answered: false, draft: false }, size: 1, internal_date: None, text_part: None },
            std::slice::from_ref(&ident),
        )
    };
    let waiting = async || crate::entities::Followup::find().all(&state.db).await.unwrap().len();
    crate::followup::check(&state, &acc, &[reply("alice@example.org", ""), reply("bo@x.test", "Auto-Submitted: auto-replied\r\n")]).await.unwrap();
    assert_eq!(waiting().await, 1);
    crate::followup::check(&state, &acc, &[reply("bo@x.test", "")]).await.unwrap();
    assert_eq!(waiting().await, 0);
    // nobody answers: one reminder, and it stays in the list
    let f = ask(1).await.unwrap();
    let mut am = f.into_active_model();
    am.due_at = Set(1);
    am.update(&state.db).await.unwrap();
    let mut told = state.push.apps.subscribe(user.id, 0).live;
    crate::followup::run_due(&state).await.unwrap();
    crate::followup::run_due(&state).await.unwrap();
    assert!(told.try_recv().unwrap().1.contains("No reply yet") && told.try_recv().is_err());
    assert_eq!(waiting().await, 1);
    // a few words typed into a notification
    crate::outbox::quick_reply(&state, user.id, acc.id, "INBOX", uid, " Sure <3\nAna ").await.unwrap();
    let row = crate::entities::Outbox::find().one(&state.db).await.unwrap().unwrap();
    let reply = crate::outbox::payload(&state, &row).unwrap();
    assert_eq!((reply.to, reply.subject.as_str()), (vec!["from@example.org".to_string()], "Re: Hello"));
    assert!(reply.text.starts_with("Sure <3\nAna\n\nOn ") && reply.text.contains("from@example.org wrote:\n> Test message"), "{}", reply.text);
    assert!(reply.html.unwrap().starts_with("<p>Sure &lt;3<br>Ana</p>"));
    assert_eq!(reply.reply.unwrap().uid, uid);
    assert!(crate::outbox::quick_reply(&state, user.id + 1, acc.id, "INBOX", uid, "x").await.is_err());
    assert!(crate::outbox::quick_reply(&state, user.id, acc.id, "INBOX", uid, "  ").await.is_err());
    User::delete_by_id(user.id).exec(&state.db).await.unwrap();
    assert!(matches!(
        resolve(&state.db, acc.id, &[uid]).await,
        Err(AppError::NotFound)
    ));
    server.abort();
}

pub(crate) fn auth_of(user: &user::Model) -> AuthUser {
    AuthUser { user: user.clone(), session_id: 0, scopes: None }
}

pub(crate) async fn setup(url: String) -> (AppState, user::Model, account::Model, identity::Model) {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    crate::migration::Migrator::up(&db, None).await.unwrap();
    let mut cfg = crate::config::Config::from_env().unwrap();
    cfg.secret_key = Some(STANDARD.encode([9; 32]));
    let cipher = crate::crypto::Cipher::load(&cfg).unwrap();
    let push = crate::push::Push::load(&db, &cfg).await.unwrap();
    let webauthn =
        webauthn_rs::WebauthnBuilder::new("localhost", &"http://localhost".parse().unwrap())
            .unwrap()
            .build()
            .unwrap();
    let state = AppState::new(Inner {
        cfg,
        db,
        cipher,
        push,
        webauthn,
        events: Default::default(),
        idle: Default::default(),
        ceremonies: Default::default(),
        limiter: Default::default(),
        updater: Default::default(),
        desktop: None,
        remote: Default::default(),
    });
    let user = user::ActiveModel {
        email: Set("alice@example.org".into()),
        name: Set("Alice".into()),
        webauthn_id: Set("alice".into()),
        created_at: Set(chrono::Utc::now()),
        ..Default::default()
    }
    .insert(&state.db)
    .await
    .unwrap();
    let acc = account::ActiveModel {
        user_id: Set(user.id),
        name: Set("Exchange".into()),
        email: Set(user.email.clone()),
        color: Set("blue".into()),
        imap_host: Set(url),
        imap_username: Set("DOMAIN\\alice".into()),
        imap_password: Set(state.cipher.encrypt("secret").unwrap()),
        imap_port: Set(0),
        imap_security: Set("tls".into()),
        smtp_host: Set(String::new()),
        smtp_username: Set(String::new()),
        smtp_password: Set(String::new()),
        smtp_port: Set(0),
        smtp_security: Set("tls".into()),
        auth_type: Set("ews".into()),
        created_at: Set(chrono::Utc::now()),
        ..Default::default()
    }
    .insert(&state.db)
    .await
    .unwrap();
    let ident = identity::ActiveModel {
        user_id: Set(user.id),
        account_id: Set(acc.id),
        name: Set("Alice".into()),
        email: Set(user.email.clone()),
        color: Set("blue".into()),
        created_at: Set(chrono::Utc::now()),
        ..Default::default()
    }
    .insert(&state.db)
    .await
    .unwrap();
    (state, user, acc, ident)
}

#[derive(Default)]
struct Exchange {
    /// (draft id, item id)
    drafts: Vec<(String, String)>,
    bcc: String,
    oof: Option<String>,
    /// received time of the newest inbox message
    arrived: Option<i64>,
    moved: Vec<String>,
    no_index: bool,
    made: u32,
}

/// Drafts, conversations, search, out-of-office and streamed new mail, end to end.
#[tokio::test]
async fn exchange_drafts_threads_search_oof_and_new_mail() {
    use axum::{body::Body, response::IntoResponse};
    use std::sync::{Arc, Mutex};
    let ex = Arc::new(Mutex::new(Exchange::default()));
    let (push, _) = tokio::sync::broadcast::channel::<String>(8);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/ews", listener.local_addr().unwrap());
    let (ex2, push2) = (ex.clone(), push.clone());
    let mock = Router::new().route("/ews", post(move |xml: String| {
        let (ex, push) = (ex2.clone(), push2.clone());
        async move {
            let between = |a: &str, b: &str| xml.split_once(a).and_then(|(_, r)| r.split_once(b)).map(|(v, _)| v.to_string());
            let ok = |op: &str, body: String| format!("<{op}ResponseMessage ResponseClass=\"Success\"><ResponseCode>NoError</ResponseCode>{body}</{op}ResponseMessage>");
            let wrap = |m: String| format!("<Envelope><Body><ResponseMessages>{m}</ResponseMessages></Body></Envelope>");
            if xml.contains("<m:GetStreamingEvents>") {
                assert!(xml.contains("<t:SubscriptionId>sub-1</t:SubscriptionId>"));
                let mut rx = push.subscribe();
                let hello = wrap(ok("GetStreamingEvents", "<ConnectionStatus>OK</ConnectionStatus>".into()));
                let body = futures::stream::unfold((Some(hello), rx.resubscribe()), |(hello, mut rx)| async move {
                    match hello {
                        Some(h) => Some((Ok::<_, std::io::Error>(h), (None, rx))),
                        None => rx.recv().await.ok().map(|e| (Ok(e), (None, rx))),
                    }
                });
                let _ = rx.try_recv();
                return Body::from_stream(body).into_response();
            }
            let mut e = ex.lock().unwrap();
            if xml.contains("<m:Subscribe>") {
                return ([("set-cookie", "X-BackEndCookie=b1; path=/")], wrap(ok("Subscribe", "<SubscriptionId>sub-1</SubscriptionId>".into()))).into_response();
            }
            if xml.contains("OofSettingsRequest>") {
                let set = xml.contains("SetUser");
                if set { e.oof = between("<t:UserOofSettings>", "</t:UserOofSettings>"); }
                let settings = e.oof.clone().unwrap_or_else(|| "<OofState>Disabled</OofState><ExternalAudience>None</ExternalAudience>".into());
                let op = if set { "Set" } else { "Get" };
                return format!("<Envelope><Body><{op}UserOofSettingsResponse><ResponseMessage ResponseClass=\"Success\"><ResponseCode>NoError</ResponseCode></ResponseMessage><OofSettings>{settings}</OofSettings></{op}UserOofSettingsResponse></Body></Envelope>").into_response();
            }
            if xml.contains("<m:GetFolder>") {
                return wrap(["inbox", "drafts", "sent", "trash", "junk", "outbox"].iter().map(|f| ok("GetFolder", format!("<Folders><Folder><FolderId Id=\"id-{f}\"/></Folder></Folders>"))).collect()).into_response();
            }
            if xml.contains("<m:FindFolder ") {
                let f: String = ["inbox", "sent"].iter().map(|f| format!("<Folder><FolderId Id=\"id-{f}\"/><FolderClass>IPF.Note</FolderClass><DisplayName>{f}</DisplayName></Folder>")).collect();
                return wrap(ok("FindFolder", format!("<RootFolder IncludesLastItemInRange=\"true\"><Folders>{f}</Folders></RootFolder>"))).into_response();
            }
            if xml.contains("<m:FindItem ") {
                let root = |ids: Vec<(String, i64)>| ok("FindItem", format!("<RootFolder TotalItemsInView=\"{}\"><Items>{}</Items></RootFolder>", ids.len(),
                    ids.iter().map(|(i, d)| format!("<Message><ItemId Id=\"{i}\"/><DateTimeReceived>{}</DateTimeReceived><IsRead>false</IsRead></Message>", chrono::DateTime::from_timestamp(*d, 0).unwrap().to_rfc3339())).collect::<String>()));
                if xml.contains("PeltyMailDraft") {
                    let want = between("Constant Value=\"", "\"").unwrap();
                    return wrap(root(e.drafts.iter().filter(|(d, _)| *d == want).map(|(_, i)| (i.clone(), 0)).collect())).into_response();
                }
                if xml.contains("<m:QueryString>") && e.no_index {
                    return wrap("<FindItemResponseMessage ResponseClass=\"Error\"><ResponseCode>ErrorContentIndexingNotEnabled</ResponseCode></FindItemResponseMessage>".repeat(2)).into_response();
                }
                if xml.contains("<t:IsGreaterThanOrEqualTo>") {
                    return wrap(root(e.arrived.iter().map(|d| ("new-1".to_string(), *d)).collect())).into_response();
                }
                // one reply per folder: inbox, then Sent
                assert!(xml.find("Id=\"inbox\"").unwrap() < xml.find("Id=\"id-sent\"").unwrap());
                return wrap(root(vec![("in-1".into(), 100), ("in-other".into(), 90)]) + &root(vec![("sent-1".into(), 200)])).into_response();
            }
            if xml.contains("<m:GetItem>") {
                let ids: Vec<&str> = xml.split("<t:ItemId Id=\"").skip(1).map(|p| p.split('"').next().unwrap()).collect();
                return wrap(ids.iter().map(|i| {
                    let conv = if *i == "in-other" { "c2" } else { "c1" };
                    let date = match *i { "in-1" => 100, "in-other" => 90, "sent-1" => 200, _ => e.arrived.unwrap_or(0) };
                    let draft = e.drafts.iter().find(|(_, x)| x == i).map(|(d, _)| format!("<IsDraft>true</IsDraft><ExtendedProperty><ExtendedFieldURI PropertyName=\"PeltyMailDraft\"/><Value>{d}</Value></ExtendedProperty><BccRecipients><Mailbox><EmailAddress>{}</EmailAddress></Mailbox></BccRecipients>", e.bcc)).unwrap_or_default();
                    let mime = STANDARD.encode(format!("From: Ana <ana@example.org>\r\nTo: alice@example.org\r\nSubject: Plan\r\nMessage-ID: <{i}@x>\r\nList-Id: <team.example.org>\r\n\r\nHello"));
                    ok("GetItem", format!("<Items><Message><ItemId Id=\"{i}\"/><Subject>Plan</Subject><InternetMessageId>&lt;{i}@x&gt;</InternetMessageId><ConversationId Id=\"{conv}\"/><ConversationTopic>Plan</ConversationTopic><IsRead>false</IsRead><DateTimeReceived>{}</DateTimeReceived><MimeContent>{mime}</MimeContent>{draft}</Message></Items>", chrono::DateTime::from_timestamp(date, 0).unwrap().to_rfc3339()))
                }).collect()).into_response();
            }
            if xml.contains("<m:CreateItem ") {
                assert!(xml.contains("SaveOnly") && xml.contains("Id=\"drafts\""));
                e.made += 1;
                let made = format!("draft-{}", e.made);
                let id = between("PropertyType=\"String\"/><t:Value>", "</t:Value>").unwrap();
                e.drafts.push((id, made));
                e.bcc = between("<t:EmailAddress>", "</t:EmailAddress>").unwrap();
                return wrap(ok("CreateItem", String::new())).into_response();
            }
            let id = between("<t:ItemId Id=\"", "\"").unwrap();
            if xml.contains("<m:DeleteItem ") {
                assert!(xml.contains("HardDelete"));
                e.drafts.retain(|(_, i)| *i != id);
                return wrap(ok("DeleteItem", String::new())).into_response();
            }
            assert!(xml.contains("<m:MoveItem>"), "{xml}");
            e.moved.push(id);
            wrap(ok("MoveItem", String::new())).into_response()
        }
    }));
    let server = tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });
    let (state, user, acc, ident) = setup(url).await;
    let auth = || auth_of(&user);

    // drafts: saving again replaces, reopening restores the id and Bcc, discarding deletes
    let save = |id: Option<String>, text: &str| {
        let body = json!({"identity_id": ident.id, "bcc": ["blind@example.org", "half-typed"], "subject": "Plan", "text": text, "draft_id": id});
        compose::save_draft(State(state.clone()), auth(), Json(serde_json::from_value(body).unwrap()))
    };
    let id = save(None, "one").await.unwrap().0["draft_id"].as_str().unwrap().to_string();
    let _ = save(Some(id.clone()), "two").await.unwrap();
    assert_eq!(ex.lock().unwrap().drafts, [(id.clone(), "draft-2".to_string())]);
    let uid = assign(&state.db, acc.id, &["draft-2".into()]).await.unwrap()["draft-2"];
    let query = || Query(serde_json::from_value(json!({"mark_seen": false})).unwrap());
    let d = mail::message(State(state.clone()), auth(), Path((acc.id, uid)), query()).await.unwrap().0;
    assert_eq!(d.draft_id.as_deref(), Some(id.as_str()));
    assert_eq!(d.bcc[0].address, "blind@example.org");
    let q = Query(serde_json::from_value(json!({"account_id": acc.id})).unwrap());
    let _ = compose::delete_draft(State(state.clone()), auth(), Path(id), q).await.unwrap();
    assert!(ex.lock().unwrap().drafts.is_empty());

    // conversation: same subject but another conversation stays out; oldest first
    let uid = assign(&state.db, acc.id, &["in-1".into()]).await.unwrap()["in-1"];
    let t = mail::thread(State(state.clone()), auth(), Path((acc.id, uid)), query()).await.unwrap().0;
    let got: Vec<_> = t.iter().map(|s| (s.message_id.as_deref().unwrap(), s.folder.as_deref().unwrap())).collect();
    assert_eq!(got, [("<in-1@x>", "INBOX"), ("<sent-1@x>", "id-sent")]);

    // search: every folder, newest first, with and without Exchange's index
    for no_index in [false, true] {
        ex.lock().unwrap().no_index = no_index;
        let q = Query(serde_json::from_value(json!({"q": "plan"})).unwrap());
        let hits = crate::routes::suite::search_mail(State(state.clone()), auth(), q).await.unwrap().0;
        let folders: Vec<_> = hits.as_array().unwrap().iter().map(|h| h["folder"].as_str().unwrap()).collect();
        assert_eq!(folders, ["id-sent", "INBOX", "INBOX"]);
    }

    // out of office
    let put = |body: serde_json::Value| crate::routes::suite::put_vacation(State(state.clone()), auth(), Path(acc.id), Json(serde_json::from_value(body).unwrap()));
    assert!(put(json!({"enabled": true, "body": "Away", "start_at": 1000})).await.is_err());
    let _ = put(json!({"enabled": true, "body": "Away <3\nBack Monday", "audience": "known", "start_at": 1000, "end_at": 2000})).await.unwrap();
    let v = crate::routes::suite::get_vacation(State(state.clone()), auth(), Path(acc.id)).await.unwrap().0;
    assert_eq!((v["exchange"].as_bool(), v["enabled"].as_bool(), v["end_at"].as_i64()), (Some(true), Some(true), Some(2000)));
    assert_eq!(v["body"], "Away <3\nBack Monday");
    assert_eq!((v["external_body"].as_str(), v["audience"].as_str()), (v["body"].as_str(), Some("known")));

    // new mail: announced over the stream, rules run on real headers, reported once
    let now = chrono::Utc::now();
    crate::entities::rule::ActiveModel {
        user_id: Set(user.id),
        name: Set("Team".into()),
        enabled: Set(true),
        conditions: Set(json!({"match_all": true, "list_id": "team.example.org"}).to_string()),
        actions: Set(json!({"move_to": "id-team"}).to_string()),
        position: Set(0),
        created_at: Set(now),
        ..Default::default()
    }
    .insert(&state.db)
    .await
    .unwrap();
    let mut events = state.events.subscribe(user.id);
    let watcher = tokio::spawn(watch(state.clone(), acc.id));
    // wait until the watcher is listening
    while push.receiver_count() == 0 { tokio::time::sleep(Duration::from_millis(10)).await; }
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(ex.lock().unwrap().moved.is_empty());
    ex.lock().unwrap().arrived = Some(now.timestamp() + 1);
    let event = "<Envelope><Body><NewMailEvent><ItemId Id=\"new-1\"/></NewMailEvent></Body></Envelope>";
    let started = Instant::now();
    push.send(event.into()).unwrap();
    let mut new_mail = 0;
    while let Ok(Ok(e)) = tokio::time::timeout(Duration::from_secs(2), events.recv()).await {
        if e.contains("new_mail") {
            new_mail += 1;
            assert!(started.elapsed() < Duration::from_secs(5));
            push.send(event.into()).unwrap(); // the same mail again is not new
        }
    }
    assert_eq!(new_mail, 1);
    assert_eq!(ex.lock().unwrap().moved, ["new-1"]);
    watcher.abort();
    // nor after a restart
    let acc = Account::find_by_id(acc.id).one(&state.db).await.unwrap().unwrap();
    check_new(&state, &acc, &mut None).await.unwrap();
    assert_eq!(ex.lock().unwrap().moved.len(), 1);
    server.abort();
}

// Certificates through the real routes and the real way messages are built.
#[tokio::test]
async fn smime_from_import_to_reading() {
    use crate::{routes::smime, smime::{Verdict, tests::{openssl, person}}};
    if std::process::Command::new("openssl").arg("version").output().is_err() {
        eprintln!("no openssl program, skipped");
        return;
    }
    let (state, user, _, ident) = setup("http://127.0.0.1:1/ews".into()).await;
    let auth = || auth_of(&user);
    let me = ident.email.split('@').next().unwrap().to_string();
    let dir = std::env::temp_dir().join(format!("pm-smime-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    openssl(&dir, "req -x509 -newkey rsa:2048 -nodes -keyout ca.key -out ca.pem -days 30 -subj /CN=Test-CA");
    person(&dir, "bo", "rsa:2048");
    person(&dir, "me", "rsa:2048");
    // for the address of the account
    std::fs::write(dir.join("me.ext"), format!("subjectAltName=email:{}\n", ident.email)).unwrap();
    openssl(&dir, "x509 -req -in me.csr -CA ca.pem -CAkey ca.key -days 30 -extfile me.ext -out me.pem");
    openssl(&dir, "pkcs12 -export -inkey me.key -in me.pem -certfile ca.pem -passout pass:secret -out me.p12");
    let input = |v: serde_json::Value| -> crate::outbox::SendInput {
        let mut all = json!({"identity_id": ident.id, "to": ["Bo <Bo@example.test>"], "subject": "Plan", "text": "Secret words",
            "html": "<p>Secret words</p>", "attachments": [{"filename": "a.txt", "content_type": "text/plain", "data": STANDARD.encode("in the file")}]});
        all.as_object_mut().unwrap().extend(v.as_object().unwrap().clone());
        serde_json::from_value(all).unwrap()
    };
    let build = async |v: serde_json::Value, draft: bool| crate::outbox::build(&state, user.id, &input(v), draft).await.map(|b| b.message.formatted());
    let failed = |r: crate::error::AppResult<Vec<u8>>| r.err().unwrap().to_string();
    let import = async |file: &str, password: &str| {
        let body = json!({"data": STANDARD.encode(std::fs::read(dir.join(file)).unwrap()), "password": password});
        smime::import(State(state.clone()), auth(), Json(serde_json::from_value(body).unwrap())).await
    };
    let read = async |raw: Vec<u8>| {
        let (raw, info) = smime::open(&state, user.id, raw, None).await.unwrap();
        let flags = super::super::parse::Flags { seen: true, flagged: false, answered: false, draft: false };
        (super::super::parse::detail(1, &raw, flags, None, std::slice::from_ref(&ident)).unwrap(), info)
    };

    assert!(failed(build(json!({"smime_sign": true}), false).await).contains("no valid S/MIME certificate"));
    assert!(import("me.p12", "nope").await.is_err());
    assert_eq!(import("me.p12", "secret").await.unwrap().0["own"], true);
    let stored = crate::entities::SmimeCert::find().one(&state.db).await.unwrap().unwrap();
    assert!(stored.private_key.unwrap().starts_with("v1:"));

    // signed: everything is still there, and the signature is no attachment
    let (m, info) = read(build(json!({"smime_sign": true}), false).await.unwrap()).await;
    assert_eq!(info.unwrap().signature.unwrap().verdict, Verdict::Valid);
    assert_eq!((m.attachments.len(), m.attachments[0].filename.as_str(), m.summary.subject.as_str()), (1, "a.txt", "Plan"));
    assert!(m.html.unwrap().contains("Secret words"), "{me}");

    // encrypted: only with the certificates of everyone
    let e = failed(build(json!({"smime_encrypt": true}), false).await);
    assert!(e.contains("bo@example.test"), "{e}");
    assert_eq!(import("bo.pem", "").await.unwrap().0["own"], false);
    assert!(failed(build(json!({"smime_encrypt": true, "bcc": ["x@example.test"]}), false).await).contains("Bcc"));
    let raw = build(json!({"smime_encrypt": true, "smime_sign": true}), false).await.unwrap();
    assert!(!String::from_utf8_lossy(&raw).contains("a.txt"));
    std::fs::write(dir.join("m"), &raw).unwrap();
    openssl(&dir, "cms -decrypt -in m -recip bo.pem -inkey bo.key -out inner");
    openssl(&dir, "cms -verify -in inner -CAfile ca.pem -out plain");
    assert!(std::fs::read_to_string(dir.join("plain")).unwrap().contains("a.txt"));
    let (m, info) = read(raw).await;
    let info = info.unwrap();
    assert!(info.encrypted && info.signature.unwrap().verdict == Verdict::Valid && m.attachments.len() == 1);

    // a draft is for our eyes only, and may have unfinished recipients
    let raw = build(json!({"smime_encrypt": true, "smime_sign": true, "to": ["nobody@example.test"]}), true).await.unwrap();
    assert!(!String::from_utf8_lossy(&raw).contains("a.txt"));
    let (m, info) = read(raw).await;
    assert!(info.unwrap().encrypted && m.attachments.len() == 1);

    let list = smime::list(State(state.clone()), auth()).await.unwrap().0;
    assert_eq!(list.len(), 2);
    std::fs::remove_dir_all(&dir).unwrap();
}

// Pictures in the text are sent as parts, come back in drafts, and are no attachments.
#[tokio::test]
async fn pictures_in_the_text() {
    use super::super::parse::{Flags, detail};
    let (state, user, _, ident) = setup("http://127.0.0.1:1/ews".into()).await;
    let one = format!("<img src=\"data:image/png;base64,{}\" width=\"40\">", STANDARD.encode("first picture"));
    let two = format!("<img alt=\"x\" src=\"data:image/jpeg;base64,{}\">", STANDARD.encode("second picture"));
    let broken = "<img src=\"data:image/png;base64,A\">";
    let html = format!("<p>Look</p>{one}<table><tbody><tr><td style=\"border:1px solid #ccc\">{two}</td></tr></tbody></table>{one}{broken}");
    for (files, draft) in [(json!([]), false), (json!([{"filename": "a.txt", "content_type": "text/plain", "data": STANDARD.encode("in the file")}]), true)] {
        let input = json!({"identity_id": ident.id, "to": ["bo@example.test"], "subject": "Plan", "text": "Look", "html": html, "attachments": files});
        let raw = crate::outbox::build(&state, user.id, &serde_json::from_value(input).unwrap(), draft).await.unwrap().message.formatted();
        let sent = String::from_utf8_lossy(&raw);
        assert_eq!((sent.matches("Content-ID:").count(), sent.contains("multipart/related")), (2, true));
        let flags = Flags { seen: true, flagged: false, answered: false, draft };
        let m = detail(1, &raw, flags, None, std::slice::from_ref(&ident)).unwrap();
        let back = m.html.unwrap();
        assert_eq!(back.matches(&STANDARD.encode("first picture")).count(), 2, "{back}");
        assert!(back.contains(&STANDARD.encode("second picture")) && back.contains("border:1px solid #ccc"));
        assert_eq!(m.attachments.iter().filter(|a| !a.inline).count(), usize::from(draft));
        assert_eq!(m.summary.has_attachments, draft);
    }
    assert!(crate::outbox::is_rich("<p>Ana</p>") && !crate::outbox::is_rich("Ana <ana@example.test>"));
}
