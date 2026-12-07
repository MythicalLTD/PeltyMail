use crate::{
    auth::AdminUser,
    entities::User,
    error::{AppError, AppResult},
    oauth::{ProviderId, Purpose},
    rbac,
    state::AppState,
};
use axum::{
    Json,
    extract::{Path, State},
};
use sea_orm::{ActiveModelTrait, ActiveValue::Set, EntityTrait, IntoActiveModel, QueryOrder};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;

pub async fn roles(State(state): State<AppState>, _: AdminUser) -> AppResult<Json<Value>> {
    let mut roles = rbac::ROLES.iter().map(|(id, name, permissions)| json!({"id": id, "name": name, "permissions": permissions, "builtin": true, "description": ""})).collect::<Vec<_>>();
    for role in crate::entities::custom_role::Entity::find()
        .order_by_asc(crate::entities::custom_role::Column::Name)
        .all(&state.db)
        .await?
    {
        let permissions: Vec<String> =
            serde_json::from_str(&role.permissions).map_err(|e| AppError::Internal(e.into()))?;
        roles.push(json!({"id": role.id, "name": role.name, "description": role.description, "permissions": permissions, "builtin": false}));
    }
    Ok(Json(json!(roles)))
}
#[derive(Deserialize)]
pub struct RoleInput {
    name: String,
    #[serde(default)]
    description: String,
    permissions: Vec<String>,
}
fn validate_role(input: &mut RoleInput) -> AppResult<()> {
    input.name = input.name.trim().to_string();
    input.description = input.description.trim().to_string();
    if input.name.is_empty()
        || input.name.chars().count() > 64
        || input.description.chars().count() > 300
    {
        return Err(AppError::bad(
            "role name must be 1–64 characters and description at most 300",
        ));
    }
    if rbac::ROLES
        .iter()
        .any(|r| r.0.eq_ignore_ascii_case(&input.name) || r.1.eq_ignore_ascii_case(&input.name))
    {
        return Err(AppError::bad("this name is reserved for a built-in role"));
    }
    if input
        .permissions
        .iter()
        .any(|p| !rbac::ALL.contains(&p.as_str()) || p == "roles.manage")
    {
        return Err(AppError::bad(
            "unknown or reserved permission; role administration is reserved for administrators",
        ));
    }
    for (write, read) in [
        ("people.manage", "people.read"),
        ("sessions.manage", "people.read"),
        ("invites.manage", "invites.read"),
        ("server.manage", "server.read"),
    ] {
        if input.permissions.iter().any(|p| p == write)
            && !input.permissions.iter().any(|p| p == read)
        {
            input.permissions.push(read.into());
        }
    }
    input.permissions.sort();
    input.permissions.dedup();
    Ok(())
}
pub async fn create_role(
    State(state): State<AppState>,
    AdminUser(me): AdminUser,
    Json(mut input): Json<RoleInput>,
) -> AppResult<Json<Value>> {
    if !me.is_admin {
        return Err(AppError::Forbidden(
            "only administrators can create roles".into(),
        ));
    }
    validate_role(&mut input)?;
    let existing = crate::entities::custom_role::Entity::find()
        .all(&state.db)
        .await?;
    if existing
        .iter()
        .any(|r| r.name.eq_ignore_ascii_case(&input.name))
    {
        return Err(AppError::Conflict(
            "a role with this name already exists".into(),
        ));
    }
    let permissions =
        serde_json::to_string(&input.permissions).map_err(|e| AppError::Internal(e.into()))?;
    let role = crate::entities::custom_role::ActiveModel {
        id: Set(format!("custom_{}", uuid::Uuid::new_v4())),
        name: Set(input.name),
        description: Set(input.description),
        permissions: Set(permissions),
    }
    .insert(&state.db)
    .await?;
    Ok(Json(
        json!({"id": role.id, "name": role.name, "description": role.description, "permissions": input.permissions, "builtin": false}),
    ))
}
#[derive(Deserialize)]
pub struct Assignment {
    role: String,
}
pub async fn assign_role(
    State(state): State<AppState>,
    AdminUser(me): AdminUser,
    Path(id): Path<i32>,
    Json(input): Json<Assignment>,
) -> AppResult<Json<Value>> {
    if !me.is_admin {
        return Err(AppError::Forbidden(
            "only administrators can assign roles".into(),
        ));
    }
    if !rbac::ROLES.iter().any(|r| r.0 == input.role)
        && crate::entities::custom_role::Entity::find_by_id(&input.role)
            .one(&state.db)
            .await?
            .is_none()
    {
        return Err(AppError::bad("unknown role"));
    }
    if me.id == id {
        return Err(AppError::bad("you cannot change your own role"));
    }
    let user = User::find_by_id(id)
        .one(&state.db)
        .await?
        .ok_or(AppError::NotFound)?;
    let mut user = user.into_active_model();
    user.is_admin = Set(input.role == "admin");
    user.admin_role = Set(if input.role == "admin" {
        "member".into()
    } else {
        input.role
    });
    user.update(&state.db).await?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Clone, Serialize, Deserialize)]
