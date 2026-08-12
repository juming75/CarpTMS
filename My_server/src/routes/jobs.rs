use actix_web::{web, HttpRequest, HttpResponse};
use serde::Deserialize;
use serde_json::json;
use sqlx::Row;

use crate::errors::{success_response, AppResult};

/// 车辆作业查询参数
#[derive(Debug, Deserialize)]
pub struct JobQuery {
    pub date: Option<String>,
    pub vehicle_id: Option<i32>,
    pub status: Option<String>,
    pub page: Option<i32>,
    pub page_size: Option<i32>,
}

/// 获取车辆作业数据（从 orders / logistics_tracks 表查询）
#[utoipa::path(
    get,
    path = "/api/v1/jobs",
    tag = "Jobs",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_jobs(
    _req: HttpRequest,
    query: web::Query<JobQuery>,
    pool: web::Data<sqlx::PgPool>,
) -> AppResult<HttpResponse> {
    tracing::info!("[Jobs] 查询车辆作业: {:?}", query);

    let page = query.page.unwrap_or(1).max(1);
    let page_size = query.page_size.unwrap_or(20).min(100);
    let offset = (page - 1) * page_size;

    // 从 orders 表查询运输作业（如果 orders 表不存在则回退到 logistics_tracks）
    let (items, total): (Vec<serde_json::Value>, i64) =
        match sqlx::query("SELECT COUNT(*) as cnt FROM orders WHERE 1=1")
            .fetch_optional(pool.get_ref())
            .await
        {
            Ok(Some(_)) => {
                // orders 表存在，从 orders 查询
                let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM orders WHERE 1=1")
                    .fetch_one(pool.get_ref())
                    .await
                    .unwrap_or(0);

                let rows = sqlx::query(
                    r#"SELECT order_id as id, vehicle_id, departure, destination,
                   status, cargo_type, weight, created_at, updated_at
                   FROM orders ORDER BY created_at DESC
                   LIMIT $1 OFFSET $2"#,
                )
                .bind(page_size as i64)
                .bind(offset as i64)
                .fetch_all(pool.get_ref())
                .await?;

                let items: Vec<serde_json::Value> = rows
                    .iter()
                    .map(|r| {
                        json!({
                            "id": r.get::<i64, _>("id"),
                            "vehicle_id": r.get::<i32, _>("vehicle_id"),
                            "departure": r.get::<String, _>("departure"),
                            "destination": r.get::<String, _>("destination"),
                            "status": r.get::<String, _>("status"),
                            "cargo_type": r.get::<String, _>("cargo_type"),
                            "weight": r.get::<Option<f64>, _>("weight"),
                            "created_at": r.get::<Option<chrono::NaiveDateTime>, _>("created_at"),
                            "updated_at": r.get::<Option<chrono::NaiveDateTime>, _>("updated_at"),
                        })
                    })
                    .collect();

                (items, total)
            },
            _ => {
                // orders 表不存在，从 logistics_tracks 回退查询
                let total: i64 =
                    sqlx::query_scalar("SELECT COUNT(*) FROM logistics_tracks WHERE 1=1")
                        .fetch_one(pool.get_ref())
                        .await
                        .unwrap_or(0);

                let rows = sqlx::query(
                    r#"SELECT id, vehicle_id, latitude, longitude, speed,
                   direction, recorded_at, created_at
                   FROM logistics_tracks ORDER BY created_at DESC
                   LIMIT $1 OFFSET $2"#,
                )
                .bind(page_size as i64)
                .bind(offset as i64)
                .fetch_all(pool.get_ref())
                .await?;

                let items: Vec<serde_json::Value> = rows
                    .iter()
                    .map(|r| {
                        json!({
                            "id": r.get::<i64, _>("id"),
                            "vehicle_id": r.get::<Option<i32>, _>("vehicle_id"),
                            "latitude": r.get::<f64, _>("latitude"),
                            "longitude": r.get::<f64, _>("longitude"),
                            "speed": r.get::<Option<f64>, _>("speed"),
                            "direction": r.get::<Option<i32>, _>("direction"),
                            "recorded_at": r.get::<Option<chrono::NaiveDateTime>, _>("recorded_at"),
                            "created_at": r.get::<Option<chrono::NaiveDateTime>, _>("created_at"),
                        })
                    })
                    .collect();

                (items, total)
            },
        };

    let total_pages = if total > 0 {
        ((total as f64) / (page_size as f64)).ceil() as i64
    } else {
        0
    };

    Ok(success_response(Some(json!({
        "items": items,
        "total": total,
        "page": page,
        "page_size": page_size,
        "pages": total_pages,
    }))))
}

/// 配置作业路由
pub fn configure_jobs_routes(cfg: &mut web::ServiceConfig) {
    cfg.route("/jobs", web::get().to(get_jobs));
}
