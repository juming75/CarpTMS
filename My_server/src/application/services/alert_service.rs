//! Alerts Application Service
//!
//! Encapsulates all SQL for alert management.

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgPool, Row};

use crate::errors::AppResult;
use crate::redis::{get_cache, set_cache};

#[derive(Debug, Deserialize)]
pub struct AlertQuery {
    pub page: Option<i64>,
    pub page_size: Option<i64>,
}

#[derive(Debug, Serialize)]
pub struct PagedAlertResponse {
    #[serde(rename = "list")]
    pub alerts: Vec<serde_json::Value>,
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
    pub pages: i64,
}

#[derive(Debug, Serialize)]
pub struct AlertStats {
    pub total: i64,
    pub unprocessed: i64,
    pub processed: i64,
    pub critical: i64,
}

pub struct AlertApplicationService {
    pool: PgPool,
}

impl AlertApplicationService {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub async fn get_alert_stats(&self) -> AppResult<AlertStats> {
        let cache_key = "alerts:stats";

        if let Ok(Some(cached)) = get_cache::<serde_json::Value>(cache_key).await {
            return Ok(AlertStats {
                total: cached["total"].as_i64().unwrap_or(0),
                unprocessed: cached["unprocessed"].as_i64().unwrap_or(0),
                processed: cached["processed"].as_i64().unwrap_or(0),
                critical: cached["critical"].as_i64().unwrap_or(0),
            });
        }

        let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM alerts")
            .fetch_one(&self.pool)
            .await
            .unwrap_or(0);

        let unprocessed: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM alerts WHERE status = 0")
            .fetch_one(&self.pool)
            .await
            .unwrap_or(0);

        let processed: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM alerts WHERE status = 1")
            .fetch_one(&self.pool)
            .await
            .unwrap_or(0);

        let critical: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM alerts WHERE priority = 1")
            .fetch_one(&self.pool)
            .await
            .unwrap_or(0);

        let stats = AlertStats {
            total,
            unprocessed,
            processed,
            critical,
        };

        let cache_value = json!({
            "total": stats.total,
            "unprocessed": stats.unprocessed,
            "processed": stats.processed,
            "critical": stats.critical
        });
        if let Err(e) = set_cache(cache_key, &cache_value, 300).await {
            tracing::warn!("Failed to cache alert stats: {}", e);
        }

        Ok(stats)
    }

    pub async fn get_alerts(&self, query: AlertQuery) -> AppResult<PagedAlertResponse> {
        // ★ [团队CR强制清单 P1] 分页除零防护：page_size必须.max(1)
        let page = query.page.unwrap_or(1).max(1);
        let page_size = query.page_size.unwrap_or(20).clamp(1, 500);
        let offset = (page - 1) * page_size;

        let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM alerts")
            .fetch_one(&self.pool)
            .await
            .unwrap_or(0);

        let rows = sqlx::query("SELECT * FROM alerts ORDER BY created_at DESC LIMIT $1 OFFSET $2")
            .bind(page_size)
            .bind(offset)
            .fetch_all(&self.pool)
            .await
            .unwrap_or_default();

        let alerts: Vec<serde_json::Value> = rows
            .iter()
            .map(|row| {
                json!({
                    "alert_id": row.get::<i64, _>("alert_id"),
                    "vehicle_id": row.get::<i32, _>("vehicle_id"),
                    "alert_type": row.get::<String, _>("alert_type"),
                    "priority": row.get::<i32, _>("priority"),
                    "status": row.get::<i32, _>("status"),
                    "created_at": row.get::<chrono::DateTime<chrono::Utc>, _>("created_at"),
                    "processed_at": row.get::<Option<chrono::DateTime<chrono::Utc>>, _>("processed_at")
                })
            })
            .collect();

        // ★ [团队CR强制清单 P1] pages计算除零防护：page_size已clamp≥1，total非负
        let pages = if total == 0 {
            1
        } else if total % page_size == 0 {
            total / page_size
        } else {
            total / page_size + 1
        };

        Ok(PagedAlertResponse {
            alerts,
            total,
            page,
            page_size,
            pages,
        })
    }

