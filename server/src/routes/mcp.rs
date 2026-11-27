//! Model Context Protocol (Streamable HTTP) — expose PeltyMail mail tools to Cursor/Claude.
//! Auth: `Authorization: Bearer pm_…` (same API keys as `/api/v1`). Scopes checked per tool.

use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::IntoResponse,
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{accounts, compose, mail};
use crate::{
    auth::AuthUser,
    error::{AppError, AppResult},
    outbox::SendInput,
    state::AppState,
};

const PROTOCOL_VERSION: &str = "2025-03-26";
const SERVER_NAME: &str = "peltymail";
const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Deserialize)]
pub struct RpcRequest {
    #[serde(default = "jsonrpc_version")]
    jsonrpc: String,
    id: Option<Value>,
    method: String,
    #[serde(default)]
    params: Value,
}

fn jsonrpc_version() -> String {
    "2.0".into()
}

fn rpc_ok(id: Option<Value>, result: Value) -> Json<Value> {
    Json(json!({
        "jsonrpc": "2.0",
        "id": id.unwrap_or(Value::Null),
        "result": result,
    }))
}

fn rpc_err(id: Option<Value>, code: i32, message: impl Into<String>) -> Json<Value> {
    Json(json!({
        "jsonrpc": "2.0",
        "id": id.unwrap_or(Value::Null),
        "error": { "code": code, "message": message.into() },
    }))
}

fn app_err_to_rpc(id: Option<Value>, e: AppError) -> (StatusCode, Json<Value>) {
    let (http, code, msg) = match &e {
        AppError::Unauthorized => (StatusCode::UNAUTHORIZED, -32001, e.to_string()),
        AppError::Forbidden(m) => (StatusCode::OK, -32002, m.clone()),
        AppError::BadRequest(m) => (StatusCode::OK, -32602, m.clone()),
        AppError::NotFound => (StatusCode::OK, -32004, "not found".into()),
        other => (StatusCode::OK, -32000, other.to_string()),
    };
    (http, rpc_err(id, code, msg))
}

/// Reject browser Origin that is not this install (DNS rebinding). No Origin = OK (Cursor, curl).
fn origin_allowed(headers: &HeaderMap, state: &AppState) -> bool {
    let Some(raw) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else {
        return true;
    };
    let Ok(origin) = url::Url::parse(raw) else {
        return false;
    };
    let pub_u = &state.cfg.public_url;
    if origin.scheme() == pub_u.scheme() && origin.host_str() == pub_u.host_str() {
        return origin.port_or_known_default() == pub_u.port_or_known_default();
    }
    // Local dev: allow localhost / 127.0.0.1 regardless of configured public host.
    matches!(origin.host_str(), Some("localhost" | "127.0.0.1" | "::1"))
}

pub async fn handle(
    State(state): State<AppState>,
    auth: AuthUser,
    headers: HeaderMap,
    Json(req): Json<RpcRequest>,
) -> impl IntoResponse {
    if !origin_allowed(&headers, &state) {
        return (
            StatusCode::FORBIDDEN,
            rpc_err(req.id, -32003, "invalid Origin"),
        )
            .into_response();
    }
    if req.jsonrpc != "2.0" {
        return rpc_err(req.id, -32600, "jsonrpc must be \"2.0\"").into_response();
    }

    // Notifications have no id — accept and return 202.
    if req.id.is_none()
        && (req.method.starts_with("notifications/") || req.method == "initialized")
    {
        return StatusCode::ACCEPTED.into_response();
    }

    match req.method.as_str() {
        "initialize" => rpc_ok(
            req.id,
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": { "tools": {} },
                "serverInfo": {
                    "name": SERVER_NAME,
                    "version": SERVER_VERSION,
                },
                "instructions": "PeltyMail mail tools. Use an API key with read/send/write scopes as needed. Create keys in Settings → API keys."
            }),
        )
        .into_response(),
        "ping" => rpc_ok(req.id, json!({})).into_response(),
        "tools/list" => rpc_ok(req.id, json!({ "tools": tool_defs() })).into_response(),
        "tools/call" => match call_tool(&state, &auth, &req.params).await {
            Ok(result) => rpc_ok(req.id, result).into_response(),
            Err(e) => app_err_to_rpc(req.id, e).into_response(),
        },
        _ => rpc_err(req.id, -32601, format!("method not found: {}", req.method)).into_response(),
    }
}

