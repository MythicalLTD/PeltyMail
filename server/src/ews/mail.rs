//! Exchange mail primitives. Item IDs are opaque and can change on move. The caller owns
//! the numeric UID mapping. Folder paths are opaque IDs, except the default `INBOX` alias.

use super::{Creds, Node, call, item_id_xml, messages, parse_utc, x};
use crate::{
    error::{AppError, AppResult},
    jmap::ListFilter,
    mail::{
        imap::Folder,
        parse::{Addr, Flags, Summary},
    },
};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::collections::{HashMap, HashSet};

fn invalid() -> AppError {
    AppError::upstream("Exchange: incomplete mail response")
}

fn checked<'a>(body: &'a Node, op: &str, count: usize) -> AppResult<Vec<&'a Node>> {
    let rows = messages(body);
    if rows.len() != count {
        return Err(invalid());
    }
    let name = format!("{op}ResponseMessage");
    rows.into_iter()
        .map(|r| {
            let n = r.map_err(|e| match e.code.as_str() {
                "ErrorItemNotFound" | "ErrorFolderNotFound" => AppError::NotFound,
                _ => e.into(),
            })?;
            if n.name != name
                || n.attr("ResponseClass") != Some("Success")
                || n.text_of("ResponseCode").as_deref() != Some("NoError")
            {
                return Err(invalid());
            }
            Ok(n)
        })
        .collect()
}

