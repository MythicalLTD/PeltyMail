use crate::{
    entities::user,
    error::{AppError, AppResult},
};
use sea_orm::{DatabaseConnection, EntityTrait};

pub const ALL: &[&str] = &[
    "people.read",
    "people.manage",
    "sessions.manage",
    "invites.read",
    "invites.manage",
    "server.read",
    "server.manage",
    "branding.manage",
    "access.manage",
    "audit.read",
    "roles.manage",
    "sso.manage",
    "shared_mail.read",
    "shared_mail.manage",
    "notes.manage",
];
pub const ROLES: &[(&str, &str, &[&str])] = &[
    ("admin", "Administrator", ALL),
    (
        "manager",
        "People manager",
        &[
            "people.read",
            "people.manage",
            "sessions.manage",
            "invites.read",
            "invites.manage",
        ],
    ),
    (
        "support",
        "Support",
        &["people.read", "sessions.manage", "server.read"],
    ),
    ("auditor", "Auditor", &["audit.read"]),
    ("member", "Member", &[]),
];
pub fn role(user: &user::Model) -> &str {
    if user.is_admin {
        "admin"
    } else {
        &user.admin_role
    }
}
pub async fn permissions(db: &DatabaseConnection, user: &user::Model) -> AppResult<Vec<String>> {
    if ROLES.iter().any(|r| r.0 == role(user)) {
        return Ok(permissions_for(role(user))
            .iter()
            .map(|p| p.to_string())
            .collect());
    }
    let Some(custom) = crate::entities::custom_role::Entity::find_by_id(role(user))
        .one(db)
        .await?
    else {
        return Ok(vec![]);
    };
    let permissions: Vec<String> =
        serde_json::from_str(&custom.permissions).map_err(|e| AppError::Internal(e.into()))?;
    Ok(permissions
        .into_iter()
        .filter(|p| ALL.contains(&p.as_str()) && p != "roles.manage")
        .collect())
}
pub fn permissions_for(role: &str) -> &'static [&'static str] {
    ROLES
        .iter()
        .find(|r| r.0 == role)
        .map(|r| r.2)
        .unwrap_or(&[])
}
pub async fn require(
    db: &DatabaseConnection,
    user: &user::Model,
    permission: &str,
) -> AppResult<()> {
    if permissions(db, user).await?.iter().any(|p| p == permission) {
        Ok(())
    } else {
        Err(AppError::Forbidden(format!(
            "missing permission: {permission}"
        )))
    }
}
pub fn required(path: &str, read: bool) -> &'static str {
    let path = path
        .strip_prefix("/api")
        .unwrap_or(path)
        .trim_end_matches('/');
    if path == "/admin/roles" || path.starts_with("/admin/roles/") || path.ends_with("/role") {
        return if read && path == "/admin/roles" {
            "people.read"
        } else {
            "roles.manage"
        };
    }
    if path.starts_with("/admin/sso") {
        return "sso.manage";
    }
    if path == "/admin/audit" {
        return "audit.read";
    }
    if path.starts_with("/admin/users") {
        if read {
            "people.read"
        } else if path.contains("/sessions/")
            || path.ends_with("/revoke-sessions")
            || path.contains("/push/")
        {
            "sessions.manage"
        } else {
            "people.manage"
        }
    } else if path.starts_with("/admin/invites") {
        if read {
            "invites.read"
        } else {
            "invites.manage"
        }
    } else if path.starts_with("/admin/branding") {
        "branding.manage"
    } else if path == "/admin/settings" {
        "access.manage"
    } else if path == "/admin/overview" {
        "people.read"
    } else if path.starts_with("/admin/") {
        if read { "server.read" } else { "server.manage" }
    } else {
        "roles.manage"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sea_orm::{ActiveModelTrait, ActiveValue::Set, Database, IntoActiveModel};
    use sea_orm_migration::MigratorTrait;
    #[tokio::test]
    async fn custom_roles_are_persistent_and_permissions_are_loaded_fresh() {
        let db = Database::connect("sqlite::memory:").await.unwrap();
        crate::migration::Migrator::up(&db, None).await.unwrap();
        let custom = crate::entities::custom_role::ActiveModel {
            id: Set("custom_test".into()),
            name: Set("Help desk".into()),
            description: Set("Session support".into()),
            permissions: Set(
                r#"["people.read","sessions.manage","roles.manage","unknown"]"#.into(),
            ),
        }
        .insert(&db)
        .await
        .unwrap();
        let user = user::ActiveModel {
            email: Set("agent@example.com".into()),
            name: Set("Agent".into()),
            password_hash: Set(None),
            is_admin: Set(false),
            admin_role: Set(custom.id.clone()),
            webauthn_id: Set("test-agent".into()),
            created_at: Set(chrono::Utc::now()),
            ..Default::default()
        }
        .insert(&db)
        .await
        .unwrap();
        assert_eq!(
            permissions(&db, &user).await.unwrap(),
            vec!["people.read", "sessions.manage"]
        );
        assert!(require(&db, &user, "roles.manage").await.is_err());
        let mut custom = custom.into_active_model();
        custom.permissions = Set(r#"["audit.read"]"#.into());
        custom.update(&db).await.unwrap();
        assert!(require(&db, &user, "sessions.manage").await.is_err());
        assert!(require(&db, &user, "audit.read").await.is_ok());
    }
    #[test]
    fn delegated_roles_cannot_escalate_or_read_sensitive_settings() {
        for role in ["manager", "support", "auditor", "member", "unknown"] {
            let grants = permissions_for(role);
            for path in [
                "/api/admin/roles",
                "/admin/users/1/role",
                "/admin/settings",
                "/admin/sso",
            ] {
                assert!(!grants.contains(&required(path, false)), "{role}: {path}");
            }
        }
        assert!(permissions_for("manager").contains(&required("/admin/users/2", false)));
        assert!(!permissions_for("support").contains(&required("/admin/users/2", false)));
        assert!(
            permissions_for("support").contains(&required("/admin/users/2/revoke-sessions", false))
        );
        assert!(permissions_for("auditor").contains(&required("/admin/audit", true)));
        assert!(permissions_for("unknown").is_empty());
    }
}
