//! 扩展报表路由（前端 reports/*.vue 子报表页契约）
//!
//! 设计原则（诚实数据）：
//! - 有真实数据源的报表（超速/超载/车辆运营/区域）从 GPS 历史与称重表计算
//! - 数据源尚未接入的报表（作业/油耗/文件记录）返回空列表 + note 说明，
//!   前端渲染为空状态，绝不下发伪造数据

use actix_web::{web, HttpResponse};
use serde::Deserialize;
use serde_json::json;
use sqlx::Row;

use crate::errors::{success_response, AppResult};

#[derive(Debug, Deserialize)]
pub struct ExtReportQuery {
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    pub vehicle_id: Option<i32>,
    pub area_id: Option<i32>,
    pub threshold: Option<f64>,
    pub page: Option<i32>,
    pub page_size: Option<i32>,
}

const NOT_CONNECTED: &str =
    "该报表数据源尚未接入（需要作业/油耗/文件记录采集链路），当前返回空列表";

/// 空报表响应（附 note 说明，前端渲染空状态）
fn empty_report(note: &str) -> serde_json::Value {
    json!({ "items": [], "total": 0, "note": note })
}

/// GET /api/areas — 区域列表（来源: vehicles.operation_area 去重）
#[utoipa::path(
    get,
    path = "/api/v1/areas",
    tag = "Reports",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_areas(pool: web::Data<sqlx::PgPool>) -> AppResult<HttpResponse> {
    let rows = sqlx::query(
        r#"SELECT DISTINCT TRIM(operation_area) AS area_name
           FROM vehicles
           WHERE operation_area IS NOT NULL AND TRIM(operation_area) <> ''
           ORDER BY 1"#,
    )
    .fetch_all(pool.get_ref())
    .await
    .unwrap_or_default();

    let items: Vec<serde_json::Value> = rows
        .iter()
        .enumerate()
        .map(|(i, r)| {
            json!({
                "areaId": i + 1,
                "areaName": r.get::<String, _>("area_name"),
                "description": ""
            })
        })
        .collect();

    Ok(success_response(Some(json!({
        "items": items,
        "total": items.len()
    }))))
}

/// GET /api/reports/area-statistics — 按运营区域聚合车辆数与 GPS 活跃度
#[utoipa::path(
    get,
    path = "/api/v1/reports/area-statistics",
    tag = "Reports",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_area_statistics(
    pool: web::Data<sqlx::PgPool>,
    query: web::Query<ExtReportQuery>,
) -> AppResult<HttpResponse> {
    let rows = sqlx::query(
        r#"SELECT TRIM(v.operation_area) AS area_name,
                  COUNT(DISTINCT v.vehicle_id) AS vehicle_count,
                  COUNT(h.id) AS gps_count
           FROM vehicles v
           LEFT JOIN vehicle_gps_history h
             ON h.vehicle_id = v.vehicle_id
            AND ($1::date IS NULL OR h.timestamp >= $1::date)
            AND ($2::date IS NULL OR h.timestamp < ($2::date + INTERVAL '1 day'))
           WHERE v.operation_area IS NOT NULL AND TRIM(v.operation_area) <> ''
           GROUP BY 1
           ORDER BY vehicle_count DESC"#,
    )
    .bind(&query.start_date)
    .bind(&query.end_date)
    .fetch_all(pool.get_ref())
    .await
    .unwrap_or_default();

    let items: Vec<serde_json::Value> = rows
        .iter()
        .enumerate()
        .map(|(i, r)| {
            json!({
                "areaId": i + 1,
                "areaName": r.get::<String, _>("area_name"),
                "vehicleCount": r.get::<i64, _>("vehicle_count"),
                "gpsCount": r.get::<i64, _>("gps_count"),
                // 作业口径数据源未接入
                "jobCount": 0,
                "totalDistance": 0,
                "totalTime": 0,
                "totalWeight": 0,
                "averageSpeed": 0,
                "efficiency": 0
            })
        })
        .collect();

    Ok(success_response(Some(json!({
        "items": items,
        "total": items.len(),
        "note": "vehicleCount/gpsCount 为真实数据；作业类指标数据源尚未接入"
    }))))
}

