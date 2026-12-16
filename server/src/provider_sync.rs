//! Pull and push Google Calendar / People and Microsoft Graph calendar / contacts.

use chrono::{Duration, TimeZone, Utc};
use serde_json::{Value, json};

use crate::{
    entities::{account, contact, event},
    error::{AppError, AppResult},
    oauth::{self, ProviderId},
    state::AppState,
};

#[derive(Debug, Clone)]
pub struct RemoteEvent {
    pub uid: String,
    pub summary: String,
    pub description: Option<String>,
    pub location: Option<String>,
    pub start_at: i64,
    pub end_at: i64,
    pub all_day: bool,
    pub tzid: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RemoteContact {
    pub external_id: String,
    pub email: String,
    pub name: Option<String>,
    pub phone: Option<String>,
    pub org: Option<String>,
    pub notes: Option<String>,
}

fn http() -> reqwest::Client {
    crate::http::builder()
        .timeout(std::time::Duration::from_secs(60))
        .build()
        .unwrap_or_else(|_| crate::http::client())
}

fn provider_err(status: reqwest::StatusCode, v: &Value) -> AppError {
    let msg = v["error"]["message"]
        .as_str()
        .or_else(|| v["error_description"].as_str())
        .or_else(|| v["error"].as_str())
        .unwrap_or("request failed");
    let hint = if status.as_u16() == 403 || status.as_u16() == 401 {
        " Reconnect the mailbox under Settings → Accounts to grant calendar/contacts write access."
    } else {
        " Reconnect the mailbox if you recently changed calendar/contacts scopes."
    };
    AppError::upstream(format!("provider HTTP {status}: {msg}.{hint}"))
}

pub(crate) async fn get_json(url: &str, token: &str) -> AppResult<Value> {
    let res = http()
        .get(url)
        .bearer_auth(token)
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|e| AppError::upstream(format!("provider request failed: {e}")))?;
    let status = res.status();
    let v: Value = res
        .json()
        .await
        .map_err(|e| AppError::upstream(format!("provider returned invalid JSON: {e}")))?;
    if !status.is_success() {
        return Err(provider_err(status, &v));
    }
    Ok(v)
}

pub(crate) async fn send_json(
    method: reqwest::Method,
    url: &str,
    token: &str,
    body: Option<&Value>,
) -> AppResult<Value> {
    let mut req = http()
        .request(method, url)
        .bearer_auth(token)
        .header("Accept", "application/json");
    if let Some(b) = body {
        req = req.header("Content-Type", "application/json").json(b);
    }
    let res = req
        .send()
        .await
        .map_err(|e| AppError::upstream(format!("provider request failed: {e}")))?;
    let status = res.status();
    if status.as_u16() == 204 {
        return Ok(Value::Null);
    }
    let text = res
        .text()
        .await
        .map_err(|e| AppError::upstream(format!("provider read failed: {e}")))?;
    if text.trim().is_empty() {
        if status.is_success() {
            return Ok(Value::Null);
        }
        return Err(AppError::upstream(format!(
            "provider HTTP {status} with empty body. Reconnect the mailbox under Settings → Accounts."
        )));
    }
    let v: Value = serde_json::from_str(&text)
        .map_err(|e| AppError::upstream(format!("provider returned invalid JSON: {e}")))?;
    if !status.is_success() {
        return Err(provider_err(status, &v));
    }
    Ok(v)
}

pub(crate) fn parse_rfc3339(s: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|d| d.timestamp())
}

/// All-day Google/Graph dates are `YYYY-MM-DD`.
fn parse_date_only(s: &str) -> Option<i64> {
    let d = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()?;
    Some(
        d.and_hms_opt(0, 0, 0)?
            .and_utc()
            .timestamp(),
    )
}

fn window() -> (String, String, i64) {
    let now = Utc::now();
    let start = now - Duration::days(30);
    let end = now + Duration::days(180);
    (start.to_rfc3339(), end.to_rfc3339(), now.timestamp())
}

fn fmt_date(ts: i64) -> String {
    Utc.timestamp_opt(ts, 0)
        .single()
        .unwrap_or_else(Utc::now)
        .format("%Y-%m-%d")
        .to_string()
}

fn fmt_rfc3339(ts: i64) -> String {
    Utc.timestamp_opt(ts, 0)
        .single()
        .unwrap_or_else(Utc::now)
        .to_rfc3339()
}

