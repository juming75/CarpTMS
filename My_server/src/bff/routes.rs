//! / BFF路由层

use crate::cache::VehicleCache;
use crate::errors::error_handler::success_response_with_message;
use crate::errors::{AppError, AppResult};
use actix_web::{web, HttpMessage, HttpResponse};
use actix_web_httpauth::middleware::HttpAuthentication;
use chrono::Utc;
use serde::Deserialize;
use sqlx::Row;

/// BFF路由配置（所有写操作需要JWT认证）
pub fn configure_bff_routes(cfg: &mut web::ServiceConfig) {
    // 读操作（公开或低敏感）
    cfg.service(web::resource("/api/bff/vehicles").route(web::get().to(get_vehicles)))
        .service(web::resource("/api/bff/vehicles/{id}").route(web::get().to(get_vehicle)))
        .service(
            web::resource("/api/bff/vehicles/{id}/location")
                .route(web::get().to(get_vehicle_location)),
        )
        .service(web::resource("/api/bff/devices").route(web::get().to(get_devices)))
        .service(web::resource("/api/bff/devices/{id}").route(web::get().to(get_device)))
        .service(
            web::resource("/api/bff/reports/vehicle-summary")
                .route(web::get().to(get_vehicle_summary)),
        )
        .service(
            web::resource("/api/bff/reports/daily-statistics")
                .route(web::get().to(get_daily_statistics)),
        )
        .service(
            web::resource("/api/bff/export/{report_type}").route(web::get().to(export_report)),
        );

    // 写操作（需要JWT认证）— 复用 routes::mod.rs 中的统一验证器
    cfg.service(
        web::scope("/api/bff")
            .wrap(HttpAuthentication::with_fn(crate::routes::jwt_validator))
            .route("/vehicles", web::post().to(create_vehicle))
            .route("/vehicles/{id}", web::put().to(update_vehicle))
            .route("/vehicles/{id}", web::delete().to(delete_vehicle))
            .route("/devices", web::post().to(create_device))
            .route("/devices/{id}", web::put().to(update_device))
            .route("/devices/{id}", web::delete().to(delete_device)),
    );
}

