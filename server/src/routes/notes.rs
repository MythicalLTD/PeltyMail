//! PeltyNotes. Every client keeps all notes itself (search, links and the graph work without the
//! server) and asks here for what changed. `seq` orders the changes of a user, `rev` counts those
//! of one note: whoever saves on top of an old `rev` gets the newer note back instead.

use std::{collections::HashMap, io::Write, sync::LazyLock};

use axum::{
    Json,
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use chrono::Utc;
use regex::Regex;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, IntoActiveModel, QueryFilter, QueryOrder,
    QuerySelect,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::{
    auth::AuthUser,
    crypto,
    entities::{Note, NoteFile, NoteVersion, note, note_file, note_version},
    error::{AppError, AppResult},
    state::AppState,
};

pub const MAX_FILE: usize = 25 * 1024 * 1024;
const MAX_FILES: i64 = 1024 * 1024 * 1024;
const MAX_BODY: usize = 2 * 1024 * 1024;
const BATCH: u64 = 500;
const KEEP_VERSIONS: u64 = 60;
/// Someone who writes for an hour gets a handful of versions, not one per word.
const VERSION_SECONDS: i64 = 10 * 60;

const LIVE: i32 = 0;
const TRASH: i32 = 1;
const GONE: i32 = 2;

/// One change at a time, so that `seq` has no holes a client could miss.
static WRITING: Mutex<()> = Mutex::const_new(());

#[derive(Serialize, Debug)]
pub struct NoteOut {
    pub key: String,
    pub title: String,
    pub folder: String,
    pub body: String,
    pub pinned: bool,
    pub trashed: bool,
    pub gone: bool,
    pub rev: i32,
    pub seq: i64,
    /// Address of the public page.
    pub public: Option<String>,
    pub public_theme: String,
    pub created_at: i64,
    pub updated_at: i64,
}

fn out(state: &AppState, n: note::Model) -> AppResult<NoteOut> {
    let origin = state.cfg.public_url.as_str().trim_end_matches('/');
    Ok(NoteOut {
        title: state.cipher.open(&n.title)?,
        folder: state.cipher.open(&n.folder)?,
        body: state.cipher.open(&n.body)?,
        key: n.key,
        pinned: n.pinned,
        trashed: n.state == TRASH,
        gone: n.state == GONE,
        rev: n.rev,
        seq: n.seq,
        public: n.public_token.map(|t| format!("{origin}/p/{t}")),
        public_theme: n.public_theme,
        created_at: n.created_at,
        updated_at: n.updated_at,
    })
}

fn check_key(key: &str) -> AppResult<()> {
    if (8..=64).contains(&key.len()) && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        Ok(())
    } else {
        Err(AppError::bad("bad key"))
    }
}

async fn find(state: &AppState, user_id: i32, key: &str) -> AppResult<Option<note::Model>> {
    Ok(Note::find()
        .filter(note::Column::UserId.eq(user_id))
        .filter(note::Column::Key.eq(key))
        .one(&state.db)
        .await?)
}

/// Call while holding `WRITING`.
async fn next_seq(state: &AppState, user_id: i32) -> AppResult<i64> {
    let last: Option<i64> = Note::find()
        .select_only()
        .column(note::Column::Seq)
        .filter(note::Column::UserId.eq(user_id))
        .order_by_desc(note::Column::Seq)
        .limit(1)
        .into_tuple()
        .one(&state.db)
        .await?;
    Ok(last.unwrap_or(0) + 1)
}

fn changed(state: &AppState, user_id: i32) {
    state.events.send(user_id, json!({"type": "notes_changed"}));
}

#[derive(Deserialize)]
pub struct Since {
    #[serde(default)]
    pub since: i64,
}

