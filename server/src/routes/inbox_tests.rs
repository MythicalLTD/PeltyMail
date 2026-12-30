use super::*;
use crate::{
    entities::{contact, message_index, user},
    mail::ews_mail::tests::{auth_of, setup},
};
use axum::{Router, extract::Path, routing::post};
use sea_orm::{ActiveModelTrait, IntoActiveModel, QueryOrder};
use std::sync::{Arc, Mutex, atomic::{AtomicU32, Ordering}};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

/// uid, headers, days ago, seen, flagged
type Box_ = Vec<(u32, String, i64, bool, bool)>;
type Boxes = Arc<Mutex<BTreeMap<String, Box_>>>;

fn head(from: &str, subject: &str, more: &str) -> String {
    format!("From: {from}\r\nTo: alice@example.org\r\nSubject: {subject}\r\n{more}")
}

/// Just enough IMAP for syncing and moving mail.
async fn imap_server(boxes: Boxes) -> u16 {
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
                    let words: Vec<String> = cmd.replace('"', "").split(' ').map(str::to_string).collect();
                    let has = |set: &str, uid: u32| set == "1:*" || set.split(',').any(|u| u.parse() == Ok(uid));
                    let mut out = String::new();
                    {
                        let mut b = boxes.lock().unwrap();
                        match words.iter().map(String::as_str).collect::<Vec<_>>()[..] {
                            ["CAPABILITY"] => out = "* CAPABILITY IMAP4rev1 MOVE\r\n".into(),
                            ["LIST", ..] => for p in b.keys() {
                                let attr = match p.as_str() { "Trash" => "\\Trash", "Archive" => "\\Archive", "Junk" => "\\Junk", _ => "" };
                                out.push_str(&format!("* LIST ({attr}) \"/\" \"{p}\"\r\n"));
                            },
                            ["STATUS", p, ..] => out = format!("* STATUS \"{p}\" (MESSAGES {})\r\n", b[p].len()),
                            ["SELECT", p] => { open = p.into(); out = format!("* {} EXISTS\r\n* OK [UIDVALIDITY 1] ok\r\n", b[p].len()); }
                            ["UID", "SEARCH", ..] => out = format!("* SEARCH {}\r\n", b[&open].iter().map(|m| m.0.to_string()).collect::<Vec<_>>().join(" ")),
                            ["UID", "FETCH", set, ..] => for (i, m) in b[&open].iter().enumerate().filter(|(_, m)| has(set, m.0)) {
                                let flags = format!("{}{}", if m.3 { "\\Seen " } else { "" }, if m.4 { "\\Flagged" } else { "" });
                                let date = Utc::now() - chrono::Duration::days(m.2);
                                let mut items = format!("UID {} FLAGS ({})", m.0, flags.trim());
                                let block = format!("{}Date: {}\r\n\r\n", m.1, date.to_rfc2822());
                                if cmd.contains("HEADER.FIELDS") {
                                    items = format!("UID {} BODY[HEADER.FIELDS (FROM)] {{{}}}\r\n{block}", m.0, block.len());
                                } else if cmd.contains("HEADER]") {
                                    items.push_str(&format!(" RFC822.SIZE 9 BODY[HEADER] {{{}}}\r\n{block}", block.len()));
                                }
                                out.push_str(&format!("* {} FETCH ({items})\r\n", i + 1));
                            },
                            ["UID", "STORE", set, _, flags] => for m in b.get_mut(&open).unwrap() {
                                if has(set, m.0) { m.3 |= flags.contains("Seen"); }
                            },
                            ["UID", "MOVE", set, to] => {
                                let (gone, stay): (Vec<_>, Vec<_>) = std::mem::take(b.get_mut(&open).unwrap()).into_iter().partition(|m| has(set, m.0));
                                b.insert(open.clone(), stay);
                                b.get_mut(to).unwrap().extend(gone);
                            }
                            ["LOGIN", ..] | ["LOGOUT"] => {}
                            _ => panic!("unexpected IMAP command {cmd}"),
                        }
                    }
                    w.write_all(format!("{out}{tag} OK done\r\n").as_bytes()).await.unwrap();
                }
            });
        }
    });
    port
}