/// GET /api/reports/speeding — 超速记录（vehicle_gps_history.speed 超过阈值）
#[utoipa::path(
    get,
    path = "/api/v1/reports/speeding",
    tag = "Reports",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_speeding_report(
    pool: web::Data<sqlx::PgPool>,
    query: web::Query<ExtReportQuery>,
) -> AppResult<HttpResponse> {
    let threshold = query.threshold.unwrap_or(80.0);

    let rows = sqlx::query(
        r#"SELECT h.vehicle_id, v.license_plate, h.speed, h.timestamp,
                  h.latitude, h.longitude
           FROM vehicle_gps_history h
           JOIN vehicles v ON v.vehicle_id = h.vehicle_id
           WHERE h.speed > $1
             AND ($2::timestamptz IS NULL OR h.timestamp >= $2::timestamptz)
             AND ($3::timestamptz IS NULL OR h.timestamp <= $3::timestamptz)
             AND ($4::int IS NULL OR h.vehicle_id = $4)
           ORDER BY h.timestamp DESC
           LIMIT 1000"#,
    )
    .bind(threshold)
    .bind(&query.start_date)
    .bind(&query.end_date)
    .bind(query.vehicle_id)
    .fetch_all(pool.get_ref())
    .await
    .unwrap_or_default();

    let items: Vec<serde_json::Value> = rows
        .iter()
        .map(|r| {
            let speed = r.get::<f64, _>("speed");
            let over_ratio = (speed - threshold) / threshold;
            let level = if over_ratio >= 0.5 {
                "严重"
            } else if over_ratio >= 0.2 {
                "一般"
            } else {
                "轻微"
            };
            json!({
                "vehicleId": r.get::<i32, _>("vehicle_id"),
                "licensePlate": r.get::<String, _>("license_plate"),
                "time": r.get::<chrono::DateTime<chrono::Utc>, _>("timestamp").format("%Y-%m-%d %H:%M:%S").to_string(),
                "location": format!("{:.6},{:.6}", r.get::<f64, _>("longitude"), r.get::<f64, _>("latitude")),
                "speed": (speed * 10.0).round() / 10.0,
                "limitSpeed": threshold,
                "level": level,
                "duration": 0
            })
        })
        .collect();

    Ok(success_response(Some(json!({
        "items": items,
        "total": items.len()
    }))))
}

/// GET /api/reports/overload — 超载记录（weighing_data.net_weight 超过车辆核定载重）
#[utoipa::path(
    get,
    path = "/api/v1/reports/overload",
    tag = "Reports",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_overload_report(
    pool: web::Data<sqlx::PgPool>,
    query: web::Query<ExtReportQuery>,
) -> AppResult<HttpResponse> {
    let rows = sqlx::query(
        r#"SELECT w.vehicle_id, v.license_plate, w.net_weight::float8 AS net_weight,
                  w.gross_weight::float8 AS gross_weight,
                  v.load_capacity::float8 AS max_weight, w.weighing_time
           FROM weighing_data w
           JOIN vehicles v ON v.vehicle_id = w.vehicle_id
           WHERE v.load_capacity::float8 > 0 AND w.net_weight::float8 > v.load_capacity::float8
             AND ($1::timestamptz IS NULL OR w.weighing_time >= $1::timestamptz)
             AND ($2::timestamptz IS NULL OR w.weighing_time <= $2::timestamptz)
             AND ($3::int IS NULL OR w.vehicle_id = $3)
           ORDER BY w.weighing_time DESC
           LIMIT 1000"#,
    )
    .bind(&query.start_date)
    .bind(&query.end_date)
    .bind(query.vehicle_id)
    .fetch_all(pool.get_ref())
    .await
    .unwrap_or_default();

    let items: Vec<serde_json::Value> = rows
        .iter()
        .map(|r| {
            let actual = r.get::<f64, _>("net_weight");
            let max_w = r.get::<f64, _>("max_weight");
            let amount = actual - max_w;
            let pct = if max_w > 0.0 { amount / max_w * 100.0 } else { 0.0 };
            let level = if pct >= 50.0 {
                "严重"
            } else if pct >= 20.0 {
                "一般"
            } else {
                "轻微"
            };
            json!({
                "vehicleId": r.get::<i32, _>("vehicle_id"),
                "licensePlate": r.get::<String, _>("license_plate"),
                "time": r.get::<chrono::NaiveDateTime, _>("weighing_time").format("%Y-%m-%d %H:%M:%S").to_string(),
                "actualWeight": (actual * 100.0).round() / 100.0,
                "maxWeight": (max_w * 100.0).round() / 100.0,
                "overloadAmount": (amount * 100.0).round() / 100.0,
                "overloadPercentage": (pct * 10.0).round() / 10.0,
                "level": level
            })
        })
        .collect();

    Ok(success_response(Some(json!({
        "items": items,
        "total": items.len()
    }))))
}