fn fmt_graph_local(ts: i64) -> String {
    Utc.timestamp_opt(ts, 0)
        .single()
        .unwrap_or_else(Utc::now)
        .format("%Y-%m-%dT%H:%M:%S.0000000")
        .to_string()
}

fn google_event_body(e: &event::Model) -> Value {
    let (start, end) = if e.all_day {
        (
            json!({ "date": fmt_date(e.start_at) }),
            json!({ "date": fmt_date(e.end_at) }),
        )
    } else {
        let tz = e.tzid.as_deref().unwrap_or("UTC");
        (
            json!({ "dateTime": fmt_rfc3339(e.start_at), "timeZone": tz }),
            json!({ "dateTime": fmt_rfc3339(e.end_at), "timeZone": tz }),
        )
    };
    let mut body = json!({
        "summary": e.summary,
        "start": start,
        "end": end,
    });
    if let Some(d) = e.description.as_deref().filter(|s| !s.is_empty()) {
        body["description"] = json!(d);
    }
    if let Some(l) = e.location.as_deref().filter(|s| !s.is_empty()) {
        body["location"] = json!(l);
    }
    body
}

fn ms_event_body(e: &event::Model) -> Value {
    let tz = e.tzid.as_deref().unwrap_or("UTC");
    let mut body = json!({
        "subject": e.summary,
        "isAllDay": e.all_day,
        "start": { "dateTime": fmt_graph_local(e.start_at), "timeZone": tz },
        "end": { "dateTime": fmt_graph_local(e.end_at), "timeZone": tz },
    });
    if let Some(d) = e.description.as_deref().filter(|s| !s.is_empty()) {
        body["body"] = json!({ "contentType": "text", "content": d });
    }
    if let Some(l) = e.location.as_deref().filter(|s| !s.is_empty()) {
        body["location"] = json!({ "displayName": l });
    }
    body
}

fn google_contact_body(c: &contact::Model) -> Value {
    let mut body = json!({
        "emailAddresses": [{ "value": c.email }],
    });
    if let Some(n) = c.name.as_deref().filter(|s| !s.is_empty()) {
        body["names"] = json!([{ "givenName": n, "displayName": n }]);
    }
    if let Some(p) = c.phone.as_deref().filter(|s| !s.is_empty()) {
        body["phoneNumbers"] = json!([{ "value": p }]);
    }
    if let Some(o) = c.org.as_deref().filter(|s| !s.is_empty()) {
        body["organizations"] = json!([{ "name": o }]);
    }
    if let Some(n) = c.notes.as_deref().filter(|s| !s.is_empty()) {
        body["biographies"] = json!([{ "value": n, "contentType": "TEXT_PLAIN" }]);
    }
    body
}

fn ms_contact_body(c: &contact::Model) -> Value {
    let mut body = json!({
        "emailAddresses": [{ "address": c.email, "name": c.name.clone().unwrap_or_default() }],
    });
    if let Some(n) = c.name.as_deref().filter(|s| !s.is_empty()) {
        body["displayName"] = json!(n);
    }
    if let Some(p) = c.phone.as_deref().filter(|s| !s.is_empty()) {
        body["mobilePhone"] = json!(p);
    }
    if let Some(o) = c.org.as_deref().filter(|s| !s.is_empty()) {
        body["companyName"] = json!(o);
    }
    if let Some(n) = c.notes.as_deref().filter(|s| !s.is_empty()) {
        body["personalNotes"] = json!(n);
    }
    body
}

/// True when `uid` is a Google/Graph object id (not a local UUID we minted on create).
fn looks_like_provider_id(uid: &str) -> bool {
    let uid = uid.trim();
    if uid.is_empty() || uid.starts_with("peltymail-") || uid.contains('@') {
        return false;
    }
    // Local creates use Uuid::new_v4(); synced rows store the provider API id.
    uuid::Uuid::parse_str(uid).is_err()
}

