use super::*;
use crate::{
    entities::{MessageLabel, message_label, user},
    mail::ews_mail::tests::{auth_of, setup},
};
use axum::{Router, routing::{get, post}};
use sea_orm::{ActiveModelTrait, ActiveValue::Set};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

struct Client {
    state: AppState,
    user: user::Model,
    acc: account::Model,
}

impl Client {
    async fn new(auth_type: &str, host: String, port: i32) -> Self {
        let (state, user, acc, _) = setup(host).await;
        let mut a: account::ActiveModel = acc.into();
        a.auth_type = Set(auth_type.into());
        a.imap_port = Set(port);
        a.imap_security = Set("none".into());
        let acc = a.update(&state.db).await.unwrap();
        crate::jmap::forget(acc.id);
        Self { state, user, acc }
    }
    async fn create(&self, name: &str, parent: Option<&str>) -> AppResult<String> {
        let input = CreateInput { name: name.into(), parent: parent.map(Into::into) };
        let r = create(State(self.state.clone()), auth_of(&self.user), Path(self.acc.id), Json(input)).await?;
        Ok(r.0["path"].as_str().unwrap().into())
    }
    async fn update(&self, path: &str, name: &str, parent: Option<&str>) -> AppResult<String> {
        let input = UpdateInput { path: path.into(), name: name.into(), parent: parent.map(Into::into) };
        let r = update(State(self.state.clone()), auth_of(&self.user), Path(self.acc.id), Json(input)).await?;
        Ok(r.0["path"].as_str().unwrap().into())
    }
    async fn delete(&self, path: &str) -> AppResult<()> {
        delete(State(self.state.clone()), auth_of(&self.user), Path(self.acc.id), Query(PathQuery { path: path.into() })).await.map(|_| ())
    }
    async fn empty(&self, path: &str) -> AppResult<()> {
        empty(State(self.state.clone()), auth_of(&self.user), Path(self.acc.id), Json(PathInput { path: path.into() })).await.map(|_| ())
    }
    async fn read(&self, path: &str) -> AppResult<()> {
        mark_read(State(self.state.clone()), auth_of(&self.user), Path(self.acc.id), Json(PathInput { path: path.into() })).await.map(|_| ())
    }
}

// ------------------------------------------------------------------ IMAP

/// Folder path -> (uid, seen, deleted)
type Boxes = Arc<Mutex<BTreeMap<String, Vec<(u32, bool, bool)>>>>;

fn wanted(set: &str, uid: u32) -> bool {
    set == "1:*" || set.split(',').any(|u| u.parse() == Ok(uid))
}

/// Splits a command at its spaces, except inside quotes.
fn words(cmd: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut quoted = false;
    for c in cmd.chars() {
        match c {
            '"' => quoted = !quoted,
            ' ' if !quoted => out.push(String::new()),
            c => out.last_mut().unwrap().push(c),
        }
    }
    out
}