/// GET /api/reports/vehicle-operation — 车辆运营报表
/// 基于 vehicle_gps_history 聚合：活跃天数/上报点数/最高速度/平均速度
#[utoipa::path(
    get,
    path = "/api/v1/reports/vehicle-operation",
    tag = "Reports",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_vehicle_operation_report(
    pool: web::Data<sqlx::PgPool>,
    query: web::Query<ExtReportQuery>,
) -> AppResult<HttpResponse> {
    let rows = sqlx::query(
        r#"SELECT v.vehicle_id, v.license_plate,
                  COUNT(DISTINCT DATE(h.timestamp)) AS active_days,
                  COUNT(h.id) AS point_count,
                  COALESCE(MAX(h.speed), 0) AS max_speed,
                  COALESCE(AVG(h.speed), 0) AS avg_speed,
                  MIN(h.timestamp) AS first_time,
                  MAX(h.timestamp) AS last_time
           FROM vehicles v
           LEFT JOIN vehicle_gps_history h
             ON h.vehicle_id = v.vehicle_id
            AND ($1::timestamptz IS NULL OR h.timestamp >= $1::timestamptz)
            AND ($2::timestamptz IS NULL OR h.timestamp <= $2::timestamptz)
           WHERE ($3::int IS NULL OR v.vehicle_id = $3)
           GROUP BY v.vehicle_id, v.license_plate
           ORDER BY point_count DESC
           LIMIT 500"#,
    )
    .bind(&query.start_date)
    .bind(&query.end_date)
    .bind(query.vehicle_id)
    .fetch_all(pool.get_ref())
    .await
    .unwrap_or_default();

    let items: Vec<serde_json::Value> = rows
        .iter()
        .map(|r| {
            let first = r.get::<Option<chrono::DateTime<chrono::Utc>>, _>("first_time");
            let last = r.get::<Option<chrono::DateTime<chrono::Utc>>, _>("last_time");
            json!({
                "id": r.get::<i32, _>("vehicle_id"),
                "vehicleId": r.get::<i32, _>("vehicle_id"),
                "licensePlate": r.get::<String, _>("license_plate"),
                "startTime": first.map(|t| t.format("%Y-%m-%d %H:%M:%S").to_string()),
                "endTime": last.map(|t| t.format("%Y-%m-%d %H:%M:%S").to_string()),
                "status": if r.get::<i64, _>("point_count") > 0 { "运营中" } else { "无数据" },
                "activeDays": r.get::<i64, _>("active_days"),
                "pointCount": r.get::<i64, _>("point_count"),
                "maxSpeed": r.get::<Option<f64>, _>("max_speed").unwrap_or(0.0),
                "averageSpeed": (r.get::<Option<f64>, _>("avg_speed").unwrap_or(0.0) * 10.0).round() / 10.0,
                // 里程需要逐点距离累计（见 /api/statistics/mileage-stats），油耗数据源未接入
                "mileage": 0,
                "duration": 0,
                "fuelConsumption": 0
            })
        })
        .collect();

    Ok(success_response(Some(json!({
        "items": items,
        "total": items.len(),
        "note": "活跃天数/速度为真实数据；里程请用 /api/statistics/mileage-stats，油耗数据源未接入"
    }))))
}

/// GET /api/reports/vehicle-operation/export — CSV 导出
#[utoipa::path(
    get,
    path = "/api/v1/reports/vehicle-operation/export",
    tag = "Reports",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn export_vehicle_operation_report(
    pool: web::Data<sqlx::PgPool>,
    query: web::Query<ExtReportQuery>,
) -> AppResult<HttpResponse> {
    let rows = sqlx::query(
        r#"SELECT v.vehicle_id, v.license_plate,
                  COUNT(DISTINCT DATE(h.timestamp)) AS active_days,
                  COUNT(h.id) AS point_count,
                  COALESCE(MAX(h.speed), 0) AS max_speed,
                  COALESCE(AVG(h.speed), 0) AS avg_speed
           FROM vehicles v
           LEFT JOIN vehicle_gps_history h
             ON h.vehicle_id = v.vehicle_id
            AND ($1::timestamptz IS NULL OR h.timestamp >= $1::timestamptz)
            AND ($2::timestamptz IS NULL OR h.timestamp <= $2::timestamptz)
           WHERE ($3::int IS NULL OR v.vehicle_id = $3)
           GROUP BY v.vehicle_id, v.license_plate
           ORDER BY point_count DESC
           LIMIT 5000"#,
    )
    .bind(&query.start_date)
    .bind(&query.end_date)
    .bind(query.vehicle_id)
    .fetch_all(pool.get_ref())
    .await
    .unwrap_or_default();

    let mut buf =
        String::from("vehicle_id,license_plate,active_days,point_count,max_speed,avg_speed\n");
    for r in &rows {
        buf.push_str(&format!(
            "{},{},{},{},{:.1},{:.1}\n",
            r.get::<i32, _>("vehicle_id"),
            r.get::<String, _>("license_plate"),
            r.get::<i64, _>("active_days"),
            r.get::<i64, _>("point_count"),
            r.get::<Option<f64>, _>("max_speed").unwrap_or(0.0),
            r.get::<Option<f64>, _>("avg_speed").unwrap_or(0.0)
        ));
    }

    Ok(HttpResponse::Ok()
        .insert_header(("Content-Type", "text/csv; charset=utf-8"))
        .insert_header((
            "Content-Disposition",
            "attachment; filename=\"vehicle_operation_report.csv\"",
        ))
        .body(buf))
}