/// Create or update a remote calendar event. Returns the provider object id to store as `uid`.
pub async fn upsert_event(
    state: &AppState,
    acc: &account::Model,
    e: &event::Model,
) -> AppResult<String> {
    let provider = ProviderId::parse(&acc.auth_type)
        .map_err(|_| AppError::bad("account is not Google or Microsoft"))?;
    let token = oauth::graph_access_token(state, acc).await?;
    match provider {
        ProviderId::Google => {
            let body = google_event_body(e);
            let existing = looks_like_provider_id(&e.uid);
            let v = if existing {
                send_json(
                    reqwest::Method::PATCH,
                    &format!(
                        "https://www.googleapis.com/calendar/v3/calendars/primary/events/{}",
                        urlencoding_encode(&e.uid)
                    ),
                    &token,
                    Some(&body),
                )
                .await?
            } else {
                send_json(
                    reqwest::Method::POST,
                    "https://www.googleapis.com/calendar/v3/calendars/primary/events",
                    &token,
                    Some(&body),
                )
                .await?
            };
            Ok(v["id"]
                .as_str()
                .unwrap_or(e.uid.as_str())
                .to_string())
        }
        ProviderId::Microsoft => {
            let body = ms_event_body(e);
            let existing = looks_like_provider_id(&e.uid);
            let v = if existing {
                send_json(
                    reqwest::Method::PATCH,
                    &format!(
                        "https://graph.microsoft.com/v1.0/me/events/{}",
                        urlencoding_encode(&e.uid)
                    ),
                    &token,
                    Some(&body),
                )
                .await?
            } else {
                send_json(
                    reqwest::Method::POST,
                    "https://graph.microsoft.com/v1.0/me/events",
                    &token,
                    Some(&body),
                )
                .await?
            };
            Ok(v["id"]
                .as_str()
                .unwrap_or(e.uid.as_str())
                .to_string())
        }
        _ => Err(AppError::bad("unsupported provider")),
    }
}

pub async fn delete_event(
    state: &AppState,
    acc: &account::Model,
    provider_id: &str,
) -> AppResult<()> {
    if provider_id.trim().is_empty() || !looks_like_provider_id(provider_id) {
        return Ok(());
    }
    let provider = ProviderId::parse(&acc.auth_type)
        .map_err(|_| AppError::bad("account is not Google or Microsoft"))?;
    let token = oauth::graph_access_token(state, acc).await?;
    match provider {
        ProviderId::Google => {
            let _ = send_json(
                reqwest::Method::DELETE,
                &format!(
                    "https://www.googleapis.com/calendar/v3/calendars/primary/events/{}",
                    urlencoding_encode(provider_id)
                ),
                &token,
                None,
            )
            .await?;
        }
        ProviderId::Microsoft => {
            let _ = send_json(
                reqwest::Method::DELETE,
                &format!(
                    "https://graph.microsoft.com/v1.0/me/events/{}",
                    urlencoding_encode(provider_id)
                ),
                &token,
                None,
            )
            .await?;
        }
        _ => return Err(AppError::bad("unsupported provider")),
    }
    Ok(())
}

/// Create or update a remote contact. Returns the provider external id.
pub async fn upsert_contact(
    state: &AppState,
    acc: &account::Model,
    c: &contact::Model,
) -> AppResult<String> {
    let provider = ProviderId::parse(&acc.auth_type)
        .map_err(|_| AppError::bad("account is not Google or Microsoft"))?;
    let token = oauth::graph_access_token(state, acc).await?;
    match provider {
        ProviderId::Google => {
            let body = google_contact_body(c);
            let resource = c
                .external_id
                .as_deref()
                .filter(|s| s.starts_with("people/"));
            let v = if let Some(rn) = resource {
                send_json(
                    reqwest::Method::PATCH,
                    &format!(
                        "https://people.googleapis.com/v1/{}:updateContact?updatePersonFields=names,emailAddresses,phoneNumbers,organizations,biographies",
                        rn
                    ),
                    &token,
                    Some(&body),
                )
                .await?
            } else {
                send_json(
                    reqwest::Method::POST,
                    "https://people.googleapis.com/v1/people:createContact",
                    &token,
                    Some(&body),
                )
                .await?
            };
            Ok(v["resourceName"]
                .as_str()
                .map(str::to_string)
                .or_else(|| c.external_id.clone())
                .unwrap_or_else(|| format!("email:{}", c.email)))
        }
        ProviderId::Microsoft => {
            let body = ms_contact_body(c);
            let id = c
                .external_id
                .as_deref()
                .filter(|s| !s.is_empty() && !s.starts_with("email:"));
            let v = if let Some(id) = id {
                send_json(
                    reqwest::Method::PATCH,
                    &format!(
                        "https://graph.microsoft.com/v1.0/me/contacts/{}",
                        urlencoding_encode(id)
                    ),
                    &token,
                    Some(&body),
                )
                .await?
            } else {
                send_json(
                    reqwest::Method::POST,
                    "https://graph.microsoft.com/v1.0/me/contacts",
                    &token,
                    Some(&body),
                )
                .await?
            };
            Ok(v["id"]
                .as_str()
                .map(str::to_string)
                .or_else(|| c.external_id.clone())
                .unwrap_or_else(|| format!("email:{}", c.email)))
        }
        _ => Err(AppError::bad("unsupported provider")),
    }
}