/// 获取车辆列表
async fn get_vehicles(
    _cache: web::Data<VehicleCache>,
    pool: web::Data<sqlx::PgPool>,
) -> AppResult<HttpResponse> {
    // 从数据库获取
    let vehicles = sqlx::query(r#"SELECT * FROM vehicles ORDER BY vehicle_id DESC"#)
        .fetch_all(pool.get_ref())
        .await?;

    // 转换为可序列化的格式
    let serialized_vehicles: Vec<serde_json::Value> = vehicles
        .into_iter()
        .map(|row| {
            serde_json::json!({
                "vehicle_id": row.get::<i32, _>("vehicle_id"),
                "vehicle_name": row.get::<String, _>("vehicle_name"),
                "license_plate": row.get::<String, _>("license_plate"),
                "vehicle_type": row.get::<String, _>("vehicle_type"),
                "status": row.get::<i32, _>("status")
            })
        })
        .collect();

    Ok(success_response_with_message(
        "车辆列表获取成功",
        serialized_vehicles,
    ))
}

/// 创建车辆
#[utoipa::path(
    post,
    path = "/api/bff/vehicles",
    tag = "BFF",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn create_vehicle(
    data: web::Json<serde_json::Value>,
    pool: web::Data<sqlx::PgPool>,
) -> AppResult<HttpResponse> {
    let v = &data;
    let vehicle_name = v.get("vehicle_name").and_then(|n| n.as_str()).unwrap_or("");
    let license_plate = v
        .get("license_plate")
        .and_then(|p| p.as_str())
        .unwrap_or("");
    if vehicle_name.is_empty() || license_plate.is_empty() {
        return Err(AppError::bad_request("车辆名称和车牌号不能为空"));
    }
    let vehicle_type = v.get("vehicle_type").and_then(|t| t.as_str()).unwrap_or("");
    let terminal_no = v.get("terminal_no").and_then(|d| d.as_str());

    let row = sqlx::query(
        r#"INSERT INTO vehicles (vehicle_name, license_plate, vehicle_type, terminal_no, status, create_time)
           VALUES ($1, $2, $3, $4, 1, NOW())
           RETURNING vehicle_id, create_time"#
    )
    .bind(vehicle_name)
    .bind(license_plate)
    .bind(vehicle_type)
    .bind(terminal_no)
    .fetch_one(pool.get_ref())
    .await
    .map_err(|e| AppError::internal_error(&format!("创建车辆失败: {}", e), None))?;

    let vehicle_id: i32 = row.get(0);
    let created_at: chrono::NaiveDateTime = row.get(1);

    let response = serde_json::json!({
        "vehicle_id": vehicle_id,
        "vehicle_name": vehicle_name,
        "license_plate": license_plate,
        "vehicle_type": vehicle_type,
        "terminal_no": terminal_no,
        "created_at": created_at,
    });

    Ok(success_response_with_message("车辆创建成功", response))
}

/// 获取单个车辆
async fn get_vehicle(
    id: web::Path<String>,
    _cache: web::Data<VehicleCache>,
    pool: web::Data<sqlx::PgPool>,
) -> AppResult<HttpResponse> {
    let vehicle_id = id.into_inner();

    // 从数据库获取
    let vehicle = sqlx::query(r#"SELECT * FROM vehicles WHERE vehicle_id = $1"#)
        .bind(vehicle_id)
        .fetch_optional(pool.get_ref())
        .await?;

    match vehicle {
        Some(v) => {
            // 转换为可序列化的格式
            let serialized_vehicle = serde_json::json!({
                "vehicle_id": v.get::<i32, _>("vehicle_id"),
                "vehicle_name": v.get::<String, _>("vehicle_name"),
                "license_plate": v.get::<String, _>("license_plate"),
                "vehicle_type": v.get::<String, _>("vehicle_type"),
                "status": v.get::<i32, _>("status")
            });

            Ok(success_response_with_message(
                "车辆信息获取成功",
                serialized_vehicle,
            ))
        },
        None => Err(AppError::resource_not_found("车辆不存在")),
    }
}

/// 更新车辆
#[utoipa::path(
    put,
    path = "/api/bff/vehicles/{id}",
    tag = "BFF",
    params(("id" = String, Path, description = "ID")),
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn update_vehicle(
    id: web::Path<String>,
    data: web::Json<serde_json::Value>,
    pool: web::Data<sqlx::PgPool>,
) -> AppResult<HttpResponse> {
    let vehicle_id: i32 = id
        .into_inner()
        .parse()
        .map_err(|_| AppError::bad_request("无效的车辆ID"))?;

    let v = &data;
    let vehicle_name = v.get("vehicle_name").and_then(|n| n.as_str());
    let license_plate = v.get("license_plate").and_then(|p| p.as_str());
    let vehicle_type = v.get("vehicle_type").and_then(|t| t.as_str());
    let terminal_no = v.get("terminal_no").and_then(|d| d.as_str());
    let status = v.get("status").and_then(|s| s.as_i64());

    let result = sqlx::query(
        r#"UPDATE vehicles SET
            vehicle_name = COALESCE($1, vehicle_name),
            license_plate = COALESCE($2, license_plate),
            vehicle_type = COALESCE($3, vehicle_type),
            terminal_no = COALESCE($4, terminal_no),
            status = COALESCE($5, status),
            update_time = NOW()
           WHERE vehicle_id = $6"#,
    )
    .bind(vehicle_name)
    .bind(license_plate)
    .bind(vehicle_type)
    .bind(terminal_no)
    .bind(status.map(|s| s as i32))
    .bind(vehicle_id)
    .execute(pool.get_ref())
    .await
    .map_err(|e| AppError::internal_error(&format!("更新车辆失败: {}", e), None))?;

    if result.rows_affected() == 0 {
        return Err(AppError::resource_not_found("车辆不存在"));
    }

    let response = serde_json::json!({
        "vehicle_id": vehicle_id,
        "vehicle_name": vehicle_name,
        "license_plate": license_plate,
        "vehicle_type": vehicle_type,
        "terminal_no": terminal_no,
        "updated": true,
    });

    Ok(success_response_with_message("车辆更新成功", response))
}

/// 删除车辆
#[utoipa::path(
    delete,
    path = "/api/bff/vehicles/{id}",
    tag = "BFF",
    params(("id" = String, Path, description = "ID")),
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn delete_vehicle(
    id: web::Path<String>,
    pool: web::Data<sqlx::PgPool>,
) -> AppResult<HttpResponse> {
    let vehicle_id = id.into_inner();

    // 从数据库删除车辆
    let result = sqlx::query(r#"DELETE FROM vehicles WHERE vehicle_id = $1"#)
        .bind(vehicle_id)
        .execute(pool.get_ref())
        .await?;

    Ok(success_response_with_message(
        &format!("Vehicle deleted, {} rows affected", result.rows_affected()),
        (),
    ))
}

/// 获取车辆位置（带访问控制）
async fn get_vehicle_location(
    id: web::Path<String>,
    _cache: web::Data<VehicleCache>,
    pool: web::Data<sqlx::PgPool>,
    req: actix_web::HttpRequest,
) -> AppResult<HttpResponse> {
    let vehicle_id = id.into_inner();

    // 提取当前用户身份（使用 jwt::Claims，与 jwt_validator 注入的类型一致）
    // 提前 clone Claims 以避免 RefCell 引用跨 await 点
    let claims = req
        .extensions()
        .get::<crate::utils::jwt::Claims>()
        .ok_or_else(|| AppError::forbidden_error("未认证，请先登录".to_string()))?
        .clone();
    let is_admin = claims.role == "admin";

    // 非管理员：校验车辆归属（vehicle.group_id == user.group_id）
    if !is_admin {
        let user_group = claims.group_id;
        let owner_check = sqlx::query_scalar::<_, Option<i32>>(
            "SELECT group_id FROM vehicles WHERE vehicle_id = $1",
        )
        .bind(&vehicle_id)
        .fetch_optional(pool.get_ref())
        .await?;

        match owner_check {
            Some(Some(vehicle_group)) if vehicle_group != user_group => {
                return Err(AppError::forbidden_error("无权查看该车辆位置".to_string()));
            },
            None => {
                return Err(AppError::not_found_error(format!(
                    "Vehicle {} not found",
                    vehicle_id
                )));
            },
            _ => {}, // 归属匹配或无 group_id，允许通过
        }
    }

    // 从数据库获取最新位置
    let location = sqlx::query(
        r#"
        SELECT * FROM vehicle_locations
        WHERE vehicle_id = $1
        ORDER BY timestamp DESC
        LIMIT 1
    "#,
    )
    .bind(&vehicle_id)
    .fetch_optional(pool.get_ref())
    .await?;

    match location {
        Some(loc) => {
            let location_data = serde_json::json!({
                "vehicle_id": vehicle_id,
                "latitude": loc.get::<f64, _>("latitude"),
                "longitude": loc.get::<f64, _>("longitude"),
                "timestamp": loc.get::<chrono::DateTime<chrono::Utc>, _>("timestamp")
            });
            Ok(success_response_with_message(
                "车辆位置获取成功",
                location_data,
            ))
        },
        None => {
            let location_data = serde_json::json!({
                "vehicle_id": vehicle_id,
                "latitude": 0.0,
                "longitude": 0.0,
                "timestamp": Utc::now()
            });
            Ok(success_response_with_message(
                "暂无车辆位置数据",
                location_data,
            ))
        },
    }
}

/// 获取设备列表
async fn get_devices(pool: web::Data<sqlx::PgPool>) -> AppResult<HttpResponse> {
    let devices = sqlx::query(r#"SELECT * FROM devices ORDER BY device_id DESC"#)
        .fetch_all(pool.get_ref())
        .await?;

    // 转换为可序列化的格式
    let serialized_devices: Vec<serde_json::Value> = devices
        .into_iter()
        .map(|row| {
            serde_json::json!({
                "device_id": row.get::<i32, _>("device_id").to_string(),
                "device_name": row.get::<String, _>("device_name"),
                "device_type": row.get::<String, _>("device_type"),
                "status": row.get::<i32, _>("status")
            })
        })
        .collect();

    Ok(success_response_with_message(
        "设备列表获取成功",
        serialized_devices,
    ))
}

/// 创建设备
#[utoipa::path(
    post,
    path = "/api/bff/devices",
    tag = "BFF",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn create_device(
    data: web::Json<serde_json::Value>,
    pool: web::Data<sqlx::PgPool>,
) -> AppResult<HttpResponse> {
    let v = &data;
    let device_name = v.get("device_name").and_then(|n| n.as_str()).unwrap_or("");
    let device_type = v.get("device_type").and_then(|t| t.as_str()).unwrap_or("");
    if device_name.is_empty() {
        return Err(AppError::bad_request("设备名称不能为空"));
    }

    let row = sqlx::query(
        r#"INSERT INTO devices (device_name, device_type, status, created_at)
           VALUES ($1, $2, 1, NOW())
           RETURNING device_id, created_at"#,
    )
    .bind(device_name)
    .bind(device_type)
    .fetch_one(pool.get_ref())
    .await
    .map_err(|e| AppError::internal_error(&format!("创建设备失败: {}", e), None))?;

    let device_id: i32 = row.get(0);
    let created_at: chrono::NaiveDateTime = row.get(1);

    let response = serde_json::json!({
        "device_id": device_id,
        "device_name": device_name,
        "device_type": device_type,
        "created_at": created_at,
    });

    Ok(success_response_with_message("设备创建成功", response))
}

/// 获取单个设备
async fn get_device(
    id: web::Path<String>,
    pool: web::Data<sqlx::PgPool>,
) -> AppResult<HttpResponse> {
    let device_id = id.into_inner();

    let device = sqlx::query(r#"SELECT * FROM devices WHERE device_id = $1"#)
        .bind(device_id)
        .fetch_optional(pool.get_ref())
        .await?;

    match device {
        Some(d) => {
            // 转换为可序列化的格式
            let serialized_device = serde_json::json!({
                "device_id": d.get::<i32, _>("device_id").to_string(),
                "device_name": d.get::<String, _>("device_name"),
                "device_type": d.get::<String, _>("device_type"),
                "status": d.get::<i32, _>("status")
            });

            Ok(success_response_with_message(
                "设备信息获取成功",
                serialized_device,
            ))
        },
        None => Err(AppError::resource_not_found("设备不存在")),
    }
}

/// 更新设备
#[utoipa::path(
    put,
    path = "/api/bff/devices/{id}",
    tag = "BFF",
    params(("id" = String, Path, description = "ID")),
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn update_device(
    id: web::Path<String>,
    data: web::Json<serde_json::Value>,
    pool: web::Data<sqlx::PgPool>,
) -> AppResult<HttpResponse> {
    let device_id: i32 = id
        .into_inner()
        .parse()
        .map_err(|_| AppError::bad_request("无效的设备ID"))?;

    let v = &data;
    let device_name = v.get("device_name").and_then(|n| n.as_str());
    let device_type = v.get("device_type").and_then(|t| t.as_str());
    let status = v.get("status").and_then(|s| s.as_i64());

    let result = sqlx::query(
        r#"UPDATE devices SET
            device_name = COALESCE($1, device_name),
            device_type = COALESCE($2, device_type),
            status = COALESCE($3, status),
            updated_at = NOW()
           WHERE device_id = $4"#,
    )
    .bind(device_name)
    .bind(device_type)
    .bind(status.map(|s| s as i32))
    .bind(device_id)
    .execute(pool.get_ref())
    .await
    .map_err(|e| AppError::internal_error(&format!("更新设备失败: {}", e), None))?;

    if result.rows_affected() == 0 {
        return Err(AppError::resource_not_found("设备不存在"));
    }

    let response = serde_json::json!({
        "device_id": device_id,
        "device_name": device_name,
        "device_type": device_type,
        "updated": true,
    });

    Ok(success_response_with_message("设备更新成功", response))
}

/// 删除设备
#[utoipa::path(
    delete,
    path = "/api/bff/devices/{id}",
    tag = "BFF",
    params(("id" = String, Path, description = "ID")),
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn delete_device(
    id: web::Path<String>,
    pool: web::Data<sqlx::PgPool>,
) -> AppResult<HttpResponse> {
    let device_id = id.into_inner();

    let result = sqlx::query(r#"DELETE FROM devices WHERE device_id = $1"#)
        .bind(device_id)
        .execute(pool.get_ref())
        .await?;

    Ok(success_response_with_message(
        &format!("Device deleted, {} rows affected", result.rows_affected()),
        (),
    ))
}

/// 获取车辆汇总报告
async fn get_vehicle_summary(
    pool: web::Data<sqlx::PgPool>,
    _query: web::Query<ReportQuery>,
) -> AppResult<HttpResponse> {
    // 从数据库获取车辆统计数据
    let total_vehicles = sqlx::query_scalar::<_, i64>(r#"SELECT COUNT(*) FROM vehicles"#)
        .fetch_one(pool.get_ref())
        .await?;

    let active_vehicles =
        sqlx::query_scalar::<_, i64>(r#"SELECT COUNT(*) FROM vehicles WHERE status = 1"#)
            .fetch_one(pool.get_ref())
            .await?;

    let offline_vehicles = total_vehicles - active_vehicles;

    let summary_data = serde_json::json!({
        "total_vehicles": total_vehicles,
        "active_vehicles": active_vehicles,
        "offline_vehicles": offline_vehicles
    });

    Ok(success_response_with_message(
        "车辆汇总报告获取成功",
        summary_data,
    ))
}

/// 获取每日统计报告
async fn get_daily_statistics(
    pool: web::Data<sqlx::PgPool>,
    query: web::Query<ReportQuery>,
) -> AppResult<HttpResponse> {
    // 修复临时值被提前释放的问题
    let default_date = Utc::now().format("%Y-%m-%d").to_string();
    let date = query.start_date.as_ref().unwrap_or(&default_date);

    // 从数据库获取每日统计数据
    // 注: vehicle_locations 是 UPSERT 表（每车仅存最新一条）且无 distance 列，
    // 日里程只能基于 vehicle_gps_history 逐点 haversine 累加
    let total_distance = sqlx::query_scalar::<_, f64>(
        r#"
        WITH ordered AS (
            SELECT latitude, longitude,
                   LAG(latitude) OVER w AS prev_lat,
                   LAG(longitude) OVER w AS prev_lng
            FROM vehicle_gps_history
            WHERE timestamp >= $1::date AND timestamp < ($1::date + INTERVAL '1 day')
            WINDOW w AS (PARTITION BY vehicle_id ORDER BY timestamp)
        )
        SELECT COALESCE(SUM(
            6371.0 * 2 * ASIN(SQRT(
                POWER(SIN(RADIANS(latitude - prev_lat) / 2), 2) +
                COS(RADIANS(prev_lat)) * COS(RADIANS(latitude)) *
                POWER(SIN(RADIANS(longitude - prev_lng) / 2), 2)
            ))
        ), 0.0)
        FROM ordered
        WHERE prev_lat IS NOT NULL
    "#,
    )
    .bind(date)
    .fetch_one(pool.get_ref())
    .await?;

    let active_vehicles = sqlx::query_scalar::<_, i64>(
        r#"SELECT COUNT(DISTINCT vehicle_id) FROM vehicle_gps_history
           WHERE timestamp >= $1::date AND timestamp < ($1::date + INTERVAL '1 day')"#,
    )
    .bind(date)
    .fetch_one(pool.get_ref())
    .await?;

    let statistics_data = serde_json::json!({
        "date": date,
        "total_distance": (total_distance * 100.0).round() / 100.0,
        "active_vehicles": active_vehicles,
        // 油位数据源未接入，恒为 0
        "total_fuel": 0.0
    });

    Ok(success_response_with_message(
        "每日统计报告获取成功",
        statistics_data,
    ))
}

/// 导出报告
async fn export_report(
    report_type: web::Path<String>,
    _pool: web::Data<sqlx::PgPool>,
    query: web::Query<ReportQuery>,
) -> AppResult<HttpResponse> {
    let export_data = serde_json::json!({
        "report_type": report_type.into_inner(),
        "format": query.format.as_ref().map(|f| f.to_string()).unwrap_or("csv".to_string()),
        "status": "ready",
        "timestamp": Utc::now()
    });

    Ok(success_response_with_message("报告导出成功", export_data))
}

/// 报告查询参数
#[derive(Debug, Deserialize)]
pub struct ReportQuery {
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    pub vehicle_ids: Option<String>,
    pub format: Option<String>,
}
