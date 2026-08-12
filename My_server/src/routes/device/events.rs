use actix_web::{web, HttpRequest, HttpResponse};
use serde::Deserialize;
use serde_json::json;
use sqlx::Row;

use crate::errors::{success_response, AppResult};

/// 事件查询参数
#[derive(Debug, Deserialize)]
pub struct EventQuery {
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    pub event_type: Option<String>,
    pub vehicle_id: Option<i32>,
    pub keyword: Option<String>,
    pub page: Option<i32>,
    pub page_size: Option<i32>,
}

/// 获取事件查询数据（从 alerts 表查询报警/事件记录）
#[utoipa::path(
    get,
    path = "/api/v1/events",
    tag = "Device",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_events(
    _req: HttpRequest,
    query: web::Query<EventQuery>,
    pool: web::Data<sqlx::PgPool>,
) -> AppResult<HttpResponse> {
    tracing::info!("[Events] 查询事件: {:?}", query);

    let page = query.page.unwrap_or(1).max(1);
    let page_size = query.page_size.unwrap_or(20).min(100);
    let offset = (page - 1) * page_size;

    // 从 alerts 表查询事件（报警即事件）
    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM alerts WHERE 1=1")
        .fetch_one(pool.get_ref())
        .await
        .unwrap_or(0);

    let rows = sqlx::query(
        r#"SELECT id, alert_type, level, title, description,
           vehicle_id, device_id, latitude, longitude,
           status, created_at, updated_at
           FROM alerts ORDER BY created_at DESC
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
                "event_type": r.get::<String, _>("alert_type"),
                "level": r.get::<Option<String>, _>("level"),
                "title": r.get::<Option<String>, _>("title"),
                "description": r.get::<Option<String>, _>("description"),
                "vehicle_id": r.get::<Option<i32>, _>("vehicle_id"),
                "terminal_no": r.get::<Option<String>, _>("device_id"),
                "latitude": r.get::<Option<f64>, _>("latitude"),
                "longitude": r.get::<Option<f64>, _>("longitude"),
                "status": r.get::<Option<String>, _>("status"),
                "created_at": r.get::<Option<chrono::NaiveDateTime>, _>("created_at"),
                "updated_at": r.get::<Option<chrono::NaiveDateTime>, _>("updated_at"),
            })
        })
        .collect();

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

/// 配置事件路由
pub fn configure_events_routes(cfg: &mut web::ServiceConfig) {
    cfg.route("/events", web::get().to(get_events));
}