    /// P1-4: 返回按 alert_type 分组的未处理报警数量（前端 quickProcessItems 期望 {type, count} 格式）
    pub async fn get_quick_process(&self) -> AppResult<Vec<serde_json::Value>> {
        let rows = sqlx::query(
            "SELECT alert_type, COUNT(*) as count
             FROM alerts
             WHERE status = 0
             GROUP BY alert_type
             ORDER BY count DESC
             LIMIT 10",
        )
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();

        let result: Vec<serde_json::Value> = rows
            .iter()
            .map(|row| {
                json!({
                    "type": row.get::<String, _>("alert_type"),
                    "count": row.get::<i64, _>("count")
                })
            })
            .collect();

        Ok(result)
    }

    pub async fn get_alert_trend(&self) -> AppResult<Vec<serde_json::Value>> {
        let rows = sqlx::query(
            "SELECT DATE(created_at) as date, COUNT(*) as count
             FROM alerts
             WHERE created_at > NOW() - INTERVAL '7 days'
             GROUP BY DATE(created_at)
             ORDER BY date",
        )
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();

        let result: Vec<serde_json::Value> = rows
            .iter()
            .map(|row| {
                json!({
                    "time": row.get::<NaiveDate, _>("date"),  // P1-4: 与前端 AlarmTrendItem.time 对齐
                    "count": row.get::<i64, _>("count")
                })
            })
            .collect();

        Ok(result)
    }

    pub async fn get_alert_types(&self) -> AppResult<Vec<serde_json::Value>> {
        let rows = sqlx::query(
            "SELECT alert_type, COUNT(*) as count
             FROM alerts
             GROUP BY alert_type
             ORDER BY count DESC",
        )
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();

        let total: i64 = rows.iter().map(|r| r.get::<i64, _>("count")).sum();
        let result: Vec<serde_json::Value> = rows
            .iter()
            .map(|row| {
                let count = row.get::<i64, _>("count");
                let percentage = if total > 0 {
                    ((count as f64 / total as f64) * 100.0 * 100.0).round() / 100.0
                } else {
                    0.0
                };
                json!({
                    "type": row.get::<String, _>("alert_type"),  // P1-4: 与前端 AlarmTypeStats.type 对齐
                    "count": count,
                    "percentage": percentage                    // P1-4: 前端期望百分比
                })
            })
            .collect();

        Ok(result)
    }

    pub async fn process_alert(
        &self,
        alert_id: i32,
        processing_result: Option<String>,
        processing_notes: Option<String>,
        processing_operator: Option<String>,
    ) -> AppResult<u64> {
        let result = sqlx::query(
            "UPDATE alerts SET status = 1, processed_at = NOW(), \
             processing_result = COALESCE($2, processing_result), \
             processing_notes = COALESCE($3, processing_notes), \
             processing_operator = COALESCE($4, processing_operator) \
             WHERE alert_id = $1",
        )
        .bind(alert_id)
        .bind(processing_result)
        .bind(processing_notes)
        .bind(processing_operator)
        .execute(&self.pool)
        .await
        .map_err(|e| {
            crate::errors::AppError::db_error("Failed to process alert", Some(&e.to_string()))
        })?;

        Ok(result.rows_affected())
    }

    pub async fn batch_process(
        &self,
        alert_ids: &[i32],
        processing_result: Option<String>,
        processing_notes: Option<String>,
        processing_operator: Option<String>,
    ) -> AppResult<u64> {
        let mut total_affected: u64 = 0;
        for &alert_id in alert_ids {
            let affected = self
                .process_alert(
                    alert_id,
                    processing_result.clone(),
                    processing_notes.clone(),
                    processing_operator.clone(),
                )
                .await?;
            total_affected += affected;
        }
        Ok(total_affected)
    }

    pub async fn quick_process_by_type(
        &self,
        alert_type: &str,
        processing_result: Option<String>,
        processing_notes: Option<String>,
        processing_operator: Option<String>,
    ) -> AppResult<u64> {
        let result = sqlx::query(
            "UPDATE alerts SET status = 1, processed_at = NOW(), \
             processing_result = COALESCE($2, processing_result), \
             processing_notes = COALESCE($3, processing_notes), \
             processing_operator = COALESCE($4, processing_operator) \
             WHERE alert_type = $1 AND status = 0",
        )
        .bind(alert_type)
        .bind(processing_result)
        .bind(processing_notes)
        .bind(processing_operator)
        .execute(&self.pool)
        .await
        .map_err(|e| {
            crate::errors::AppError::db_error(
                "Failed to quick process alerts by type",
                Some(&e.to_string()),
            )
        })?;

        Ok(result.rows_affected())
    }
}