fn tool_defs() -> Vec<Value> {
    vec![
        tool(
            "list_accounts",
            "List connected mail accounts (id, name, email).",
            json!({ "type": "object", "properties": {} }),
        ),
        tool(
            "list_folders",
            "List folders for an account.",
            json!({
                "type": "object",
                "properties": {
                    "account_id": { "type": "integer", "description": "Account id from list_accounts" }
                },
                "required": ["account_id"]
            }),
        ),
        tool(
            "list_messages",
            "List messages in a folder (optional search / unread / flagged filters).",
            json!({
                "type": "object",
                "properties": {
                    "account_id": { "type": "integer" },
                    "folder": { "type": "string", "default": "INBOX" },
                    "q": { "type": "string", "description": "Search query" },
                    "unread": { "type": "boolean" },
                    "flagged": { "type": "boolean" },
                    "page": { "type": "integer" },
                    "page_size": { "type": "integer" }
                },
                "required": ["account_id"]
            }),
        ),
        tool(
            "search_mail",
            "Search mail in a folder (requires q).",
            json!({
                "type": "object",
                "properties": {
                    "account_id": { "type": "integer" },
                    "folder": { "type": "string", "default": "INBOX" },
                    "q": { "type": "string" },
                    "page": { "type": "integer" },
                    "page_size": { "type": "integer" }
                },
                "required": ["account_id", "q"]
            }),
        ),
        tool(
            "get_message",
            "Read a full message by account_id + uid.",
            json!({
                "type": "object",
                "properties": {
                    "account_id": { "type": "integer" },
                    "uid": { "type": "integer" },
                    "folder": { "type": "string", "default": "INBOX" },
                    "mark_seen": { "type": "boolean", "default": true }
                },
                "required": ["account_id", "uid"]
            }),
        ),
        tool(
            "list_contacts",
            "List or search contacts.",
            json!({
                "type": "object",
                "properties": {
                    "q": { "type": "string", "description": "Optional name/email filter" }
                }
            }),
        ),
        tool(
            "send_mail",
            "Send an email. Needs the send scope.",
            json!({
                "type": "object",
                "properties": {
                    "identity_id": { "type": "integer" },
                    "from_address": { "type": "string" },
                    "to": { "type": "array", "items": { "type": "string" } },
                    "cc": { "type": "array", "items": { "type": "string" } },
                    "bcc": { "type": "array", "items": { "type": "string" } },
                    "subject": { "type": "string" },
                    "text": { "type": "string" },
                    "html": { "type": "string" }
                },
                "required": ["identity_id", "to", "subject"]
            }),
        ),
        tool(
            "mail_action",
            "Move, flag, archive, trash, mark read/unread. Needs the write scope.",
            json!({
                "type": "object",
                "properties": {
                    "account_id": { "type": "integer" },
                    "folder": { "type": "string" },
                    "uids": { "type": "array", "items": { "type": "integer" } },
                    "action": {
                        "type": "string",
                        "description": "read | unread | flag | unflag | move | delete | archive | spam"
                    },
                    "to": { "type": "string", "description": "Destination folder for move" }
                },
                "required": ["account_id", "folder", "uids", "action"]
            }),
        ),
    ]
}

fn tool(name: &str, description: &str, input_schema: Value) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": input_schema,
    })
}

fn tool_result(data: Value) -> Value {
    let text = match serde_json::to_string_pretty(&data) {
        Ok(s) => s,
        Err(_) => data.to_string(),
    };
    json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": data,
    })
}

fn tool_err(msg: impl Into<String>) -> Value {
    json!({
        "content": [{ "type": "text", "text": msg.into() }],
        "isError": true,
    })
}

fn arg_i32(args: &Value, key: &str) -> AppResult<i32> {
    args.get(key)
        .and_then(|v| v.as_i64().map(|n| n as i32).or_else(|| v.as_str()?.parse().ok()))
        .ok_or_else(|| AppError::bad(format!("missing or invalid \"{key}\"")))
}

