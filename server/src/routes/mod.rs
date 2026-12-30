pub mod accounts;
pub mod admin;
pub mod audit;
pub mod auth;
pub mod automation;
pub mod branding;
pub mod compose;
pub mod enterprise;
pub mod events;
pub mod folders;
pub mod exchange;
pub mod identities;
pub mod keys;
pub mod mail;
pub mod mcp;
pub mod media;
pub mod notes;
pub mod oab;
pub mod oauth;
pub mod passkeys;
pub mod push;
pub mod smime;
pub mod inbox;
pub mod suite;
pub mod tasks;
pub mod transfer;
pub mod twofa;
pub mod update;

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State},
    http::{HeaderValue, StatusCode, header},
    routing::{delete, get, post, put},
};
use sea_orm::ConnectionTrait;
use serde_json::{Value, json};
use tower_http::{
    compression::CompressionLayer,
    services::{ServeDir, ServeFile},
    set_header::{SetResponseHeader, SetResponseHeaderLayer},
    trace::TraceLayer,
};

use crate::{ai::routes as ai, state::AppState};

/// Cheap liveness: process is up (used by orchestrators that only need a TCP/HTTP poke).
async fn health() -> Json<Value> {
    Json(json!({"ok": true}))
}

/// Readiness: DB answers and the data directory is writable.
async fn ready(State(state): State<AppState>) -> Result<Json<Value>, StatusCode> {
    if state.db.execute_unprepared("SELECT 1").await.is_err() {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    let probe = state.cfg.data_dir.join(".ready-probe");
    if std::fs::write(&probe, b"ok").is_err() {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    let _ = std::fs::remove_file(&probe);
    Ok(Json(json!({"ok": true, "ready": true})))
}

pub fn router(state: AppState) -> Router {
    let api = Router::new()
        .route("/health", get(health))
        .route("/ready", get(ready))
        // setup + auth
        .route("/setup/status", get(auth::status))
        .route("/setup", post(auth::setup))
        .route("/auth/login", post(auth::login))
        .route("/auth/register", post(auth::register))
        .route("/auth/logout", post(auth::logout))
        .route("/auth/app", post(auth::app_allow))
        .route("/auth/app/token", post(auth::app_token))
        .route("/auth/me", get(auth::me).put(auth::update_profile))
        .route("/auth/invite/{token}", get(auth::invite_preview))
        .route("/auth/invite/{token}/accept", post(auth::invite_accept))
        .route("/auth/verify/{token}", post(auth::verify_email))
        .route("/auth/verify/resend", post(auth::resend_verification))
        .route("/auth/sessions", get(auth::list_sessions))
        .route("/auth/sessions/{id}", delete(auth::revoke_session))
        .route("/auth/sessions/revoke-others", post(auth::revoke_others))
        .route("/auth/sessions/revoke-all", post(auth::revoke_all))
        .route("/auth/2fa/setup/start", post(twofa::setup_start))
        .route("/auth/2fa/setup/confirm", post(twofa::setup_confirm))
        .route("/auth/2fa/disable", post(twofa::disable))
        .route("/auth/2fa/backup-codes", post(twofa::regen_backup_codes))
        .route("/auth/2fa/verify", post(twofa::verify_login))
        // oauth / sso
        .route("/oauth/providers", get(oauth::providers))
        .route("/oauth/{provider}/start", get(oauth::start))
        .route("/oauth/{provider}/callback", get(oauth::callback))
        .route("/auth/logins", get(oauth::list_logins))
        .route("/auth/logins/{id}", delete(oauth::delete_login))
        // passkeys
        .route("/passkeys", get(passkeys::list))
        .route("/passkeys/{id}", delete(passkeys::delete))
        .route("/passkeys/register/start", post(passkeys::register_start))
        .route("/passkeys/register/finish", post(passkeys::register_finish))
        .route("/passkeys/login/start", post(passkeys::login_start))
        .route("/passkeys/login/finish", post(passkeys::login_finish))
        // accounts + identities
        .route("/accounts", get(accounts::list).post(accounts::create))
        .route("/accounts/test", post(accounts::test))
        .route("/accounts/discover", get(accounts::discover))
        .route("/accounts/jmap", post(accounts::create_jmap))
        .route("/accounts/ews", post(accounts::create_ews))
        .route("/accounts/{id}/exchange", post(exchange::setup_for_account))
        .route("/accounts/order", put(accounts::reorder))
        .route(
            "/accounts/{id}",
            put(accounts::update).delete(accounts::delete),
        )
        .route(
            "/identities",
            get(identities::list).post(identities::create),
        )
        .route(
            "/identities/{id}",
            put(identities::update).delete(identities::delete),
        )
        // mail
        .route("/accounts/{id}/oab", post(oab::sync))
        .route("/accounts/{id}/folders/update", post(folders::update))
        .route("/accounts/{id}/folders/empty", post(folders::empty))
        .route("/accounts/{id}/folders/read", post(folders::mark_read))
        .route("/accounts/{id}/folders", get(mail::folders).post(folders::create).delete(folders::delete))
        .route("/accounts/{id}/messages", get(mail::messages))
        .route("/accounts/{id}/messages/{uid}", get(mail::message))
        .route(
            "/accounts/{id}/messages/{uid}/attachments/{index}",
            get(mail::attachment),
        )
        .route("/accounts/{id}/actions", post(mail::action))
        .route("/accounts/{id}/messages/{uid}/thread", get(mail::thread))
        .route("/accounts/{id}/messages/{uid}/reply", post(compose::quick_reply))
        .route("/accounts/{id}/snooze", post(mail::snooze))
        .route("/unified", get(mail::unified))
        .route("/sync", get(mail::sync_status))
        .route("/accounts/{id}/sync", post(mail::trigger_sync))
        .route(
            "/send",
            post(compose::send).layer(DefaultBodyLimit::max(40 * 1024 * 1024)),
        )
        .route(
            "/drafts",
            post(compose::save_draft).layer(DefaultBodyLimit::max(40 * 1024 * 1024)),
        )
        .route("/drafts/{id}", delete(compose::delete_draft))
        .route("/outbox", get(compose::list_outbox))
        .route("/outbox/{id}", delete(compose::cancel_outbox))
        .route("/outbox/{id}/send-now", post(compose::send_now))
        .route("/prefs", get(compose::get_prefs).put(compose::put_prefs))
        .route(
            "/contacts",
            get(compose::contacts).post(compose::create_contact),
        )
        .route(
            "/contacts/{id}",
            put(compose::update_contact).delete(compose::delete_contact),
        )
        .route("/snoozed", get(compose::list_snoozed))
        .route("/followups", get(compose::list_followups))
        .route("/followups/{id}", delete(compose::delete_followup))
        .route(
            "/accounts/{id}/messages/{uid}/invite.ics",
            get(transfer::invite_ics),
        )
        .route("/accounts/{id}/messages/{uid}/rsvp", post(transfer::rsvp))
        .route("/accounts/{id}/messages/{uid}/mdn", post(transfer::mdn))
        .route(
            "/accounts/{id}/messages/{uid}/raw",
            get(transfer::raw_message),
        )
        .route("/accounts/{id}/export", get(transfer::export_mbox))
        .route(
            "/accounts/{id}/import",
            post(transfer::import).layer(DefaultBodyLimit::max(256 * 1024 * 1024)),
        )
        .route("/keys", get(keys::list).post(keys::create))
        .route("/keys/{id}", delete(keys::delete))
        .route("/avatar", get(media::avatar))
        .route(
            "/me/avatar",
            get(media::my_avatar)
                .put(media::put_my_avatar)
                .delete(media::delete_my_avatar)
                .layer(DefaultBodyLimit::max(16 * 1024 * 1024)),
        )
        .route(
            "/me/background",
            get(media::my_background)
                .put(media::put_background)
                .delete(media::delete_background)
                .layer(DefaultBodyLimit::max(16 * 1024 * 1024)),
        )
        .route(
            "/identities/{id}/avatar",
            get(media::identity_avatar)
                .put(media::put_identity_avatar)
                .delete(media::delete_identity_avatar)
                .layer(DefaultBodyLimit::max(16 * 1024 * 1024)),
        )
        .route(
            "/rules",
            get(automation::rules).post(automation::create_rule),
        )
        .route("/rules/order", put(automation::reorder_rules))
        .route(
            "/rules/{id}",
            put(automation::update_rule).delete(automation::delete_rule),
        )
        .route("/rules/{id}/run", post(automation::run_rule))
        .route(
            "/templates",
            get(automation::templates).post(automation::create_template),
        )
        .route(
            "/templates/{id}",
            put(automation::update_template).delete(automation::delete_template),
        )
        .route(
            "/webhooks",
            get(automation::webhooks).post(automation::create_webhook),
        )
        .route(
            "/webhooks/{id}",
            put(automation::update_webhook).delete(automation::delete_webhook),
        )
        .route("/webhooks/{id}/test", post(automation::test_webhook))
        .route("/snoozed/{id}", delete(compose::wake_now))
        // push + live events
        .route("/push/key", get(push::key))
        .route("/push/subscribe", post(push::subscribe))
        .route("/push/unsubscribe", post(push::unsubscribe))
        .route("/push/devices", get(push::devices))
        .route("/push/devices/{id}", delete(push::delete_device))
        .route("/push/test", post(push::test))
        .route("/events", get(events::stream))
        .route("/events/notices", get(events::notices))
        .route("/events/notices/check", post(events::still_new))
        // suite: calendar, search, labels, vacation, pgp, ai, team
        .route("/features", get(suite::features))
        .route(
            "/calendars",
            get(suite::list_calendars).post(suite::create_calendar),
        )
        .route(
            "/calendars/{id}",
            put(suite::update_calendar).delete(suite::delete_calendar),
        )
        .route(
            "/calendars/{id}/events",
            get(suite::list_events).post(suite::create_event),
        )
        .route("/calendars/{id}/sync", post(suite::sync_calendar))
        .route(
            "/events/{id}",
            put(suite::update_event).delete(suite::delete_event),
        )
        // tasks & memos
        .route(
            "/task-lists",
            get(tasks::list_lists).post(tasks::create_list),
        )
        .route("/task-lists/remote", get(tasks::remote_lists))
        .route(
            "/task-lists/{id}",
            put(tasks::update_list).delete(tasks::delete_list),
        )
        .route("/task-lists/{id}/sync", post(tasks::sync_list))
        .route(
            "/task-lists/{id}/tasks",
            get(tasks::list_tasks).post(tasks::create_task),
        )
        .route(
            "/task-lists/{id}/memos",
            get(tasks::list_memos).post(tasks::create_memo),
        )
        .route(
            "/tasks/{id}",
            put(tasks::update_task).delete(tasks::delete_task),
        )
        .route(
            "/memos/{id}",
            put(tasks::update_memo).delete(tasks::delete_memo),
        )
        .route(
            "/contact-sources",
            get(suite::list_contact_sources).post(suite::create_contact_source),
        )
        .route(
            "/contact-sources/{id}/sync",
            post(suite::sync_contact_source),
        )
        .route("/search", get(suite::search_mail))
        .route(
            "/saved-searches",
            get(suite::list_saved_searches).post(suite::create_saved_search),
        )
        .route("/saved-searches/{id}", delete(suite::delete_saved_search))
        .route("/inbox/tabs", get(inbox::tabs))
        .route("/inbox/read", post(inbox::read))
        .route("/inbox/senders", get(inbox::senders).put(inbox::put_sender))
        .route("/newsletters", get(inbox::newsletters))
        .route("/newsletters/unsubscribe", post(inbox::unsubscribe))
        .route("/newsletters/left", post(inbox::left))
        .route("/newsletters/clean", post(inbox::clean))
        .route("/labels", get(suite::list_labels).post(suite::create_label))
        .route("/labels/{id}", delete(suite::delete_label))
        .route("/accounts/{id}/labels/apply", post(suite::apply_label))
        .route(
            "/accounts/{id}/vacation",
            get(suite::get_vacation).put(suite::put_vacation),
        )
        .route(
            "/pgp/keys",
            get(suite::list_pgp_keys).put(suite::put_pgp_key),
        )
        .route("/smime/certs", get(smime::list).post(smime::import))
        .route("/smime/certs/{id}", delete(smime::remove))
        .route("/smime/trust", post(smime::trust))
        .route("/pgp/keys/lookup", get(suite::lookup_pgp_key))
        .route("/pgp/keys/{id}", delete(suite::delete_pgp_key))
        .route("/ai/settings", get(ai::settings).put(ai::put_settings))
        .route("/ai/models", post(ai::models))
        .route("/ai/test", post(ai::test))
        .route("/ai/complete", post(ai::complete))
        .route("/ai/summary", post(ai::summary))
        .route("/ai/chats", get(ai::chats).post(ai::start).delete(ai::delete_chats))
        .route("/ai/chats/{id}", get(ai::chat).post(ai::send).delete(ai::delete_chat))
        .route("/ai/chats/{id}/decide", post(ai::decide))
        .route("/shared-mailboxes", get(suite::list_my_shared))
        .route(
            "/accounts/{id}/messages/{uid}/assignment",
            get(suite::get_assignment).put(suite::put_assignment),
        )
        .route(
            "/accounts/{id}/messages/{uid}/notes",
            get(suite::list_notes).post(suite::create_note),
        )
        // public branding assets (no auth: login / PWA / SEO)
        .route("/branding/{kind}", get(branding::get_asset))
        // admin
        .route(
            "/admin/settings",
            get(admin::get_settings).put(admin::put_settings),
        )
        .route("/admin/ai", put(ai::put_server))
        .route(
            "/admin/shared-mailboxes",
            get(suite::list_shared_admin).post(suite::create_shared),
        )
        .route("/admin/shared-mailboxes/{id}", delete(suite::delete_shared))
        .route(
            "/admin/branding/{kind}",
            put(branding::put_asset)
                .delete(branding::delete_asset)
                .layer(DefaultBodyLimit::max(16 * 1024 * 1024)),
        )
        .route("/admin/overview", get(admin::overview))
        .route("/admin/sync", get(admin::sync_status))
        .route("/admin/users", get(admin::users).post(admin::create_user))
        .route(
            "/admin/users/{id}",
            get(admin::user_detail)
                .patch(admin::patch_user)
                .delete(admin::delete_user),
        )
        .route(
            "/admin/users/{id}/revoke-sessions",
            post(admin::revoke_sessions),
        )
        .route(
            "/admin/users/{id}/sessions/{sid}",
            delete(admin::delete_session),
        )
        .route("/admin/users/{id}/push/{pid}", delete(admin::delete_push))
        .route("/admin/users/{id}/remind", post(admin::resend_user_invite))
        .route(
            "/admin/invites",
            get(admin::list_invites).post(admin::create_invite),
        )
        .route("/admin/invites/{id}/resend", post(admin::resend_invite))
        .route("/admin/invites/{id}", delete(admin::delete_invite))
        .route("/admin/update", get(update::status))
        .route("/admin/update/settings", put(update::put_settings))
        .route("/admin/update/check", post(update::check))
        .route("/admin/update/apply", post(update::apply))
        .route("/admin/update/rollback", post(update::rollback))
        .route("/admin/restart", post(update::restart))
        .route("/admin/audit", get(audit::list))
        .route(
            "/admin/roles",
            get(enterprise::roles).post(enterprise::create_role),
        )
        .route("/admin/users/{id}/role", put(enterprise::assign_role))
        .route("/admin/users/{id}/avatar", get(media::admin_user_avatar))
        .route("/admin/sso", get(enterprise::sso).put(enterprise::save_sso))
        // notes
        .route("/notes", get(notes::list))
        .route("/notes/export", get(notes::export))
        .route(
            "/notes/{key}",
            put(notes::save).delete(notes::purge).layer(DefaultBodyLimit::max(8 * 1024 * 1024)),
        )
        .route("/notes/{key}/versions", get(notes::versions))
        .route("/notes/{key}/versions/{id}", get(notes::version))
        .route("/notes/{key}/public", put(notes::publish))
        .route(
            "/notes/files/{key}",
            get(notes::file)
                .put(notes::add_file)
                .delete(notes::delete_file)
                .layer(DefaultBodyLimit::max(notes::MAX_FILE)),
        )
        .route("/public/notes/{token}", get(notes::public_note))
        .route("/public/notes/{token}/files/{key}", get(notes::public_file))
        // Public schema for ChatGPT Custom GPT Actions (no auth: describes endpoints only).
        .route("/v1/openapi.json", get(openapi_spec))
        .nest("/v1", v1())
        .fallback(|| async { crate::error::AppError::NotFound })
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            audit::record,
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store"),
        ));

    let api = if state.cfg.desktop { api.merge(crate::desktop::routes()) } else { api };

    let web_dir = state.cfg.web_dir.clone();
    let index = web_dir.join("index.html");
    // public notes are for people with the link, not for search engines
    let public_page = SetResponseHeader::overriding(
        ServeFile::new(&index),
        axum::http::HeaderName::from_static("x-robots-tag"),
        HeaderValue::from_static("noindex, nofollow"),
    );
    let spa = ServeDir::new(&web_dir).fallback(ServeFile::new(index));

    let app = Router::new()
        .route("/manifest.webmanifest", get(branding::manifest))
        .route_service("/p/{token}", public_page)
        .nest("/api", api)
        .fallback_service(spa)
        .layer(SetResponseHeaderLayer::if_not_present(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::REFERRER_POLICY,
            HeaderValue::from_static("same-origin"),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::X_FRAME_OPTIONS,
            HeaderValue::from_static("DENY"),
        ))
        .layer(CompressionLayer::new())
        .layer(TraceLayer::new_for_http());
    let app = if state.cfg.desktop {
        app.layer(axum::middleware::from_fn_with_state(state.clone(), crate::desktop::guard))
    } else {
        app
    };
    app.with_state(state)
}