async fn imap_server(boxes: Boxes, caps: &'static str) -> i32 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((sock, _)) = listener.accept().await {
            let boxes = boxes.clone();
            tokio::spawn(async move {
                let (r, mut w) = sock.into_split();
                let mut lines = BufReader::new(r).lines();
                w.write_all(b"* OK ready\r\n").await.unwrap();
                let mut open = String::new();
                while let Ok(Some(line)) = lines.next_line().await {
                    let (tag, cmd) = line.split_once(' ').unwrap();
                    let words: Vec<String> = words(cmd);
                    let mut out = String::new();
                    let mut verdict = "OK done";
                    {
                        let mut b = boxes.lock().unwrap();
                        let expunge = |b: &mut BTreeMap<String, Vec<(u32, bool, bool)>>, open: &str, set: &str, all: bool, out: &mut String| {
                            let list = b.get_mut(open).unwrap();
                            let mut i = 0;
                            while i < list.len() {
                                if wanted(set, list[i].0) && (all || list[i].2) {
                                    list.remove(i);
                                    out.push_str(&format!("* {} EXPUNGE\r\n", i + 1));
                                } else {
                                    i += 1;
                                }
                            }
                        };
                        match words.iter().map(String::as_str).collect::<Vec<_>>()[..] {
                            ["CAPABILITY", ..] => out = format!("* CAPABILITY IMAP4rev1 {caps}\r\n"),
                            ["LIST", ..] => for p in b.keys() {
                                let attr = match p.as_str() { "Trash" => "\\Trash", "Sent" => "\\Sent", _ => "" };
                                out.push_str(&format!("* LIST ({attr}) \"/\" \"{p}\"\r\n"));
                            },
                            ["SELECT", ref p] => match b.get(*p) {
                                Some(l) => { open = p.to_string(); out = format!("* {} EXISTS\r\n", l.len()); }
                                None => verdict = "NO missing",
                            },
                            ["CREATE", p] => { b.insert(p.into(), vec![]); }
                            ["DELETE", p] => {
                                assert_ne!(open, p, "deleted the open folder");
                                assert!(b.remove(p).is_some());
                            }
                            ["RENAME", from, to] => {
                                let below = format!("{from}/");
                                let keys: Vec<String> = b.keys().filter(|k| *k == from || k.starts_with(&below)).cloned().collect();
                                for k in keys { let v = b.remove(&k).unwrap(); b.insert(format!("{to}{}", &k[from.len()..]), v); }
                            }
                            ["UID", "MOVE", set, to] | ["UID", "COPY", set, to] => {
                                let mail: Vec<_> = b[&open].iter().filter(|m| wanted(set, m.0)).cloned().collect();
                                let to = b.get_mut(to).unwrap();
                                for m in mail { to.push((to.len() as u32 + 100, m.1, false)); }
                                if words[1] == "MOVE" { expunge(&mut b, &open, set, true, &mut out); }
                            }
                            ["UID", "SEARCH", what] => {
                                out = "* SEARCH".into();
                                for m in &b[&open] { if what == "ALL" || !m.1 { out.push_str(&format!(" {}", m.0)); } }
                                out.push_str("\r\n");
                            }
                            ["UID", "STORE", set, _, flags] => for m in b.get_mut(&open).unwrap() {
                                if wanted(set, m.0) { m.1 |= flags.contains("Seen"); m.2 |= flags.contains("Deleted"); }
                            },
                            ["UID", "EXPUNGE", set] => expunge(&mut b, &open, set, false, &mut out),
                            ["EXPUNGE"] => expunge(&mut b, &open, "1:*", false, &mut out),
                            ["LOGIN", ..] | ["SUBSCRIBE", _] | ["UNSUBSCRIBE", _] | ["LOGOUT"] => {}
                            _ => { eprintln!("unexpected IMAP command {cmd}"); verdict = "BAD what"; }
                        }
                    }
                    w.write_all(format!("{out}{tag} {verdict}\r\n").as_bytes()).await.unwrap();
                }
            });
        }
    });
    port as i32
}