async fn page(state: &AppState, user: &user::Model, acc: i32, query: Value) -> Value {
    crate::routes::mail::messages(State(state.clone()), auth_of(user), Path(acc), Query(serde_json::from_value(query).unwrap())).await.unwrap().0
}
fn uids(v: &Value) -> Vec<u64> {
    v["messages"].as_array().unwrap().iter().map(|m| m["uid"].as_u64().unwrap()).collect()
}

#[tokio::test]
async fn imap_tabs_senders_newsletters_and_cleaning() {
    let (state, user, acc, _) = setup("127.0.0.1".into()).await;
    let news = |n: i64| head("Shop <News@shop.test>", &format!("Offers {n}"), "List-Unsubscribe: <mailto:out@shop.test?subject=stop+1>, <https://shop.test/u>\r\n");
    let boxes: Boxes = Default::default();
    boxes.lock().unwrap().extend([
        ("INBOX".to_string(), vec![
            (1, head("Bo <bo@example.org>", "Hi", ""), 1, false, false),
            (2, news(2), 400, true, false),
            (3, news(3), 100, true, true),
            (4, news(4), 2, false, false),
            (5, head("Shop <no-reply@store.test>", "Your order has been shipped", ""), 1, false, false),
            (6, head("Bank <alerts@bank.test>", "Hello", ""), 1, false, false),
            (7, head("Cara <cara@list.test>", "Hello", "List-Unsubscribe: <https://list.test/u>\r\n"), 1, false, false),
        ]),
        ("Archive".into(), vec![(1, news(0), 10, false, false)]),
        ("Junk".into(), vec![(1, news(0), 10, false, false)]),
        ("Trash".into(), vec![]),
    ]);
    let port = imap_server(boxes.clone()).await;
    let mut a = acc.into_active_model();
    a.auth_type = Set("password".into());
    a.imap_port = Set(port as i32);
    a.imap_security = Set("none".into());
    let acc = a.update(&state.db).await.unwrap();
    contact::ActiveModel { user_id: Set(user.id), email: Set("cara@list.test".into()), times: Set(1), last_used: Set(0), source: Set("local".into()), ..Default::default() }
        .insert(&state.db).await.unwrap();

    // one mail was indexed before there were tabs
    message_index::ActiveModel {
        account_id: Set(acc.id), folder: Set("INBOX".into()), uid: Set(5), seen: Set(false), flagged: Set(false),
        data: Set(state.cipher.seal(&serde_json::to_string(&json!({"uid": 5, "subject": "Your order", "from": {"name": "Shop", "address": "no-reply@store.test"}, "to": [], "cc": [], "date": 9, "seen": false, "flagged": false, "answered": false, "draft": false, "size": 1, "has_attachments": false, "identity": null, "preview": "", "message_id": null, "thread_root": null})).unwrap()).unwrap()),
        msg_date: Set(Some(9)), has_attachment: Set(false), from_addr: Set(Some("no-reply@store.test".into())), ..Default::default()
    }.insert(&state.db).await.unwrap();

    state.idle.sync.start(&state, acc.id);
    for _ in 0..200 {
        let n = MessageIndex::find().filter(message_index::Column::AccountId.eq(acc.id)).count(&state.db).await.unwrap();
        let unsorted = MessageIndex::find().filter(message_index::Column::Folder.eq("INBOX")).filter(message_index::Column::Category.is_null()).count(&state.db).await.unwrap();
        if n == 9 && unsorted == 0 { break }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    let rows = MessageIndex::find().order_by_asc(message_index::Column::Folder).order_by_asc(message_index::Column::Uid).all(&state.db).await.unwrap();
    assert_eq!(rows.iter().map(|r| r.category.as_deref().unwrap_or("-")).collect::<Vec<_>>(),
        ["newsletters", "people", "newsletters", "newsletters", "newsletters", "receipts", "notifications", "people", "-"]);

    let tab = async |c: &str| page(&state, &user, acc.id, json!({"category": c})).await;
    assert_eq!(uids(&tab("people").await), [7, 1]);
    assert_eq!(uids(&tab("newsletters").await), [4, 3, 2]);
    assert_eq!(uids(&page(&state, &user, acc.id, json!({"category": "newsletters", "unread": true})).await), [4]);
    assert_eq!(uids(&page(&state, &user, acc.id, json!({})).await).len(), 7);
    let all = crate::routes::mail::unified(State(state.clone()), auth_of(&user), Query(serde_json::from_value(json!({"category": "people"})).unwrap())).await.unwrap().0;
    assert_eq!((uids(&all).len(), all["total"].as_u64(), all["partial"].as_bool()), (2, Some(2), Some(false)));

    let counts = async || tabs(State(state.clone()), auth_of(&user), Query(AccountQuery { account_id: None })).await.unwrap().0;
    assert_eq!(counts().await, json!({"unread": {"people": 2, "newsletters": 1, "receipts": 1, "notifications": 1}, "more": false}));

    // the user's word counts, for this user only, and can be taken back
    let put = async |a: &str, c: Option<&str>| put_sender(State(state.clone()), auth_of(&user), Json(SenderInput { address: a.into(), category: c.map(Into::into) })).await;
    assert!(put("news@shop.test", Some("nonsense")).await.is_err() && put("nobody", Some("people")).await.is_err());
    _ = put(" News@Shop.test", Some("people")).await.unwrap();
    assert_eq!(uids(&tab("people").await), [7, 4, 3, 2, 1]);
    assert!(uids(&tab("newsletters").await).is_empty());
    assert_eq!(senders(State(state.clone()), auth_of(&user)).await.unwrap().0, json!([{"address": "news@shop.test", "category": "people"}]));
    let other = user::Model { id: user.id + 1, ..user.clone() };
    assert_eq!(MessageIndex::find().filter(category::only(other.id, "people")).filter(message_index::Column::Folder.eq("INBOX")).count(&state.db).await.unwrap(), 2);
    _ = put("news@shop.test", None).await.unwrap();
    assert_eq!(uids(&tab("newsletters").await), [4, 3, 2]);

    // newsletters: Archive counts, Junk does not
    let list = async || newsletters(State(state.clone()), auth_of(&user)).await.unwrap().0;
    let n = list().await;
    assert_eq!(n["senders"].as_array().unwrap().len(), 1);
    let s = &n["senders"][0];
    assert_eq!((&s["name"], &s["count"], &s["read"], &s["inbox"], &s["recent"], &s["way"]), (&json!("Shop"), &json!(4), &json!(2), &json!(3), &json!(2), &json!("mail")));
    assert_eq!((&s["folder"], &s["uid"], &s["unsubscribed_at"]), (&json!("INBOX"), &json!(4), &Value::Null));
    mark_left(&state, user.id, "news@shop.test".into()).await.unwrap();
    _ = put("news@shop.test", None).await.unwrap();
    assert!(list().await["senders"][0]["unsubscribed_at"].as_i64().unwrap() > Utc::now().timestamp() - 60);

    // cleaning: old, not starred, inbox only
    let run = async |action: &str, days, dry| clean(State(state.clone()), auth_of(&user), Json(CleanInput { account_id: acc.id, address: "news@shop.test".into(), action: action.into(), older_than_days: days, dry })).await.map(|r| r.0["count"].as_u64().unwrap());
    let ids = |p: &str| boxes.lock().unwrap()[p].iter().map(|m| m.0).collect::<Vec<_>>();
    assert_eq!((run("delete", 30, true).await.unwrap(), run("delete", 0, true).await.unwrap()), (1, 2));
    assert_eq!(ids("INBOX").len(), 7);
    assert!(run("spam", 0, false).await.is_err());
    assert_eq!(run("delete", 30, false).await.unwrap(), 1);
    assert_eq!((ids("INBOX"), ids("Trash")), (vec![1, 3, 4, 5, 6, 7], vec![2]));
    // without a Trash a delete would be final
    boxes.lock().unwrap().remove("Trash");
    assert!(run("delete", 0, false).await.is_err());
    assert_eq!(run("archive", 0, false).await.unwrap(), 1);
    assert_eq!(ids("INBOX"), [1, 3, 5, 6, 7]);

    // one tab as read
    _ = read(State(state.clone()), auth_of(&user), Json(ReadInput { account_id: Some(acc.id), category: "people".into() })).await.unwrap();
    assert_eq!(boxes.lock().unwrap()["INBOX"].iter().filter(|m| !m.3).map(|m| m.0).collect::<Vec<_>>(), [5, 6]);
    state.idle.sync.stop(acc.id);
}

#[tokio::test]
async fn exchange_tabs_are_read_live() {
    // item N is N days old; every third one is a newsletter, item 4 is starred
    const N: u32 = 130;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/ews", listener.local_addr().unwrap());
    let moved: Arc<Mutex<Vec<String>>> = Default::default();
    let gone = moved.clone();
    let mock = Router::new().route("/ews", post(move |xml: String| async move {
        let between = |x: &str, a: &str, b: &str| x.split_once(a).and_then(|(_, r)| r.split_once(b)).map(|(v, _)| v.to_string());
        let wrap = |m: String| format!("<Envelope><Body><ResponseMessages>{m}</ResponseMessages></Body></Envelope>");
        let ok = |op: &str, body: String| format!("<{op}ResponseMessage ResponseClass=\"Success\"><ResponseCode>NoError</ResponseCode>{body}</{op}ResponseMessage>");
        if xml.contains("<m:FindItem ") {
            let offset: u32 = between(&xml, "Offset=\"", "\"").unwrap().parse().unwrap();
            let max: u32 = between(&xml, "MaxEntriesReturned=\"", "\"").unwrap().parse().unwrap();
            let from = xml.contains("news@shop.test");
            assert_eq!(from, xml.contains("IsLessThan"));
            let hits: Vec<u32> = (1..=N).filter(|i| !from || i % 3 == 0 && *i > 100).collect();
            let items: String = hits.iter().skip(offset as usize).take(max as usize).map(|i| format!("<Message><ItemId Id=\"i{i}\"/></Message>")).collect();
            return wrap(ok("FindItem", format!("<RootFolder TotalItemsInView=\"{}\"><Items>{items}</Items></RootFolder>", hits.len())));
        }
        let ids: Vec<u32> = xml.split("ItemId Id=\"i").skip(1).map(|r| r.split('"').next().unwrap().parse().unwrap()).collect();
        if xml.contains("<m:GetItem>") {
            let headers = xml.contains("0x007D");
            return wrap(ids.iter().map(|i| {
                let news = i % 3 == 0;
                let extra = if headers && news { "<ExtendedProperty><ExtendedFieldURI PropertyTag=\"0x7d\" PropertyType=\"String\"/><Value>Received: x\nList-Unsubscribe: &lt;https://shop.test/u&gt;\nList-Unsubscribe-Post: List-Unsubscribe=One-Click\n\n</Value></ExtendedProperty>" } else { "" };
                let date = (Utc::now() - chrono::Duration::days(*i as i64)).format("%Y-%m-%dT%H:%M:%SZ");
                ok("GetItem", format!("<Items><Message><ItemId Id=\"i{i}\"/><Subject>S{i}</Subject><DateTimeReceived>{date}</DateTimeReceived><IsRead>{}</IsRead><From><Mailbox><Name>N</Name><EmailAddress>{}</EmailAddress></Mailbox></From>{extra}</Message></Items>",
                    news, if news { "News@shop.test" } else { "bo@example.org" }))
            }).collect());
        }
        if xml.contains("<m:DeleteItem") || xml.contains("<m:MoveItem") {
            gone.lock().unwrap().extend(ids.iter().map(|i| format!("i{i}")));
            let op = if xml.contains("<m:DeleteItem") { "DeleteItem" } else { "MoveItem" };
            return wrap(ids.iter().map(|_| ok(op, String::new())).collect());
        }
        if !xml.contains("Id=\"inbox\"") {
            return wrap(ok("GetFolder", "<Folders><Folder><FolderId Id=\"id-trash\"/></Folder></Folders>".into()));
        }
        // folders: only the inbox and the trash
        wrap(["inbox", "", "", "trash", "", ""].iter().map(|f| if f.is_empty() {
            "<GetFolderResponseMessage ResponseClass=\"Error\"><ResponseCode>ErrorFolderNotFound</ResponseCode></GetFolderResponseMessage>".to_string()
        } else { ok("GetFolder", format!("<Folders><Folder><FolderId Id=\"id-{f}\"/></Folder></Folders>")) }).collect())
    }));
    tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });
    let (state, user, acc, _) = setup(url).await;

    let first = page(&state, &user, acc.id, json!({"category": "newsletters"})).await;
    // 50 mails hold 16 newsletters, so it read on
    assert_eq!((uids(&first).len(), &first["next"], &first["partial"]), (33, &json!(2), &json!(true)));
    let second = page(&state, &user, acc.id, json!({"category": "newsletters", "page": 2})).await;
    assert_eq!((uids(&second).len(), &second["has_more"]), (10, &json!(false)));

    let n = newsletters(State(state.clone()), auth_of(&user)).await.unwrap().0;
    let s = &n["senders"][0];
    assert_eq!((&s["address"], &s["name"], &s["count"], &s["read"], &s["way"]), (&json!("news@shop.test"), &json!("N"), &json!(43), &json!(43), &json!("one_click")));
    assert_eq!((&n["partial"], &n["failed"]), (&json!([]), &json!([])));

    let input = |dry| Json(CleanInput { account_id: acc.id, address: "news@shop.test".into(), action: "delete".into(), older_than_days: 100, dry });
    assert_eq!(clean(State(state.clone()), auth_of(&user), input(true)).await.unwrap().0["count"], 10);
    assert!(moved.lock().unwrap().is_empty());
    _ = clean(State(state.clone()), auth_of(&user), input(false)).await.unwrap();
    assert_eq!(moved.lock().unwrap().len(), 10);
}