fn arg_u32(args: &Value, key: &str) -> AppResult<u32> {
    args.get(key)
        .and_then(|v| v.as_u64().map(|n| n as u32).or_else(|| v.as_str()?.parse().ok()))
        .ok_or_else(|| AppError::bad(format!("missing or invalid \"{key}\"")))
}

async fn call_tool(state: &AppState, auth: &AuthUser, params: &Value) -> AppResult<Value> {
    let name = params
        .get("name")
        .and_then(|v| v.as_str())
        .ok_or_else(|| AppError::bad("tools/call requires params.name"))?;
    let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));

    let result = match name {
        "list_accounts" => {
            auth.require_scope("read")?;
            let Json(v) = accounts::list(State(state.clone()), clone_auth(auth)).await?;
            tool_result(json!({ "accounts": v }))
        }
        "list_folders" => {
            auth.require_scope("read")?;
            let id = arg_i32(&args, "account_id")?;
            let Json(v) = mail::folders(State(state.clone()), clone_auth(auth), Path(id)).await?;
            tool_result(v)
        }
        "list_messages" | "search_mail" => {
            auth.require_scope("read")?;
            let id = arg_i32(&args, "account_id")?;
            if name == "search_mail" {
                let q = args
                    .get("q")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                if q.is_none() {
                    return Ok(tool_err("search_mail requires a non-empty \"q\""));
                }
            }
            let q: mail::ListQuery = serde_json::from_value(json!({
                "folder": args.get("folder").cloned().unwrap_or(json!("INBOX")),
                "q": args.get("q"),
                "unread": args.get("unread").and_then(|v| v.as_bool()).unwrap_or(false),
                "flagged": args.get("flagged").and_then(|v| v.as_bool()).unwrap_or(false),
                "page": args.get("page"),
                "page_size": args.get("page_size"),
            }))
            .map_err(|e| AppError::bad(e.to_string()))?;
            let Json(v) =
                mail::messages(State(state.clone()), clone_auth(auth), Path(id), Query(q)).await?;
            tool_result(v)
        }
        "get_message" => {
            auth.require_scope("read")?;
            let id = arg_i32(&args, "account_id")?;
            let uid = arg_u32(&args, "uid")?;
            let q: mail::FolderQuery = serde_json::from_value(json!({
                "folder": args.get("folder").cloned().unwrap_or(json!("INBOX")),
                "mark_seen": args.get("mark_seen"),
            }))
            .map_err(|e| AppError::bad(e.to_string()))?;
            let Json(v) = mail::message(
                State(state.clone()),
                clone_auth(auth),
                Path((id, uid)),
                Query(q),
            )
            .await?;
            tool_result(serde_json::to_value(v).unwrap_or(json!({})))
        }
        "list_contacts" => {
            auth.require_scope("read")?;
            let q: compose::ContactQuery = serde_json::from_value(json!({
                "q": args.get("q"),
            }))
            .map_err(|e| AppError::bad(e.to_string()))?;
            let Json(v) = compose::contacts(State(state.clone()), clone_auth(auth), Query(q)).await?;
            tool_result(json!({ "contacts": v }))
        }
        "send_mail" => {
            auth.require_scope("send")?;
            let input: SendInput = serde_json::from_value(args).map_err(|e| AppError::bad(e.to_string()))?;
            if input.to.is_empty() {
                return Ok(tool_err("send_mail requires at least one recipient in \"to\""));
            }
            let Json(v) = compose::send(State(state.clone()), clone_auth(auth), Json(input)).await?;
            tool_result(v)
        }
        "mail_action" => {
            auth.require_scope("write")?;
            let id = arg_i32(&args, "account_id")?;
            let input: mail::ActionInput = serde_json::from_value(json!({
                "folder": args.get("folder"),
                "uids": args.get("uids"),
                "action": args.get("action"),
                "to": args.get("to"),
            }))
            .map_err(|e| AppError::bad(e.to_string()))?;
            let Json(v) =
                mail::action(State(state.clone()), clone_auth(auth), Path(id), Json(input)).await?;
            tool_result(v)
        }
        other => return Ok(tool_err(format!("unknown tool: {other}"))),
    };
    Ok(result)
}

fn clone_auth(auth: &AuthUser) -> AuthUser {
    AuthUser {
        user: auth.user.clone(),
        session_id: auth.session_id,
        scopes: auth.scopes.clone(),
    }
}
