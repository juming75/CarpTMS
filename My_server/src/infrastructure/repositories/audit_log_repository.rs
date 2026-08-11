use crate::domain::entities::audit_log::{AuditLog, CreateAuditLog};
use crate::domain::use_cases::audit::AuditRepository;
use anyhow::Result;
use sqlx::PgPool;
use std::sync::Arc;

/// 审计日志仓库实现 (Infrastructure Layer)
///
/// 实现 Domain 层的 AuditRepository trait，使用 PostgreSQL 持久化审计数据。
pub struct AuditLogRepository {
    pool: Arc<PgPool>,
}

impl AuditLogRepository {
    pub fn new(pool: Arc<PgPool>) -> Self {
        Self { pool }
    }
}

#[async_trait::async_trait]
impl AuditRepository for AuditLogRepository {
    async fn create(&self, log: CreateAuditLog) -> Result<AuditLog> {
        let audit_log = sqlx::query_as::<_, AuditLog>(
            r#"
            INSERT INTO audit_logs (
                user_id,
                action_type,
                resource_type,
                resource_id,
                old_value,
                new_value,
                ip_address,
                user_agent
            ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
            RETURNING
                id,
                user_id,
                action_type,
                resource_type,
                resource_id,
                old_value,
                new_value,
                ip_address,
                user_agent,
                created_at
            "#,
        )
        .bind(log.user_id)
        .bind(log.action_type)
        .bind(log.resource_type)
        .bind(log.resource_id)
        .bind(log.old_value)
        .bind(log.new_value)
        .bind(log.ip_address)
        .bind(log.user_agent)
        .fetch_one(&*self.pool)
        .await?;

        Ok(audit_log)
    }

    async fn get_by_id(&self, id: i32) -> Result<Option<AuditLog>> {
        let audit_log = sqlx::query_as::<_, AuditLog>(
            r#"
            SELECT
                id,
                user_id,
                action_type,
                resource_type,
                resource_id,
                old_value,
                new_value,
                ip_address,
                user_agent,
                created_at
            FROM audit_logs
            WHERE id = $1
            "#,
        )
        .bind(id)
        .fetch_optional(&*self.pool)
        .await?;

        Ok(audit_log)
    }

    async fn get_all(&self, limit: i32, offset: i32) -> Result<Vec<AuditLog>> {
        let audit_logs = sqlx::query_as::<_, AuditLog>(
            r#"
            SELECT
                id,
                user_id,
                action_type,
                resource_type,
                resource_id,
                old_value,
                new_value,
                ip_address,
                user_agent,
                created_at
            FROM audit_logs
            ORDER BY created_at DESC
            LIMIT $1 OFFSET $2
            "#,
        )
        .bind(limit)
        .bind(offset)
        .fetch_all(&*self.pool)
        .await?;

        Ok(audit_logs)
    }

    async fn get_by_user_id(&self, user_id: i32, limit: i32, offset: i32) -> Result<Vec<AuditLog>> {
        let audit_logs = sqlx::query_as::<_, AuditLog>(
            r#"
            SELECT
                id,
                user_id,
                action_type,
                resource_type,
                resource_id,
                old_value,
                new_value,
                ip_address,
                user_agent,
                created_at
            FROM audit_logs
            WHERE user_id = $1
            ORDER BY created_at DESC
            LIMIT $2 OFFSET $3
            "#,
        )
        .bind(user_id)
        .bind(limit)
        .bind(offset)
        .fetch_all(&*self.pool)
        .await?;

        Ok(audit_logs)
    }

    async fn get_by_resource_type(
        &self,
        resource_type: &str,
        limit: i32,
        offset: i32,
    ) -> Result<Vec<AuditLog>> {
        let audit_logs = sqlx::query_as::<_, AuditLog>(
            r#"
            SELECT
                id,
                user_id,
                action_type,
                resource_type,
                resource_id,
                old_value,
                new_value,
                ip_address,
                user_agent,
                created_at
            FROM audit_logs
            WHERE resource_type = $1
            ORDER BY created_at DESC
            LIMIT $2 OFFSET $3
            "#,
        )
        .bind(resource_type)
        .bind(limit)
        .bind(offset)
        .fetch_all(&*self.pool)
        .await?;

        Ok(audit_logs)
    }

    async fn search(
        &self,
        user_id: Option<i32>,
        action: Option<&str>,
        resource: Option<&str>,
        start_time: Option<chrono::NaiveDateTime>,
        end_time: Option<chrono::NaiveDateTime>,
        page: i32,
        page_size: i32,
    ) -> Result<Vec<AuditLog>> {
        let offset = (page - 1) * page_size;

        let mut query_builder = sqlx::query_builder::QueryBuilder::new(
            "SELECT id, user_id, action_type, resource_type, resource_id, \
                 old_value, new_value, ip_address, user_agent, created_at \
                 FROM audit_logs WHERE 1=1",
        );

        if let Some(uid) = user_id {
            query_builder.push(" AND user_id = ").push_bind(uid);
        }
        if let Some(act) = action {
            query_builder.push(" AND action_type = ").push_bind(act);
        }
        if let Some(res) = resource {
            query_builder.push(" AND resource_type = ").push_bind(res);
        }
        if let Some(st) = start_time {
            query_builder.push(" AND created_at >= ").push_bind(st);
        }
        if let Some(et) = end_time {
            query_builder.push(" AND created_at <= ").push_bind(et);
        }

        query_builder
            .push(" ORDER BY created_at DESC LIMIT ")
            .push_bind(page_size)
            .push(" OFFSET ")
            .push_bind(offset);

        let query = query_builder.build_query_as::<AuditLog>();
        let logs = query.fetch_all(&*self.pool).await?;
        Ok(logs)
    }
}