pub async fn delete_contact(
    state: &AppState,
    acc: &account::Model,
    external_id: &str,
) -> AppResult<()> {
    let id = external_id.trim();
    if id.is_empty() || id.starts_with("email:") {
        return Ok(());
    }
    let provider = ProviderId::parse(&acc.auth_type)
        .map_err(|_| AppError::bad("account is not Google or Microsoft"))?;
    let token = oauth::graph_access_token(state, acc).await?;
    match provider {
        ProviderId::Google => {
            if !id.starts_with("people/") {
                return Ok(());
            }
            let _ = send_json(
                reqwest::Method::DELETE,
                &format!("https://people.googleapis.com/v1/{id}:deleteContact"),
                &token,
                None,
            )
            .await?;
        }
        ProviderId::Microsoft => {
            let _ = send_json(
                reqwest::Method::DELETE,
                &format!(
                    "https://graph.microsoft.com/v1.0/me/contacts/{}",
                    urlencoding_encode(id)
                ),
                &token,
                None,
            )
            .await?;
        }
        _ => return Err(AppError::bad("unsupported provider")),
    }
    Ok(())
}

pub async fn fetch_events(
    state: &AppState,
    acc: &account::Model,
) -> AppResult<(Vec<RemoteEvent>, String)> {
    let provider = ProviderId::parse(&acc.auth_type)
        .map_err(|_| AppError::bad("account is not Google or Microsoft"))?;
    match provider {
        ProviderId::Google => fetch_google_events(state, acc).await,
        ProviderId::Microsoft => fetch_ms_events(state, acc).await,
        _ => Err(AppError::bad("unsupported provider")),
    }
}

pub async fn fetch_contacts(
    state: &AppState,
    acc: &account::Model,
) -> AppResult<(Vec<RemoteContact>, String)> {
    let provider = ProviderId::parse(&acc.auth_type)
        .map_err(|_| AppError::bad("account is not Google or Microsoft"))?;
    match provider {
        ProviderId::Google => fetch_google_contacts(state, acc).await,
        ProviderId::Microsoft => fetch_ms_contacts(state, acc).await,
        _ => Err(AppError::bad("unsupported provider")),
    }
}

async fn fetch_google_events(
    state: &AppState,
    acc: &account::Model,
) -> AppResult<(Vec<RemoteEvent>, String)> {
    let token = oauth::graph_access_token(state, acc).await?;
    let (time_min, time_max, _) = window();
    let mut url = format!(
        "https://www.googleapis.com/calendar/v3/calendars/primary/events?singleEvents=true&orderBy=startTime&maxResults=2500&timeMin={}&timeMax={}",
        urlencoding_encode(&time_min),
        urlencoding_encode(&time_max),
    );
    let mut out = Vec::new();
    let mut pages = 0u32;
    let mut sync_mark = format!("google:{}", Utc::now().timestamp());
    loop {
        pages += 1;
        if pages > 10 {
            break;
        }
        let v = get_json(&url, &token).await?;
        if let Some(tok) = v["nextSyncToken"].as_str() {
            sync_mark = format!("google-sync:{tok}");
        }
        for item in v["items"].as_array().into_iter().flatten() {
            if item["status"].as_str() == Some("cancelled") {
                continue;
            }
            // Prefer API id so write-back PATCH/DELETE hit the right object.
            let uid = item["id"]
                .as_str()
                .or_else(|| item["iCalUID"].as_str())
                .unwrap_or("")
                .to_string();
            if uid.is_empty() {
                continue;
            }
            let Ok((start_at, all_day, tzid)) = google_instant(&item["start"]) else {
                continue;
            };
            let (end_at, _, _) =
                google_instant(&item["end"]).unwrap_or((start_at + 3600, all_day, None));
            out.push(RemoteEvent {
                uid,
                summary: item["summary"].as_str().unwrap_or("(no title)").to_string(),
                description: item["description"].as_str().map(str::to_string),
                location: item["location"].as_str().map(str::to_string),
                start_at,
                end_at,
                all_day,
                tzid,
            });
        }
        match v["nextPageToken"].as_str() {
            Some(page) if !page.is_empty() => {
                url = format!(
                    "https://www.googleapis.com/calendar/v3/calendars/primary/events?singleEvents=true&orderBy=startTime&maxResults=2500&timeMin={}&timeMax={}&pageToken={}",
                    urlencoding_encode(&time_min),
                    urlencoding_encode(&time_max),
                    urlencoding_encode(page),
                );
            }
            _ => break,
        }
    }
    Ok((out, sync_mark))
}