pub async fn list(State(state): State<AppState>, AuthUser { user, .. }: AuthUser, Query(q): Query<Since>) -> AppResult<Json<Value>> {
    let rows = Note::find()
        .filter(note::Column::UserId.eq(user.id))
        .filter(note::Column::Seq.gt(q.since))
        .order_by_asc(note::Column::Seq)
        .limit(BATCH)
        .all(&state.db)
        .await?;
    let more = rows.len() as u64 == BATCH;
    let seq = rows.last().map_or(q.since, |n| n.seq);
    // less than what the device has seen when this server was restored from a backup
    let last = match rows.last() {
        Some(n) => n.seq,
        None => Note::find()
            .filter(note::Column::UserId.eq(user.id))
            .order_by_desc(note::Column::Seq)
            .one(&state.db)
            .await?
            .map_or(0, |n| n.seq),
    };
    let notes: Vec<NoteOut> = rows.into_iter().map(|n| out(&state, n)).collect::<AppResult<_>>()?;
    Ok(Json(json!({
        "notes": notes,
        "seq": seq,
        "last": last,
        "more": more,
        "files": file_list(&state, user.id).await?,
        "can_publish": can_publish(&state).await,
    })))
}

#[derive(Deserialize)]
pub struct NoteInput {
    title: String,
    #[serde(default)]
    folder: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    pinned: bool,
    #[serde(default)]
    trashed: bool,
    /// The version this change was made on, 0 for a new note.
    #[serde(default)]
    rev: i32,
    created_at: Option<i64>,
    updated_at: Option<i64>,
}

pub async fn save(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(key): Path<String>,
    Json(input): Json<NoteInput>,
) -> AppResult<Response> {
    check_key(&key)?;
    let title = input.title.trim();
    if title.is_empty() || title.chars().count() > 250 || input.folder.chars().count() > 500 {
        return Err(AppError::bad("The title is missing or too long"));
    }
    if input.body.len() > MAX_BODY {
        return Err(AppError::bad("This note is too long. Split it into several notes."));
    }
    let folder = input.folder.split('/').map(str::trim).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("/");
    let now = Utc::now().timestamp();
    // a device with a wrong clock must not put notes in the future
    let at = |t: Option<i64>| t.filter(|t| (0..=now + 60).contains(t)).unwrap_or(now);
    let state_now = if input.trashed { TRASH } else { LIVE };

    let _one = WRITING.lock().await;
    let old = find(&state, user.id, &key).await?;
    let saved = match old {
        None => {
            note::ActiveModel {
                user_id: Set(user.id),
                key: Set(key),
                title: Set(state.cipher.seal(title)?),
                folder: Set(state.cipher.seal(&folder)?),
                body: Set(state.cipher.seal(&input.body)?),
                pinned: Set(input.pinned),
                state: Set(state_now),
                rev: Set(1),
                seq: Set(next_seq(&state, user.id).await?),
                public_token: Set(None),
                public_theme: Set(String::new()),
                created_at: Set(at(input.created_at)),
                updated_at: Set(at(input.updated_at)),
                ..Default::default()
            }
            .insert(&state.db)
            .await?
        }
        Some(old) => {
            let before = out(&state, old.clone())?;
            let same_text = before.title == title && before.body == input.body;
            if same_text && before.folder == folder && before.pinned == input.pinned && old.state == state_now {
                // sent twice, because the first answer got lost
                return Ok(Json(before).into_response());
            }
            if old.rev != input.rev || old.state == GONE {
                return Ok((StatusCode::CONFLICT, Json(json!({"error": "This note was changed elsewhere", "note": before}))).into_response());
            }
            if !same_text {
                keep_version(&state, &old, before.body.len() > 200 && input.body.len() < before.body.len() / 2).await?;
            }
            let rev = old.rev + 1;
            let mut am = old.into_active_model();
            am.title = Set(state.cipher.seal(title)?);
            am.folder = Set(state.cipher.seal(&folder)?);
            am.body = Set(state.cipher.seal(&input.body)?);
            am.pinned = Set(input.pinned);
            am.state = Set(state_now);
            if input.trashed {
                am.public_token = Set(None);
            }
            am.rev = Set(rev);
            am.seq = Set(next_seq(&state, user.id).await?);
            if !same_text {
                am.updated_at = Set(at(input.updated_at));
            }
            am.update(&state.db).await?
        }
    };
    changed(&state, user.id);
    Ok(Json(out(&state, saved)?).into_response())
}

