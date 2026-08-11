use actix_web::{web, HttpResponse};
use chrono::{DateTime, NaiveDateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use tracing::{info, warn};
use utoipa::ToSchema;

use crate::errors::{success_response_with_message, AppError, AppResult};
use crate::schemas::PagedResponse;

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct OpenapiVehicleResponse {
    pub vehicle_id: i32,
    pub license_plate: String,
    pub operating_company: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct OpenapiTrackPoint {
    pub id: i64,
    pub vehicle_id: i32,
    pub latitude: f64,
    pub longitude: f64,
    pub speed: Option<f64>,
    pub direction: Option<f64>,
    pub altitude: Option<f64>,
    pub gps_time: DateTime<Utc>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct TrackQueryParams {
    pub start_time: Option<String>,
    pub end_time: Option<String>,
    pub page: Option<i32>,
    pub page_size: Option<i32>,
}

#[utoipa::path(
    path = "/api/openapi/vehicles/{vehicle_id}",
    get,
    params(
        ("vehicle_id" = i32, Path, description = "车辆ID"),
    ),
    responses(
        (status = 200, description = "车辆信息查询成功", body = ApiResponse<OpenapiVehicleResponse>),
        (status = 404, description = "车辆不存在", body = ApiResponse<()>),
        (status = 500, description = "服务器错误", body = ApiResponse<()>),
    )
)]
pub async fn get_openapi_vehicle(
    vehicle_id: web::Path<i32>,
    pool: web::Data<sqlx::PgPool>,
) -> AppResult<HttpResponse> {
    let vehicle_id = vehicle_id.into_inner();

    info!("OpenAPI: 查询车辆信息, vehicle_id={}", vehicle_id);

    let rows = sqlx::query(
        r#"
        SELECT vehicle_id, license_plate, operation_company
        FROM vehicles
        WHERE vehicle_id = $1
        "#,
    )
    .bind(vehicle_id)
    .fetch_all(pool.get_ref())
    .await
    .map_err(|e| AppError::db_error("查询车辆信息失败", Some(&e.to_string())))?;

    if rows.is_empty() {
        warn!("OpenAPI: 车辆不存在, vehicle_id={}", vehicle_id);
        return Err(AppError::not_found_error("车辆不存在".to_string()));
    }

    let row = &rows[0];
    let response = OpenapiVehicleResponse {
        vehicle_id: row.try_get("vehicle_id").unwrap_or(0),
        license_plate: row.try_get("license_plate").unwrap_or_default(),
        operating_company: row.try_get("operation_company").ok(),
    };

    Ok(success_response_with_message(
        "车辆信息查询成功",
        Some(response),
    ))
}

#[utoipa::path(
    path = "/api/openapi/vehicles/{vehicle_id}/track",
    get,
    params(
        ("vehicle_id" = i32, Path, description = "车辆ID"),
        ("start_time" = String, Query, description = "开始时间 (格式: YYYY-MM-DD HH:MM:SS)"),
        ("end_time" = String, Query, description = "结束时间 (格式: YYYY-MM-DD HH:MM:SS)"),
        ("page" = i32, Query, description = "页码"),
        ("page_size" = i32, Query, description = "每页大小"),
    ),
    responses(
        (status = 200, description = "轨迹信息查询成功", body = ApiResponse<PagedResponse<OpenapiTrackPoint>>),
        (status = 404, description = "车辆不存在", body = ApiResponse<()>),
        (status = 500, description = "服务器错误", body = ApiResponse<()>),
    )
)]
pub async fn get_openapi_vehicle_track(
    vehicle_id: web::Path<i32>,
    query: web::Query<TrackQueryParams>,
    pool: web::Data<sqlx::PgPool>,
) -> AppResult<HttpResponse> {
    let vehicle_id = vehicle_id.into_inner();
    let params = query.into_inner();

    info!(
        "OpenAPI: 查询车辆轨迹, vehicle_id={}, start_time={:?}, end_time={:?}",
        vehicle_id, params.start_time, params.end_time
    );

    let page = params.page.unwrap_or(1);
    let page_size = params.page_size.unwrap_or(100);
    let offset = (page - 1) * page_size;

    let start_time: Option<NaiveDateTime> = params
        .start_time
        .as_ref()
        .and_then(|s| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").ok());

    let end_time: Option<NaiveDateTime> = params
        .end_time
        .as_ref()
        .and_then(|s| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").ok());

    let (total, rows) = match (start_time, end_time) {
        (Some(st), Some(et)) => {
            let total: i64 = sqlx::query_scalar(r#"SELECT COUNT(*) FROM gps_track_data g WHERE g.vehicle_id = $1 AND g.gps_time >= $2 AND g.gps_time <= $3"#)
                .bind(vehicle_id)
                .bind(st)
                .bind(et)
                .fetch_one(pool.get_ref())
                .await
                .map_err(|e| AppError::db_error("查询轨迹数量失败", Some(&e.to_string())))?;

            let rows = sqlx::query(r#"SELECT g.id, g.vehicle_id, g.latitude, g.longitude, g.speed, g.direction, g.altitude, g.gps_time FROM gps_track_data g WHERE g.vehicle_id = $1 AND g.gps_time >= $2 AND g.gps_time <= $3 ORDER BY g.gps_time ASC LIMIT $4 OFFSET $5"#)
                .bind(vehicle_id)
                .bind(st)
                .bind(et)
                .bind(page_size)
                .bind(offset)
                .fetch_all(pool.get_ref())
                .await
                .map_err(|e| AppError::db_error("查询轨迹数据失败", Some(&e.to_string())))?;

            (total, rows)
        },
        (Some(st), None) => {
            let total: i64 = sqlx::query_scalar(r#"SELECT COUNT(*) FROM gps_track_data g WHERE g.vehicle_id = $1 AND g.gps_time >= $2"#)
                .bind(vehicle_id)
                .bind(st)
                .fetch_one(pool.get_ref())
                .await
                .map_err(|e| AppError::db_error("查询轨迹数量失败", Some(&e.to_string())))?;

            let rows = sqlx::query(r#"SELECT g.id, g.vehicle_id, g.latitude, g.longitude, g.speed, g.direction, g.altitude, g.gps_time FROM gps_track_data g WHERE g.vehicle_id = $1 AND g.gps_time >= $2 ORDER BY g.gps_time ASC LIMIT $3 OFFSET $4"#)
                .bind(vehicle_id)
                .bind(st)
                .bind(page_size)
                .bind(offset)
                .fetch_all(pool.get_ref())
                .await
                .map_err(|e| AppError::db_error("查询轨迹数据失败", Some(&e.to_string())))?;

            (total, rows)
        },
        (None, Some(et)) => {
            let total: i64 = sqlx::query_scalar(r#"SELECT COUNT(*) FROM gps_track_data g WHERE g.vehicle_id = $1 AND g.gps_time <= $2"#)
                .bind(vehicle_id)
                .bind(et)
                .fetch_one(pool.get_ref())
                .await
                .map_err(|e| AppError::db_error("查询轨迹数量失败", Some(&e.to_string())))?;

            let rows = sqlx::query(r#"SELECT g.id, g.vehicle_id, g.latitude, g.longitude, g.speed, g.direction, g.altitude, g.gps_time FROM gps_track_data g WHERE g.vehicle_id = $1 AND g.gps_time <= $2 ORDER BY g.gps_time ASC LIMIT $3 OFFSET $4"#)
                .bind(vehicle_id)
                .bind(et)
                .bind(page_size)
                .bind(offset)
                .fetch_all(pool.get_ref())
                .await
                .map_err(|e| AppError::db_error("查询轨迹数据失败", Some(&e.to_string())))?;

            (total, rows)
        },
        (None, None) => {
            let total: i64 = sqlx::query_scalar(
                r#"SELECT COUNT(*) FROM gps_track_data g WHERE g.vehicle_id = $1"#,
            )
            .bind(vehicle_id)
            .fetch_one(pool.get_ref())
            .await
            .map_err(|e| AppError::db_error("查询轨迹数量失败", Some(&e.to_string())))?;

            let rows = sqlx::query(r#"SELECT g.id, g.vehicle_id, g.latitude, g.longitude, g.speed, g.direction, g.altitude, g.gps_time FROM gps_track_data g WHERE g.vehicle_id = $1 ORDER BY g.gps_time ASC LIMIT $2 OFFSET $3"#)
                .bind(vehicle_id)
                .bind(page_size)
                .bind(offset)
                .fetch_all(pool.get_ref())
                .await
                .map_err(|e| AppError::db_error("查询轨迹数据失败", Some(&e.to_string())))?;

            (total, rows)
        },
    };

    let track_points: Vec<OpenapiTrackPoint> = rows
        .into_iter()
        .map(|row| OpenapiTrackPoint {
            id: row.try_get::<i64, _>("id").unwrap_or(0),
            vehicle_id: row.try_get::<i32, _>("vehicle_id").unwrap_or(0),
            latitude: row.try_get::<f64, _>("latitude").unwrap_or(0.0),
            longitude: row.try_get::<f64, _>("longitude").unwrap_or(0.0),
            speed: row.try_get::<Option<f64>, _>("speed").ok().flatten(),
            direction: row.try_get::<Option<f64>, _>("direction").ok().flatten(),
            altitude: row.try_get::<Option<f64>, _>("altitude").ok().flatten(),
            gps_time: DateTime::from_naive_utc_and_offset(
                row.try_get::<NaiveDateTime, _>("gps_time")
                    .unwrap_or(chrono::NaiveDateTime::default()),
                Utc,
            ),
        })
        .collect();

    let pages = if total % page_size as i64 == 0 {
        total / page_size as i64
    } else {
        total / page_size as i64 + 1
    };

    let paged_response = PagedResponse {
        list: track_points,
        total,
        page,
        page_size,
        pages: pages as i32,
    };

    Ok(success_response_with_message(
        "轨迹信息查询成功",
        Some(paged_response),
    ))
}

#[utoipa::path(
    path = "/api/openapi/vehicles/online",
    get,
    responses(
        (status = 200, description = "在线车辆查询成功", body = ApiResponse<Vec<OpenapiVehicleResponse>>),
        (status = 500, description = "服务器错误", body = ApiResponse<()>),
    )
)]
pub async fn get_openapi_online_vehicles(pool: web::Data<sqlx::PgPool>) -> AppResult<HttpResponse> {
    info!("OpenAPI: 查询在线车辆");

    let rows = sqlx::query(
        r#"
        SELECT vehicle_id, license_plate, operation_company
        FROM vehicles
        WHERE last_gps_time IS NOT NULL 
          AND last_gps_time > NOW() - INTERVAL '30 minutes'
        ORDER BY license_plate
        "#,
    )
    .fetch_all(pool.get_ref())
    .await
    .map_err(|e| AppError::db_error("查询在线车辆失败", Some(&e.to_string())))?;

    let vehicles: Vec<OpenapiVehicleResponse> = rows
        .into_iter()
        .map(|row| OpenapiVehicleResponse {
            vehicle_id: row.try_get("vehicle_id").unwrap_or(0),
            license_plate: row.try_get("license_plate").unwrap_or_default(),
            operating_company: row.try_get("operation_company").ok(),
        })
        .collect();

    Ok(success_response_with_message(
        "在线车辆查询成功",
        Some(vehicles),
    ))
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct OpenapiLoadingReportResponse {
    pub id: i64,
    pub vehicle_id: i32,
    pub license_plate: String,
    pub collection_date: String,
    pub collection_point_name: Option<String>,
    pub tare_weight: Option<f64>,
    pub gross_weight: f64,
    pub net_weight: f64,
    pub operating_company: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct LoadingReportQueryParams {
    pub vehicle_id: Option<i32>,
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    pub page: Option<i32>,
    pub page_size: Option<i32>,
}

#[utoipa::path(
    path = "/api/openapi/loading-report",
    get,
    params(
        ("vehicle_id" = i32, Query, description = "车辆ID"),
        ("start_date" = String, Query, description = "开始日期 (格式: YYYY-MM-DD)"),
        ("end_date" = String, Query, description = "结束日期 (格式: YYYY-MM-DD)"),
        ("page" = i32, Query, description = "页码"),
        ("page_size" = i32, Query, description = "每页大小"),
    ),
    responses(
        (status = 200, description = "装载点作业报表查询成功", body = ApiResponse<PagedResponse<OpenapiLoadingReportResponse>>),
        (status = 500, description = "服务器错误", body = ApiResponse<()>),
    )
)]
pub async fn get_openapi_loading_report(
    query: web::Query<LoadingReportQueryParams>,
    pool: web::Data<sqlx::PgPool>,
) -> AppResult<HttpResponse> {
    let params = query.into_inner();
    let page = params.page.unwrap_or(1);
    let page_size = params.page_size.unwrap_or(50);
    let offset = (page - 1) * page_size;

    info!(
        "OpenAPI: 查询装载点作业报表, vehicle_id={:?}, start_date={:?}, end_date={:?}",
        params.vehicle_id, params.start_date, params.end_date
    );

    let (total, rows) = match (
        params.vehicle_id,
        params.start_date.as_ref(),
        params.end_date.as_ref(),
    ) {
        (Some(vid), Some(sd), Some(ed)) => {
            let total: i64 = sqlx::query_scalar(
                r#"SELECT COUNT(*) FROM weighing_data w JOIN vehicles v ON w.vehicle_id = v.vehicle_id 
                   WHERE w.vehicle_id = $1 AND w.weighing_time >= $2 AND w.weighing_time <= $3"#
            )
            .bind(vid)
            .bind(format!("{} 00:00:00", sd))
            .bind(format!("{} 23:59:59", ed))
            .fetch_one(pool.get_ref())
            .await
            .map_err(|e| AppError::db_error("查询装载点报表数量失败", Some(&e.to_string())))?;

            let rows = sqlx::query(
                r#"SELECT w.id, w.vehicle_id, v.license_plate, 
                          TO_CHAR(w.weighing_time, 'YYYY-MM-DD') as collection_date,
                          w.tare_weight, w.gross_weight, w.net_weight, v.operation_company
                   FROM weighing_data w JOIN vehicles v ON w.vehicle_id = v.vehicle_id 
                   WHERE w.vehicle_id = $1 AND w.weighing_time >= $2 AND w.weighing_time <= $3
                   ORDER BY w.weighing_time DESC LIMIT $4 OFFSET $5"#,
            )
            .bind(vid)
            .bind(format!("{} 00:00:00", sd))
            .bind(format!("{} 23:59:59", ed))
            .bind(page_size)
            .bind(offset)
            .fetch_all(pool.get_ref())
            .await
            .map_err(|e| AppError::db_error("查询装载点报表数据失败", Some(&e.to_string())))?;

            (total, rows)
        },
        (Some(vid), Some(sd), None) => {
            let total: i64 = sqlx::query_scalar(
                r#"SELECT COUNT(*) FROM weighing_data w JOIN vehicles v ON w.vehicle_id = v.vehicle_id 
                   WHERE w.vehicle_id = $1 AND w.weighing_time >= $2"#
            )
            .bind(vid)
            .bind(format!("{} 00:00:00", sd))
            .fetch_one(pool.get_ref())
            .await
            .map_err(|e| AppError::db_error("查询装载点报表数量失败", Some(&e.to_string())))?;

            let rows = sqlx::query(
                r#"SELECT w.id, w.vehicle_id, v.license_plate, 
                          TO_CHAR(w.weighing_time, 'YYYY-MM-DD') as collection_date,
                          w.tare_weight, w.gross_weight, w.net_weight, v.operation_company
                   FROM weighing_data w JOIN vehicles v ON w.vehicle_id = v.vehicle_id 
                   WHERE w.vehicle_id = $1 AND w.weighing_time >= $2
                   ORDER BY w.weighing_time DESC LIMIT $3 OFFSET $4"#,
            )
            .bind(vid)
            .bind(format!("{} 00:00:00", sd))
            .bind(page_size)
            .bind(offset)
            .fetch_all(pool.get_ref())
            .await
            .map_err(|e| AppError::db_error("查询装载点报表数据失败", Some(&e.to_string())))?;

            (total, rows)
        },
        (Some(vid), None, Some(ed)) => {
            let total: i64 = sqlx::query_scalar(
                r#"SELECT COUNT(*) FROM weighing_data w JOIN vehicles v ON w.vehicle_id = v.vehicle_id 
                   WHERE w.vehicle_id = $1 AND w.weighing_time <= $2"#
            )
            .bind(vid)
            .bind(format!("{} 23:59:59", ed))
            .fetch_one(pool.get_ref())
            .await
            .map_err(|e| AppError::db_error("查询装载点报表数量失败", Some(&e.to_string())))?;

            let rows = sqlx::query(
                r#"SELECT w.id, w.vehicle_id, v.license_plate, 
                          TO_CHAR(w.weighing_time, 'YYYY-MM-DD') as collection_date,
                          w.tare_weight, w.gross_weight, w.net_weight, v.operation_company
                   FROM weighing_data w JOIN vehicles v ON w.vehicle_id = v.vehicle_id 
                   WHERE w.vehicle_id = $1 AND w.weighing_time <= $2
                   ORDER BY w.weighing_time DESC LIMIT $3 OFFSET $4"#,
            )
            .bind(vid)
            .bind(format!("{} 23:59:59", ed))
            .bind(page_size)
            .bind(offset)
            .fetch_all(pool.get_ref())
            .await
            .map_err(|e| AppError::db_error("查询装载点报表数据失败", Some(&e.to_string())))?;

            (total, rows)
        },
        (Some(vid), None, None) => {
            let total: i64 = sqlx::query_scalar(
                r#"SELECT COUNT(*) FROM weighing_data w JOIN vehicles v ON w.vehicle_id = v.vehicle_id 
                   WHERE w.vehicle_id = $1"#
            )
            .bind(vid)
            .fetch_one(pool.get_ref())
            .await
            .map_err(|e| AppError::db_error("查询装载点报表数量失败", Some(&e.to_string())))?;

            let rows = sqlx::query(
                r#"SELECT w.id, w.vehicle_id, v.license_plate, 
                          TO_CHAR(w.weighing_time, 'YYYY-MM-DD') as collection_date,
                          w.tare_weight, w.gross_weight, w.net_weight, v.operation_company
                   FROM weighing_data w JOIN vehicles v ON w.vehicle_id = v.vehicle_id 
                   WHERE w.vehicle_id = $1 ORDER BY w.weighing_time DESC LIMIT $2 OFFSET $3"#,
            )
            .bind(vid)
            .bind(page_size)
            .bind(offset)
            .fetch_all(pool.get_ref())
            .await
            .map_err(|e| AppError::db_error("查询装载点报表数据失败", Some(&e.to_string())))?;

            (total, rows)
        },
        (None, Some(sd), Some(ed)) => {
            let total: i64 = sqlx::query_scalar(
                r#"SELECT COUNT(*) FROM weighing_data w JOIN vehicles v ON w.vehicle_id = v.vehicle_id 
                   WHERE w.weighing_time >= $1 AND w.weighing_time <= $2"#
            )
            .bind(format!("{} 00:00:00", sd))
            .bind(format!("{} 23:59:59", ed))
            .fetch_one(pool.get_ref())
            .await
            .map_err(|e| AppError::db_error("查询装载点报表数量失败", Some(&e.to_string())))?;

            let rows = sqlx::query(
                r#"SELECT w.id, w.vehicle_id, v.license_plate, 
                          TO_CHAR(w.weighing_time, 'YYYY-MM-DD') as collection_date,
                          w.tare_weight, w.gross_weight, w.net_weight, v.operation_company
                   FROM weighing_data w JOIN vehicles v ON w.vehicle_id = v.vehicle_id 
                   WHERE w.weighing_time >= $1 AND w.weighing_time <= $2
                   ORDER BY w.weighing_time DESC LIMIT $3 OFFSET $4"#,
            )
            .bind(format!("{} 00:00:00", sd))
            .bind(format!("{} 23:59:59", ed))
            .bind(page_size)
            .bind(offset)
            .fetch_all(pool.get_ref())
            .await
            .map_err(|e| AppError::db_error("查询装载点报表数据失败", Some(&e.to_string())))?;

            (total, rows)
        },
        (None, _, _) => {
            let total: i64 = sqlx::query_scalar(
                r#"SELECT COUNT(*) FROM weighing_data w JOIN vehicles v ON w.vehicle_id = v.vehicle_id"#
            )
            .fetch_one(pool.get_ref())
            .await
            .map_err(|e| AppError::db_error("查询装载点报表数量失败", Some(&e.to_string())))?;

            let rows = sqlx::query(
                r#"SELECT w.id, w.vehicle_id, v.license_plate, 
                          TO_CHAR(w.weighing_time, 'YYYY-MM-DD') as collection_date,
                          w.tare_weight, w.gross_weight, w.net_weight, v.operation_company
                   FROM weighing_data w JOIN vehicles v ON w.vehicle_id = v.vehicle_id 
                   ORDER BY w.weighing_time DESC LIMIT $1 OFFSET $2"#,
            )
            .bind(page_size)
            .bind(offset)
            .fetch_all(pool.get_ref())
            .await
            .map_err(|e| AppError::db_error("查询装载点报表数据失败", Some(&e.to_string())))?;

            (total, rows)
        },
    };

    let reports: Vec<OpenapiLoadingReportResponse> = rows
        .into_iter()
        .map(|row| OpenapiLoadingReportResponse {
            id: row.try_get("id").unwrap_or(0),
            vehicle_id: row.try_get("vehicle_id").unwrap_or(0),
            license_plate: row.try_get("license_plate").unwrap_or_default(),
            collection_date: row.try_get("collection_date").unwrap_or_default(),
            collection_point_name: None,
            tare_weight: row.try_get("tare_weight").ok(),
            gross_weight: row.try_get("gross_weight").unwrap_or(0.0),
            net_weight: row.try_get("net_weight").unwrap_or(0.0),
            operating_company: row.try_get("operation_company").ok(),
        })
        .collect();

    let pages = if total % page_size as i64 == 0 {
        total / page_size as i64
    } else {
        total / page_size as i64 + 1
    };

    let paged_response = PagedResponse {
        list: reports,
        total,
        page,
        page_size,
        pages: pages as i32,
    };

    Ok(success_response_with_message(
        "装载点作业报表查询成功",
        Some(paged_response),
    ))
}

pub fn configure_openapi_vehicles_routes(cfg: &mut web::ServiceConfig) {
    cfg.route(
        "/openapi/vehicles/online",
        web::get().to(get_openapi_online_vehicles),
    )
    .route(
        "/openapi/vehicles/{vehicle_id}",
        web::get().to(get_openapi_vehicle),
    )
    .route(
        "/openapi/vehicles/{vehicle_id}/track",
        web::get().to(get_openapi_vehicle_track),
    )
    .route(
        "/openapi/loading-report",
        web::get().to(get_openapi_loading_report),
    );
}
