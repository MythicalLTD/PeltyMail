pub mod accounts;
pub mod admin;
pub mod auth;
pub mod automation;
pub mod branding;
pub mod compose;
pub mod events;
pub mod identities;
pub mod keys;
pub mod mail;
pub mod mcp;
pub mod media;
pub mod oauth;
pub mod passkeys;
pub mod push;
pub mod transfer;
pub mod twofa;
pub mod update;

use axum::{
    Json, Router,
    extract::DefaultBodyLimit,
    http::{HeaderValue, StatusCode, header},
    routing::{delete, get, post, put},
};
use serde_json::json;
use tower_http::{
    compression::CompressionLayer,
    services::{ServeDir, ServeFile},
    set_header::SetResponseHeaderLayer,
    trace::TraceLayer,
};

use crate::state::AppState;

pub fn router(state: AppState) -> Router {
    let api = Router::new()
        .route("/health", get(|| async { Json(json!({"ok": true})) }))
        // setup + auth
        .route("/setup/status", get(auth::status))
        .route("/setup", post(auth::setup))
        .route("/auth/login", post(auth::login))
        .route("/auth/register", post(auth::register))
        .route("/auth/logout", post(auth::logout))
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
        .route("/accounts/{id}/folders", get(mail::folders))
        .route("/accounts/{id}/messages", get(mail::messages))
        .route("/accounts/{id}/messages/{uid}", get(mail::message))
        .route(
            "/accounts/{id}/messages/{uid}/attachments/{index}",
            get(mail::attachment),
        )
        .route("/accounts/{id}/actions", post(mail::action))
        .route("/accounts/{id}/messages/{uid}/thread", get(mail::thread))
        .route("/accounts/{id}/snooze", post(mail::snooze))
        .route("/unified", get(mail::unified))
        .route("/sync", get(mail::sync_status))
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
        .route(
            "/accounts/{id}/messages/{uid}/invite.ics",
            get(transfer::invite_ics),
        )
        .route("/accounts/{id}/messages/{uid}/rsvp", post(transfer::rsvp))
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
        // public branding assets (no auth — login / PWA / SEO)
        .route("/branding/{kind}", get(branding::get_asset))
        // admin
        .route(
            "/admin/settings",
            get(admin::get_settings).put(admin::put_settings),
        )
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
        .route(
            "/admin/users/{id}/remind",
            post(admin::resend_user_invite),
        )
        .route(
            "/admin/invites",
            get(admin::list_invites).post(admin::create_invite),
        )
        .route(
            "/admin/invites/{id}/resend",
            post(admin::resend_invite),
        )
        .route("/admin/invites/{id}", delete(admin::delete_invite))
        .route("/admin/update", get(update::status))
        .route("/admin/update/settings", put(update::put_settings))
        .route("/admin/update/check", post(update::check))
        .route("/admin/update/apply", post(update::apply))
        .route("/admin/update/rollback", post(update::rollback))
        .route("/admin/restart", post(update::restart))
        .nest("/v1", v1())
        .fallback(|| async { crate::error::AppError::NotFound })
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store"),
        ));

    let web_dir = state.cfg.web_dir.clone();
    let index = web_dir.join("index.html");
    let spa = ServeDir::new(&web_dir).fallback(ServeFile::new(index));

    Router::new()
        .route("/manifest.webmanifest", get(branding::manifest))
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
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

/// Public API for scripts and integrations (Authorization: Bearer pm_…). Same handlers as the app.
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