fn google_instant(node: &Value) -> AppResult<(i64, bool, Option<String>)> {
    if let Some(d) = node["date"].as_str() {
        let ts = parse_date_only(d).ok_or_else(|| AppError::upstream("bad all-day date"))?;
        return Ok((ts, true, None));
    }
    let dt = node["dateTime"]
        .as_str()
        .ok_or_else(|| AppError::upstream("event missing start"))?;
    let ts = parse_rfc3339(dt).ok_or_else(|| AppError::upstream("bad event time"))?;
    let tzid = node["timeZone"].as_str().map(str::to_string);
    Ok((ts, false, tzid))
}

async fn fetch_ms_events(
    state: &AppState,
    acc: &account::Model,
) -> AppResult<(Vec<RemoteEvent>, String)> {
    let token = oauth::graph_access_token(state, acc).await?;
    let (start, end, _) = window();
    let mut url = format!(
        "https://graph.microsoft.com/v1.0/me/calendarView?startDateTime={}&endDateTime={}&$top=100&$select=id,subject,bodyPreview,location,start,end,isAllDay,iCalUId",
        urlencoding_encode(&start),
        urlencoding_encode(&end),
    );
    let mut out = Vec::new();
    let mut pages = 0u32;
    loop {
        pages += 1;
        if pages > 20 {
            break;
        }
        let v = get_json(&url, &token).await?;
        for item in v["value"].as_array().into_iter().flatten() {
            let uid = item["id"]
                .as_str()
                .or_else(|| item["iCalUId"].as_str())
                .unwrap_or("")
                .to_string();
            if uid.is_empty() {
                continue;
            }
            let all_day = item["isAllDay"].as_bool().unwrap_or(false);
            let Ok((start_at, tzid)) = ms_instant(&item["start"], all_day) else {
                continue;
            };
            let (end_at, _) =
                ms_instant(&item["end"], all_day).unwrap_or((start_at + 3600, None));
            out.push(RemoteEvent {
                uid,
                summary: item["subject"].as_str().unwrap_or("(no title)").to_string(),
                description: item["bodyPreview"].as_str().map(str::to_string),
                location: item["location"]["displayName"].as_str().map(str::to_string),
                start_at,
                end_at,
                all_day,
                tzid,
            });
        }
        match v["@odata.nextLink"].as_str() {
            Some(next) if !next.is_empty() => url = next.to_string(),
            _ => break,
        }
    }
    Ok((out, format!("ms-graph:{}", Utc::now().timestamp())))
}

fn ms_instant(node: &Value, all_day: bool) -> AppResult<(i64, Option<String>)> {
    let raw = node["dateTime"]
        .as_str()
        .ok_or_else(|| AppError::upstream("event missing time"))?;
    let tzid = node["timeZone"].as_str().map(str::to_string);
    if all_day {
        // Graph all-day often looks like "2024-01-15T00:00:00.0000000"
        let date = raw.get(..10).unwrap_or(raw);
        let ts = parse_date_only(date).ok_or_else(|| AppError::upstream("bad all-day date"))?;
        return Ok((ts, tzid));
    }
    // Prefer RFC3339; Graph may omit offset — treat as UTC if bare.
    let ts = parse_rfc3339(raw)
        .or_else(|| {
            chrono::NaiveDateTime::parse_from_str(raw, "%Y-%m-%dT%H:%M:%S%.f")
                .ok()
                .map(|n| n.and_utc().timestamp())
        })
        .or_else(|| {
            chrono::NaiveDateTime::parse_from_str(raw, "%Y-%m-%dT%H:%M:%S")
                .ok()
                .map(|n| n.and_utc().timestamp())
        })
        .ok_or_else(|| AppError::upstream("bad event time"))?;
    Ok((ts, tzid))
}

