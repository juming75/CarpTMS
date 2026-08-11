use actix_web::{web, HttpResponse};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use tracing::info;
use utoipa::ToSchema;

use crate::errors::{success_response_with_message, AppResult};
use crate::schemas::PagedResponse;

// 加载点响应体
#[derive(Debug, Serialize, Deserialize, ToSchema, Clone)]
pub struct LoadingPointResponse {
    pub id: i32,
    pub name: String,
    pub address: String,
    pub latitude: f64,
    pub longitude: f64,
    pub status: String,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub updated_at: Option<chrono::DateTime<chrono::Utc>>,
}

// 加载点查询参数
#[derive(Debug, Clone, Deserialize, ToSchema, utoipa::IntoParams)]
pub struct LoadingPointQuery {
    pub page: Option<i32>,
    pub page_size: Option<i32>,
    pub name: Option<String>,
    pub status: Option<String>,
}

// 获取加载点列表（从 vehicles 表查询真实运营车辆数据）
#[utoipa::path(
    path = "/api/openapi/loading-points",
    get,
    params(LoadingPointQuery),
    responses(
        (status = 200, description = "Loading points fetched successfully", body = ApiResponse<PagedResponse<LoadingPointResponse>>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn get_loading_points(
    query: web::Query<LoadingPointQuery>,
    pool: web::Data<sqlx::PgPool>,
) -> AppResult<HttpResponse> {
    let page = query.page.unwrap_or(1).max(1);
    let page_size = query.page_size.unwrap_or(20).min(100);
    let offset = (page - 1) * page_size;

    // 从 vehicles 表查询真实装载点数据（以运营车辆位置作为装载点）
    let rows = sqlx::query(
        r#"SELECT v.vehicle_id as id,
                   COALESCE(v.operation_area, v.license_plate) as name,
                   COALESCE(v.operation_route, v.operation_area, '') as address,
                   COALESCE(vl.latitude, 0.0) as latitude,
                   COALESCE(vl.longitude, 0.0) as longitude,
                   CASE WHEN v.status = 1 THEN 'active' ELSE 'inactive' END as status,
                   v.create_time as created_at,
                   v.update_time as updated_at
            FROM vehicles v
            LEFT JOIN vehicle_locations vl ON v.vehicle_id = vl.vehicle_id
            ORDER BY v.vehicle_id
            LIMIT $1 OFFSET $2"#,
    )
    .bind(page_size as i64)
    .bind(offset as i64)
    .fetch_all(pool.get_ref())
    .await?;

    let _total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM vehicles")
        .fetch_one(pool.get_ref())
        .await
        .unwrap_or(0);

    let loading_points: Vec<LoadingPointResponse> = rows
        .iter()
        .map(|r| LoadingPointResponse {
            id: r.get::<i32, _>("id"),
            name: r.get::<String, _>("name"),
            address: r.get::<String, _>("address"),
            latitude: r.get::<f64, _>("latitude"),
            longitude: r.get::<f64, _>("longitude"),
            status: r.get::<String, _>("status"),
            created_at: r.get::<chrono::DateTime<chrono::Utc>, _>("created_at"),
            updated_at: r.get::<Option<chrono::DateTime<chrono::Utc>>, _>("updated_at"),
        })
        .collect();

    // 过滤加载点
    let filtered_loading_points: Vec<LoadingPointResponse> = loading_points
        .into_iter()
        .filter(|point| {
            if let Some(name) = &query.name {
                if !point.name.contains(name) {
                    return false;
                }
            }
            if let Some(status) = &query.status {
                if point.status != *status {
                    return false;
                }
            }
            true
        })
        .collect();

    // 分页处理
    let filtered_total = filtered_loading_points.len() as i64;
    let pages = if filtered_total % page_size as i64 == 0 {
        filtered_total / page_size as i64
    } else {
        filtered_total / page_size as i64 + 1
    };

    let start = ((page - 1) * page_size) as usize;
    let end = (start + page_size as usize).min(filtered_loading_points.len());
    let paginated_loading_points = if start < filtered_loading_points.len() {
        filtered_loading_points[start..end].to_vec()
    } else {
        vec![]
    };

    let paged_response = PagedResponse {
        list: paginated_loading_points,
        total: filtered_total,
        page,
        page_size,
        pages: pages as i32,
    };

    info!("Loading points fetched successfully from database");
    Ok(success_response_with_message(
        "Loading points fetched successfully",
        Some(paged_response),
    ))
}

// 配置加载点路由
pub fn configure_loading_points_routes(cfg: &mut web::ServiceConfig) {
    cfg.route("/openapi/loading-points", web::get().to(get_loading_points));
}