#[tokio::test]
async fn one_click_posts_once_and_only_outside() {
    let hits = Arc::new(AtomicU32::new(0));
    let h = hits.clone();
    let app = Router::new()
        .route("/u", post(move |body: String| async move {
            assert_eq!(body, "List-Unsubscribe=One-Click");
            h.fetch_add(1, Ordering::SeqCst);
        }))
        .route("/moved", post(|| async { axum::response::Redirect::temporary("/u") }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    assert!(one_click(&format!("{base}/u"), false).await.is_err(), "private address");
    assert!(one_click(&format!("{base}/moved"), true).await.is_err());
    assert_eq!(hits.load(Ordering::SeqCst), 0);
    one_click(&format!("{base}/u"), true).await.unwrap();
    assert_eq!(hits.load(Ordering::SeqCst), 1);
}

#[test]
fn mailto_links() {
    let m = |l: &str| leave_mail(l, 7, "me@example.org");
    let a = m("mailto:out+x1@shop.test?subject=stop+1%20a%0D%0ABcc:%20x@y.z&body=bye&bcc=evil@x.test&attach=/etc/passwd").unwrap();
    assert_eq!((a.identity_id, a.to, a.subject.as_str(), a.text.as_str()), (7, vec!["out+x1@shop.test".to_string()], "stop+1 a  Bcc: x@y.z", "bye"));
    assert!(a.bcc.is_empty() && a.attachments.is_empty());
    let b = m("mailto:out%40shop.test,b@c.d").unwrap();
    assert_eq!((b.to, b.subject.as_str()), (vec!["out@shop.test".to_string()], "unsubscribe"));
    assert!(m("mailto:").is_err());
}
