use actix_web::{web, HttpResponse};
use csv::StringRecord;
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::json;
use sqlx::Row;

use crate::domain::entities::extras::ReportTemplate;
use crate::errors::{success_response, AppError, AppResult};
use crate::schemas::ReportGenerateRequest;

#[derive(Debug, Deserialize)]
pub struct ReportQuery {
    pub vehicle_id: Option<i32>,
    pub start_time: Option<String>,
    pub end_time: Option<String>,
    pub page: Option<i32>,
    pub page_size: Option<i32>,
    pub report_type: Option<String>,
}

#[utoipa::path(
    path = "/api/reports/templates",
    get,
    responses(
        (status = 200, description = "Report templates fetched successfully", body = ApiResponse<Vec<ReportTemplate>>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn get_report_templates(pool: web::Data<sqlx::PgPool>) -> AppResult<HttpResponse> {
    let templates =
        sqlx::query_as::<_, ReportTemplate>("SELECT * FROM report_templates ORDER BY id")
            .fetch_all(pool.get_ref())
            .await
            .map_err(|e| {
                AppError::db_error("Failed to fetch report templates", Some(&e.to_string()))
            })?;

    Ok(success_response(Some(templates)))
}

#[utoipa::path(
    path = "/api/reports/data",
    get,
    responses(
        (status = 200, description = "Report data fetched successfully", body = ApiResponse<PagedResponse<serde_json::Value>>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn get_report_data(
    pool: web::Data<sqlx::PgPool>,
    query: web::Query<ReportQuery>,
) -> AppResult<HttpResponse> {
    let page = query.page.unwrap_or(1);
    let page_size = query.page_size.unwrap_or(20);
    let offset = (page - 1) * page_size;

    let rows = sqlx::query(
        "SELECT v.vehicle_id, v.license_plate AS plate_number, v.vehicle_type, v.status, v.create_time \
         FROM vehicles v ORDER BY v.create_time DESC LIMIT $1 OFFSET $2",
    )
    .bind(page_size)
    .bind(offset)
    .fetch_all(pool.get_ref())
    .await
    .map_err(|e| AppError::db_error("Failed to fetch report data", Some(&e.to_string())))?;

    let items: Vec<serde_json::Value> = rows
        .iter()
        .map(|row| {
            json!({
                "vehicle_id": row.try_get::<i32, _>("vehicle_id").unwrap_or(0),
                "plate_number": row.try_get::<String, _>("plate_number").unwrap_or_default(),
                "vehicle_type": row.try_get::<String, _>("vehicle_type").unwrap_or_default(),
                "status": row.try_get::<i32, _>("status").unwrap_or(0),
            })
        })
        .collect();

    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM vehicles")
        .fetch_one(pool.get_ref())
        .await
        .map_err(|e| AppError::db_error("Failed to count vehicles", Some(&e.to_string())))?;

    let pages = if total % page_size as i64 == 0 {
        total / page_size as i64
    } else {
        total / page_size as i64 + 1
    };

    Ok(success_response(Some(json!({
        "items": items,
        "total": total,
        "page": page,
        "page_size": page_size,
        "pages": pages
    }))))
}

#[utoipa::path(
    path = "/api/reports/generate",
    post,
    request_body = ReportGenerateRequest,
    responses(
        (status = 201, description = "Report generated successfully", body = ApiResponse<serde_json::Value>),
        (status = 400, description = "Invalid request parameters", body = ApiResponse<()>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn generate_report(
    pool: web::Data<sqlx::PgPool>,
    request: web::Json<ReportGenerateRequest>,
) -> AppResult<HttpResponse> {
    let start_time = request.start_time.naive_utc().to_string();
    let end_time = request.end_time.naive_utc().to_string();

    let vehicle_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM vehicles WHERE create_time >= $1::timestamp AND create_time <= $2::timestamp",
    )
    .bind(&start_time)
    .bind(&end_time)
    .fetch_one(pool.get_ref())
    .await
    .map_err(|e| AppError::db_error("Failed to count vehicles for report", Some(&e.to_string())))?;

    let online_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM vehicles WHERE status = 1 AND create_time >= $1::timestamp AND create_time <= $2::timestamp",
    )
    .bind(&start_time)
    .bind(&end_time)
    .fetch_one(pool.get_ref())
    .await
    .map_err(|e| AppError::db_error("Failed to count online vehicles", Some(&e.to_string())))?;

    let offline_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM vehicles WHERE status = 0 AND create_time >= $1::timestamp AND create_time <= $2::timestamp",
    )
    .bind(&start_time)
    .bind(&end_time)
    .fetch_one(pool.get_ref())
    .await
    .map_err(|e| AppError::db_error("Failed to count offline vehicles", Some(&e.to_string())))?;

    let alarm_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM alerts WHERE created_at >= $1::timestamp AND created_at <= $2::timestamp",
    )
    .bind(&start_time)
    .bind(&end_time)
    .fetch_one(pool.get_ref())
    .await
    .map_err(|e| AppError::db_error("Failed to count alarms for report", Some(&e.to_string())))?;

    let alarm_processed: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM alerts WHERE status = 1 AND created_at >= $1::timestamp AND created_at <= $2::timestamp",
    )
    .bind(&start_time)
    .bind(&end_time)
    .fetch_one(pool.get_ref())
    .await
    .map_err(|e| AppError::db_error("Failed to count processed alarms", Some(&e.to_string())))?;

    let order_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM orders WHERE create_time >= $1::timestamp AND create_time <= $2::timestamp",
    )
    .bind(&start_time)
    .bind(&end_time)
    .fetch_one(pool.get_ref())
    .await
    .map_err(|e| AppError::db_error("Failed to count orders for report", Some(&e.to_string())))?;

    let total_mileage: f64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(mileage), 0) FROM vehicles WHERE mileage IS NOT NULL AND create_time >= $1::timestamp AND create_time <= $2::timestamp",
    )
    .bind(&start_time)
    .bind(&end_time)
    .fetch_one(pool.get_ref())
    .await
    .map_err(|e| AppError::db_error("Failed to sum mileage for report", Some(&e.to_string())))?;

    let avg_speed: f64 = sqlx::query_scalar(
        "SELECT COALESCE(AVG(speed), 0) FROM vehicle_locations WHERE created_at >= $1::timestamp AND created_at <= $2::timestamp",
    )
    .bind(&start_time)
    .bind(&end_time)
    .fetch_one(pool.get_ref())
    .await
    .map_err(|e| AppError::db_error("Failed to compute average speed", Some(&e.to_string())))?;

    let alarm_handling_rate = if alarm_count > 0 {
        (alarm_processed as f64 / alarm_count as f64) * 100.0
    } else {
        100.0
    };

    let online_rate = if vehicle_count > 0 {
        (online_count as f64 / vehicle_count as f64) * 100.0
    } else {
        0.0
    };

    Ok(success_response(Some(json!({
        "template_id": request.template_id,
        "start_time": start_time,
        "end_time": end_time,
        "period_type": request.period_type,
        "summary": {
            "vehicle_count": vehicle_count,
            "online_count": online_count,
            "offline_count": offline_count,
            "online_rate": (online_rate * 100.0).round() / 100.0,
            "alarm_count": alarm_count,
            "alarm_processed": alarm_processed,
            "alarm_handling_rate": (alarm_handling_rate * 100.0).round() / 100.0,
            "order_count": order_count,
            "total_mileage": (total_mileage * 100.0).round() / 100.0,
            "avg_speed": (avg_speed * 100.0).round() / 100.0,
        },
        "generated_at": chrono::Utc::now().to_rfc3339(),
    }))))
}