fn distinguished(id: &str) -> String {
    format!(r#"<t:DistinguishedFolderId Id="{}"/>"#, x(id))
}
fn folder_ref(id: &str) -> String {
    if id.eq_ignore_ascii_case("inbox") {
        distinguished("inbox")
    } else {
        format!(r#"<t:FolderId Id="{}"/>"#, x(id))
    }
}
fn field(uri: &str) -> String {
    format!(r#"<t:FieldURI FieldURI="{uri}"/>"#)
}
fn id<'a>(n: &'a Node, kind: &str) -> AppResult<&'a str> {
    n.child(kind)
        .and_then(|n| n.attr("Id"))
        .filter(|v| !v.is_empty())
        .ok_or_else(invalid)
}
const SPECIAL: [(&str, &str); 6] = [
    ("inbox", "inbox"),
    ("drafts", "drafts"),
    ("sentitems", "sent"),
    ("deleteditems", "trash"),
    ("junkemail", "junk"),
    // Exchange's transient submission queue; Outlook hides it and PeltyMail has its own.
    ("outbox", "outbox"),
];

/// Exchange has no well-known ID for Outlook's Archive folder, so match its usual names.
fn archive_by_name(name: &str) -> bool {
    matches!(
        name.trim().to_lowercase().as_str(),
        "archive" | "archiv" | "arhivă" | "arhiva" | "archives" | "archivio" | "archivo" | "archief"
    )
}

pub async fn list_folders(c: &Creds) -> AppResult<Vec<Folder>> {
    // Resolve roles by ID: Exchange display names are localized.
    let ids: String = SPECIAL.iter().map(|(key, _)| distinguished(key)).collect();
    let body = call(c, &format!("<m:GetFolder><m:FolderShape><t:BaseShape>IdOnly</t:BaseShape></m:FolderShape><m:FolderIds>{ids}</m:FolderIds></m:GetFolder>")).await?;
    let mut roles = HashMap::new();
    let replies = messages(&body);
    if replies.len() != SPECIAL.len() {
        return Err(invalid());
    }
    for ((_, role), reply) in SPECIAL.into_iter().zip(replies) {
        match reply {
            Ok(m) => {
                roles.insert(
                    m.find("FolderId")
                        .and_then(|n| n.attr("Id"))
                        .ok_or_else(invalid)?
                        .to_owned(),
                    role,
                );
            }
            Err(e) if e.code == "ErrorFolderNotFound" => (),
            Err(e) => return Err(e.into()),
        }
    }
    let props: String = [
        "folder:DisplayName",
        "folder:FolderClass",
        "folder:ParentFolderId",
        "folder:UnreadCount",
        "folder:TotalCount",
    ]
    .into_iter()
    .map(field)
    .collect();
    let mut folders = Vec::new();
    let mut offset = 0u32;
    loop {
        let body = call(c, &format!(r#"<m:FindFolder Traversal="Deep"><m:FolderShape><t:BaseShape>IdOnly</t:BaseShape><t:AdditionalProperties>{props}</t:AdditionalProperties></m:FolderShape><m:IndexedPageFolderView MaxEntriesReturned="256" Offset="{offset}" BasePoint="Beginning"/><m:ParentFolderIds><t:DistinguishedFolderId Id="msgfolderroot"/></m:ParentFolderIds></m:FindFolder>"#)).await?;
        let root = checked(&body, "FindFolder", 1)?[0]
            .child("RootFolder")
            .ok_or_else(invalid)?;
        for f in &root.child("Folders").ok_or_else(invalid)?.children {
            if f.name != "Folder"
                || !f.text_of("FolderClass").is_none_or(|v| {
                    v.eq_ignore_ascii_case("IPF.Note")
                        || v.to_ascii_lowercase().starts_with("ipf.note.")
                })
            {
                continue;
            }
            let fid = id(f, "FolderId")?;
            let name = f.text_of("DisplayName").ok_or_else(invalid)?;
            let special = roles.get(fid).copied().or_else(|| {
                (archive_by_name(&name) && !roles.values().any(|r| *r == "archive")).then_some("archive")
            });
            if special == Some("outbox") {
                continue;
            }
            folders.push(Folder {
                path: if special == Some("inbox") {
                    "INBOX"
                } else {
                    fid
                }
                .into(),
                name,
                special,
                selectable: true,
                delimiter: None,
                unread: f.text_of("UnreadCount").and_then(|s| s.parse().ok()),
                total: f.text_of("TotalCount").and_then(|s| s.parse().ok()),
                // The inbox is addressed as INBOX, so its children must point there too.
                parent: f.child("ParentFolderId").and_then(|p| p.attr("Id")).map(|pid| {
                    if roles.get(pid) == Some(&"inbox") { "INBOX".to_string() } else { pid.to_string() }
                }),
            });
        }
        if root.attr("IncludesLastItemInRange") == Some("true") {
            // Only the first folder of each role keeps it, as for IMAP.
            let mut seen = HashSet::new();
            for f in folders.iter_mut() {
                if let Some(sp) = f.special
                    && !seen.insert(sp)
                {
                    f.special = None;
                }
            }
            folders.sort_by_key(|f| (crate::mail::imap::rank(f.special), f.name.to_lowercase()));
            return Ok(folders);
        }
        offset = root
            .attr("IndexedPagingOffset")
            .and_then(|s| s.parse().ok())
            .filter(|n| *n > offset)
            .ok_or_else(invalid)?;
    }
}

// ------------------------------------------------------------------ folder changes

/// `None` is the top of the mailbox.
fn parent_ref(parent: Option<&str>) -> String {
    parent.map_or_else(|| distinguished("msgfolderroot"), folder_ref)
}

/// Runs one folder operation and returns the folder id Exchange answers with, if any.
async fn folder_op(c: &Creds, op: &str, attrs: &str, inner: &str) -> AppResult<Option<String>> {
    let body = call(c, &format!("<m:{op}{attrs}>{inner}</m:{op}>")).await?;
    if let Some(Err(e)) = messages(&body).into_iter().next()
        && e.code == "ErrorFolderExists"
    {
        return Err(AppError::bad("there is already a folder with that name here"));
    }
    let m = checked(&body, op, 1)?[0];
    Ok(m.find("FolderId").and_then(|n| n.attr("Id")).map(str::to_owned))
}

pub async fn create_folder(c: &Creds, name: &str, parent: Option<&str>) -> AppResult<String> {
    folder_op(c, "CreateFolder", "", &format!("<m:ParentFolderId>{}</m:ParentFolderId><m:Folders><t:Folder><t:FolderClass>IPF.Note</t:FolderClass><t:DisplayName>{}</t:DisplayName></t:Folder></m:Folders>", parent_ref(parent), x(name)))
        .await?
        .ok_or_else(invalid)
}

pub async fn rename_folder(c: &Creds, path: &str, name: &str) -> AppResult<()> {
    // updating a folder needs its current change key
    let body = call(c, &format!("<m:GetFolder><m:FolderShape><t:BaseShape>IdOnly</t:BaseShape></m:FolderShape><m:FolderIds>{}</m:FolderIds></m:GetFolder>", folder_ref(path))).await?;
    let n = checked(&body, "GetFolder", 1)?[0].find("FolderId").ok_or_else(invalid)?;
    let key = n.attr("ChangeKey").map(|k| format!(r#" ChangeKey="{}""#, x(k))).unwrap_or_default();
    folder_op(c, "UpdateFolder", "", &format!(r#"<m:FolderChanges><t:FolderChange><t:FolderId Id="{}"{key}/><t:Updates><t:SetFolderField>{}<t:Folder><t:DisplayName>{}</t:DisplayName></t:Folder></t:SetFolderField></t:Updates></t:FolderChange></m:FolderChanges>"#, x(path), field("folder:DisplayName"), x(name))).await?;
    Ok(())
}

/// Returns the folder's id afterwards.
pub async fn move_folder(c: &Creds, path: &str, parent: Option<&str>) -> AppResult<String> {
    let new = folder_op(c, "MoveFolder", "", &format!("<m:ToFolderId>{}</m:ToFolderId><m:FolderIds>{}</m:FolderIds>", parent_ref(parent), folder_ref(path))).await?;
    Ok(new.unwrap_or_else(|| path.to_string()))
}

/// Moves the folder, mail and subfolders included, to Deleted Items; `forever` removes it.
pub async fn delete_folder(c: &Creds, path: &str, forever: bool) -> AppResult<()> {
    let mode = if forever { "SoftDelete" } else { "MoveToDeletedItems" };
    folder_op(c, "DeleteFolder", &format!(r#" DeleteType="{mode}""#), &format!("<m:FolderIds>{}</m:FolderIds>", folder_ref(path))).await?;
    Ok(())
}

pub async fn empty_folder(c: &Creds, path: &str) -> AppResult<()> {
    folder_op(c, "EmptyFolder", r#" DeleteType="SoftDelete" DeleteSubFolders="true""#, &format!("<m:FolderIds>{}</m:FolderIds>", folder_ref(path))).await?;
    Ok(())
}

pub async fn is_trash(c: &Creds, path: &str) -> AppResult<bool> {
    let body = call(c, &format!("<m:GetFolder><m:FolderShape><t:BaseShape>IdOnly</t:BaseShape></m:FolderShape><m:FolderIds>{}</m:FolderIds></m:GetFolder>", distinguished("deleteditems"))).await?;
    let id = checked(&body, "GetFolder", 1)?[0].find("FolderId").and_then(|n| n.attr("Id"));
    Ok(id == Some(path))
}

pub async fn mark_all_read(c: &Creds, path: &str) -> AppResult<()> {
    let unread = all_of(&[compare("IsEqualTo", &field("message:IsRead"), "false")]);
    let mut done = HashSet::new();
    loop {
        // read mail drops out of the result, so the next batch is always at the top
        let batch: Vec<String> = find(c, &[path.to_string()], &unread, 200).await?.into_iter().map(|h| h.id).filter(|id| done.insert(id.clone())).collect();
        if batch.is_empty() {
            return Ok(());
        }
        let changes: String = batch.iter().map(|id| format!("<t:ItemChange>{}<t:Updates><t:SetItemField>{}<t:Message><t:IsRead>true</t:IsRead></t:Message></t:SetItemField></t:Updates></t:ItemChange>", item_id_xml(id), field("message:IsRead"))).collect();
        let body = call(c, &format!(r#"<m:UpdateItem MessageDisposition="SaveOnly" ConflictResolution="AlwaysOverwrite"><m:ItemChanges>{changes}</m:ItemChanges></m:UpdateItem>"#)).await?;
        for m in messages(&body) {
            match m {
                Err(e) if e.code != "ErrorItemNotFound" => return Err(e.into()),
                _ => {}
            }
        }
    }
}

// PidTagFlagStatus is supported on Exchange 2010 (item:Flag requires 2013).
const FLAG: &str = r#"<t:ExtendedFieldURI PropertyTag="0x1090" PropertyType="Integer"/>"#;
fn flags(n: &Node) -> Flags {
    Flags {
        seen: n.text_of("IsRead").as_deref() == Some("true"),
        draft: n.text_of("IsDraft").as_deref() == Some("true"),
        answered: false,
        flagged: n.children_named("ExtendedProperty").any(|p| {
            p.child("ExtendedFieldURI")
                .and_then(|u| u.attr("PropertyTag"))
                .is_some_and(|s| s.eq_ignore_ascii_case("0x1090"))
                && p.text_of("Value").as_deref() == Some("2")
        }),
    }
}
fn date(n: &Node) -> Option<i64> {
    n.text_of("DateTimeReceived").and_then(|s| parse_utc(&s))
}
fn addresses(n: &Node, key: &str) -> Vec<Addr> {
    n.child(key)
        .into_iter()
        .flat_map(|p| p.children_named("Mailbox"))
        .filter_map(|m| {
            Some(Addr {
                address: m.text_of("EmailAddress")?,
                name: m.text_of("Name"),
            })
        })
        .collect()
}
/// PidTagTransportMessageHeaders, when it was asked for.
const HEADERS: &str = "0x007D";
fn transport_headers(n: &Node) -> Option<String> {
    n.children_named("ExtendedProperty")
        .find(|p| {
            // the server leaves out the zeros: 0x7d
            p.child("ExtendedFieldURI")
                .and_then(|u| u.attr("PropertyTag"))
                .and_then(|t| u32::from_str_radix(t.trim_start_matches("0x"), 16).ok())
                == Some(0x7d)
        })
        .and_then(|p| p.text_of("Value"))
}
fn summary(n: &Node) -> AppResult<(String, Summary)> {
    let f = flags(n);
    Ok((
        id(n, "ItemId")?.into(),
        Summary {
            uid: 0,
            subject: n.text_of("Subject").unwrap_or_default(),
            from: addresses(n, "From").into_iter().next(),
            to: addresses(n, "ToRecipients"),
            cc: addresses(n, "CcRecipients"),
            date: date(n).unwrap_or_default(),
            seen: f.seen,
            flagged: f.flagged,
            answered: f.answered,
            draft: f.draft,
            size: n
                .text_of("Size")
                .and_then(|s| s.parse().ok())
                .unwrap_or_default(),
            has_attachments: n.text_of("HasAttachments").as_deref() == Some("true"),
            message_id: n.text_of("InternetMessageId"),
            thread_root: n
                .child("ConversationId")
                .and_then(|c| c.attr("Id"))
                .map(str::to_owned),
            thread_count: 1,
            identity: None,
            preview: String::new(),
            body_excerpt: String::new(),
            account_id: None,
            folder: None,
            list_id: None,
            category: None,
            headers: transport_headers(n).map(|h| crate::mail::parse::kept_headers(h.as_bytes())).unwrap_or_default(),
        },
    ))
}
fn get_request(ids: &str, fields: &[&str], mime: bool) -> String {
    let props: String = fields.iter().map(|s| field(s)).collect();
    format!(
        "<m:GetItem><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape><t:IncludeMimeContent>{mime}</t:IncludeMimeContent><t:AdditionalProperties>{props}{FLAG}</t:AdditionalProperties></m:ItemShape><m:ItemIds>{ids}</m:ItemIds></m:GetItem>"
    )
}
fn item(m: &Node) -> AppResult<&Node> {
    m.child("Items")
        .and_then(|i| i.children.first())
        .ok_or_else(invalid)
}

/// What `ListFilter` means to Exchange, or an empty string for the whole folder. Runs
/// on the server so totals and paging stay right.
fn restriction(f: &ListFilter<'_>) -> String {
    let mut parts = Vec::new();
    if f.unread {
        parts.push(compare("IsEqualTo", &field("message:IsRead"), "false"));
    }
    if f.flagged {
        parts.push(compare("IsEqualTo", FLAG, "2"));
    }
    if let Some(t) = f.text.map(str::trim).filter(|t| !t.is_empty()) {
        parts.push(any_text(t));
    }
    if let Some(a) = f.from {
        parts.push(any(&sender_props(), a));
    }
    if let Some(t) = f.before {
        parts.push(compare("IsLessThan", &field("item:DateTimeReceived"), &super::fmt_utc(t)));
    }
    if let Some(t) = f.to.map(str::trim).filter(|t| !t.is_empty()) {
        // Display names often hide the address; the original headers (0x007D) have it.
        parts.push(to_text(t.strip_prefix('*').unwrap_or(t)));
    }
    all_of(&parts)
}

fn compare(op: &str, path: &str, value: &str) -> String {
    format!(
        r#"<t:{op}>{path}<t:FieldURIOrConstant><t:Constant Value="{}"/></t:FieldURIOrConstant></t:{op}>"#,
        x(value)
    )
}
fn prop(tag: &str) -> String {
    format!(r#"<t:ExtendedFieldURI PropertyTag="{tag}" PropertyType="String"/>"#)
}
fn any(paths: &[String], text: &str) -> String {
    let each: String = paths
        .iter()
        .map(|p| format!(r#"<t:Contains ContainmentMode="Substring" ContainmentComparison="IgnoreCase">{p}<t:Constant Value="{}"/></t:Contains>"#, x(text)))
        .collect();
    format!("<t:Or>{each}</t:Or>")
}
/// Sender name, address, and SMTP address (for colleagues on the same Exchange).
fn sender_props() -> Vec<String> {
    ["0x0042", "0x0065", "0x5D02"].map(prop).to_vec()
}
fn any_text(t: &str) -> String {
    let mut paths = sender_props();
    paths.extend(["item:Subject", "item:Body", "item:DisplayTo", "item:DisplayCc"].map(field));
    any(&paths, t)
}
fn to_text(t: &str) -> String {
    any(&[prop("0x007D"), field("item:DisplayTo"), field("item:DisplayCc")], t)
}
fn all_of(parts: &[String]) -> String {
    match parts.len() {
        0 => String::new(),
        1 => format!("<m:Restriction>{}</m:Restriction>", parts[0]),
        _ => format!("<m:Restriction><t:And>{}</t:And></m:Restriction>", parts.concat()),
    }
}

/// Newest received first, zero-based offset, page size 1..=100. Returns (folder total, rows).
/// GetItem hydrates page metadata because FindItem omits recipient collections.
pub async fn list_messages(
    c: &Creds,
    folder: &str,
    offset: u32,
    limit: u32,
    filter: &ListFilter<'_>,
) -> AppResult<(u32, Vec<(String, Summary)>)> {
    if !(1..=100).contains(&limit) {
        return Err(AppError::bad("Exchange page size must be 1..=100"));
    }
    let body=call(c,&format!(r#"<m:FindItem Traversal="Shallow"><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape></m:ItemShape><m:IndexedPageItemView MaxEntriesReturned="{limit}" Offset="{offset}" BasePoint="Beginning"/>{}<m:SortOrder><t:FieldOrder Order="Descending"><t:FieldURI FieldURI="item:DateTimeReceived"/></t:FieldOrder></m:SortOrder><m:ParentFolderIds>{}</m:ParentFolderIds></m:FindItem>"#,restriction(filter),folder_ref(folder))).await?;
    let root = checked(&body, "FindItem", 1)?[0]
        .child("RootFolder")
        .ok_or_else(invalid)?;
    let total = root
        .attr("TotalItemsInView")
        .and_then(|v| v.parse().ok())
        .ok_or_else(invalid)?;
    let rows = &root.child("Items").ok_or_else(invalid)?.children;
    if rows.is_empty() {
        return Ok((total, vec![]));
    }
    let ids = rows
        .iter()
        .map(|r| Ok(id(r, "ItemId")?.to_owned()))
        .collect::<AppResult<Vec<_>>>()?;
    Ok((total, hydrate_with(c, &ids, filter.headers).await?))
}

/// List rows for these items, in the same order.
pub async fn hydrate(c: &Creds, ids: &[String]) -> AppResult<Vec<(String, Summary)>> {
    hydrate_with(c, ids, false).await
}

async fn hydrate_with(c: &Creds, ids: &[String], headers: bool) -> AppResult<Vec<(String, Summary)>> {
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let xml: String = ids.iter().map(|i| item_id_xml(i)).collect();
    let mut request = get_request(
            &xml,
            &[
                "item:Subject",
                "item:DateTimeReceived",
                "item:IsDraft",
                "item:Size",
                "item:HasAttachments",
                "item:ConversationId",
                "message:IsRead",
                "message:From",
                "message:ToRecipients",
                "message:CcRecipients",
                "message:InternetMessageId",
            ],
            false,
        );
    if headers {
        request = request.replacen(FLAG, &format!("{FLAG}{}", prop(HEADERS)), 1);
    }
    let body = call(c, &request).await?;
    checked(&body, "GetItem", ids.len())?
        .into_iter()
        .map(|m| summary(item(m)?))
        .collect()
}

/// A search hit before its details are loaded. `folder` indexes the searched folders.
pub struct Hit {
    pub folder: usize,
    pub id: String,
    pub date: i64,
    seen: bool,
    has_attachments: bool,
}

/// Newest first, up to `limit` per folder. `filter` is a Restriction or a QueryString.
async fn find(c: &Creds, folders: &[String], filter: &str, limit: u32) -> AppResult<Vec<Hit>> {
    let refs: String = folders.iter().map(|f| folder_ref(f)).collect();
    let props: String = ["item:DateTimeReceived", "item:HasAttachments", "message:IsRead"]
        .map(field)
        .concat();
    // The schema wants a Restriction before the sort order and a QueryString last.
    let (before, after) = if filter.starts_with("<m:QueryString") { ("", filter) } else { (filter, "") };
    let body = call(c, &format!(r#"<m:FindItem Traversal="Shallow"><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape><t:AdditionalProperties>{props}</t:AdditionalProperties></m:ItemShape><m:IndexedPageItemView MaxEntriesReturned="{limit}" Offset="0" BasePoint="Beginning"/>{before}<m:SortOrder><t:FieldOrder Order="Descending"><t:FieldURI FieldURI="item:DateTimeReceived"/></t:FieldOrder></m:SortOrder><m:ParentFolderIds>{refs}</m:ParentFolderIds>{after}</m:FindItem>"#)).await?;
    let mut hits = Vec::new();
    for (folder, m) in checked(&body, "FindItem", folders.len())?.into_iter().enumerate() {
        let items = m.child("RootFolder").and_then(|r| r.child("Items")).ok_or_else(invalid)?;
        for n in &items.children {
            hits.push(Hit {
                folder,
                id: id(n, "ItemId")?.into(),
                date: date(n).unwrap_or_default(),
                seen: n.text_of("IsRead").as_deref() == Some("true"),
                has_attachments: n.text_of("HasAttachments").as_deref() == Some("true"),
            });
        }
    }
    hits.sort_by_key(|h| std::cmp::Reverse(h.date));
    Ok(hits)
}

/// Inbox mail received at or after `since`, newest first.
pub async fn received_since(c: &Creds, since: i64) -> AppResult<Vec<Hit>> {
    let when = compare("IsGreaterThanOrEqualTo", &field("item:DateTimeReceived"), &super::fmt_utc(since));
    find(c, &["INBOX".into()], &all_of(&[when]), 100).await
}

/// The other messages of a message's conversation. Exchange can't filter on the
/// conversation id, so match its topic (the bare subject) and compare ids afterwards.
pub async fn conversation(
    c: &Creds,
    item_id: &str,
    folders: &[String],
) -> AppResult<Vec<(usize, String, Summary)>> {
    let body = call(c, &get_request(&item_id_xml(item_id), &["item:ConversationId", "message:ConversationTopic"], false)).await?;
    let n = item(checked(&body, "GetItem", 1)?[0])?;
    let (Some(topic), Ok(conv)) = (n.text_of("ConversationTopic"), id(n, "ConversationId")) else {
        return Ok(vec![]);
    };
    let hits = find(c, folders, &all_of(&[compare("IsEqualTo", &prop("0x0070"), &topic)]), 50).await?;
    let ids: Vec<String> = hits.iter().map(|h| h.id.clone()).collect();
    let rows = hydrate(c, &ids).await?;
    Ok(hits
        .into_iter()
        .zip(rows)
        .filter(|(_, (_, s))| s.thread_root.as_deref() == Some(conv))
        .map(|(h, (id, s))| (h.folder, id, s))
        .collect())
}

#[derive(Clone, Default)]
pub struct Search {
    pub free: Vec<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub unread: bool,
    pub has_attachment: bool,
    pub before: Option<i64>,
    pub after: Option<i64>,
}

/// Exchange's indexed search. It can't be combined with a Restriction.
fn query_string(s: &Search) -> Option<String> {
    let quoted = |t: &str| {
        let t = t.replace('"', " ");
        if t.chars().all(char::is_alphanumeric) { format!("{t}*") } else { format!("\"{}\"", t.trim()) }
    };
    let mut q: Vec<String> = s.free.iter().map(|t| quoted(t)).collect();
    q.extend(s.from.iter().map(|t| format!("from:{}", quoted(t))));
    q.extend(s.to.iter().map(|t| format!("to:{}", quoted(t))));
    (!q.is_empty()).then(|| format!("<m:QueryString>{}</m:QueryString>", x(&q.join(" AND "))))
}

fn search_restriction(s: &Search) -> String {
    let mut parts: Vec<String> = s.free.iter().map(|t| any_text(t)).collect();
    parts.extend(s.from.iter().map(|t| any(&sender_props(), t)));
    parts.extend(s.to.iter().map(|t| to_text(t)));
    if s.unread {
        parts.push(compare("IsEqualTo", &field("message:IsRead"), "false"));
    }
    if s.has_attachment {
        parts.push(compare("IsEqualTo", &field("item:HasAttachments"), "true"));
    }
    let date = field("item:DateTimeReceived");
    parts.extend(s.before.map(|t| compare("IsLessThan", &date, &super::fmt_utc(t))));
    parts.extend(s.after.map(|t| compare("IsGreaterThanOrEqualTo", &date, &super::fmt_utc(t))));
    all_of(&parts)
}

/// Searches several folders at once, newest first.
pub async fn search(c: &Creds, folders: &[String], s: &Search, limit: u32) -> AppResult<Vec<Hit>> {
    let mut hits = match query_string(s) {
        // The index only sees text; the rest is checked on what it returns.
        Some(q) => match find(c, folders, &q, limit.max(200)).await {
            Ok(h) => h,
            Err(e) => {
                tracing::debug!("Exchange indexed search failed ({e}); scanning instead");
                find(c, folders, &search_restriction(s), limit).await?
            }
        },
        None => find(c, folders, &search_restriction(s), limit).await?,
    };
    hits.retain(|h| {
        (!s.unread || !h.seen)
            && (!s.has_attachment || h.has_attachments)
            && s.before.is_none_or(|t| h.date < t)
            && s.after.is_none_or(|t| h.date >= t)
    });
    hits.truncate(limit as usize);
    Ok(hits)
}

/// Marks drafts saved by PeltyMail, so the composer can replace and reopen them.
const DRAFT: &str = r#"<t:ExtendedFieldURI DistinguishedPropertySetId="PublicStrings" PropertyName="PeltyMailDraft" PropertyType="String"/>"#;

pub async fn find_drafts(c: &Creds, draft_id: &str) -> AppResult<Vec<String>> {
    let filter = all_of(&[compare("IsEqualTo", DRAFT, draft_id)]);
    let body = call(c, &format!(r#"<m:FindItem Traversal="Shallow"><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape></m:ItemShape>{filter}<m:ParentFolderIds>{}</m:ParentFolderIds></m:FindItem>"#, distinguished("drafts"))).await?;
    let root = checked(&body, "FindItem", 1)?[0].child("RootFolder").ok_or_else(invalid)?;
    root.child("Items")
        .ok_or_else(invalid)?
        .children
        .iter()
        .map(|n| Ok(id(n, "ItemId")?.to_owned()))
        .collect()
}

pub async fn create_draft(c: &Creds, draft_id: &str, mime: &[u8], bcc: &[String]) -> AppResult<()> {
    let body = call(c, &format!(
        r#"<m:CreateItem MessageDisposition="SaveOnly"><m:SavedItemFolderId>{}</m:SavedItemFolderId><m:Items><t:Message><t:MimeContent>{}</t:MimeContent><t:ExtendedProperty>{DRAFT}<t:Value>{}</t:Value></t:ExtendedProperty>{}<t:IsRead>true</t:IsRead></t:Message></m:Items></m:CreateItem>"#,
        distinguished("drafts"), STANDARD.encode(mime), x(draft_id), bcc_xml(bcc)
    )).await?;
    checked(&body, "CreateItem", 1)?;
    Ok(())
}

/// Full RFC 5322 message (including MIME attachments); does not mark read.
pub async fn raw(c: &Creds, id: &str) -> AppResult<(Vec<u8>, Flags, Option<i64>)> {
    let request = get_request(
        &item_id_xml(id),
        &["message:IsRead", "item:IsDraft", "item:DateTimeReceived", "message:BccRecipients"],
        true,
    )
    .replace(FLAG, &format!("{FLAG}{DRAFT}"));
    let body = call(c, &request).await?;
    let n = item(checked(&body, "GetItem", 1)?[0])?;
    let mut mime = decode_mime(n)?;
    let flags = flags(n);
    if flags.draft {
        mime = draft_headers(n, mime);
    }
    Ok((mime, flags, date(n)))
}

/// Exchange rebuilds the MIME of a draft, so put back what the composer needs from it.
fn draft_headers(n: &Node, mime: Vec<u8>) -> Vec<u8> {
    use crate::mail::parse::raw_header_values;
    let mut head = String::new();
    let draft_id = n.children_named("ExtendedProperty").find(|p| {
        p.child("ExtendedFieldURI").and_then(|u| u.attr("PropertyName")) == Some("PeltyMailDraft")
    });
    if let Some(v) = draft_id.and_then(|p| p.text_of("Value"))
        && raw_header_values(&mime, "X-PeltyMail-Draft").is_empty()
        && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        head.push_str(&format!("X-PeltyMail-Draft: {v}\r\n"));
    }
    let bcc: Vec<String> = addresses(n, "BccRecipients")
        .into_iter()
        .map(|a| a.address)
        .filter(|a| !a.contains(['\r', '\n']))
        .collect();
    if !bcc.is_empty() && raw_header_values(&mime, "Bcc").is_empty() {
        head.push_str(&format!("Bcc: {}\r\n", bcc.join(", ")));
    }
    let mut out = head.into_bytes();
    out.extend(mime);
    out
}
fn decode_mime(n: &Node) -> AppResult<Vec<u8>> {
    let mut s = n.text_of("MimeContent").ok_or_else(invalid)?;
    s.retain(|c| !c.is_ascii_whitespace());
    STANDARD
        .decode(s)
        .map_err(|_| AppError::upstream("Exchange: invalid MIME base64"))
}

/// Send an already composed MIME message and keep a copy in Sent Items. Supply envelope
/// Bcc addresses separately when the MIME builder has stripped the Bcc header.
pub async fn send(c: &Creds, mime: &[u8], bcc: &[String]) -> AppResult<()> {
    let body = call(c, &send_request(mime, bcc)).await?;
    checked(&body, "CreateItem", 1)?;
    Ok(())
}
fn bcc_xml(bcc: &[String]) -> String {
    let mut recipients = String::new();
    if !bcc.is_empty() {
        recipients.push_str("<t:BccRecipients>");
        for addr in bcc {
            recipients.push_str(&format!(
                "<t:Mailbox><t:EmailAddress>{}</t:EmailAddress></t:Mailbox>",
                x(addr)
            ));
        }
        recipients.push_str("</t:BccRecipients>");
    }
    recipients
}
fn send_request(mime: &[u8], bcc: &[String]) -> String {
    let recipients = bcc_xml(bcc);
    format!(
        r#"<m:CreateItem MessageDisposition="SendAndSaveCopy"><m:SavedItemFolderId><t:DistinguishedFolderId Id="sentitems"/></m:SavedItemFolderId><m:Items><t:Message><t:MimeContent>{}</t:MimeContent>{recipients}</t:Message></m:Items></m:CreateItem>"#,
        STANDARD.encode(mime)
    )
}

/// Single-item action. Move/spam return the new ID when supplied by Exchange. `delete`
/// trashes; only explicit `purge` permanently deletes. `archive` requires a destination.
pub async fn action(
    c: &Creds,
    id: &str,
    action: &str,
    target: Option<&str>,
) -> AppResult<Option<String>> {
    let (op, request) = action_request(id, action, target)?;
    let body = call(c, &request).await?;
    Ok(super::returned_item_id(checked(&body, op, 1)?[0]))
}
fn action_request(
    id: &str,
    action: &str,
    target: Option<&str>,
) -> AppResult<(&'static str, String)> {
    let item = item_id_xml(id);
    match action {
        "move" | "archive" | "spam" => {
            let dest = if action == "spam" {
                distinguished("junkemail")
            } else {
                folder_ref(
                    target
                        .filter(|v| !v.is_empty())
                        .ok_or_else(|| AppError::bad("missing target folder"))?,
                )
            };
            Ok((
                "MoveItem",
                format!(
                    "<m:MoveItem><m:ToFolderId>{dest}</m:ToFolderId><m:ItemIds>{item}</m:ItemIds></m:MoveItem>"
                ),
            ))
        }
        "delete" | "purge" => {
            let mode = if action == "delete" {
                "MoveToDeletedItems"
            } else {
                "HardDelete"
            };
            Ok((
                "DeleteItem",
                format!(
                    r#"<m:DeleteItem DeleteType="{mode}"><m:ItemIds>{item}</m:ItemIds></m:DeleteItem>"#
                ),
            ))
        }
        "read" | "unread" | "flag" | "unflag" => {
            let (selector, value) = match action {
                "read" | "unread" => (
                    field("message:IsRead"),
                    format!("<t:IsRead>{}</t:IsRead>", action == "read"),
                ),
                _ => (
                    FLAG.into(),
                    format!(
                        "<t:ExtendedProperty>{FLAG}<t:Value>{}</t:Value></t:ExtendedProperty>",
                        if action == "flag" { 2 } else { 0 }
                    ),
                ),
            };
            Ok((
                "UpdateItem",
                format!(
                    r#"<m:UpdateItem MessageDisposition="SaveOnly" ConflictResolution="AlwaysOverwrite"><m:ItemChanges><t:ItemChange>{item}<t:Updates><t:SetItemField>{selector}<t:Message>{value}</t:Message></t:SetItemField></t:Updates></t:ItemChange></m:ItemChanges></m:UpdateItem>"#
                ),
            ))
        }
        _ => Err(AppError::bad("unknown Exchange mail action")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ews::parse_xml;

    #[test]
    fn mime_and_blind_recipients_round_trip() {
        let bytes = b"Subject: test\r\n\r\n\x00\xff";
        let doc = parse_xml(&send_request(bytes, &["a&b@example.test".into()])).unwrap();
        let msg = doc.find("Message").unwrap();
        assert_eq!(decode_mime(msg).unwrap(), bytes);
        assert_eq!(
            addresses(msg, "BccRecipients")[0].address,
            "a&b@example.test"
        );
        assert!(decode_mime(&parse_xml("<MimeContent>!</MimeContent>").unwrap()).is_err());
    }

    #[test]
    fn summary_keeps_opaque_id_and_flags() {
        let doc=parse_xml(r#"<Message><ItemId Id="A+/="/><IsRead>true</IsRead><ExtendedProperty><ExtendedFieldURI PropertyType="Integer" PropertyTag="0x1090"/><Value>2</Value></ExtendedProperty><DateTimeReceived>1970-01-01T00:01:00Z</DateTimeReceived><From><Mailbox><EmailAddress>a@b.test</EmailAddress></Mailbox></From></Message>"#).unwrap();
        let (id, s) = summary(doc.find("Message").unwrap()).unwrap();
        assert_eq!(id, "A+/=");
        assert!(s.seen && s.flagged);
        assert_eq!(s.date, 60);
        assert_eq!(s.from.unwrap().address, "a@b.test");
    }

    #[test]
    fn filters_become_restrictions() {
        let f = |text, to, unread, flagged| restriction(&ListFilter { text, to, unread, flagged, ..Default::default() });
        assert_eq!(f(Some("  "), None, false, false), "");
        let unread = f(None, None, true, false);
        assert!(unread.contains("message:IsRead") && !unread.contains("<t:And>"));
        let both = f(Some("a&\"b"), Some("*@example.org"), true, true);
        let doc = parse_xml(&format!("<R>{both}</R>")).unwrap();
        assert_eq!(doc.find("And").unwrap().children.len(), 4);
        let constants = |n: &str| {
            let mut v = vec![];
            doc.find_all(n, &mut v);
            v.iter().filter_map(|c| c.attr("Value").map(str::to_owned)).collect::<Vec<_>>()
        };
        let c = constants("Constant");
        assert!(c.contains(&"a&\"b".to_string()) && c.contains(&"@example.org".to_string()));
    }

    #[test]
    fn searches_use_the_index_and_can_fall_back() {
        let s = Search {
            free: vec!["invoice".into(), "a\"b.c".into()],
            from: Some("ana@example.org".into()),
            unread: true,
            ..Default::default()
        };
        let q = parse_xml(&query_string(&s).unwrap()).unwrap();
        assert_eq!(q.find("QueryString").map(|n| n.text.as_str()).unwrap_or(&q.text), "invoice* AND \"a b.c\" AND from:\"ana@example.org\"");
        let doc = parse_xml(&format!("<R>{}</R>", search_restriction(&s))).unwrap();
        assert_eq!(doc.find("And").unwrap().children.len(), 4);
        assert!(query_string(&Search { unread: true, ..Default::default() }).is_none());
    }

    #[test]
    fn drafts_keep_their_id_and_bcc() {
        let doc = parse_xml(r#"<Message><ExtendedProperty><ExtendedFieldURI PropertyName="PeltyMailDraft"/><Value>ab-1</Value></ExtendedProperty><BccRecipients><Mailbox><EmailAddress>b@x.test</EmailAddress></Mailbox></BccRecipients></Message>"#).unwrap();
        let n = doc.find("Message").unwrap();
        let out = draft_headers(n, b"Subject: s\r\n\r\nhi".to_vec());
        assert_eq!(out, b"X-PeltyMail-Draft: ab-1\r\nBcc: b@x.test\r\nSubject: s\r\n\r\nhi");
        assert_eq!(draft_headers(n, out.clone()), out);
    }

    #[test]
    fn mutation_targets_and_errors() {
        assert!(action_request("x", "move", None).is_err());
        let (_, mv) = action_request("<&", "move", Some("INBOX")).unwrap();
        let doc = parse_xml(&mv).unwrap();
        assert_eq!(
            doc.find("DistinguishedFolderId").unwrap().attr("Id"),
            Some("inbox")
        );
        assert_eq!(doc.find("ItemId").unwrap().attr("Id"), Some("<&"));
        assert!(
            action_request("id", "delete", None)
                .unwrap()
                .1
                .contains("MoveToDeletedItems")
        );
        let err=parse_xml(r#"<ResponseMessages><GetItemResponseMessage ResponseClass="Error"><ResponseCode>ErrorItemNotFound</ResponseCode></GetItemResponseMessage></ResponseMessages>"#).unwrap();
        assert!(matches!(
            checked(&err, "GetItem", 1),
            Err(AppError::NotFound)
        ));
        assert!(checked(&err, "GetItem", 2).is_err());
    }
}