#[tokio::test]
async fn imap_folders() {
    for caps in ["MOVE UIDPLUS", "UIDPLUS", ""] {
        let boxes: Boxes = Default::default();
        let mail = |uids: &[u32]| uids.iter().map(|u| (*u, false, false)).collect::<Vec<_>>();
        boxes.lock().unwrap().extend([
            ("INBOX".to_string(), mail(&[1, 2])), ("Sent".into(), vec![]), ("Trash".into(), mail(&[1])),
            ("Work".into(), mail(&[1, 2, 3])), ("Work/Old".into(), mail(&[7])), ("Workshop".into(), mail(&[9])),
        ]);
        let port = imap_server(boxes.clone(), caps).await;
        let c = Client::new("password", "127.0.0.1".into(), port).await;
        let names = || boxes.lock().unwrap().keys().cloned().collect::<Vec<_>>();
        let count = |p: &str| boxes.lock().unwrap()[p].len();

        // create
        assert_eq!(c.create("Entwürfe & Co", Some("Work")).await.unwrap(), "Work/Entw&APw-rfe &- Co");
        assert!(c.create("work", None).await.is_ok(), "IMAP names are case sensitive");
        for (bad, parent) in [("a/b", None), ("  ", None), ("Old", Some("Work")), ("x", Some("Nope"))] {
            assert!(c.create(bad, parent).await.is_err(), "{bad}");
        }

        // rename: subfolders come along, and what refers to them keeps pointing there
        let label = crate::entities::label::ActiveModel { user_id: Set(c.user.id), name: Set("Red".into()), color: Set("red".into()), keyword: Set("red".into()), created_at: Set(chrono::Utc::now()), ..Default::default() }.insert(&c.state.db).await.unwrap();
        for (folder, uid) in [("Work", 1), ("Work/Old", 7), ("Workshop", 9)] {
            message_label::ActiveModel { account_id: Set(c.acc.id), folder: Set(folder.into()), uid: Set(uid), label_id: Set(label.id), ..Default::default() }.insert(&c.state.db).await.unwrap();
            c.state.db.execute_raw(Statement::from_string(c.state.db.get_database_backend(), format!("INSERT INTO folder_sync (account_id, folder, uid_validity, ready, synced_at) VALUES ({}, '{folder}', 1, 1, 0)", c.acc.id))).await.unwrap();
        }
        for (name, to) in [("r1", "Work/Old"), ("r2", "Workshop")] {
            rule::ActiveModel { user_id: Set(c.user.id), name: Set(name.into()), enabled: Set(true), conditions: Set("{}".into()), actions: Set(json!({"move_to": to, "star": true}).to_string()), position: Set(0), created_at: Set(chrono::Utc::now()), ..Default::default() }.insert(&c.state.db).await.unwrap();
        }
        // subfolders are found through the index
        index_row(&c, "Work/Old", 7).await;
        assert!(c.update("Sent", "Gone", None).await.is_err());
        assert!(c.update("Work", "Work", Some("Work/Old")).await.is_err());
        assert_eq!(c.update("Work", "Jobs", None).await.unwrap(), "Jobs");
        assert_eq!(names(), ["INBOX", "Jobs", "Jobs/Entw&APw-rfe &- Co", "Jobs/Old", "Sent", "Trash", "Workshop", "work"]);
        let mut labels: Vec<_> = MessageLabel::find().all(&c.state.db).await.unwrap().into_iter().map(|l| l.folder).collect();
        labels.sort();
        assert_eq!(labels, ["Jobs", "Jobs/Old", "Workshop"]);
        let rules: Vec<Value> = Rule::find().all(&c.state.db).await.unwrap().iter().map(|r| serde_json::from_str(&r.actions).unwrap()).collect();
        assert_eq!(rules, [json!({"move_to": "Jobs/Old", "star": true}), json!({"move_to": "Workshop", "star": true})]);
        // move
        assert_eq!(c.update("Workshop", "Workshop", Some("Jobs")).await.unwrap(), "Jobs/Workshop");

        // mark all read
        c.read("Jobs").await.unwrap();
        assert!(boxes.lock().unwrap()["Jobs"].iter().all(|m| m.1));
        assert!(boxes.lock().unwrap()["INBOX"].iter().all(|m| !m.1));

        // delete: 3 + 1 + 1 messages end up in Trash
        assert!(c.delete("INBOX").await.is_err());
        c.delete("Jobs").await.unwrap();
        assert_eq!(names(), ["INBOX", "Sent", "Trash", "work"]);
        assert_eq!(count("Trash"), 6);

        // empty
        assert!(c.empty("INBOX").await.is_err());
        c.empty("Trash").await.unwrap();
        assert_eq!((count("Trash"), count("INBOX")), (0, 2));
        c.empty("Trash").await.unwrap();
    }
}

async fn index_row(c: &Client, folder: &str, uid: u32) {
    message_index::ActiveModel {
        account_id: Set(c.acc.id),
        folder: Set(folder.into()),
        uid: Set(uid as i64),
        seen: Set(false),
        flagged: Set(false),
        data: Set(String::new()),
        has_attachment: Set(false),
        ..Default::default()
    }
    .insert(&c.state.db)
    .await
    .unwrap();
}

