use axum::{
    Json,
    extract::{Path, State},
};
use chrono::Utc;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, IntoActiveModel, PaginatorTrait,
    QueryFilter, QueryOrder,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::HashMap, time::Duration};

use crate::{
    auth::AdminUser,
    branding::{self, KEY_ACCENT, KEY_APP_NAME, KEY_DESCRIPTION, KEY_SHORT_NAME},
    crypto,
    entities::{
        Account, Invite, Passkey, PushSubscription, Session, User, account, invite, passkey,
        push_subscription, session, user,
    },
    error::{AppError, AppResult},
    state::AppState,
    system_mail,
};

pub async fn get_settings(State(state): State<AppState>, AdminUser(me): AdminUser) -> AppResult<Json<Value>> {
    let brand = branding::resolve(&state).await;
    let system_mail_account_id = system_mail::system_account_id(&state).await;
    let my_accounts: Vec<Value> = Account::find()
        .filter(account::Column::UserId.eq(me.id))
        .order_by_asc(account::Column::Position)
        .all(&state.db)
        .await?
        .into_iter()
        .map(|a| json!({ "id": a.id, "name": a.name, "email": a.email }))
        .collect();
    Ok(Json(json!({
        "allow_registration": state.get_setting("allow_registration").await.as_deref() == Some("true"),
        "invite_only": state.get_setting("invite_only").await.as_deref() == Some("true"),
        "require_2fa": state.get_setting("require_2fa").await.as_deref() == Some("true"),
        "feature_calendar": state.get_setting("feature_calendar").await.as_deref() != Some("false"),
        "feature_ai": state.get_setting("feature_ai").await.as_deref() == Some("true"),
        "feature_pgp": state.get_setting("feature_pgp").await.as_deref() != Some("false"),
        "feature_shared_mail": state.get_setting("feature_shared_mail").await.as_deref() == Some("true"),
        "feature_public_notes": state.get_setting("feature_public_notes").await.as_deref() != Some("false"),
        "system_mail_account_id": system_mail_account_id,
        "my_accounts": my_accounts,
        "app_name": brand.app_name,
        "short_name": brand.short_name,
        "description": brand.description,
        "accent": brand.accent,
        "assets": {
            "logo_light": brand.logo_light,
            "logo_dark": brand.logo_dark,
            "favicon": brand.favicon,
            "icon": brand.icon,
        },
    })))
}

#[derive(Deserialize)]
pub struct SettingsInput {
    allow_registration: bool,
    #[serde(default)]
    invite_only: bool,
    #[serde(default)]
    require_2fa: bool,
    #[serde(default)]
    feature_calendar: Option<bool>,
    #[serde(default)]
    feature_ai: Option<bool>,
    #[serde(default)]
    feature_pgp: Option<bool>,
    #[serde(default)]
    feature_shared_mail: Option<bool>,
    #[serde(default)]
    feature_public_notes: Option<bool>,
    /// When present in JSON (including null), updates the mailbox used for invites.
    #[serde(default)]
    system_mail_account_id: Option<i32>,
    #[serde(default)]
    set_system_mail: bool,
    #[serde(default)]
    app_name: Option<String>,
    #[serde(default)]
    short_name: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    accent: Option<String>,
}

