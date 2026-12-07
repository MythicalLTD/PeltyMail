use crate::{auth::AdminUser, entities::audit_log, error::AppResult, state::AppState};
use axum::{
    Json,
    extract::{FromRequestParts, Query, Request, State},
    middleware::Next,
    response::{IntoResponse, Response},
};
use chrono::Utc;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, Condition, EntityTrait, IntoActiveModel,
    PaginatorTrait, QueryFilter, QueryOrder, QuerySelect,
};
use serde::Deserialize;
use serde_json::{Value, json};

// Persist the attempt before executing it. No bodies, query strings, tokens or passwords.
pub async fn record(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let path = request
        .uri()
        .path()
        .strip_prefix("/api")
        .unwrap_or(request.uri().path())
        .to_owned();
    if !path.starts_with("/admin/")
        || matches!(request.method().as_str(), "GET" | "HEAD" | "OPTIONS")
    {
        return next.run(request).await;
    }
    let (mut parts, body) = request.into_parts();
    let actor = match AdminUser::from_request_parts(&mut parts, &state).await {
        Ok(AdminUser(actor)) => actor,
        Err(error) => return error.into_response(),
    };
    let entry = audit_log::ActiveModel {
        actor_id: Set(actor.id),
        actor_email: Set(actor.email),
        method: Set(parts.method.to_string()),
        path: Set(path),
        status: Set(None),
        created_at: Set(Utc::now()),
        ..Default::default()
    }
    .insert(&state.db)
    .await;
    let entry = match entry {
        Ok(entry) => entry,
        Err(error) => return crate::error::AppError::from(error).into_response(),
    };
    let response = next.run(Request::from_parts(parts, body)).await;
    let mut entry = entry.into_active_model();
    entry.status = Set(Some(i32::from(response.status().as_u16())));
    if let Err(error) = entry.update(&state.db).await {
        tracing::error!(%error, "could not finalize audit event");
    }
    response
}

#[derive(Deserialize, Default)]
pub struct Filters {
    q: Option<String>,
    outcome: Option<String>,
    before: Option<i32>,
}

pub async fn list(
    State(state): State<AppState>,
    _: AdminUser,
    Query(filters): Query<Filters>,
) -> AppResult<Json<Value>> {
    let mut query = audit_log::Entity::find();
    if let Some(q) = filters.q.filter(|q| !q.trim().is_empty()) {
        let q = q.trim().chars().take(200).collect::<String>();
        query = query.filter(
            Condition::any()
                .add(audit_log::Column::ActorEmail.contains(&q))
                .add(audit_log::Column::Path.contains(&q))
                .add(audit_log::Column::Method.contains(&q)),
        );
    }
    query = match filters.outcome.as_deref() {
        Some("success") => query.filter(audit_log::Column::Status.between(200, 299)),
        Some("failed") => query.filter(audit_log::Column::Status.gte(400)),
        Some("pending") => query.filter(audit_log::Column::Status.is_null()),
        _ => query,
    };
    let total = query.clone().count(&state.db).await?;
    if let Some(before) = filters.before {
        query = query.filter(audit_log::Column::Id.lt(before));
    }
    let mut entries = query
        .order_by_desc(audit_log::Column::Id)
        .limit(51)
        .all(&state.db)
        .await?;
    let more = entries.len() > 50;
    entries.truncate(50);
    let next = if more {
        entries.last().map(|e| e.id)
    } else {
        None
    };
    Ok(Json(
        json!({ "total": total, "next": next, "entries": entries.into_iter().map(|e| json!({
        "id": e.id, "actor_id": e.actor_id, "actor_email": e.actor_email,
        "method": e.method, "path": e.path, "status": e.status, "created_at": e.created_at,
    })).collect::<Vec<_>>() }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sea_orm::{ConnectionTrait, Database};
    use sea_orm_migration::MigratorTrait;

    #[tokio::test]
    async fn audit_survives_actor_deletion_and_records_outcome() {
        let db = Database::connect("sqlite::memory:").await.unwrap();
        crate::migration::Migrator::up(&db, None).await.unwrap();
        crate::entities::user::ActiveModel {
            id: Set(42),
            email: Set("admin@example.com".into()),
            name: Set("Admin".into()),
            password_hash: Set(None),
            is_admin: Set(true),
            admin_role: Set("member".into()),
            webauthn_id: Set("audit-test".into()),
            created_at: Set(Utc::now()),
            totp_enabled: Set(false),
            totp_secret: Set(None),
            totp_backup_hashes: Set(None),
            email_verified_at: Set(Some(Utc::now())),
        }
        .insert(&db)
        .await
        .unwrap();
        let event = audit_log::ActiveModel {
            actor_id: Set(42),
            actor_email: Set("admin@example.com".into()),
            method: Set("DELETE".into()),
            path: Set("/admin/users/9".into()),
            status: Set(None),
            created_at: Set(Utc::now()),
            ..Default::default()
        }
        .insert(&db)
        .await
        .unwrap();
        db.execute_unprepared("DELETE FROM users WHERE id = 42")
            .await
            .unwrap();
        let mut event = event.into_active_model();
        event.status = Set(Some(204));
        let event = event.update(&db).await.unwrap();
        assert_eq!(event.status, Some(204));
        assert_eq!(audit_log::Entity::find().count(&db).await.unwrap(), 1);
        assert_eq!(event.actor_email, "admin@example.com");
    }
}