pub struct SsoPolicy {
    pub enabled: Vec<String>,
    pub auto_register: bool,
    pub allowed_domains: Vec<String>,
}
pub async fn policy(state: &AppState) -> AppResult<SsoPolicy> {
    if let Some(value) = state.get_setting("sso_policy").await {
        return serde_json::from_str(&value).map_err(|e| AppError::Internal(e.into()));
    }
    Ok(SsoPolicy {
        enabled: vec![
            "google".into(),
            "microsoft".into(),
            "github".into(),
            "oidc".into(),
        ],
        auto_register: state.cfg.sso_auto_register,
        allowed_domains: vec![],
    })
}
pub fn configured(state: &AppState, id: &str) -> bool {
    match id {
        "google" => state.cfg.google.is_some(),
        "microsoft" => state.cfg.microsoft.is_some(),
        "github" => state.cfg.github.is_some(),
        "oidc" => state.cfg.oidc.is_some(),
        _ => false,
    }
}
pub async fn check_provider(state: &AppState, id: ProviderId, purpose: &Purpose) -> AppResult<()> {
    if *purpose == Purpose::Link {
        return Ok(());
    }
    if !policy(state)
        .await?
        .enabled
        .iter()
        .any(|s| s == id.as_str())
    {
        return Err(AppError::Forbidden("this SSO provider is disabled".into()));
    }
    Ok(())
}
pub fn domain_allowed(domains: &[String], email: Option<&str>, verified: bool) -> bool {
    domains.is_empty()
        || (verified
            && email
                .and_then(|e| e.rsplit_once('@'))
                .is_some_and(|(_, domain)| domains.iter().any(|d| d.eq_ignore_ascii_case(domain))))
}
pub async fn sso(State(state): State<AppState>, _: AdminUser) -> AppResult<Json<Value>> {
    let providers = ["google", "microsoft", "github", "oidc"].into_iter().map(|id| json!({
        "id": id, "configured": configured(&state, id), "callback": state.cfg.oauth_redirect(id),
        "name": if id == "oidc" { state.cfg.oidc.as_ref().map(|o| o.name.as_str()).unwrap_or("OpenID Connect") } else { id },
    })).collect::<Vec<_>>();
    Ok(Json(
        json!({"policy": policy(&state).await?, "providers": providers}),
    ))
}
pub async fn save_sso(
    State(state): State<AppState>,
    actor: AdminUser,
    Json(mut input): Json<SsoPolicy>,
) -> AppResult<Json<Value>> {
    if state.rate_limited(
        &format!("admin-sso:{}", actor.0.id),
        30,
        Duration::from_secs(60),
    ) {
        return Err(AppError::TooManyRequests);
    }
    if input.enabled.iter().any(|p| ProviderId::parse(p).is_err()) {
        return Err(AppError::bad("unknown provider"));
    }
    input.enabled.sort();
    input.enabled.dedup();
    if input.allowed_domains.len() > 100 {
        return Err(AppError::bad("at most 100 domains are allowed"));
    }
    for domain in &mut input.allowed_domains {
        *domain = domain.trim().to_ascii_lowercase();
        if domain.len() > 253
            || !domain.contains('.')
            || domain.split('.').any(|label| {
                label.is_empty()
                    || label.len() > 63
                    || label.starts_with('-')
                    || label.ends_with('-')
                    || !label
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || c == b'-')
            })
        {
            return Err(AppError::bad("enter valid email domains without @ or URLs"));
        }
    }
    input.allowed_domains.sort();
    input.allowed_domains.dedup();
    state
        .set_setting(
            "sso_policy",
            &serde_json::to_string(&input).map_err(|e| AppError::Internal(e.into()))?,
        )
        .await?;
    sso(State(state), actor).await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn custom_roles_validate_permissions_and_add_read_dependencies() {
        let mut role = RoleInput {
            name: " Help desk ".into(),
            description: String::new(),
            permissions: vec!["sessions.manage".into(), "sessions.manage".into()],
        };
        validate_role(&mut role).unwrap();
        assert_eq!(role.name, "Help desk");
        assert_eq!(role.permissions, vec!["people.read", "sessions.manage"]);
        role.permissions = vec!["roles.manage".into()];
        assert!(validate_role(&mut role).is_err());
        role.permissions = vec!["invented.permission".into()];
        assert!(validate_role(&mut role).is_err());
        role.permissions.clear();
        role.name = "Administrator".into();
        assert!(validate_role(&mut role).is_err());
        role.name = " ".into();
        assert!(validate_role(&mut role).is_err());
    }
    #[test]
    fn domain_policy_requires_verified_exact_domain() {
        let domains = vec!["example.com".into()];
        assert!(domain_allowed(&domains, Some("a@EXAMPLE.com"), true));
        assert!(!domain_allowed(&domains, Some("a@evil-example.com"), true));
        assert!(!domain_allowed(&domains, Some("a@example.com"), false));
        assert!(!domain_allowed(&domains, None, true));
        assert!(domain_allowed(&[], None, false));
    }
}
