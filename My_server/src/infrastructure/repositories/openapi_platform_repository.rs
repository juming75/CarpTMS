use std::sync::Arc;

use async_trait::async_trait;
use sqlx::PgPool;

use crate::domain::entities::openapi_platform::{
    OpenapiPlatform, OpenapiPlatformQuery, OpenapiPlatformUpdateRequest,
};
use crate::domain::use_cases::openapi_platform::OpenapiPlatformRepository;
use crate::errors::{AppError, AppResult};

#[derive(Clone)]
pub struct OpenapiPlatformRepositoryImpl {
    db: Arc<PgPool>,
}

impl OpenapiPlatformRepositoryImpl {
    pub fn new(db: Arc<PgPool>) -> Self {
        Self { db }
    }

    pub async fn update_push_status(
        &self,
        id: i32,
        push_status: &str,
    ) -> AppResult<OpenapiPlatform> {
        let result = sqlx::query_as::<_, OpenapiPlatform>(
            r#"UPDATE openapi_platforms
            SET push_status = $1, updated_at = $2
            WHERE id = $3
            RETURNING *"#,
        )
        .bind(push_status)
        .bind(chrono::Utc::now().naive_utc())
        .bind(id)
        .fetch_one(&*self.db)
        .await
        .map_err(|e| {
            AppError::db_error(
                "Failed to update openapi platform push status",
                Some(&e.to_string()),
            )
        })?;

        Ok(result)
    }

    pub async fn update_last_push_time(
        &self,
        id: i32,
        last_push_time: chrono::NaiveDateTime,
    ) -> AppResult<OpenapiPlatform> {
        let result = sqlx::query_as::<_, OpenapiPlatform>(
            r#"UPDATE openapi_platforms
            SET last_push_time = $1, updated_at = $2
            WHERE id = $3
            RETURNING *"#,
        )
        .bind(last_push_time)
        .bind(chrono::Utc::now().naive_utc())
        .bind(id)
        .fetch_one(&*self.db)
        .await
        .map_err(|e| {
            AppError::db_error(
                "Failed to update openapi platform last push time",
                Some(&e.to_string()),
            )
        })?;

        Ok(result)
    }

    pub async fn update_test_end_date(
        &self,
        id: i32,
        test_end_date: chrono::NaiveDate,
    ) -> AppResult<OpenapiPlatform> {
        let result = sqlx::query_as::<_, OpenapiPlatform>(
            r#"UPDATE openapi_platforms
            SET test_end_date = $1, updated_at = $2
            WHERE id = $3
            RETURNING *"#,
        )
        .bind(test_end_date)
        .bind(chrono::Utc::now().naive_utc())
        .bind(id)
        .fetch_one(&*self.db)
        .await
        .map_err(|e| {
            AppError::db_error(
                "Failed to update openapi platform test end date",
                Some(&e.to_string()),
            )
        })?;

        Ok(result)
    }
}

#[async_trait]
impl OpenapiPlatformRepository for OpenapiPlatformRepositoryImpl {
    async fn create(&self, platform: &OpenapiPlatform) -> AppResult<OpenapiPlatform> {
        let result = sqlx::query_as::<_, OpenapiPlatform>(
            r#"INSERT INTO openapi_platforms (
                name,
                url,
                api_key,
                app_secret,
                auth_type,
                push_endpoint,
                event_types,
                status,
                push_mode,
                vehicle_ids,
                push_time,
                push_interval_minutes,
                test_days,
                test_end_date,
                last_push_time,
                push_status,
                created_at,
                updated_at
            ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18)
            RETURNING *"#,
        )
        .bind(&platform.name)
        .bind(&platform.url)
        .bind(&platform.api_key)
        .bind(&platform.app_secret)
        .bind(&platform.auth_type)
        .bind(&platform.push_endpoint)
        .bind(&platform.event_types)
        .bind(&platform.status)
        .bind(&platform.push_mode)
        .bind(&platform.vehicle_ids)
        .bind(&platform.push_time)
        .bind(platform.push_interval_minutes)
        .bind(platform.test_days)
        .bind(platform.test_end_date)
        .bind(platform.last_push_time)
        .bind(&platform.push_status)
        .bind(platform.created_at)
        .bind(platform.updated_at)
        .fetch_one(&*self.db)
        .await
        .map_err(|e| {
            AppError::db_error("Failed to create openapi platform", Some(&e.to_string()))
        })?;

