//! System mail (invites / verification) sent through an admin's connected mailbox.

use chrono::Utc;
use sea_orm::{ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, QueryFilter, QueryOrder};

use crate::{
    branding,
    entities::{Account, Identity, Invite, account, identity, invite},
    error::{AppError, AppResult},
    outbox::{self, SendInput},
    state::AppState,
};

pub const KIND_INVITE: &str = "invite";
pub const KIND_VERIFY: &str = "verify";

pub async fn system_account_id(state: &AppState) -> Option<i32> {
    state
        .get_setting("system_mail_account_id")
        .await
        .and_then(|s| s.parse().ok())
}

pub async fn resolve_system_account(
    state: &AppState,
    admin_user_id: i32,
) -> AppResult<(account::Model, identity::Model)> {
    let Some(id) = system_account_id(state).await else {
        return Err(AppError::bad(
            "Pick a mailbox in Admin → Access to send invite emails from",
        ));
    };
    let acc = Account::find_by_id(id)
        .one(&state.db)
        .await?
        .ok_or_else(|| AppError::bad("System mail mailbox no longer exists. Pick another in Access"))?;
    if acc.user_id != admin_user_id {
        // allow any admin's configured mailbox as long as it still exists and belongs to an admin
        let owner = crate::entities::User::find_by_id(acc.user_id)
            .one(&state.db)
            .await?
            .ok_or_else(|| AppError::bad("System mail mailbox owner missing"))?;
        if !owner.is_admin {
            return Err(AppError::bad(
                "System mail mailbox must belong to an admin",
            ));
        }
    }
    let ident = Identity::find()
        .filter(identity::Column::AccountId.eq(acc.id))
        .order_by_desc(identity::Column::IsDefault)
        .order_by_asc(identity::Column::Id)
        .all(&state.db)
        .await?
        .into_iter()
        .find(|i| !i.email.contains('*'))
        .ok_or_else(|| {
            AppError::bad("System mail mailbox needs a normal (non catch-all) send address")
        })?;
    Ok((acc, ident))
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub async fn send_token_mail(
    state: &AppState,
    admin_user_id: i32,
    to: &str,
    name: &str,
    kind: &str,
    raw_token: &str,
) -> AppResult<()> {
    let (acc, ident) = resolve_system_account(state, admin_user_id).await?;
    let brand = branding::resolve(state).await;
    let base = state.cfg.public_url.as_str().trim_end_matches('/');
    let link = if kind == KIND_VERIFY {
        format!("{base}/verify/{raw_token}")
    } else {
        format!("{base}/invite/{raw_token}")
    };
    let greeting = if name.trim().is_empty() {
        "Hi,".into()
    } else {
        format!("Hi {},", name.trim())
    };
    let (subject, lead, cta) = if kind == KIND_VERIFY {
        (
            format!("Verify your {} login", brand.app_name),
            format!(
                "Confirm this email to finish creating your {} account.",
                brand.app_name
            ),
            "Verify email",
        )
    } else {
        (
            format!("You're invited to {}", brand.app_name),
            format!(
                "You've been invited to {}, a self-hosted inbox. Open the link to create your login, then connect the email you want to read there.",
                brand.app_name
            ),
            "Accept invite",
        )
    };
    let text = format!(
        "{greeting}\n\n{lead}\n\n{cta}: {link}\n\nThis link expires in 7 days.\n"
    );
    let html = format!(
        r#"<!doctype html><html><body style="margin:0;padding:24px;background:#0b0b0c;color:#f5f5f7;font-family:-apple-system,BlinkMacSystemFont,Segoe UI,sans-serif;">
  <div style="max-width:480px;margin:0 auto;padding:28px 24px;border-radius:16px;background:#161618;border:1px solid #2c2c2e;">
    <div style="font-size:13px;letter-spacing:.04em;text-transform:uppercase;color:#8e8e93;margin-bottom:12px;">{app}</div>
    <h1 style="margin:0 0 12px;font-size:22px;letter-spacing:-0.03em;">{subject}</h1>
    <p style="margin:0 0 8px;color:#aeaeb2;line-height:1.5;">{greeting}</p>
    <p style="margin:0 0 22px;color:#aeaeb2;line-height:1.5;">{lead}</p>
    <a href="{link}" style="display:inline-block;padding:12px 18px;border-radius:12px;background:{accent};color:#fff;text-decoration:none;font-weight:600;">{cta}</a>
    <p style="margin:22px 0 0;font-size:12px;color:#636366;line-height:1.45;">If the button doesn't work, open:<br>{link}<br><br>Expires in 7 days.</p>
  </div>
</body></html>"#,
        app = escape_html(&brand.app_name),
        subject = escape_html(&subject),
        greeting = escape_html(&greeting),
        lead = escape_html(&lead),
        link = escape_html(&link),
        cta = escape_html(cta),
        accent = escape_html(&brand.accent),
    );

    let input = SendInput {
        identity_id: ident.id,
        from_address: Some(ident.email.clone()),
        to: vec![to.to_string()],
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
    // send as the mailbox owner so SMTP/OAuth credentials match
    outbox::deliver(state, acc.user_id, &input).await?;
    let _ = acc;
    Ok(())
}

pub async fn create_invite_row(
    state: &AppState,
    email: &str,
    name: &str,
    kind: &str,
    is_admin: bool,
    created_by: Option<i32>,
    raw_token: &str,
) -> AppResult<invite::Model> {
    let now = Utc::now();
    Ok(invite::ActiveModel {
        email: Set(email.to_string()),
        name: Set(name.trim().to_string()),
        token_hash: Set(crate::crypto::digest_token(raw_token)),
        kind: Set(kind.to_string()),
        is_admin: Set(is_admin),
        created_by: Set(created_by),
        expires_at: Set(now + chrono::Duration::days(7)),
        accepted_at: Set(None),
        last_sent_at: Set(Some(now)),
        created_at: Set(now),
        ..Default::default()
    }
    .insert(&state.db)
    .await?)
}

pub async fn find_valid_token(
    state: &AppState,
    raw_token: &str,
    kind: Option<&str>,
) -> AppResult<invite::Model> {
    let hash = crate::crypto::digest_token(raw_token);
    let mut q = Invite::find().filter(invite::Column::TokenHash.eq(hash));
    if let Some(k) = kind {
        q = q.filter(invite::Column::Kind.eq(k));
    }
    let row = q
        .one(&state.db)
        .await?
        .ok_or_else(|| AppError::NotFound)?;
    if row.accepted_at.is_some() {
        return Err(AppError::bad("this link was already used"));
    }
    if row.expires_at < Utc::now() {
        return Err(AppError::bad("this link has expired"));
    }
    Ok(row)
}