async fn fetch_google_contacts(
    state: &AppState,
    acc: &account::Model,
) -> AppResult<(Vec<RemoteContact>, String)> {
    let token = oauth::graph_access_token(state, acc).await?;
    let mut url =
        "https://people.googleapis.com/v1/people/me/connections?personFields=names,emailAddresses,phoneNumbers,organizations,biographies&pageSize=500"
            .to_string();
    let mut out = Vec::new();
    let mut pages = 0u32;
    loop {
        pages += 1;
        if pages > 20 {
            break;
        }
        let v = get_json(&url, &token).await?;
        for person in v["connections"].as_array().into_iter().flatten() {
            let resource = person["resourceName"].as_str().unwrap_or("").to_string();
            let email = person["emailAddresses"]
                .as_array()
                .into_iter()
                .flatten()
                .find_map(|e| e["value"].as_str())
                .map(str::to_string);
            let Some(email) = email.filter(|e| e.contains('@')) else {
                continue;
            };
            let name = person["names"]
                .as_array()
                .into_iter()
                .flatten()
                .find_map(|n| n["displayName"].as_str())
                .map(str::to_string);
            let phone = person["phoneNumbers"]
                .as_array()
                .into_iter()
                .flatten()
                .find_map(|p| p["value"].as_str())
                .map(str::to_string);
            let org = person["organizations"]
                .as_array()
                .into_iter()
                .flatten()
                .find_map(|o| o["name"].as_str())
                .map(str::to_string);
            let notes = person["biographies"]
                .as_array()
                .into_iter()
                .flatten()
                .find_map(|b| b["value"].as_str())
                .map(str::to_string);
            out.push(RemoteContact {
                external_id: if resource.is_empty() {
                    format!("email:{email}")
                } else {
                    resource
                },
                email,
                name,
                phone,
                org,
                notes,
            });
        }
        match v["nextPageToken"].as_str() {
            Some(page) if !page.is_empty() => {
                url = format!(
                    "https://people.googleapis.com/v1/people/me/connections?personFields=names,emailAddresses,phoneNumbers,organizations,biographies&pageSize=500&pageToken={}",
                    urlencoding_encode(page),
                );
            }
            _ => break,
        }
    }
    Ok((out, format!("google-people:{}", Utc::now().timestamp())))
}

async fn fetch_ms_contacts(
    state: &AppState,
    acc: &account::Model,
) -> AppResult<(Vec<RemoteContact>, String)> {
    let token = oauth::graph_access_token(state, acc).await?;
    let mut url =
        "https://graph.microsoft.com/v1.0/me/contacts?$top=100&$select=id,displayName,emailAddresses,mobilePhone,businessPhones,companyName,personalNotes"
            .to_string();
    let mut out = Vec::new();
    let mut pages = 0u32;
    loop {
        pages += 1;
        if pages > 30 {
            break;
        }
        let v = get_json(&url, &token).await?;
        for item in v["value"].as_array().into_iter().flatten() {
            let id = item["id"].as_str().unwrap_or("").to_string();
            let email = item["emailAddresses"]
                .as_array()
                .into_iter()
                .flatten()
                .find_map(|e| e["address"].as_str())
                .map(str::to_string);
            let Some(email) = email.filter(|e| e.contains('@')) else {
                continue;
            };
            let phone = item["mobilePhone"]
                .as_str()
                .map(str::to_string)
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    item["businessPhones"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find_map(|p| p.as_str().map(str::to_string))
                });
            out.push(RemoteContact {
                external_id: if id.is_empty() {
                    format!("email:{email}")
                } else {
                    id
                },
                email,
                name: item["displayName"].as_str().map(str::to_string),
                phone,
                org: item["companyName"].as_str().map(str::to_string),
                notes: item["personalNotes"].as_str().map(str::to_string),
            });
        }
        match v["@odata.nextLink"].as_str() {
            Some(next) if !next.is_empty() => url = next.to_string(),
            _ => break,
        }
    }
    Ok((out, format!("ms-people:{}", Utc::now().timestamp())))
}

pub(crate) fn urlencoding_encode(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}
