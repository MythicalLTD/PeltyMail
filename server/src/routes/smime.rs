//! The user's own certificates and those of the people they write to.

use std::collections::HashSet;

use axum::{
    Json,
    extract::{Path, State},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::Utc;
use sea_orm::{ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, QueryFilter, QueryOrder};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    auth::AuthUser,
    entities::{SmimeCert, smime_cert},
    error::{AppError, AppResult},
    smime::{self, Cert, Info, Own, Verdict, Wrapped},
    state::AppState,
};

async fn rows(state: &AppState, user_id: i32) -> AppResult<Vec<smime_cert::Model>> {
    Ok(SmimeCert::find()
        .filter(smime_cert::Column::UserId.eq(user_id))
        .order_by_asc(smime_cert::Column::Id)
        .all(&state.db)
        .await?)
}

/// The certificate first, then its authorities.
fn certs_of(row: &smime_cert::Model) -> Vec<Cert> {
    row.certs.lines().filter_map(|l| Cert::parse(&STANDARD.decode(l).ok()?)).collect()
}

fn own_of(state: &AppState, row: &smime_cert::Model) -> Option<Own> {
    let sealed = row.private_key.as_deref()?;
    let key = STANDARD.decode(state.cipher.open(sealed).ok()?).ok()?;
    let mut certs = certs_of(row);
    if certs.is_empty() {
        return None;
    }
    Some(Own { cert: certs.remove(0), chain: certs, key })
}

async fn save(state: &AppState, user_id: i32, certs: &[Cert], key: Option<&[u8]>) -> AppResult<()> {
    let Some(cert) = certs.first() else { return Ok(()) };
    let fingerprint = cert.fingerprint();
    let old = rows(state, user_id).await?.into_iter().find(|r| r.fingerprint == fingerprint);
    if let Some(old) = old {
        if key.is_none() || old.private_key.is_some() {
            return Ok(());
        }
        SmimeCert::delete_by_id(old.id).exec(&state.db).await?;
    }
    let sealed = key.map(|k| state.cipher.seal(&STANDARD.encode(k))).transpose()?;
    smime_cert::ActiveModel {
        user_id: Set(user_id),
        fingerprint: Set(fingerprint),
        certs: Set(certs.iter().map(|c| STANDARD.encode(&c.der)).collect::<Vec<_>>().join("\n")),
        private_key: Set(sealed),
        created_at: Set(Utc::now()),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;
    Ok(())
}

/// Decrypts and checks a message for this user. Other messages come back as they were.
pub async fn open(
    state: &AppState,
    user_id: i32,
    raw: Vec<u8>,
    date: Option<i64>,
) -> AppResult<(Vec<u8>, Option<Info>)> {
    if !smime::is_smime(&raw) {
        return Ok((raw, None));
    }
    let rows = rows(state, user_id).await?;
    let known: Vec<String> = rows.iter().map(|r| r.fingerprint.clone()).collect();
    let keys: Vec<Own> = rows.iter().filter_map(|r| own_of(state, r)).collect();
    let (raw, info, new) = tokio::task::spawn_blocking(move || match smime::open(&raw, date, &keys, &known) {
        Some((opened, info)) => {
            let now = Utc::now().timestamp();
            let new = match &info.signature {
                Some(s) if s.verdict == Verdict::Valid => smime::worth_keeping(s, now),
                _ => vec![],
            };
            let new: Vec<Cert> =
                new.into_iter().filter(|c| c.valid_at(now) && !known.contains(&c.fingerprint())).collect();
            (opened, Some(info), new)
        }
        None => (raw, None, vec![]),
    })
    .await
    .map_err(|e| AppError::Internal(e.into()))?;
    // from now on we can encrypt for them
    for c in new {
        save(state, user_id, &[c], None).await?;
    }
    Ok((raw, info))
}

/// How a message that is being sent should be protected.
pub struct Protect<'a> {
    pub from: &'a str,
    /// Addresses only.
    pub to: Vec<String>,
    pub sign: bool,
    pub encrypt: bool,
    /// Only we have to be able to read it again.
    pub draft: bool,
}