#[test]
fn new_folders_go_below_the_inbox_when_the_server_wants_it() {
    let f = |path: &str| Folder { path: path.into(), name: path.rsplit('.').next().unwrap().into(), delimiter: Some(".".into()), special: None, selectable: true, unread: None, total: None, parent: None };
    let courier = [f("INBOX"), f("INBOX.Sent")];
    assert_eq!(imap_path("Neu", None, &courier).unwrap(), "INBOX.Neu");
    assert_eq!(imap_path("Neu", None, &[f("INBOX"), f("Sent")]).unwrap(), "Neu");
    assert_eq!(imap_path("Neu", None, &[f("INBOX")]).unwrap(), "Neu");
}

// ------------------------------------------------------------------ JMAP

#[derive(Default)]
struct Jmap {
    /// id -> (name, parent, role)
    boxes: BTreeMap<String, (String, Option<String>, Option<&'static str>)>,
    /// id -> (mailboxes, seen)
    mail: BTreeMap<String, (Vec<String>, bool)>,
}

fn jmap_call(j: &mut Jmap, name: &str, a: &Value, before: &[Value]) -> Value {
    match name {
        "Mailbox/get" => json!({"list": j.boxes.iter().map(|(id, (n, p, r))| json!({"id": id, "name": n, "parentId": p, "role": r, "totalEmails": 0, "unreadEmails": 0})).collect::<Vec<_>>()}),
        "Mailbox/set" => {
            if let Some((_, c)) = a["create"].as_object().into_iter().flatten().next() {
                j.boxes.insert("new".into(), (c["name"].as_str().unwrap().into(), c["parentId"].as_str().map(Into::into), None));
                return json!({"created": {"n": {"id": "new"}}});
            }
            for (id, c) in a["update"].as_object().into_iter().flatten() {
                let b = j.boxes.get_mut(id).unwrap();
                (b.0, b.1) = (c["name"].as_str().unwrap().into(), c["parentId"].as_str().map(Into::into));
            }
            for id in a["destroy"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                if j.mail.values().any(|m| m.0.iter().any(|b| b == id)) { return json!({"notDestroyed": {id: {"type": "mailboxHasEmail"}}}); }
                if j.boxes.values().any(|b| b.1.as_deref() == Some(id)) { return json!({"notDestroyed": {id: {"type": "mailboxHasChild"}}}); }
                j.boxes.remove(id);
            }
            json!({})
        }
        "Email/query" => {
            let b = a["filter"]["inMailbox"].as_str().unwrap();
            let unseen = a["filter"]["notKeyword"] == "$seen";
            json!({"ids": j.mail.iter().filter(|(_, m)| m.0.iter().any(|x| x == b) && !(unseen && m.1)).map(|(id, _)| id).take(200).collect::<Vec<_>>()})
        }
        "Email/get" => json!({"list": before[0]["ids"].as_array().unwrap().iter().map(|id| {
            let boxes: serde_json::Map<String, Value> = j.mail[id.as_str().unwrap()].0.iter().map(|b| (b.clone(), json!(true))).collect();
            json!({"id": id, "mailboxIds": boxes})
        }).collect::<Vec<_>>()}),
        "Email/set" => {
            for (id, u) in a["update"].as_object().into_iter().flatten() {
                let m = j.mail.get_mut(id).unwrap();
                for (k, v) in u.as_object().unwrap() {
                    match k.as_str() {
                        "keywords/$seen" => m.1 = true,
                        "mailboxIds" => m.0 = v.as_object().unwrap().keys().cloned().collect(),
                        k => { let b = k.strip_prefix("mailboxIds/").unwrap(); assert!(v.is_null()); m.0.retain(|x| x != b); }
                    }
                }
            }
            for id in a["destroy"].as_array().into_iter().flatten().filter_map(Value::as_str) { j.mail.remove(id); }
            json!({})
        }
        other => panic!("unexpected JMAP call {other}"),
    }
}

#[tokio::test]
async fn jmap_folders() {
    let j = Arc::new(Mutex::new(Jmap::default()));
    {
        let mut j = j.lock().unwrap();
        for (id, name, parent, role) in [("i", "Inbox", None, Some("inbox")), ("t", "Trash", None, Some("trash")), ("w", "Work", None, None), ("o", "Old", Some("w"), None)] {
            j.boxes.insert(id.into(), (name.into(), parent.map(Into::into), role));
        }
        for n in 0..450 { j.mail.insert(format!("w{n}"), (vec!["w".into()], false)); }
        j.mail.insert("both".into(), (vec!["o".into(), "i".into()], false));
        j.mail.insert("bin".into(), (vec!["t".into()], false));
    }
    let server = j.clone();
    let app = Router::new()
        .route("/jmap/session", get(|| async { Json(json!({"primaryAccounts": {"urn:ietf:params:jmap:mail": "a"}, "apiUrl": "/jmap/api", "downloadUrl": "/d", "uploadUrl": "/u", "capabilities": {}})) }))
        .route("/jmap/api", post(move |Json(b): Json<Value>| async move {
            let mut j = server.lock().unwrap();
            let mut out: Vec<Value> = vec![];
            for c in b["methodCalls"].as_array().unwrap() { let r = jmap_call(&mut j, c[0].as_str().unwrap(), &c[1], &out); out.push(r); }
            Json(json!({"methodResponses": out.into_iter().map(|r| json!(["x", r, "c"])).collect::<Vec<_>>()}))
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/jmap/session", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let c = Client::new("jmap", url, 0).await;

    assert_eq!(c.create("Neu", Some("Work")).await.unwrap(), "Work/Neu");
    assert!(c.create("neu", Some("Work")).await.is_err());
    assert_eq!(c.update("Work", "Jobs", None).await.unwrap(), "Jobs");
    assert_eq!(c.update("Jobs/Neu", "Neu", None).await.unwrap(), "Neu");
    assert!(c.update("Jobs", "Jobs", Some("Jobs/Old")).await.is_err());
    c.read("Jobs").await.unwrap();
    assert_eq!(j.lock().unwrap().mail.values().filter(|m| m.1).count(), 450);
    c.delete("Jobs").await.unwrap();
    {
        let j = j.lock().unwrap();
        assert_eq!(j.boxes.keys().collect::<Vec<_>>(), ["i", "new", "t"]);
        assert_eq!(j.mail["both"].0, ["i"], "mail that is also elsewhere stays there");
        assert_eq!(j.mail.values().filter(|m| m.0 == ["t"]).count(), 451);
    }
    assert!(c.empty("INBOX").await.is_err());
    c.empty("Trash").await.unwrap();
    assert_eq!(j.lock().unwrap().mail.keys().collect::<Vec<_>>(), ["both"]);
}

// ------------------------------------------------------------------ Exchange

#[tokio::test]
async fn exchange_folders() {
    let log: Arc<Mutex<Vec<String>>> = Default::default();
    let unread = Arc::new(Mutex::new(450usize));
    let (l, u) = (log.clone(), unread.clone());
    let app = Router::new().route("/ews", post(move |xml: String| async move {
        let ok = |op: &str, body: &str| format!("<{op}ResponseMessage ResponseClass=\"Success\"><ResponseCode>NoError</ResponseCode>{body}</{op}ResponseMessage>");
        let id = |id: &str| format!("<Folders><Folder><FolderId Id=\"{id}\" ChangeKey=\"ck-{id}\"/></Folder></Folders>");
        let inner = if xml.contains("<m:GetFolder>") {
            // inbox and deleteditems are known by role; anything else by id
            let mut out = String::new();
            for part in xml.split("FolderId Id=\"").skip(1) {
                let key = part.split('"').next().unwrap();
                out += &match key {
                    "inbox" => ok("GetFolder", &id("i")),
                    "deleteditems" => ok("GetFolder", &id("t")),
                    "w" | "o" => ok("GetFolder", &id(key)),
                    _ => "<GetFolderResponseMessage ResponseClass=\"Error\"><ResponseCode>ErrorFolderNotFound</ResponseCode></GetFolderResponseMessage>".into(),
                };
            }
            out
        } else if xml.contains("<m:FindFolder ") {
            let f = |id: &str, parent: &str, name: &str| format!("<Folder><FolderId Id=\"{id}\"/><ParentFolderId Id=\"{parent}\"/><FolderClass>IPF.Note</FolderClass><DisplayName>{name}</DisplayName><TotalCount>1</TotalCount><UnreadCount>0</UnreadCount></Folder>");
            ok("FindFolder", &format!("<RootFolder IncludesLastItemInRange=\"true\"><Folders>{}{}{}{}{}</Folders></RootFolder>", f("i", "root", "Posteingang"), f("t", "root", "Papierkorb"), f("w", "root", "Work"), f("o", "w", "Old"), f("g", "t", "Gone")))
        } else if xml.contains("<m:FindItem ") {
            assert!(xml.contains("message:IsRead"));
            let n = (*u.lock().unwrap()).min(200);
            ok("FindItem", &format!("<RootFolder><Items>{}</Items></RootFolder>", (0..n).map(|i| format!("<Message><ItemId Id=\"m{}\"/><IsRead>false</IsRead></Message>", *u.lock().unwrap() - i)).collect::<String>()))
        } else if xml.contains("<m:UpdateItem ") {
            let n = xml.matches("<t:IsRead>true</t:IsRead>").count();
            *u.lock().unwrap() -= n;
            ok("UpdateItem", "").repeat(n)
        } else {
            let op = ["CreateFolder", "UpdateFolder", "MoveFolder", "DeleteFolder", "EmptyFolder"].into_iter().find(|o| xml.contains(&format!("<m:{o}"))).unwrap();
            let start = xml.find(&format!("<m:{op}")).unwrap();
            l.lock().unwrap().push(xml[start..].split(&format!("</m:{op}>")).next().unwrap().to_string());
            if xml.contains("Taken") {
                format!("<{op}ResponseMessage ResponseClass=\"Error\"><ResponseCode>ErrorFolderExists</ResponseCode></{op}ResponseMessage>")
            } else {
                ok(op, &if op == "CreateFolder" { id("n") } else if op == "MoveFolder" { id("w") } else { String::new() })
            }
        };
        format!("<Envelope><Body><ResponseMessages>{inner}</ResponseMessages></Body></Envelope>")
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/ews", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let c = Client::new("ews", url, 0).await;
    let last = || log.lock().unwrap().last().unwrap().clone();

    assert_eq!(c.create("R & D", Some("INBOX")).await.unwrap(), "n");
    assert!(last().contains("<t:DistinguishedFolderId Id=\"inbox\"/>") && last().contains("R &amp; D"));
    let e = c.create("Taken", None).await.unwrap_err();
    assert!(e.to_string().contains("already a folder"), "{e}");
    assert!(last().contains("msgfolderroot"));

    // renaming in place doesn't move, moving doesn't rename
    log.lock().unwrap().clear();
    assert_eq!(c.update("w", "Jobs", None).await.unwrap(), "w");
    assert_eq!(log.lock().unwrap().len(), 1);
    assert!(last().contains("ChangeKey=\"ck-w\"") && last().contains("<t:DisplayName>Jobs</t:DisplayName>"));
    c.update("w", "Work", Some("INBOX")).await.unwrap();
    assert_eq!(log.lock().unwrap().len(), 2);
    assert!(last().starts_with("<m:MoveFolder"));
    assert!(c.update("w", "Work", Some("o")).await.is_err());
    assert!(c.update("INBOX", "x", None).await.is_err());

    c.delete("w").await.unwrap();
    assert!(last().contains("MoveToDeletedItems"));
    c.delete("g").await.unwrap();
    assert!(last().contains("SoftDelete"), "already in Trash");
    assert!(c.delete("t").await.is_err());

    assert!(c.empty("INBOX").await.is_err());
    c.empty("t").await.unwrap();
    assert!(last().contains("DeleteSubFolders=\"true\""));
    c.read("INBOX").await.unwrap();
    assert_eq!(*unread.lock().unwrap(), 0);
}