async fn keep_version(state: &AppState, old: &note::Model, always: bool) -> AppResult<()> {
    let of_note = || NoteVersion::find().filter(note_version::Column::NoteId.eq(old.id));
    let now = Utc::now().timestamp();
    let last = of_note().order_by_desc(note_version::Column::Id).one(&state.db).await?;
    if old.body.is_empty() || (!always && last.is_some_and(|v| now - v.created_at < VERSION_SECONDS)) {
        return Ok(());
    }
    note_version::ActiveModel {
        note_id: Set(old.id),
        title: Set(old.title.clone()),
        body: Set(old.body.clone()),
        created_at: Set(now),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;
    let extra: Vec<i32> = of_note()
        .select_only()
        .column(note_version::Column::Id)
        .order_by_desc(note_version::Column::Id)
        .offset(KEEP_VERSIONS)
        .limit(1000)
        .into_tuple()
        .all(&state.db)
        .await?;
    if !extra.is_empty() {
        NoteVersion::delete_many().filter(note_version::Column::Id.is_in(extra)).exec(&state.db).await?;
    }
    Ok(())
}

/// Deletes for good. An empty row stays, so that the other devices delete it too.
pub async fn purge(State(state): State<AppState>, AuthUser { user, .. }: AuthUser, Path(key): Path<String>) -> AppResult<Json<Value>> {
    let _one = WRITING.lock().await;
    let old = find(&state, user.id, &key).await?.ok_or(AppError::NotFound)?;
    if old.state == LIVE {
        return Err(AppError::bad("Move the note to the trash first"));
    }
    NoteVersion::delete_many().filter(note_version::Column::NoteId.eq(old.id)).exec(&state.db).await?;
    let rev = old.rev + 1;
    let mut am = old.into_active_model();
    am.title = Set(String::new());
    am.folder = Set(String::new());
    am.body = Set(String::new());
    am.public_token = Set(None);
    am.state = Set(GONE);
    am.rev = Set(rev);
    am.seq = Set(next_seq(&state, user.id).await?);
    am.update(&state.db).await?;
    changed(&state, user.id);
    Ok(Json(json!({"ok": true})))
}

pub async fn versions(State(state): State<AppState>, AuthUser { user, .. }: AuthUser, Path(key): Path<String>) -> AppResult<Json<Vec<Value>>> {
    let n = find(&state, user.id, &key).await?.ok_or(AppError::NotFound)?;
    let rows: Vec<(i32, i64)> = NoteVersion::find()
        .select_only()
        .column(note_version::Column::Id)
        .column(note_version::Column::CreatedAt)
        .filter(note_version::Column::NoteId.eq(n.id))
        .order_by_desc(note_version::Column::Id)
        .into_tuple()
        .all(&state.db)
        .await?;
    Ok(Json(rows.into_iter().map(|(id, at)| json!({"id": id, "created_at": at})).collect()))
}

pub async fn version(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path((key, id)): Path<(String, i32)>,
) -> AppResult<Json<Value>> {
    let n = find(&state, user.id, &key).await?.ok_or(AppError::NotFound)?;
    let v = NoteVersion::find_by_id(id).one(&state.db).await?.filter(|v| v.note_id == n.id).ok_or(AppError::NotFound)?;
    Ok(Json(json!({"title": state.cipher.open(&v.title)?, "body": state.cipher.open(&v.body)?, "created_at": v.created_at})))
}

// ------------------------------------------------------------------ files

type FileMeta = (String, String, String, i64, i64);

async fn file_list(state: &AppState, user_id: i32) -> AppResult<Vec<Value>> {
    let rows: Vec<FileMeta> = NoteFile::find()
        .select_only()
        .columns([
            note_file::Column::Key,
            note_file::Column::Name,
            note_file::Column::Mime,
            note_file::Column::Size,
            note_file::Column::CreatedAt,
        ])
        .filter(note_file::Column::UserId.eq(user_id))
        .order_by_asc(note_file::Column::Id)
        .into_tuple()
        .all(&state.db)
        .await?;
    rows.into_iter()
        .map(|(key, name, mime, size, at)| Ok(json!({"key": key, "name": state.cipher.open(&name)?, "mime": mime, "size": size, "created_at": at})))
        .collect()
}

async fn find_file(state: &AppState, user_id: i32, key: &str) -> AppResult<note_file::Model> {
    NoteFile::find()
        .filter(note_file::Column::UserId.eq(user_id))
        .filter(note_file::Column::Key.eq(key))
        .one(&state.db)
        .await?
        .ok_or(AppError::NotFound)
}

#[derive(Deserialize)]
pub struct FileName {
    name: String,
}

pub async fn add_file(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(key): Path<String>,
    Query(q): Query<FileName>,
    headers: HeaderMap,
    data: Bytes,
) -> AppResult<Json<Value>> {
    check_key(&key)?;
    let name: String = q.name.chars().filter(|c| !c.is_control() && !"[]|#^/\\".contains(*c)).take(200).collect();
    if name.trim().is_empty() || data.is_empty() {
        return Err(AppError::bad("This file is empty or has no name"));
    }
    let sizes: Vec<i64> = NoteFile::find()
        .select_only()
        .column(note_file::Column::Size)
        .filter(note_file::Column::UserId.eq(user.id))
        .into_tuple()
        .all(&state.db)
        .await?;
    if sizes.iter().sum::<i64>() + data.len() as i64 > MAX_FILES {
        return Err(AppError::bad("The files in your notes are limited to 1 GB in total"));
    }
    let mime = headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("application/octet-stream");
    let row = note_file::ActiveModel {
        user_id: Set(user.id),
        key: Set(key.clone()),
        name: Set(state.cipher.seal(name.trim())?),
        mime: Set(mime.chars().take(100).collect()),
        size: Set(data.len() as i64),
        data: Set(state.cipher.encrypt_bytes(&data)?),
        created_at: Set(Utc::now().timestamp()),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;
    changed(&state, user.id);
    Ok(Json(json!({"key": key, "name": name.trim(), "mime": row.mime, "size": row.size, "created_at": row.created_at})))
}

pub async fn delete_file(State(state): State<AppState>, AuthUser { user, .. }: AuthUser, Path(key): Path<String>) -> AppResult<Json<Value>> {
    NoteFile::delete_many()
        .filter(note_file::Column::UserId.eq(user.id))
        .filter(note_file::Column::Key.eq(key))
        .exec(&state.db)
        .await?;
    changed(&state, user.id);
    Ok(Json(json!({"ok": true})))
}

pub async fn file(State(state): State<AppState>, AuthUser { user, .. }: AuthUser, Path(key): Path<String>) -> AppResult<Response> {
    serve(&state, find_file(&state, user.id, &key).await?)
}

/// Files come from the same address as the mail, so nothing in them may run there.
fn serve(state: &AppState, f: note_file::Model) -> AppResult<Response> {
    let name = state.cipher.open(&f.name)?;
    let data = state.cipher.decrypt_bytes(&f.data)?;
    let shown = matches!(
        f.mime.as_str(),
        "image/png" | "image/jpeg" | "image/gif" | "image/webp" | "image/avif" | "image/svg+xml" | "application/pdf" | "audio/mpeg" | "audio/mp4" | "audio/ogg" | "audio/wav" | "video/mp4" | "video/webm"
    );
    let mime = if shown { f.mime } else { "application/octet-stream".into() };
    // a sandboxed PDF stays blank in the browser, so it is downloaded as well
    let how = if shown && mime != "image/svg+xml" && mime != "application/pdf" { "inline" } else { "attachment" };
    let encoded: String = url::form_urlencoded::byte_serialize(name.as_bytes()).collect::<String>().replace('+', "%20");
    Ok((
        [
            (header::CONTENT_TYPE, mime),
            (header::CONTENT_DISPOSITION, format!("{how}; filename*=UTF-8''{encoded}")),
            (header::CONTENT_SECURITY_POLICY, "default-src 'none'; style-src 'unsafe-inline'; sandbox".into()),
        ],
        data,
    )
        .into_response())
}

/// All notes as Markdown files in their folders, which Obsidian opens as they are.
pub async fn export(State(state): State<AppState>, AuthUser { user, .. }: AuthUser) -> AppResult<Response> {
    let rows = Note::find()
        .filter(note::Column::UserId.eq(user.id))
        .filter(note::Column::State.eq(LIVE))
        .order_by_asc(note::Column::Id)
        .all(&state.db)
        .await?;
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let mut used: HashMap<String, usize> = HashMap::new();
    let mut unique = |dir: &str, stem: &str, ext: &str| {
        let safe = |s: &str| {
            let s: String = s.chars().map(|c| if c.is_control() || "<>:\"\\|?*/".contains(c) { '-' } else { c }).collect();
            let s = s.trim().trim_matches('.').to_string();
            if s.is_empty() { "note".into() } else { s }
        };
        let dir: String = dir.split('/').filter(|s| !s.is_empty()).map(|s| safe(s) + "/").collect();
        let path = format!("{dir}{}", safe(stem));
        let n = used.entry(format!("{path}{ext}").to_lowercase()).and_modify(|n| *n += 1).or_insert(1);
        if *n == 1 { format!("{path}{ext}") } else { format!("{path} ({n}){ext}") }
    };
    let failed = |e: zip::result::ZipError| AppError::Internal(e.into());
    for n in rows {
        let n = out(&state, n)?;
        zip.start_file(unique(&n.folder, &n.title, ".md"), options).map_err(failed)?;
        zip.write_all(n.body.as_bytes()).map_err(|e| AppError::Internal(e.into()))?;
    }
    let keys: Vec<String> = NoteFile::find()
        .select_only()
        .column(note_file::Column::Key)
        .filter(note_file::Column::UserId.eq(user.id))
        .into_tuple()
        .all(&state.db)
        .await?;
    for key in keys {
        let f = find_file(&state, user.id, &key).await?;
        let name = state.cipher.open(&f.name)?;
        let (stem, ext) = name.rsplit_once('.').map_or((name.as_str(), String::new()), |(a, b)| (a, format!(".{b}")));
        zip.start_file(unique("Files", stem, &ext), options).map_err(failed)?;
        zip.write_all(&state.cipher.decrypt_bytes(&f.data)?).map_err(|e| AppError::Internal(e.into()))?;
    }
    let data = zip.finish().map_err(failed)?.into_inner();
    let name = format!("attachment; filename=\"PeltyNotes {}.zip\"", Utc::now().format("%Y-%m-%d"));
    Ok(([(header::CONTENT_TYPE, "application/zip".to_string()), (header::CONTENT_DISPOSITION, name)], data).into_response())
}

// ----------------------------------------------------------------- public

/// The desktop app without a server has no address that others could open.
pub async fn can_publish(state: &AppState) -> bool {
    !state.cfg.desktop && state.get_setting("feature_public_notes").await.as_deref() != Some("false")
}

#[derive(Deserialize)]
pub struct PublishInput {
    on: bool,
    #[serde(default)]
    theme: String,
}

pub async fn publish(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(key): Path<String>,
    Json(input): Json<PublishInput>,
) -> AppResult<Json<NoteOut>> {
    if input.on && !can_publish(&state).await {
        return Err(AppError::Forbidden("Public notes are turned off on this server".into()));
    }
    if input.theme.len() > 30 || !input.theme.chars().all(|c| c.is_ascii_lowercase() || c == '-') {
        return Err(AppError::bad("unknown theme"));
    }
    let _one = WRITING.lock().await;
    let old = find(&state, user.id, &key).await?.filter(|n| n.state == LIVE).ok_or(AppError::NotFound)?;
    // turning it off and on again gives a new address: the old one stays dead
    let token = match (input.on, &old.public_token) {
        (false, _) => None,
        (true, Some(t)) => Some(t.clone()),
        (true, None) => Some(crypto::random_token()),
    };
    let mut am = old.into_active_model();
    am.public_token = Set(token);
    am.public_theme = Set(input.theme);
    am.seq = Set(next_seq(&state, user.id).await?);
    let n = am.update(&state.db).await?;
    changed(&state, user.id);
    Ok(Json(out(&state, n)?))
}

async fn by_token(state: &AppState, token: &str) -> AppResult<note::Model> {
    if !can_publish(state).await {
        return Err(AppError::NotFound);
    }
    Note::find()
        .filter(note::Column::PublicToken.eq(token))
        .filter(note::Column::State.eq(LIVE))
        .one(&state.db)
        .await?
        .ok_or(AppError::NotFound)
}

/// Leaves out what its reader would not see in the text either: properties at the top and
/// comments (`%% … %%`, `<!-- … -->`). Code is left as it is.
fn for_readers(body: &str) -> String {
    static HIDDEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)%%.*?(%%|\z)|<!--.*?(-->|\z)").unwrap());
    let body = body.replace("\r\n", "\n");
    let body = match body.strip_prefix("---\n") {
        Some(rest) if rest.starts_with("---\n") => &rest[4..],
        Some(rest) => rest.find("\n---\n").map_or_else(|| if rest.ends_with("\n---") { "" } else { &body }, |i| &rest[i + 5..]),
        None => &body,
    };
    let mut done = String::with_capacity(body.len());
    let mut text = String::new();
    let mut fence: Option<String> = None;
    for line in body.split_inclusive('\n') {
        let t = line.trim_start();
        let mark: String = t.chars().take_while(|c| *c == '`').collect();
        let mark = if mark.is_empty() { t.chars().take_while(|c| *c == '~').collect() } else { mark };
        // a comment that is still open reaches over the fence
        let open = || text.matches("%%").count() % 2 == 1 || text.rfind("<!--") > text.rfind("-->");
        match &fence {
            Some(f) => {
                done.push_str(line);
                if mark.starts_with(f.as_str()) && t.trim_end() == mark {
                    fence = None;
                }
            }
            None if mark.len() >= 3 && !open() => {
                done.push_str(&HIDDEN.replace_all(&text, ""));
                text.clear();
                done.push_str(line);
                fence = Some(mark);
            }
            None => text.push_str(line),
        }
    }
    done.push_str(&HIDDEN.replace_all(&text, ""));
    done
}

/// What stands in [[…]]: the title, without the folder, the heading and the other name for it.
fn link_targets(body: &str) -> Vec<String> {
    static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\[([^\[\]|#\n]+)").unwrap());
    LINK.captures_iter(body)
        .map(|c| c[1].trim().rsplit('/').next().unwrap_or_default().trim_end_matches(".md").to_lowercase())
        .collect()
}

/// Whether the text that readers see shows this file.
fn shows(body: &str, key: &str, name: &str) -> bool {
    let name = name.to_lowercase();
    body.contains(key) || link_targets(body).contains(&name)
}

pub async fn public_note(State(state): State<AppState>, Path(token): Path<String>) -> AppResult<Json<Value>> {
    let n = by_token(&state, &token).await?;
    let body = for_readers(&state.cipher.open(&n.body)?);
    // links lead only to notes that are public too; of the others, not even their existence is told
    let targets = link_targets(&body);
    let mut links = serde_json::Map::new();
    let public = Note::find()
        .filter(note::Column::UserId.eq(n.user_id))
        .filter(note::Column::PublicToken.is_not_null())
        .filter(note::Column::State.eq(LIVE))
        .all(&state.db)
        .await?;
    for other in public {
        let title = state.cipher.open(&other.title)?.to_lowercase();
        if targets.contains(&title) {
            links.insert(title, json!(other.public_token));
        }
    }
    let files: Vec<Value> = file_list(&state, n.user_id)
        .await?
        .into_iter()
        .filter(|f| shows(&body, f["key"].as_str().unwrap_or_default(), f["name"].as_str().unwrap_or_default()))
        .collect();
    Ok(Json(json!({
        "title": state.cipher.open(&n.title)?,
        "body": body,
        "theme": n.public_theme,
        "updated_at": n.updated_at,
        "links": links,
        "files": files,
    })))
}

pub async fn public_file(State(state): State<AppState>, Path((token, key)): Path<(String, String)>) -> AppResult<Response> {
    let n = by_token(&state, &token).await?;
    let f = find_file(&state, n.user_id, &key).await?;
    if !shows(&for_readers(&state.cipher.open(&n.body)?), &f.key, &state.cipher.open(&f.name)?) {
        return Err(AppError::NotFound);
    }
    serve(&state, f)
}

#[cfg(test)]
mod tests {
    use sea_orm::PaginatorTrait;

    use super::*;
    use crate::mail::ews_mail::tests::{auth_of, setup};

    async fn body(r: Response) -> (StatusCode, HeaderMap, Vec<u8>) {
        let (p, b) = r.into_parts();
        (p.status, p.headers, axum::body::to_bytes(b, usize::MAX).await.unwrap().to_vec())
    }

    #[test]
    fn readers_do_not_see_hidden_parts() {
        let b = "---\nsecret: 1\n---\n# Hi\n%% hidden\n```\nstill hidden\n```\n%% seen <!-- no --> \n```mermaid\n%% a comment in the diagram\ngraph TD\n```\nend %% open";
        let r = for_readers(b);
        assert_eq!(r, "# Hi\n seen  \n```mermaid\n%% a comment in the diagram\ngraph TD\n```\nend ");
        assert_eq!(for_readers("---\nonly: 1\n---"), "");
        assert_eq!(for_readers("--- not properties"), "--- not properties");
        assert_eq!(link_targets("[[Work/Plan#Part|the plan]] ![[Cat.PNG|200]] [[Ana]]"), ["plan", "cat.png", "ana"]);
    }

    #[tokio::test]
    async fn write_conflict_publish_and_export() {
        let (state, user, _, _) = setup("http://127.0.0.1:1/ews".into()).await;
        let auth = || auth_of(&user);
        let save = async |key: &str, v: Value| {
            let (s, _, b) = body(super::save(State(state.clone()), auth(), Path(key.into()), Json(serde_json::from_value(v).unwrap())).await.unwrap()).await;
            (s.as_u16(), serde_json::from_slice::<Value>(&b).unwrap())
        };
        let since = async |n: i64| list(State(state.clone()), auth(), Query(Since { since: n })).await.unwrap().0;

        let text = "see [[Other]] and [[Private]] ![[cat.png]] %% not for you [[dog.png]] %%";
        let (s, a) = save("note-aaaa", json!({"title": " Plan ", "folder": "/Work// 2027/", "body": text, "rev": 0})).await;
        assert_eq!((s, a["title"].as_str(), a["folder"].as_str(), a["rev"].as_i64()), (200, Some("Plan"), Some("Work/2027"), Some(1)));
        save("note-bbbb", json!({"title": "Other", "body": "b"})).await;
        save("note-cccc", json!({"title": "Private", "body": "c"})).await;
        // nothing readable in the database
        let row = Note::find().one(&state.db).await.unwrap().unwrap();
        assert!(row.title.starts_with("v1:") && row.body.starts_with("v1:") && row.folder.starts_with("v1:"));

        let all = since(0).await;
        assert_eq!((all["notes"].as_array().unwrap().len(), all["seq"].as_i64(), all["more"].as_bool()), (3, Some(3), Some(false)));
        // the same change twice is fine, a change on an old version is not
        assert_eq!(save("note-bbbb", json!({"title": "Other", "body": "b", "rev": 0})).await.0, 200);
        assert_eq!(save("note-bbbb", json!({"title": "Other", "body": "b2", "rev": 1})).await.1["rev"], 2);
        let (s, c) = save("note-bbbb", json!({"title": "Other", "body": "b3", "rev": 1})).await;
        assert_eq!((s, c["note"]["body"].as_str()), (409, Some("b2")));
        assert_eq!((since(99).await["last"].as_i64(), since(99).await["seq"].as_i64()), (Some(4), Some(99)));
        let news = since(3).await;
        assert_eq!((news["notes"].as_array().unwrap().len(), news["notes"][0]["body"].as_str()), (1, Some("b2")));
        let v = versions(State(state.clone()), auth(), Path("note-bbbb".into())).await.unwrap().0;
        assert_eq!(v.len(), 1);
        let old = version(State(state.clone()), auth(), Path(("note-bbbb".into(), v[0]["id"].as_i64().unwrap() as i32))).await.unwrap().0;
        assert_eq!(old["body"], "b");

        // files
        let put = async |key: &str, name: &str, mime: &'static str| {
            let mut h = HeaderMap::new();
            h.insert(header::CONTENT_TYPE, mime.parse().unwrap());
            add_file(State(state.clone()), auth(), Path(key.into()), Query(FileName { name: name.into() }), h, Bytes::from_static(b"<script>")).await.unwrap()
        };
        let _ = put("file-aaaa", "Cat.png", "image/png").await;
        let _ = put("file-bbbb", "dog.png", "text/html").await;
        let (_, h, b) = body(file(State(state.clone()), auth(), Path("file-bbbb".into())).await.unwrap()).await;
        assert_eq!((h[header::CONTENT_TYPE].to_str().unwrap(), b.as_slice()), ("application/octet-stream", &b"<script>"[..]));
        assert!(h[header::CONTENT_DISPOSITION].to_str().unwrap().starts_with("attachment") && h[header::CONTENT_SECURITY_POLICY].to_str().unwrap().contains("sandbox"));

        // public: only what is meant to be
        let publish = async |key: &str, on: bool| super::publish(State(state.clone()), auth(), Path(key.into()), Json(PublishInput { on, theme: "paper".into() })).await;
        let link = publish("note-aaaa", true).await.unwrap().0.public.unwrap();
        let token = link.rsplit('/').next().unwrap().to_string();
        let _ = publish("note-bbbb", true).await.unwrap();
        let p = public_note(State(state.clone()), Path(token.clone())).await.unwrap().0;
        assert_eq!((p["title"].as_str(), p["theme"].as_str()), (Some("Plan"), Some("paper")));
        assert!(!p.to_string().contains("not for you"));
        assert_eq!(p["links"].as_object().unwrap().keys().collect::<Vec<_>>(), ["other"]);
        assert_eq!(p["files"].as_array().unwrap().len(), 1);
        let get = async |key: &str| public_file(State(state.clone()), Path((token.clone(), key.into()))).await;
        assert!(get("file-aaaa").await.is_ok() && get("file-bbbb").await.is_err());
        state.set_setting("feature_public_notes", "false").await.unwrap();
        assert!(public_note(State(state.clone()), Path(token.clone())).await.is_err() && publish("note-cccc", true).await.is_err());
        state.set_setting("feature_public_notes", "true").await.unwrap();
        let _ = publish("note-aaaa", false).await.unwrap();
        assert!(public_note(State(state.clone()), Path(token.clone())).await.is_err());
        assert_ne!(publish("note-aaaa", true).await.unwrap().0.public.unwrap(), link);

        // export
        save("note-dddd", json!({"title": "plan", "folder": "Work/2027", "body": "second"})).await;
        let (_, _, b) = body(export(State(state.clone()), auth()).await.unwrap()).await;
        let zip = zip::ZipArchive::new(std::io::Cursor::new(b)).unwrap();
        let mut names: Vec<String> = zip.file_names().map(|n| n.unwrap().into_owned()).collect();
        names.sort();
        assert_eq!(names, ["Files/Cat.png", "Files/dog.png", "Other.md", "Private.md", "Work/2027/Plan.md", "Work/2027/plan (2).md"]);

        // trash, then gone: other devices hear of it, the public page ends
        assert!(purge(State(state.clone()), auth(), Path("note-bbbb".into())).await.is_err());
        let (_, t) = save("note-bbbb", json!({"title": "Other", "body": "b2", "rev": 2, "trashed": true})).await;
        assert!(t["trashed"].as_bool().unwrap() && t["public"].is_null());
        let seq = since(0).await["seq"].as_i64().unwrap();
        let _ = purge(State(state.clone()), auth(), Path("note-bbbb".into())).await.unwrap();
        let news = since(seq).await;
        assert!(news["notes"][0]["gone"].as_bool().unwrap() && news["notes"][0]["body"] == "");
        assert_eq!(NoteVersion::find().count(&state.db).await.unwrap(), 0);
        assert_eq!(save("note-bbbb", json!({"title": "Other", "body": "late", "rev": 3})).await.0, 409);
    }
}