/// OpenAPI 3.1 for ChatGPT Custom GPTs: import URL, auth = API Key header `X-Api-Key`.
async fn openapi_spec(State(state): State<AppState>) -> Json<Value> {
    let base = state.cfg.public_url.as_str().trim_end_matches('/');
    Json(json!({
        "openapi": "3.1.0",
        "info": {
            "title": "PeltyMail",
            "version": env!("CARGO_PKG_VERSION"),
            "description": "Read and send mail through your PeltyMail inbox. Use with ChatGPT Custom GPT Actions."
        },
        "servers": [{ "url": format!("{base}/api/v1") }],
        "components": {
            "securitySchemes": {
                "ApiKey": {
                    "type": "apiKey",
                    "in": "header",
                    "name": "X-Api-Key",
                    "description": "PeltyMail API key (starts with pm_)"
                }
            }
        },
        "security": [{ "ApiKey": [] }],
        "paths": {
            "/accounts": {
                "get": {
                    "operationId": "listAccounts",
                    "summary": "List connected mailboxes",
                    "responses": { "200": { "description": "OK" } }
                }
            },
            "/accounts/{id}/folders": {
                "get": {
                    "operationId": "listFolders",
                    "summary": "List folders for a mailbox",
                    "parameters": [{ "name": "id", "in": "path", "required": true, "schema": { "type": "integer" } }],
                    "responses": { "200": { "description": "OK" } }
                }
            },
            "/accounts/{id}/messages": {
                "get": {
                    "operationId": "listMessages",
                    "summary": "List messages in a folder (newest first)",
                    "parameters": [
                        { "name": "id", "in": "path", "required": true, "schema": { "type": "integer" } },
                        { "name": "folder", "in": "query", "schema": { "type": "string", "default": "INBOX" } },
                        { "name": "page", "in": "query", "schema": { "type": "integer", "default": 0 } },
                        { "name": "q", "in": "query", "schema": { "type": "string" }, "description": "Search query" }
                    ],
                    "responses": { "200": { "description": "OK" } }
                }
            },
            "/accounts/{id}/messages/{uid}": {
                "get": {
                    "operationId": "getMessage",
                    "summary": "Read one message (headers + body)",
                    "parameters": [
                        { "name": "id", "in": "path", "required": true, "schema": { "type": "integer" } },
                        { "name": "uid", "in": "path", "required": true, "schema": { "type": "integer" } },
                        { "name": "folder", "in": "query", "schema": { "type": "string", "default": "INBOX" } }
                    ],
                    "responses": { "200": { "description": "OK" } }
                }
            },
            "/contacts": {
                "get": {
                    "operationId": "listContacts",
                    "summary": "List contacts",
                    "responses": { "200": { "description": "OK" } }
                }
            },
            "/send": {
                "post": {
                    "operationId": "sendMail",
                    "summary": "Send an email",
                    "requestBody": {
                        "required": true,
                        "content": {
                            "application/json": {
                                "schema": {
                                    "type": "object",
                                    "required": ["identity_id", "to", "subject"],
                                    "properties": {
                                        "identity_id": { "type": "integer" },
                                        "to": { "type": "array", "items": { "type": "string" } },
                                        "cc": { "type": "array", "items": { "type": "string" } },
                                        "subject": { "type": "string" },
                                        "text": { "type": "string" },
                                        "html": { "type": "string" }
                                    }
                                }
                            }
                        }
                    },
                    "responses": { "200": { "description": "Queued or sent" } }
                }
            },
            "/accounts/{id}/actions": {
                "post": {
                    "operationId": "mailAction",
                    "summary": "Mark read/unread, star, archive, delete, or move messages",
                    "parameters": [{ "name": "id", "in": "path", "required": true, "schema": { "type": "integer" } }],
                    "requestBody": {
                        "required": true,
                        "content": {
                            "application/json": {
                                "schema": {
                                    "type": "object",
                                    "required": ["folder", "uids", "action"],
                                    "properties": {
                                        "folder": { "type": "string" },
                                        "uids": { "type": "array", "items": { "type": "integer" } },
                                        "action": { "type": "string", "enum": ["read", "unread", "flag", "unflag", "archive", "delete", "move"] },
                                        "target": { "type": "string", "description": "Destination folder for move" }
                                    }
                                }
                            }
                        }
                    },
                    "responses": { "200": { "description": "OK" } }
                }
            }
        }
    }))
}

/// Public API for scripts and integrations (Bearer / X-Api-Key pm_…). Same handlers as the app.
fn v1() -> Router<AppState> {
    Router::new()
        .route("/me", get(auth::me))
        .route("/accounts", get(accounts::list))
        .route("/identities", get(identities::list))
        .route("/unified", get(mail::unified))
        .route("/accounts/{id}/folders", get(mail::folders))
        .route("/accounts/{id}/messages", get(mail::messages))
        .route("/accounts/{id}/messages/{uid}", get(mail::message))
        .route(
            "/accounts/{id}/messages/{uid}/raw",
            get(transfer::raw_message),
        )
        .route(
            "/accounts/{id}/messages/{uid}/attachments/{index}",
            get(mail::attachment),
        )
        .route("/accounts/{id}/actions", post(mail::action))
        .route("/accounts/{id}/snooze", post(mail::snooze))
        .route(
            "/send",
            post(compose::send).layer(DefaultBodyLimit::max(40 * 1024 * 1024)),
        )
        .route("/outbox", get(compose::list_outbox))
        .route("/contacts", get(compose::contacts))
        .route(
            "/mcp",
            post(mcp::handle).get(|| async { StatusCode::METHOD_NOT_ALLOWED }),
        )
}