pub async fn put_settings(
    State(state): State<AppState>,
    AdminUser(me): AdminUser,
    Json(input): Json<SettingsInput>,
) -> AppResult<Json<Value>> {
    if state.rate_limited(&format!("admin-settings:{}", me.id), 60, Duration::from_secs(60)) {
        return Err(AppError::TooManyRequests);
    }
    let grants = crate::rbac::permissions(&state.db, &me).await?;
    let can_access = grants.iter().any(|p| p == "access.manage");
    if input.app_name.is_some() || input.short_name.is_some() || input.description.is_some() || input.accent.is_some() {
        crate::rbac::require(&state.db, &me, "branding.manage").await?;
    }
    if !can_access {
        let current_allow = state.get_setting("allow_registration").await.as_deref() == Some("true");
        let current_invite = state.get_setting("invite_only").await.as_deref() == Some("true");
        let current_2fa = state.get_setting("require_2fa").await.as_deref() == Some("true");
        if input.allow_registration != current_allow || input.invite_only != current_invite || input.require_2fa != current_2fa || input.set_system_mail {
            return Err(AppError::Forbidden("missing permission: access.manage".into()));
        }
    }
    if can_access {
    state
        .set_setting(
            "allow_registration",
            if input.allow_registration {
                "true"
            } else {
                "false"
            },
        )
        .await?;
    state
        .set_setting(
            "invite_only",
            if input.invite_only { "true" } else { "false" },
        )
        .await?;
    state
        .set_setting(
            "require_2fa",
            if input.require_2fa { "true" } else { "false" },
        )
        .await?;
    for (key, val) in [
        ("feature_calendar", input.feature_calendar),
        ("feature_ai", input.feature_ai),
        ("feature_pgp", input.feature_pgp),
        ("feature_shared_mail", input.feature_shared_mail),
        ("feature_public_notes", input.feature_public_notes),
    ] {
        if let Some(v) = val {
            state
                .set_setting(key, if v { "true" } else { "false" })
                .await?;
        }
    }

    if input.set_system_mail {
        match input.system_mail_account_id {
            None => {
                state.set_setting("system_mail_account_id", "").await?;
            }
            Some(id) => {
                let acc = Account::find_by_id(id)
                    .one(&state.db)
                    .await?
                    .ok_or_else(|| AppError::bad("mailbox not found"))?;
                if acc.user_id != me.id {
                    return Err(AppError::bad("pick one of your own mailboxes"));
                }
                state
                    .set_setting("system_mail_account_id", &id.to_string())
                    .await?;
            }
        }
    }

    }
    if let Some(name) = input.app_name {
        let name = branding::validate_app_name(&name)?;
        branding::set_or_clear(&state, KEY_APP_NAME, &name).await?;
    }
    if let Some(short) = input.short_name {
        let short = branding::validate_short_name(&short)?;
        branding::set_or_clear(&state, KEY_SHORT_NAME, &short).await?;
    }
    if let Some(desc) = input.description {
        let desc = branding::validate_description(&desc)?;
        branding::set_or_clear(&state, KEY_DESCRIPTION, &desc).await?;
    }
    if let Some(accent) = input.accent {
        let trimmed = accent.trim();
        if trimmed.is_empty() {
            branding::set_or_clear(&state, KEY_ACCENT, "").await?;
        } else {
            let accent = branding::validate_accent(trimmed)?;
            branding::set_or_clear(&state, KEY_ACCENT, &accent).await?;
        }
    }

    get_settings(State(state), AdminUser(me)).await
}

#[derive(Serialize)]
pub struct UserOut {
    id: i32,
    email: String,
    name: String,
    is_admin: bool,
    admin_role: String,
    avatar: Option<i64>,
    accounts: i64,
    email_verified: bool,
    created_at: chrono::DateTime<chrono::Utc>,
}

fn user_out(u: &user::Model, accounts: i64) -> UserOut {
    UserOut {
        id: u.id,
        email: u.email.clone(),
        name: u.name.clone(),
        is_admin: u.is_admin,
        admin_role: crate::rbac::role(u).to_string(),
        avatar: crate::media::version(&crate::media::user_avatar(u.id)),
        accounts,
        email_verified: u.email_verified_at.is_some(),
        created_at: u.created_at,
    }
}

async fn account_counts(state: &AppState) -> AppResult<HashMap<i32, i64>> {
    let mut counts: HashMap<i32, i64> = HashMap::new();
    for a in Account::find().all(&state.db).await? {
        *counts.entry(a.user_id).or_default() += 1;
    }
    Ok(counts)
}

pub async fn users(State(state): State<AppState>, _a: AdminUser) -> AppResult<Json<Vec<UserOut>>> {
    let rows = User::find()
        .order_by_asc(user::Column::Id)
        .all(&state.db)
        .await?;
    let counts = account_counts(&state).await?;
    Ok(Json(
        rows.into_iter()
            .map(|u| {
                let n = counts.get(&u.id).copied().unwrap_or(0);
                user_out(&u, n)
            })
            .collect(),
    ))
}