pub async fn protect(state: &AppState, user_id: i32, entity: Vec<u8>, how: Protect<'_>) -> AppResult<Wrapped> {
    let now = Utc::now().timestamp();
    let rows = rows(state, user_id).await?;
    let mut own: Vec<Own> = rows.iter().filter_map(|r| own_of(state, r)).filter(|o| o.cert.valid_at(now)).collect();
    // the newest first
    own.sort_by_key(|o| std::cmp::Reverse(o.cert.not_before));
    let no_own = || {
        AppError::bad(format!(
            "There is no valid S/MIME certificate for {}. Import one under Settings → Encryption",
            how.from
        ))
    };
    let signer = own.iter().find(|o| o.cert.is_for(how.from)).cloned();
    let mut to = vec![];
    if how.encrypt {
        let me = own
            .iter()
            .filter(|o| o.cert.can_encrypt)
            .min_by_key(|o| !o.cert.is_for(how.from))
            .filter(|o| how.draft || o.cert.is_for(how.from));
        to.push(me.ok_or_else(no_own)?.cert.clone());
        if !how.draft {
            let mut all: Vec<Cert> = rows.iter().filter_map(|r| certs_of(r).into_iter().next()).collect();
            all.retain(|c| c.can_encrypt && c.valid_at(now));
            all.sort_by_key(|c| std::cmp::Reverse(c.not_before));
            let mut missing = vec![];
            for a in &how.to {
                match all.iter().find(|c| c.is_for(a)) {
                    Some(c) if to.iter().any(|t| t.der == c.der) => {}
                    Some(c) => to.push(c.clone()),
                    None => missing.push(a.as_str()),
                }
            }
            if !missing.is_empty() {
                return Err(AppError::bad(format!("No S/MIME certificate to encrypt for {}", missing.join(", "))));
            }
        }
    }
    let sign = how.sign && !how.draft;
    let signer = if sign { Some(signer.ok_or_else(no_own)?) } else { None };
    tokio::task::spawn_blocking(move || {
        let Some(own) = signer else { return smime::encrypt(&entity, &to) };
        let signed = smime::sign(&entity, &own)?;
        if to.is_empty() {
            return Ok(signed);
        }
        let mut inner = format!("Content-Type: {}\r\n\r\n", signed.content_type).into_bytes();
        inner.extend(signed.body);
        smime::encrypt(&inner, &to)
    })
    .await
    .map_err(|e| AppError::Internal(e.into()))?
}

// ------------------------------------------------------------------ routes

#[derive(Serialize)]
pub struct CertOut {
    id: i32,
    /// We have the private key.
    own: bool,
    name: String,
    emails: Vec<String>,
    issuer: String,
    not_after: i64,
    expired: bool,
    can_encrypt: bool,
    fingerprint: String,
}

pub async fn list(State(state): State<AppState>, AuthUser { user, .. }: AuthUser) -> AppResult<Json<Vec<CertOut>>> {
    let now = Utc::now().timestamp();
    let out = rows(&state, user.id).await?.into_iter().filter_map(|r| {
        let c = certs_of(&r).into_iter().next()?;
        Some(CertOut {
            id: r.id,
            own: r.private_key.is_some(),
            expired: !c.valid_at(now),
            fingerprint: r.fingerprint,
            name: c.name,
            emails: c.emails,
            issuer: c.issuer_name,
            not_after: c.not_after,
            can_encrypt: c.can_encrypt,
        })
    });
    Ok(Json(out.collect()))
}

#[derive(Deserialize)]
pub struct ImportInput {
    /// The file, base64.
    data: String,
    #[serde(default)]
    password: String,
}

/// Adds a .p12 with a private key, or somebody else's certificate.
pub async fn import(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Json(input): Json<ImportInput>,
) -> AppResult<Json<Value>> {
    let data = STANDARD
        .decode(input.data.split(',').next_back().unwrap_or(""))
        .map_err(|_| AppError::bad("not a valid file"))?;
    if data.len() > 1024 * 1024 {
        return Err(AppError::bad("This file is too large for a certificate"));
    }
    if let Some(c) = Cert::from_file(&data) {
        if c.emails.is_empty() {
            return Err(AppError::bad("This certificate is not for an email address"));
        }
        save(&state, user.id, std::slice::from_ref(&c), None).await?;
        return Ok(Json(json!({"ok": true, "own": false, "emails": c.emails})));
    }
    // the password check is slow on purpose
    let own = tokio::task::spawn_blocking(move || Own::from_p12(&data, &input.password))
        .await
        .map_err(|e| AppError::Internal(e.into()))??;
    let mut certs = vec![own.cert.clone()];
    certs.extend(own.chain);
    save(&state, user.id, &certs, Some(&own.key)).await?;
    Ok(Json(json!({"ok": true, "own": true, "emails": own.cert.emails})))
}

pub async fn remove(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Path(id): Path<i32>,
) -> AppResult<Json<Value>> {
    SmimeCert::delete_many()
        .filter(smime_cert::Column::Id.eq(id))
        .filter(smime_cert::Column::UserId.eq(user.id))
        .exec(&state.db)
        .await?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
pub struct TrustInput {
    account_id: i32,
    folder: String,
    uid: u32,
    /// What the user saw.
    fingerprint: String,
}

/// Accepts the signer of a message although no known authority vouches for them.
pub async fn trust(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Json(input): Json<TrustInput>,
) -> AppResult<Json<Value>> {
    let acc = super::accounts::accessible_account(&state, user.id, input.account_id).await?.account;
    let (raw, _, date) = super::mail::load_raw(&state, &acc, &input.folder, input.uid).await?;
    let (_, info) = open(&state, user.id, raw, date).await?;
    let cert = info
        .and_then(|i| i.signature)
        .filter(|s| s.verdict == Verdict::UnknownIssuer && s.fingerprint == input.fingerprint)
        .and_then(|s| s.cert)
        .ok_or_else(|| AppError::bad("This signature cannot be trusted"))?;
    save(&state, user.id, &[cert], None).await?;
    Ok(Json(json!({"ok": true})))
}

/// Addresses without their names, each once.
pub fn bare(list: impl Iterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    list.map(|a| a.to_lowercase()).filter(|a| seen.insert(a.clone())).collect()
}
