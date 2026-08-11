//! Phase 4.1: sqlx SyncRepository 实现从 domain 迁移至 infrastructure
//! 实现 domain::repositories::SyncRepository trait（trait 本身不含 sqlx）

use chrono::NaiveDateTime;
use serde_json::Value;
use sqlx::{postgres::PgPool, Row};

use crate::domain::repositories::SyncRepository;
use crate::errors::AppResult;
use crate::schemas::SyncStatus;

pub struct SqlxSyncRepository {
    pool: PgPool,
}

impl SqlxSyncRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait::async_trait]
impl SyncRepository for SqlxSyncRepository {
    async fn upload_data(&self, data: &Value) -> AppResult<()> {
        tracing::info!("Uploading data: {:?}", data);
        Ok(())
    }

    async fn download_data(
        &self,
        table_name: &str,
        last_sync_time: Option<NaiveDateTime>,
    ) -> AppResult<Vec<Value>> {
        tracing::info!(
            "Downloading data from table {} since {:?}",
            table_name,
            last_sync_time
        );
        Ok(vec![])
    }

    async fn save_sync_status(&self, status: &SyncStatus) -> AppResult<()> {
        let sync_id = status
            .id
            .map(|id| id.to_string())
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());

        sqlx::query(
            r#"
            INSERT INTO sync_status (
                sync_id, sync_type, status, start_time, end_time,
                synced_count, failed_count, message, tables
            ) VALUES (
                $1, $2, $3, $4, $5, $6, $7, $8, $9
            ) ON CONFLICT (sync_id) DO UPDATE SET
                status = $3,
                synced_count = $6,
                failed_count = $7,
                end_time = $5,
                message = $8
            "#,
        )
        .bind(sync_id)
        .bind(&status.sync_type)
        .bind(&status.status)
        .bind(status.start_time)
        .bind(status.end_time)
        .bind(status.processed_records)
        .bind(status.failed_records)
        .bind(&status.error_message)
        .bind(serde_json::Value::Array(vec![]))
        .execute(&self.pool)
        .await?;

        Ok(())
    }

    async fn get_sync_status(&self, sync_id: &str) -> AppResult<SyncStatus> {
        let row = sqlx::query(
            r#"
            SELECT sync_id, sync_type, status, start_time, end_time,
                   synced_count, failed_count, message, tables
            FROM sync_status
            WHERE sync_id = $1
            "#,
        )
        .bind(sync_id)
        .fetch_one(&self.pool)
        .await?;

        Ok(SyncStatus {
            id: None,
            sync_type: row.get("sync_type"),
            source_type: "local".to_string(),
            status: row.get("status"),
            start_time: row.get("start_time"),
            end_time: row.get("end_time"),
            total_records: (row.get::<i64, _>("synced_count") + row.get::<i64, _>("failed_count"))
                as i32,
            processed_records: row.get("synced_count"),
            failed_records: row.get("failed_count"),
            error_message: row.get("message"),
            last_sync_time: None,
            created_at: None,
            updated_at: None,
        })
    }

    async fn get_sync_history(&self) -> AppResult<Vec<SyncStatus>> {
        let rows: Vec<sqlx::postgres::PgRow> = sqlx::query(
            r#"
            SELECT sync_id, sync_type, status, start_time, end_time,
                   synced_count, failed_count, message, tables
            FROM sync_status
            ORDER BY start_time DESC
            LIMIT 100
            "#,
        )
        .fetch_all(&self.pool)
        .await?;

        let history: Vec<SyncStatus> = rows
            .into_iter()
            .map(|row| SyncStatus {
                id: None,
                sync_type: row.get("sync_type"),
                source_type: "local".to_string(),
                status: row.get("status"),
                start_time: row.get("start_time"),
                end_time: row.get("end_time"),
                total_records: (row.get::<i64, _>("synced_count")
                    + row.get::<i64, _>("failed_count")) as i32,
                processed_records: row.get("synced_count"),
                failed_records: row.get("failed_count"),
                error_message: row.get("message"),
                last_sync_time: None,
                created_at: None,
                updated_at: None,
            })
            .collect();

        Ok(history)
    }

    async fn clean_sync_history(&self) -> AppResult<()> {
        sqlx::query(
            r#"
            DELETE FROM sync_status
            WHERE start_time < NOW() - INTERVAL '30 days'
            "#,
        )
        .execute(&self.pool)
        .await?;

        Ok(())
    }
}