pub async fn overview(State(state): State<AppState>, _a: AdminUser) -> AppResult<Json<Value>> {
    let counts = account_counts(&state).await?;
    let users = User::find().all(&state.db).await?;
    let total = users.len();
    let admins = users.iter().filter(|u| u.is_admin).count();
    let waiting = users
        .iter()
        .filter(|u| counts.get(&u.id).copied().unwrap_or(0) == 0)
        .count();
    let unverified = users
        .iter()
        .filter(|u| u.email_verified_at.is_none())
        .count();
    let pending_invites = Invite::find()
        .filter(invite::Column::Kind.eq(system_mail::KIND_INVITE))
        .filter(invite::Column::AcceptedAt.is_null())
        .count(&state.db)
        .await?;
    let accounts = Account::find().count(&state.db).await?;
    let idle_running = state.idle.running_ids().len();
    Ok(Json(json!({
        "users": total,
        "admins": admins,
        "waiting_for_mailbox": waiting,
        "unverified": unverified,
        "pending_invites": pending_invites,
        "accounts": accounts,
        "idle_running": idle_running,
    })))
}

#[derive(Serialize)]
struct AccountBrief {
    id: i32,
    name: String,
    email: String,
}

#[derive(Serialize)]
struct SessionBrief {
    id: i32,
    device: String,
    ip: Option<String>,
    created_at: chrono::DateTime<chrono::Utc>,
    last_seen_at: Option<chrono::DateTime<chrono::Utc>>,
}

#[derive(Serialize)]
struct PushBrief {
    id: i32,
    device_name: String,
    created_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Serialize)]
pub struct UserDetail {
    #[serde(flatten)]
    user: UserOut,
    accounts_list: Vec<AccountBrief>,
    passkeys: u64,
    sessions: Vec<SessionBrief>,
    push_devices: Vec<PushBrief>,
}

pub async fn user_detail(
    State(state): State<AppState>,
    _a: AdminUser,
    Path(id): Path<i32>,
) -> AppResult<Json<UserDetail>> {
    let u = User::find_by_id(id)
        .one(&state.db)
        .await?
        .ok_or(AppError::NotFound)?;
    let accounts_list: Vec<AccountBrief> = Account::find()
        .filter(account::Column::UserId.eq(id))
        .order_by_asc(account::Column::Position)
        .all(&state.db)
        .await?
        .into_iter()
        .map(|a| AccountBrief {
            id: a.id,
            name: a.name,
            email: a.email,
        })
        .collect();
    let passkeys = Passkey::find()
        .filter(passkey::Column::UserId.eq(id))
        .count(&state.db)
        .await?;
    let sessions = Session::find()
        .filter(session::Column::UserId.eq(id))
        .order_by_desc(session::Column::LastSeenAt)
        .order_by_desc(session::Column::CreatedAt)
        .all(&state.db)
        .await?
        .into_iter()
        .map(|s| SessionBrief {
            id: s.id,
            device: super::passkeys::guess_device(s.user_agent.as_deref().unwrap_or("")),
            ip: s.ip,
            created_at: s.created_at,
            last_seen_at: s.last_seen_at,
        })
        .collect();
    let push_devices = PushSubscription::find()
        .filter(push_subscription::Column::UserId.eq(id))
        .order_by_desc(push_subscription::Column::Id)
        .all(&state.db)
        .await?
        .into_iter()
        .map(|p| PushBrief {
            id: p.id,
            device_name: p.device_name,
            created_at: p.created_at,
        })
        .collect();
    Ok(Json(UserDetail {
        user: user_out(&u, accounts_list.len() as i64),
        accounts_list,
        passkeys,
        sessions,
        push_devices,
    }))
}

#[derive(Deserialize)]
pub struct PatchUser {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    is_admin: Option<bool>,
    #[serde(default)]
    reset_password: Option<String>,
    #[serde(default)]
    mark_verified: Option<bool>,
}