        Ok(result)
    }

    async fn get_by_id(&self, id: i32) -> AppResult<Option<OpenapiPlatform>> {
        let platform = sqlx::query_as::<_, OpenapiPlatform>(
            r#"SELECT * FROM openapi_platforms WHERE id = $1"#,
        )
        .bind(id)
        .fetch_optional(&*self.db)
        .await
        .map_err(|e| {
            AppError::db_error("Failed to get openapi platform by id", Some(&e.to_string()))
        })?;

        Ok(platform)
    }

    async fn get_all(
        &self,
        query: &OpenapiPlatformQuery,
    ) -> AppResult<(Vec<OpenapiPlatform>, i64)> {
        let page = query.page.unwrap_or(1);
        let page_size = query.page_size.unwrap_or(10);
        let offset = (page - 1) * page_size;

        let mut where_clauses = vec![];
        let mut params = vec![];

        if let Some(name) = &query.name {
            let param_idx = params.len() + 1;
            where_clauses.push(format!("name LIKE ${}", param_idx));
            params.push(format!("%{}%", name));
        }

        if let Some(status) = &query.status {
            let param_idx = params.len() + 1;
            where_clauses.push(format!("status = ${}", param_idx));
            params.push(status.clone());
        }

        let where_clause = if where_clauses.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", where_clauses.join(" AND "))
        };

        let count_query = format!("SELECT COUNT(*) FROM openapi_platforms {}", where_clause);

        let mut count_query_builder = sqlx::query_scalar(&count_query);
        for param in &params {
            count_query_builder = count_query_builder.bind(param);
        }
        let total: i64 = count_query_builder
            .fetch_one(&*self.db)
            .await
            .map_err(|e| {
                AppError::db_error("Failed to count openapi platforms", Some(&e.to_string()))
            })?;

        let param_count = params.len();
        let limit_param = param_count + 1;
        let offset_param = limit_param + 1;

        let pagination_query = format!(
            r#"SELECT * FROM openapi_platforms
            {}
            ORDER BY created_at DESC
            LIMIT ${} OFFSET ${}"#,
            where_clause, limit_param, offset_param
        );

        let mut query_builder = sqlx::query_as::<_, OpenapiPlatform>(&pagination_query);

        for param in &params {
            query_builder = query_builder.bind(param);
        }

        query_builder = query_builder.bind(page_size);
        query_builder = query_builder.bind(offset);

        let platforms = query_builder.fetch_all(&*self.db).await.map_err(|e| {
            AppError::db_error("Failed to get openapi platforms", Some(&e.to_string()))
        })?;

        Ok((platforms, total))
    }

    async fn update(
        &self,
        id: i32,
        platform: &OpenapiPlatformUpdateRequest,
    ) -> AppResult<OpenapiPlatform> {
        let result = sqlx::query_as::<_, OpenapiPlatform>(
            r#"UPDATE openapi_platforms
            SET name = COALESCE($1, name),
                url = COALESCE($2, url),
                api_key = COALESCE($3, api_key),
                app_secret = COALESCE($4, app_secret),
                auth_type = COALESCE($5, auth_type),
                push_endpoint = COALESCE($6, push_endpoint),
                event_types = COALESCE($7, event_types),
                status = COALESCE($8, status),
                push_mode = COALESCE($9, push_mode),
                vehicle_ids = COALESCE($10, vehicle_ids),
                push_time = COALESCE($11, push_time),
                push_interval_minutes = COALESCE($12, push_interval_minutes),
                test_days = COALESCE($13, test_days),
                updated_at = $14
            WHERE id = $15
            RETURNING *"#,
        )
        .bind(platform.name.clone())
        .bind(platform.url.clone())
        .bind(platform.api_key.clone())
        .bind(platform.app_secret.clone())
        .bind(platform.auth_type.clone())
        .bind(platform.push_endpoint.clone())
        .bind(platform.event_types.clone())
        .bind(platform.status.clone())
        .bind(platform.push_mode.clone())
        .bind(platform.vehicle_ids.clone())
        .bind(platform.push_time.clone())
        .bind(platform.push_interval_minutes)
        .bind(platform.test_days)
        .bind(chrono::Utc::now())
        .bind(id)
        .fetch_one(&*self.db)
        .await
        .map_err(|e| {
            AppError::db_error("Failed to update openapi platform", Some(&e.to_string()))
        })?;

        Ok(result)
    }

    async fn update_status(&self, id: i32, status: &str) -> AppResult<OpenapiPlatform> {
        let result = sqlx::query_as::<_, OpenapiPlatform>(
            r#"UPDATE openapi_platforms
            SET status = $1, updated_at = $2
            WHERE id = $3
            RETURNING *"#,
        )
        .bind(status)
        .bind(chrono::Utc::now())
        .bind(id)
        .fetch_one(&*self.db)
        .await
        .map_err(|e| {
            AppError::db_error(
                "Failed to update openapi platform status",
                Some(&e.to_string()),
            )
        })?;

        Ok(result)
    }

    async fn delete(&self, id: i32) -> AppResult<bool> {
        let result = sqlx::query("DELETE FROM openapi_platforms WHERE id = $1")
            .bind(id)
            .execute(&*self.db)
            .await
            .map_err(|e| {
                AppError::db_error("Failed to delete openapi platform", Some(&e.to_string()))
            })?;

        Ok(result.rows_affected() > 0)
    }
}