#[utoipa::path(
    path = "/api/reports/export",
    get,
    responses(
        (status = 200, description = "Report exported successfully", body = [u8]),
        (status = 400, description = "Invalid request parameters", body = ApiResponse<()>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn export_report(
    pool: web::Data<sqlx::PgPool>,
    query: web::Query<ReportQuery>,
) -> AppResult<HttpResponse> {
    let report_type = query.report_type.as_deref().unwrap_or("vehicle");
    let start_time = query.start_time.as_deref().unwrap_or("1970-01-01");
    let end_time = query.end_time.as_deref().unwrap_or("2100-01-01");

    match report_type {
        "vehicle" => {
            let rows = sqlx::query(
                "SELECT vehicle_id, license_plate AS plate_number, vehicle_type, status FROM vehicles ORDER BY vehicle_id LIMIT 1000",
            )
            .fetch_all(pool.get_ref())
            .await
            .map_err(|e| AppError::db_error("Failed to fetch vehicles for export", Some(&e.to_string())))?;

            let mut csv = String::from("Vehicle ID,Plate Number,Type,Status\n");
            for row in &rows {
                let vid: i32 = row.try_get("vehicle_id").unwrap_or(0);
                let plate: String = row.try_get("plate_number").unwrap_or_default();
                let vtype: String = row.try_get("vehicle_type").unwrap_or_default();
                let status: i32 = row.try_get("status").unwrap_or(0);
                csv.push_str(&format!("{},{},{},{}\n", vid, plate, vtype, status));
            }

            Ok(HttpResponse::Ok()
                .content_type("text/csv; charset=utf-8")
                .append_header((
                    "Content-Disposition",
                    "attachment; filename=vehicle_report.csv",
                ))
                .body(csv))
        },
        "alarm" => {
            let rows = sqlx::query(
                "SELECT alert_id, vehicle_id, alert_type, priority, status, created_at, processed_at \
                 FROM alerts WHERE created_at >= $1::timestamp AND created_at <= $2::timestamp \
                 ORDER BY created_at DESC LIMIT 1000",
            )
            .bind(start_time)
            .bind(end_time)
            .fetch_all(pool.get_ref())
            .await
            .map_err(|e| AppError::db_error("Failed to fetch alarms for export", Some(&e.to_string())))?;

            let mut csv = String::from(
                "Alert ID,Vehicle ID,Alert Type,Priority,Status,Created At,Processed At\n",
            );
            for row in &rows {
                let aid: i64 = row.try_get("alert_id").unwrap_or(0);
                let vid: i32 = row.try_get("vehicle_id").unwrap_or(0);
                let atype: String = row.try_get("alert_type").unwrap_or_default();
                let priority: i32 = row.try_get("priority").unwrap_or(0);
                let status: i32 = row.try_get("status").unwrap_or(0);
                let created: String = row
                    .try_get::<chrono::DateTime<chrono::Utc>, _>("created_at")
                    .map(|t| t.to_rfc3339())
                    .unwrap_or_default();
                let processed: String = row
                    .try_get::<Option<chrono::DateTime<chrono::Utc>>, _>("processed_at")
                    .map(|t| t.map(|v| v.to_rfc3339()).unwrap_or_default())
                    .unwrap_or_default();
                csv.push_str(&format!(
                    "{},{},{},{},{},{},{}\n",
                    aid, vid, atype, priority, status, created, processed
                ));
            }

            Ok(HttpResponse::Ok()
                .content_type("text/csv; charset=utf-8")
                .append_header((
                    "Content-Disposition",
                    "attachment; filename=alarm_report.csv",
                ))
                .body(csv))
        },
        "order" => {
            let rows = sqlx::query(
                "SELECT order_id, vehicle_id, customer_name, origin, destination, order_status, create_time \
                 FROM orders WHERE create_time >= $1::timestamp AND create_time <= $2::timestamp \
                 ORDER BY create_time DESC LIMIT 1000",
            )
            .bind(start_time)
            .bind(end_time)
            .fetch_all(pool.get_ref())
            .await
            .map_err(|e| AppError::db_error("Failed to fetch orders for export", Some(&e.to_string())))?;

            let mut csv = String::from(
                "Order ID,Vehicle ID,Customer,Origin,Destination,Status,Create Time\n",
            );
            for row in &rows {
                let oid: i32 = row.try_get("order_id").unwrap_or(0);
                let vid: i32 = row.try_get("vehicle_id").unwrap_or(0);
                let customer: String = row.try_get("customer_name").unwrap_or_default();
                let origin: String = row.try_get("origin").unwrap_or_default();
                let dest: String = row.try_get("destination").unwrap_or_default();
                let status: i16 = row.try_get("order_status").unwrap_or(0);
                let created: String = row
                    .try_get::<chrono::NaiveDateTime, _>("create_time")
                    .map(|t| t.to_string())
                    .unwrap_or_default();
                csv.push_str(&format!(
                    "{},{},{},{},{},{},{}\n",
                    oid, vid, customer, origin, dest, status, created
                ));
            }

            Ok(HttpResponse::Ok()
                .content_type("text/csv; charset=utf-8")
                .append_header((
                    "Content-Disposition",
                    "attachment; filename=order_report.csv",
                ))
                .body(csv))
        },
        "mileage" => {
            let rows = sqlx::query(
                "SELECT vehicle_id, license_plate AS plate_number, mileage, update_time \
                 FROM vehicles WHERE mileage IS NOT NULL ORDER BY mileage DESC NULLS LAST LIMIT 1000",
            )
            .fetch_all(pool.get_ref())
            .await
            .map_err(|e| AppError::db_error("Failed to fetch mileage for export", Some(&e.to_string())))?;

            let mut csv = String::from("Vehicle ID,Plate Number,Mileage,Update Time\n");
            for row in &rows {
                let vid: i32 = row.try_get("vehicle_id").unwrap_or(0);
                let plate: String = row.try_get("plate_number").unwrap_or_default();
                let mileage: f64 = row.try_get("mileage").unwrap_or(0.0);
                let updated: String = row
                    .try_get::<chrono::NaiveDateTime, _>("update_time")
                    .map(|t| t.to_string())
                    .unwrap_or_default();
                csv.push_str(&format!("{},{},{},{}\n", vid, plate, mileage, updated));
            }

            Ok(HttpResponse::Ok()
                .content_type("text/csv; charset=utf-8")
                .append_header((
                    "Content-Disposition",
                    "attachment; filename=mileage_report.csv",
                ))
                .body(csv))
        },
        _ => Err(AppError::validation_error(
            &format!("Unsupported report type: {}", report_type),
            Some("Supported types: vehicle, alarm, order, mileage"),
        )),
    }
}

#[utoipa::path(
    path = "/api/reports/vehicle-history",
    get,
    responses(
        (status = 200, description = "Vehicle history fetched successfully", body = ApiResponse<Vec<serde_json::Value>>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn get_vehicle_history(
    pool: web::Data<sqlx::PgPool>,
    query: web::Query<ReportQuery>,
) -> AppResult<HttpResponse> {
    let vehicle_id = query.vehicle_id.unwrap_or(0);
    let start_time = query.start_time.as_deref().unwrap_or("1970-01-01");
    let end_time = query.end_time.as_deref().unwrap_or("2100-01-01");

    let rows = sqlx::query(
        "SELECT location_id, vehicle_id, latitude, longitude, speed, heading, create_time \
         FROM vehicle_locations \
         WHERE vehicle_id = $1 AND create_time >= $2::timestamp AND create_time <= $3::timestamp \
         ORDER BY create_time DESC LIMIT 500",
    )
    .bind(vehicle_id)
    .bind(start_time)
    .bind(end_time)
    .fetch_all(pool.get_ref())
    .await
    .map_err(|e| AppError::db_error("Failed to fetch vehicle history", Some(&e.to_string())))?;

    let items: Vec<serde_json::Value> = rows
        .iter()
        .map(|row| {
            json!({
                "location_id": row.try_get::<i32, _>("location_id").unwrap_or(0),
                "vehicle_id": row.try_get::<i32, _>("vehicle_id").unwrap_or(0),
                "latitude": row.try_get::<f64, _>("latitude").unwrap_or(0.0),
                "longitude": row.try_get::<f64, _>("longitude").unwrap_or(0.0),
                "speed": row.try_get::<f64, _>("speed").unwrap_or(0.0),
                "heading": row.try_get::<f64, _>("heading").unwrap_or(0.0),
                "create_time": row.try_get::<chrono::NaiveDateTime, _>("create_time").map(|t| t.to_string()).unwrap_or_default(),
            })
        })
        .collect();

    Ok(success_response(Some(
        json!({ "items": items, "total": items.len() }),
    )))
}

#[utoipa::path(
    path = "/api/reports/speed-filter",
    get,
    responses(
        (status = 200, description = "Speed filter data fetched successfully", body = ApiResponse<PagedResponse<serde_json::Value>>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn get_speed_filter(
    pool: web::Data<sqlx::PgPool>,
    query: web::Query<ReportQuery>,
) -> AppResult<HttpResponse> {
    let start_time = query.start_time.as_deref().unwrap_or("1970-01-01");
    let end_time = query.end_time.as_deref().unwrap_or("2100-01-01");
    let page = query.page.unwrap_or(1);
    let page_size = query.page_size.unwrap_or(20);
    let offset = (page - 1) * page_size;

    let rows = sqlx::query(
        "SELECT vl.vehicle_id, v.license_plate AS plate_number, vl.speed, vl.latitude, vl.longitude, vl.create_time \
         FROM vehicle_locations vl JOIN vehicles v ON vl.vehicle_id = v.vehicle_id \
         WHERE vl.speed > 80 AND vl.create_time >= $1::timestamp AND vl.create_time <= $2::timestamp \
         ORDER BY vl.speed DESC LIMIT $3 OFFSET $4",
    )
    .bind(start_time)
    .bind(end_time)
    .bind(page_size)
    .bind(offset)
    .fetch_all(pool.get_ref())
    .await
    .map_err(|e| AppError::db_error("Failed to fetch speed filter data", Some(&e.to_string())))?;

    let items: Vec<serde_json::Value> = rows
        .iter()
        .map(|row| {
            json!({
                "vehicle_id": row.try_get::<i32, _>("vehicle_id").unwrap_or(0),
                "plate_number": row.try_get::<String, _>("plate_number").unwrap_or_default(),
                "speed": row.try_get::<f64, _>("speed").unwrap_or(0.0),
                "latitude": row.try_get::<f64, _>("latitude").unwrap_or(0.0),
                "longitude": row.try_get::<f64, _>("longitude").unwrap_or(0.0),
                "create_time": row.try_get::<chrono::NaiveDateTime, _>("create_time").map(|t| t.to_string()).unwrap_or_default(),
            })
        })
        .collect();

    let total: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM vehicle_locations WHERE speed > 80 AND created_at >= $1::timestamp AND created_at <= $2::timestamp",
    )
    .bind(start_time)
    .bind(end_time)
    .fetch_one(pool.get_ref())
    .await
    .map_err(|e| AppError::db_error("Failed to count speed filter records", Some(&e.to_string())))?;

    let pages = if total % page_size as i64 == 0 {
        total / page_size as i64
    } else {
        total / page_size as i64 + 1
    };

    Ok(success_response(Some(
        json!({ "items": items, "total": total, "page": page, "page_size": page_size, "pages": pages }),
    )))
}

#[utoipa::path(
    path = "/api/reports/parking-stats",
    get,
    responses(
        (status = 200, description = "Parking stats fetched successfully", body = ApiResponse<PagedResponse<serde_json::Value>>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn get_parking_stats(
    pool: web::Data<sqlx::PgPool>,
    query: web::Query<ReportQuery>,
) -> AppResult<HttpResponse> {
    let page = query.page.unwrap_or(1);
    let page_size = query.page_size.unwrap_or(20);
    let offset = (page - 1) * page_size;

    let rows = sqlx::query(
        "SELECT v.vehicle_id, v.license_plate AS plate_number, v.status, v.update_time \
         FROM vehicles v WHERE v.status = 0 ORDER BY v.update_time DESC LIMIT $1 OFFSET $2",
    )
    .bind(page_size)
    .bind(offset)
    .fetch_all(pool.get_ref())
    .await
    .map_err(|e| AppError::db_error("Failed to fetch parking stats", Some(&e.to_string())))?;

    let items: Vec<serde_json::Value> = rows.iter().map(|row| {
        json!({
            "vehicle_id": row.try_get::<i32, _>("vehicle_id").unwrap_or(0),
            "plate_number": row.try_get::<String, _>("plate_number").unwrap_or_default(),
            "status": row.try_get::<i32, _>("status").unwrap_or(0),
            "update_time": row.try_get::<chrono::NaiveDateTime, _>("update_time").map(|t| t.to_string()).unwrap_or_default(),
        })
    }).collect();

    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM vehicles WHERE status = 0")
        .fetch_one(pool.get_ref())
        .await
        .map_err(|e| AppError::db_error("Failed to count parked vehicles", Some(&e.to_string())))?;
    let pages = if total % page_size as i64 == 0 {
        total / page_size as i64
    } else {
        total / page_size as i64 + 1
    };

    Ok(success_response(Some(
        json!({ "items": items, "total": total, "page": page, "page_size": page_size, "pages": pages }),
    )))
}

#[utoipa::path(
    path = "/api/reports/online-stats",
    get,
    responses(
        (status = 200, description = "Online stats fetched successfully", body = ApiResponse<PagedResponse<serde_json::Value>>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn get_online_stats(
    pool: web::Data<sqlx::PgPool>,
    query: web::Query<ReportQuery>,
) -> AppResult<HttpResponse> {
    let page = query.page.unwrap_or(1);
    let page_size = query.page_size.unwrap_or(20);
    let offset = (page - 1) * page_size;

    // 在线口径统一: GPS 心跳新鲜度 < ONLINE_THRESHOLD_SECS (见 domain::iot::online_status)
    // 整数字段 status 语义是"启用"，IoT 链路不维护它，不能作在线依据
    let rows = sqlx::query(
        "SELECT v.vehicle_id, v.license_plate AS plate_number, v.status, v.update_time \
         FROM vehicles v WHERE v.status = 1 \
         AND v.last_gps_time > NOW() - INTERVAL '60 seconds' \
         ORDER BY v.update_time DESC LIMIT $1 OFFSET $2",
    )
    .bind(page_size)
    .bind(offset)
    .fetch_all(pool.get_ref())
    .await
    .map_err(|e| AppError::db_error("Failed to fetch online stats", Some(&e.to_string())))?;

    let items: Vec<serde_json::Value> = rows.iter().map(|row| {
        json!({
            "vehicle_id": row.try_get::<i32, _>("vehicle_id").unwrap_or(0),
            "plate_number": row.try_get::<String, _>("plate_number").unwrap_or_default(),
            "status": row.try_get::<i32, _>("status").unwrap_or(0),
            "update_time": row.try_get::<chrono::NaiveDateTime, _>("update_time").map(|t| t.to_string()).unwrap_or_default(),
        })
    }).collect();

    let total: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM vehicles WHERE status = 1 AND last_gps_time > NOW() - INTERVAL '60 seconds'",
    )
        .fetch_one(pool.get_ref())
        .await
        .map_err(|e| AppError::db_error("Failed to count online vehicles", Some(&e.to_string())))?;
    let pages = if total % page_size as i64 == 0 {
        total / page_size as i64
    } else {
        total / page_size as i64 + 1
    };

    Ok(success_response(Some(
        json!({ "items": items, "total": total, "page": page, "page_size": page_size, "pages": pages }),
    )))
}

#[utoipa::path(
    path = "/api/reports/mileage-stats",
    get,
    responses(
        (status = 200, description = "Mileage stats fetched successfully", body = ApiResponse<PagedResponse<serde_json::Value>>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn get_mileage_stats(
    pool: web::Data<sqlx::PgPool>,
    query: web::Query<ReportQuery>,
) -> AppResult<HttpResponse> {
    let page = query.page.unwrap_or(1);
    let page_size = query.page_size.unwrap_or(20);
    let offset = (page - 1) * page_size;

    let rows = sqlx::query(
        "SELECT v.vehicle_id, v.license_plate AS plate_number, v.mileage, v.update_time \
         FROM vehicles v WHERE v.mileage IS NOT NULL ORDER BY v.mileage DESC NULLS LAST LIMIT $1 OFFSET $2",
    )
    .bind(page_size)
    .bind(offset)
    .fetch_all(pool.get_ref())
    .await
    .map_err(|e| AppError::db_error("Failed to fetch mileage stats", Some(&e.to_string())))?;

    let items: Vec<serde_json::Value> = rows.iter().map(|row| {
        json!({
            "vehicle_id": row.try_get::<i32, _>("vehicle_id").unwrap_or(0),
            "plate_number": row.try_get::<String, _>("plate_number").unwrap_or_default(),
            "mileage": row.try_get::<f64, _>("mileage").unwrap_or(0.0),
            "update_time": row.try_get::<chrono::NaiveDateTime, _>("update_time").map(|t| t.to_string()).unwrap_or_default(),
        })
    }).collect();

    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM vehicles WHERE mileage IS NOT NULL")
        .fetch_one(pool.get_ref())
        .await
        .map_err(|e| {
            AppError::db_error(
                "Failed to count vehicles with mileage",
                Some(&e.to_string()),
            )
        })?;
    let pages = if total % page_size as i64 == 0 {
        total / page_size as i64
    } else {
        total / page_size as i64 + 1
    };

    Ok(success_response(Some(
        json!({ "items": items, "total": total, "page": page, "page_size": page_size, "pages": pages }),
    )))
}

#[utoipa::path(
    path = "/api/reports/status-query",
    get,
    responses(
        (status = 200, description = "Status query data fetched successfully", body = ApiResponse<PagedResponse<serde_json::Value>>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn get_status_query(
    pool: web::Data<sqlx::PgPool>,
    query: web::Query<ReportQuery>,
) -> AppResult<HttpResponse> {
    let page = query.page.unwrap_or(1);
    let page_size = query.page_size.unwrap_or(20);
    let offset = (page - 1) * page_size;

    let rows = sqlx::query(
        "SELECT vehicle_id, license_plate AS plate_number, vehicle_type, status, create_time FROM vehicles ORDER BY vehicle_id LIMIT $1 OFFSET $2",
    )
    .bind(page_size)
    .bind(offset)
    .fetch_all(pool.get_ref())
    .await
    .map_err(|e| AppError::db_error("Failed to fetch status query data", Some(&e.to_string())))?;

    let items: Vec<serde_json::Value> = rows.iter().map(|row| {
        json!({
            "vehicle_id": row.try_get::<i32, _>("vehicle_id").unwrap_or(0),
            "plate_number": row.try_get::<String, _>("plate_number").unwrap_or_default(),
            "vehicle_type": row.try_get::<String, _>("vehicle_type").unwrap_or_default(),
            "status": row.try_get::<i32, _>("status").unwrap_or(0),
            "create_time": row.try_get::<chrono::NaiveDateTime, _>("create_time").map(|t| t.to_string()).unwrap_or_default(),
        })
    }).collect();

    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM vehicles")
        .fetch_one(pool.get_ref())
        .await
        .map_err(|e| {
            AppError::db_error(
                "Failed to count vehicles for status query",
                Some(&e.to_string()),
            )
        })?;
    let pages = if total % page_size as i64 == 0 {
        total / page_size as i64
    } else {
        total / page_size as i64 + 1
    };

    Ok(success_response(Some(
        json!({ "items": items, "total": total, "page": page, "page_size": page_size, "pages": pages }),
    )))
}

#[utoipa::path(
    path = "/api/reports/alarm-records",
    get,
    responses(
        (status = 200, description = "Alarm records fetched successfully", body = ApiResponse<PagedResponse<serde_json::Value>>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn get_alarm_records(
    pool: web::Data<sqlx::PgPool>,
    query: web::Query<ReportQuery>,
) -> AppResult<HttpResponse> {
    let page = query.page.unwrap_or(1);
    let page_size = query.page_size.unwrap_or(20);
    let offset = (page - 1) * page_size;
    let start_time = query.start_time.as_deref().unwrap_or("1970-01-01");
    let end_time = query.end_time.as_deref().unwrap_or("2100-01-01");

    let rows = sqlx::query(
        "SELECT id, vehicle_id, alarm_type, severity, description, status, create_time \
         FROM alarms \
         WHERE create_time >= $1::timestamp AND create_time <= $2::timestamp \
         ORDER BY create_time DESC LIMIT $3 OFFSET $4",
    )
    .bind(start_time)
    .bind(end_time)
    .bind(page_size)
    .bind(offset)
    .fetch_all(pool.get_ref())
    .await
    .map_err(|e| AppError::db_error("Failed to fetch alarm records", Some(&e.to_string())))?;

    let items: Vec<serde_json::Value> = rows.iter().map(|row| {
        json!({
            "id": row.try_get::<i32, _>("id").unwrap_or(0),
            "vehicle_id": row.try_get::<i32, _>("vehicle_id").unwrap_or(0),
            "alarm_type": row.try_get::<String, _>("alarm_type").unwrap_or_default(),
            "severity": row.try_get::<String, _>("severity").unwrap_or_default(),
            "description": row.try_get::<String, _>("description").unwrap_or_default(),
            "status": row.try_get::<String, _>("status").unwrap_or_default(),
            "create_time": row.try_get::<chrono::NaiveDateTime, _>("create_time").map(|t| t.to_string()).unwrap_or_default(),
        })
    }).collect();

    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM alarms")
        .fetch_one(pool.get_ref())
        .await
        .map_err(|e| AppError::db_error("Failed to count alarm records", Some(&e.to_string())))?;
    let pages = if total % page_size as i64 == 0 {
        total / page_size as i64
    } else {
        total / page_size as i64 + 1
    };

    Ok(success_response(Some(
        json!({ "items": items, "total": total, "page": page, "page_size": page_size, "pages": pages }),
    )))
}

#[utoipa::path(
    path = "/api/reports/vehicle-info",
    get,
    responses(
        (status = 200, description = "Vehicle info fetched successfully", body = ApiResponse<PagedResponse<serde_json::Value>>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn get_vehicle_info(
    pool: web::Data<sqlx::PgPool>,
    query: web::Query<ReportQuery>,
) -> AppResult<HttpResponse> {
    get_status_query(pool, query).await
}

#[utoipa::path(
    path = "/api/reports/daily-event-report",
    get,
    responses(
        (status = 200, description = "Daily event report fetched successfully", body = ApiResponse<PagedResponse<serde_json::Value>>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn get_daily_event_report(
    pool: web::Data<sqlx::PgPool>,
    query: web::Query<ReportQuery>,
) -> AppResult<HttpResponse> {
    let start_time = query.start_time.as_deref().unwrap_or("1970-01-01");
    let end_time = query.end_time.as_deref().unwrap_or("2100-01-01");

    let vehicle_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM vehicles")
        .fetch_one(pool.get_ref())
        .await
        .map_err(|e| {
            AppError::db_error(
                "Failed to count vehicles for daily report",
                Some(&e.to_string()),
            )
        })?;
    // 在线口径统一: GPS 心跳新鲜度 < ONLINE_THRESHOLD_SECS (见 domain::iot::online_status)
    let online_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM vehicles WHERE status = 1 AND last_gps_time > NOW() - INTERVAL '60 seconds'",
    )
        .fetch_one(pool.get_ref())
        .await
        .map_err(|e| {
            AppError::db_error(
                "Failed to count online vehicles for daily report",
                Some(&e.to_string()),
            )
        })?;
    let alarm_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM alarms WHERE create_time >= $1::timestamp AND create_time <= $2::timestamp",
    )
    .bind(start_time).bind(end_time)
    .fetch_one(pool.get_ref()).await.map_err(|e| AppError::db_error("Failed to count alarms for daily report", Some(&e.to_string())))?;
    let order_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM orders WHERE create_time >= $1::timestamp AND create_time <= $2::timestamp",
    )
    .bind(start_time).bind(end_time)
    .fetch_one(pool.get_ref()).await.map_err(|e| AppError::db_error("Failed to count orders for daily report", Some(&e.to_string())))?;

    Ok(success_response(Some(json!({
        "items": [{
            "date": start_time,
            "total_vehicles": vehicle_count,
            "online_vehicles": online_count,
            "alarm_count": alarm_count,
            "order_count": order_count,
        }],
        "total": 1,
        "page": 1,
        "page_size": 20,
        "pages": 1,
    }))))
}

#[utoipa::path(
    path = "/api/reports/track-playback",
    get,
    responses(
        (status = 200, description = "Track playback data fetched successfully", body = ApiResponse<PagedResponse<serde_json::Value>>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn get_track_playback(
    pool: web::Data<sqlx::PgPool>,
    query: web::Query<ReportQuery>,
) -> AppResult<HttpResponse> {
    get_vehicle_history(pool, query).await
}

#[utoipa::path(
    path = "/api/reports/import",
    post,
    responses(
        (status = 200, description = "Report imported successfully", body = ApiResponse<serde_json::Value>),
        (status = 400, description = "Invalid file format", body = ApiResponse<()>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn import_report(
    pool: web::Data<sqlx::PgPool>,
    mut payload: web::Payload,
) -> AppResult<HttpResponse> {
    let mut body = String::new();
    while let Some(chunk) = payload.next().await {
        let chunk = chunk.map_err(|e| {
            AppError::validation_error("Failed to read request body", Some(&e.to_string()))
        })?;
        body.push_str(&String::from_utf8_lossy(&chunk));
    }

    let mut reader = csv::ReaderBuilder::new()
        .has_headers(true)
        .from_reader(body.as_bytes());

    let headers = reader.headers().map_err(|e| {
        AppError::validation_error("Failed to read CSV headers", Some(&e.to_string()))
    })?;
    let header_names: Vec<String> = headers.iter().map(|h| h.to_string()).collect();

    let mut imported_count = 0;
    let mut errors = Vec::new();

    for (row_num, result) in reader.records().enumerate() {
        let record = result.map_err(|e| {
            AppError::validation_error(
                &format!("Failed to read row {}", row_num + 2),
                Some(&e.to_string()),
            )
        })?;

        match import_report_record(pool.get_ref(), &record, &header_names).await {
            Ok(_) => imported_count += 1,
            Err(e) => errors.push(format!("Row {}: {}", row_num + 2, e)),
        }
    }

    Ok(success_response(Some(json!({
        "imported_count": imported_count,
        "error_count": errors.len(),
        "errors": errors,
    }))))
}

async fn import_report_record(
    pool: &sqlx::PgPool,
    record: &StringRecord,
    headers: &[String],
) -> Result<(), String> {
    let get_value = |name: &str| -> Option<String> {
        headers
            .iter()
            .position(|h| h.eq_ignore_ascii_case(name))
            .and_then(|i| record.get(i))
            .map(|s| s.trim().to_string())
    };

    let license_plate = get_value("license_plate")
        .or_else(|| get_value("plate_number"))
        .or_else(|| get_value("车牌号"))
        .ok_or_else(|| "车牌号不能为空".to_string())?;

    let vehicle_id = match get_value("vehicle_id").or_else(|| get_value("车辆ID")) {
        Some(v) => v.parse::<i32>().ok(),
        None => None,
    };

    let device_id = get_value("device_id")
        .or_else(|| get_value("设备ID"))
        .unwrap_or_default();
    let weighing_time_str = get_value("time")
        .or_else(|| get_value("装货时间"))
        .or_else(|| get_value("collectionPointDate"))
        .or_else(|| get_value("weighing_time"));

    let weighing_time = match weighing_time_str {
        Some(t) => chrono::NaiveDateTime::parse_from_str(&t, "%Y-%m-%d %H:%M:%S")
            .or_else(|_| chrono::NaiveDateTime::parse_from_str(&t, "%Y/%m/%d %H:%M:%S"))
            .or_else(|_| {
                chrono::NaiveDate::parse_from_str(&t, "%Y-%m-%d")
                    .map(|d| d.and_hms_opt(0, 0, 0).expect("0:0:0 is a valid time"))
            })
            .unwrap_or_else(|_| chrono::Local::now().naive_local()),
        None => chrono::Local::now().naive_local(),
    };

    let net_weight = get_value("weight")
        .or_else(|| get_value("装货重量"))
        .or_else(|| get_value("netWeight"))
        .and_then(|w| w.parse::<f64>().ok())
        .unwrap_or(0.0);

    let gross_weight = get_value("gross_weight")
        .or_else(|| get_value("毛重"))
        .and_then(|w| w.parse::<f64>().ok())
        .unwrap_or(net_weight);

    let tare_weight = get_value("tare_weight")
        .or_else(|| get_value("皮重"))
        .and_then(|w| w.parse::<f64>().ok());

    let vid = match vehicle_id {
        Some(id) => id,
        None => {
            let existing_vehicle: Option<i32> =
                sqlx::query_scalar("SELECT vehicle_id FROM vehicles WHERE license_plate = $1")
                    .bind(&license_plate)
                    .fetch_optional(pool)
                    .await
                    .map_err(|e| format!("查询车辆失败: {}", e))?;

            existing_vehicle.ok_or_else(|| format!("车辆 {} 不存在", license_plate))?
        },
    };

    sqlx::query!(
        "INSERT INTO weighing_data (vehicle_id, device_id, weighing_time, gross_weight, tare_weight, net_weight, status)
         VALUES ($1, $2, $3, $4, $5, $6, 1) ON CONFLICT DO NOTHING",
        vid,
        device_id,
        weighing_time,
        gross_weight,
        tare_weight,
        net_weight,
    )
    .execute(pool)
    .await
    .map_err(|e| format!("插入数据库失败: {}", e))?;

    Ok(())
}

pub fn configure_report_routes(cfg: &mut web::ServiceConfig) {
    cfg.route("/reports/templates", web::get().to(get_report_templates))
        .route("/reports/data", web::get().to(get_report_data))
        .route("/reports/generate", web::post().to(generate_report))
        .route("/reports/export", web::get().to(export_report))
        .route("/reports/import", web::post().to(import_report))
        .route(
            "/reports/vehicle-history",
            web::get().to(get_vehicle_history),
        )
        .route("/reports/speed-filter", web::get().to(get_speed_filter))
        .route("/reports/parking-stats", web::get().to(get_parking_stats))
        .route("/reports/online-stats", web::get().to(get_online_stats))
        .route("/reports/mileage-stats", web::get().to(get_mileage_stats))
        .route("/reports/status-query", web::get().to(get_status_query))
        .route("/reports/alarm-records", web::get().to(get_alarm_records))
        .route("/reports/vehicle-info", web::get().to(get_vehicle_info))
        .route(
            "/reports/daily-event-report",
            web::get().to(get_daily_event_report),
        )
        .route("/reports/track-playback", web::get().to(get_track_playback));
}