pub async fn patch_user(
    State(state): State<AppState>,
    AdminUser(me): AdminUser,
    Path(id): Path<i32>,
    Json(input): Json<PatchUser>,
) -> AppResult<Json<Value>> {
    let u = User::find_by_id(id)
        .one(&state.db)
        .await?
        .ok_or(AppError::NotFound)?;
    let mut am = u.into_active_model();
    if let Some(name) = input.name {
        let name = name.trim();
        if name.is_empty() {
            return Err(AppError::bad("name is required"));
        }
        am.name = Set(name.to_string());
    }
    if let Some(is_admin) = input.is_admin {
        if !me.is_admin { return Err(AppError::Forbidden("only administrators can change roles".into())); }
        if id == me.id && !is_admin {
            return Err(AppError::bad("you cannot remove your own admin role"));
        }
        am.is_admin = Set(is_admin);
    }
    let mut temp_password: Option<String> = None;
    if let Some(pw) = input.reset_password {
        super::auth::validate_password(&pw)?;
        am.password_hash = Set(Some(crypto::hash_password(&pw)?));
        temp_password = Some(pw);
    }
    if input.mark_verified == Some(true) {
        am.email_verified_at = Set(Some(Utc::now()));
    }
    let u = am.update(&state.db).await?;
    let n = Account::find()
        .filter(account::Column::UserId.eq(id))
        .count(&state.db)
        .await?;
    Ok(Json(json!({
        "user": user_out(&u, n as i64),
        "temp_password": temp_password,
    })))
}

#[derive(Deserialize)]
pub struct NewUser {
    name: String,
    email: String,
    password: String,
    #[serde(default)]
    is_admin: bool,
}

pub async fn create_user(
    State(state): State<AppState>,
    AdminUser(me): AdminUser,
    Json(input): Json<NewUser>,
) -> AppResult<Json<UserOut>> {
    if input.is_admin && !me.is_admin { return Err(AppError::Forbidden("only administrators can create administrators".into())); }
    let u = super::auth::create_user_admin(
        &state,
        &input.name,
        &input.email,
        &input.password,
        input.is_admin,
        true,
    )
    .await?;
    Ok(Json(user_out(&u, 0)))
}

pub async fn delete_user(
    State(state): State<AppState>,
    AdminUser(me): AdminUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    if id == me.id {
        return Err(AppError::bad("you cannot delete yourself"));
    }
    for a in Account::find()
        .filter(account::Column::UserId.eq(id))
        .all(&state.db)
        .await?
    {
        state.idle.stop(a.id);
    }
    User::delete_by_id(id).exec(&state.db).await?;
    Ok(Json(json!({"ok": true})))
}

pub async fn revoke_sessions(
    State(state): State<AppState>,
    _a: AdminUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    let res = Session::delete_many()
        .filter(session::Column::UserId.eq(id))
        .exec(&state.db)
        .await?;
    Ok(Json(json!({ "revoked": res.rows_affected })))
}