/// GET /api/reports/file-records — 文件记录（采集链路未接入，返回空列表）
#[utoipa::path(
    get,
    path = "/api/v1/reports/file-records",
    tag = "Reports",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_file_records(
    _pool: web::Data<sqlx::PgPool>,
    _query: web::Query<ExtReportQuery>,
) -> AppResult<HttpResponse> {
    Ok(success_response(Some(empty_report(
        "文件记录采集链路尚未接入，当前返回空列表",
    ))))
}

/// GET /api/reports/file-records/export — CSV 导出（仅表头）
#[utoipa::path(
    get,
    path = "/api/v1/reports/file-records/export",
    tag = "Reports",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn export_file_records(
    _pool: web::Data<sqlx::PgPool>,
    _query: web::Query<ExtReportQuery>,
) -> AppResult<HttpResponse> {
    Ok(HttpResponse::Ok()
        .insert_header(("Content-Type", "text/csv; charset=utf-8"))
        .insert_header((
            "Content-Disposition",
            "attachment; filename=\"file_records.csv\"",
        ))
        .body("id,file_name,file_type,file_size,upload_time,upload_user,vehicle_id,description\n"))
}

/// 作业类报表统一空实现（vehicle-job/loading-job/unloading-job/transport-job/fleet-job）
#[utoipa::path(
    get,
    path = "/api/v1/reports/vehicle-job",
    tag = "Reports",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_job_report_stub() -> AppResult<HttpResponse> {
    Ok(success_response(Some(empty_report(NOT_CONNECTED))))
}

/// GET /api/reports/fuel-consumption — 油耗报表（油位数据源未接入）
#[utoipa::path(
    get,
    path = "/api/v1/reports/fuel-consumption",
    tag = "Reports",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_fuel_consumption_report(
    _pool: web::Data<sqlx::PgPool>,
    _query: web::Query<ExtReportQuery>,
) -> AppResult<HttpResponse> {
    Ok(success_response(Some(empty_report(
        "油位/加油数据源尚未接入，当前返回空列表",
    ))))
}

pub fn configure_report_extended_routes(cfg: &mut web::ServiceConfig) {
    cfg.route("/areas", web::get().to(get_areas))
        .route(
            "/reports/area-statistics",
            web::get().to(get_area_statistics),
        )
        .route("/reports/speeding", web::get().to(get_speeding_report))
        .route("/reports/overload", web::get().to(get_overload_report))
        .route(
            "/reports/vehicle-operation",
            web::get().to(get_vehicle_operation_report),
        )
        .route(
            "/reports/vehicle-operation/export",
            web::get().to(export_vehicle_operation_report),
        )
        .route("/reports/file-records", web::get().to(get_file_records))
        .route(
            "/reports/file-records/export",
            web::get().to(export_file_records),
        )
        .route(
            "/reports/fuel-consumption",
            web::get().to(get_fuel_consumption_report),
        )
        .route("/reports/vehicle-job", web::get().to(get_job_report_stub))
        .route("/reports/loading-job", web::get().to(get_job_report_stub))
        .route("/reports/unloading-job", web::get().to(get_job_report_stub))
        .route("/reports/transport-job", web::get().to(get_job_report_stub))
        .route("/reports/fleet-job", web::get().to(get_job_report_stub));
}


/// 装载作业报表（转发到 get_job_report_stub，同 handler 多契约路径）
#[utoipa::path(
    get,
    path = "/api/v1/reports/loading-job",
    tag = "Reports",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_loading_job_report() -> impl actix_web::Responder {
    get_job_report_stub().await
}


/// 卸载作业报表（转发到 get_job_report_stub，同 handler 多契约路径）
#[utoipa::path(
    get,
    path = "/api/v1/reports/unloading-job",
    tag = "Reports",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_unloading_job_report() -> impl actix_web::Responder {
    get_job_report_stub().await
}


/// 运输作业报表（转发到 get_job_report_stub，同 handler 多契约路径）
#[utoipa::path(
    get,
    path = "/api/v1/reports/transport-job",
    tag = "Reports",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_transport_job_report() -> impl actix_web::Responder {
    get_job_report_stub().await
}


/// 车队作业报表（转发到 get_job_report_stub，同 handler 多契约路径）
#[utoipa::path(
    get,
    path = "/api/v1/reports/fleet-job",
    tag = "Reports",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_fleet_job_report() -> impl actix_web::Responder {
    get_job_report_stub().await
}