pub async fn delete_session(
    State(state): State<AppState>,
    _a: AdminUser,
    Path((uid, sid)): Path<(i32, i32)>,
) -> AppResult<Json<Value>> {
    let row = Session::find_by_id(sid)
        .one(&state.db)
        .await?
        .ok_or(AppError::NotFound)?;
    if row.user_id != uid {
        return Err(AppError::NotFound);
    }
    Session::delete_by_id(sid).exec(&state.db).await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn delete_push(
    State(state): State<AppState>,
    _a: AdminUser,
    Path((uid, pid)): Path<(i32, i32)>,
) -> AppResult<Json<Value>> {
    let row = PushSubscription::find_by_id(pid)
        .one(&state.db)
        .await?
        .ok_or(AppError::NotFound)?;
    if row.user_id != uid {
        return Err(AppError::NotFound);
    }
    PushSubscription::delete_by_id(pid).exec(&state.db).await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn sync_status(State(state): State<AppState>, _a: AdminUser) -> AppResult<Json<Value>> {
    let accounts = Account::find()
        .order_by_asc(account::Column::Id)
        .all(&state.db)
        .await?;
    let ids: Vec<i32> = accounts.iter().map(|a| a.id).collect();
    let progress = state.idle.sync.progress_for(&ids);
    let running: std::collections::HashSet<i32> =
        state.idle.running_ids().into_iter().collect();
    let rows: Vec<Value> = accounts
        .into_iter()
        .map(|a| {
            let p = progress.iter().find(|x| x.account_id == a.id);
            json!({
                "account_id": a.id,
                "user_id": a.user_id,
                "name": a.name,
                "email": a.email,
                "idle": running.contains(&a.id),
                "folder": p.map(|x| x.folder.clone()),
                "done": p.map(|x| x.done).unwrap_or(0),
                "total": p.map(|x| x.total).unwrap_or(0),
            })
        })
        .collect();
    Ok(Json(json!({ "accounts": rows })))
}

#[derive(Serialize)]
pub struct InviteOut {
    id: i32,
    email: String,
    name: String,
    kind: String,
    is_admin: bool,
    created_by: Option<i32>,
    expires_at: chrono::DateTime<chrono::Utc>,
    accepted_at: Option<chrono::DateTime<chrono::Utc>>,
    last_sent_at: Option<chrono::DateTime<chrono::Utc>>,
    created_at: chrono::DateTime<chrono::Utc>,
}

fn invite_out(r: invite::Model) -> InviteOut {
    InviteOut {
        id: r.id,
        email: r.email,
        name: r.name,
        kind: r.kind,
        is_admin: r.is_admin,
        created_by: r.created_by,
        expires_at: r.expires_at,
        accepted_at: r.accepted_at,
        last_sent_at: r.last_sent_at,
        created_at: r.created_at,
    }
}

pub async fn list_invites(
    State(state): State<AppState>,
    _a: AdminUser,
) -> AppResult<Json<Vec<InviteOut>>> {
    let rows = Invite::find()
        .filter(invite::Column::Kind.eq(system_mail::KIND_INVITE))
        .order_by_desc(invite::Column::CreatedAt)
        .all(&state.db)
        .await?;
    Ok(Json(rows.into_iter().map(invite_out).collect()))
}

#[derive(Deserialize)]
pub struct NewInvite {
    /// Optional: leave empty for a shareable open invite link.
    #[serde(default)]
    email: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    is_admin: bool,
    /// When false, only create the link (no outbound email). Default true if email set.
    #[serde(default)]
    send_email: Option<bool>,
}

fn invite_url(state: &AppState, token: &str) -> String {
    format!(
        "{}/invite/{}",
        state.cfg.public_url.as_str().trim_end_matches('/'),
        token
    )
}

pub async fn create_invite(
    State(state): State<AppState>,
    AdminUser(me): AdminUser,
    Json(input): Json<NewInvite>,
) -> AppResult<Json<Value>> {
    if state.rate_limited(&format!("admin-invite:{}", me.id), 30, Duration::from_secs(300)) {
        return Err(AppError::TooManyRequests);
    }
    if input.is_admin && !me.is_admin { return Err(AppError::Forbidden("only administrators can invite administrators".into())); }
    let email_raw = input.email.trim().to_lowercase();
    let email = if email_raw.is_empty() {
        String::new()
    } else {
        super::auth::validate_email(&email_raw)?
    };
    if !email.is_empty() {
        if User::find()
            .filter(user::Column::Email.eq(&email))
            .one(&state.db)
            .await?
            .is_some()
        {
            return Err(AppError::Conflict(
                "a user with this email already exists".into(),
            ));
        }
        // drop older unused invites for same email
        Invite::delete_many()
            .filter(invite::Column::Email.eq(&email))
            .filter(invite::Column::Kind.eq(system_mail::KIND_INVITE))
            .filter(invite::Column::AcceptedAt.is_null())
            .exec(&state.db)
            .await?;
    }

    let token = crypto::random_token();
    let row = system_mail::create_invite_row(
        &state,
        &email,
        &input.name,
        system_mail::KIND_INVITE,
        input.is_admin,
        Some(me.id),
        &token,
    )
    .await?;
    let want_email = input.send_email.unwrap_or(!email.is_empty());
    let mut mail_error: Option<String> = None;
    if want_email {
        if email.is_empty() {
            return Err(AppError::bad(
                "Add an email to send an invite, or turn off send and copy the link",
            ));
        }
        if let Err(e) = system_mail::send_token_mail(
            &state,
            me.id,
            &email,
            &input.name,
            system_mail::KIND_INVITE,
            &token,
        )
        .await
        {
            mail_error = Some(e.to_string());
        }
    }
    Ok(Json(json!({
        "invite": invite_out(row),
        "token": token,
        "url": invite_url(&state, &token),
        "mail_error": mail_error,
    })))
}

pub async fn resend_invite(
    State(state): State<AppState>,
    AdminUser(me): AdminUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    let row = Invite::find_by_id(id)
        .one(&state.db)
        .await?
        .ok_or(AppError::NotFound)?;
    if row.kind != system_mail::KIND_INVITE {
        return Err(AppError::bad("not an invite"));
    }
    if row.accepted_at.is_some() {
        return Err(AppError::bad("already accepted"));
    }
    // rotate token on resend / regenerate link
    let token = crypto::random_token();
    let mut am = row.clone().into_active_model();
    am.token_hash = Set(crypto::digest_token(&token));
    am.expires_at = Set(Utc::now() + chrono::Duration::days(7));
    am.last_sent_at = Set(Some(Utc::now()));
    let row = am.update(&state.db).await?;
    let mut mail_error: Option<String> = None;
    if !row.email.is_empty() {
        if let Err(e) = system_mail::send_token_mail(
            &state,
            me.id,
            &row.email,
            &row.name,
            system_mail::KIND_INVITE,
            &token,
        )
        .await
        {
            mail_error = Some(e.to_string());
        }
    }
    Ok(Json(json!({
        "invite": invite_out(row),
        "token": token,
        "url": invite_url(&state, &token),
        "mail_error": mail_error,
    })))
}

pub async fn delete_invite(
    State(state): State<AppState>,
    _a: AdminUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    Invite::delete_by_id(id).exec(&state.db).await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn resend_user_invite(
    State(state): State<AppState>,
    AdminUser(me): AdminUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    let u = User::find_by_id(id)
        .one(&state.db)
        .await?
        .ok_or(AppError::NotFound)?;
    // For users waiting on mailbox, send a friendly "connect your email" note via system mail
    // by creating a short-lived verify-style reminder using invite kind with accept that just signs them... 
    // Simpler: send a verify/connect reminder email with link to the app root.
    let (acc, ident) = system_mail::resolve_system_account(&state, me.id).await?;
    let brand = branding::resolve(&state).await;
    let base = state.cfg.public_url.as_str().trim_end_matches('/');
    let subject = format!("Connect your email on {}", brand.app_name);
    let text = format!(
        "Hi {},\n\nYour {} login is ready. Sign in at {} and connect the mailbox you want to read there.\n",
        u.name, brand.app_name, base
    );
    let html = format!(
        "<p>Hi {},</p><p>Your {} login is ready. <a href=\"{}\">Sign in</a> and connect the mailbox you want to read there.</p>",
        u.name, brand.app_name, base
    );
    let input = crate::outbox::SendInput {
        identity_id: ident.id,
        from_address: Some(ident.email.clone()),
        to: vec![u.email.clone()],
        cc: vec![],
        bcc: vec![],
        subject,
        text,
        html: Some(html),
        in_reply_to: None,
        references: vec![],
        reply: None,
        attachments: vec![],
        send_at: None,
        draft_id: None,
        mime_content_type: None,
        mime_body: None,
        remind_days: None,
        smime_sign: false,
        smime_encrypt: false,
    };
    crate::outbox::deliver(&state, acc.user_id, &input).await?;
    Ok(Json(json!({ "ok": true })))
}
