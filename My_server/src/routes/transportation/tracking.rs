//! / 轨迹跟踪与回放路由模块
//! 提供 tracking.vue 页面所需的全部 7 个 API 端点
//!
//! 数据来源：全部从真实数据库表查询，无 mock 回退

use actix_web::{web, web::ServiceConfig, HttpResponse};
use serde::{Deserialize, Serialize};
use sqlx::Row;

// ============================================================
// 通用查询参数
// ============================================================

#[derive(Deserialize)]
pub struct DateVehicleQuery {
    date: Option<String>,
    #[serde(alias = "vehicleId", alias = "vehicle_id")]
    vehicle_id: Option<i32>,
}

#[derive(Deserialize)]
pub struct DateRangeQuery {
    #[serde(rename = "dateRange")]
    date_range: Option<String>,
    #[serde(alias = "vehicleId", alias = "vehicle_id")]
    vehicle_id: Option<i32>,
    #[serde(alias = "plateNumber", alias = "plate_number")]
    plate_number: Option<String>,
}

#[derive(Deserialize)]
pub struct PlaybackQuery {
    #[serde(alias = "vehicleId", alias = "vehicle_id")]
    vehicle_id: Option<i32>,
    #[serde(alias = "plateNumber", alias = "plate_number")]
    plate_number: Option<String>,
    /// 回放起始时间（ISO 8601格式，如 2024-01-15T08:00:00）
    #[serde(alias = "startTime", alias = "start_time")]
    start_time: Option<String>,
    /// 回放结束时间（ISO 8601格式，如 2024-01-15T18:00:00）
    #[serde(alias = "endTime", alias = "end_time")]
    end_time: Option<String>,
}

// ============================================================
// 1. 载重分析 /api/tracking/load-analysis
// ============================================================

#[derive(Serialize)]
struct LoadAnalysisPoint {
    time: String,
    weight: f64,
    status: String, // loading/unloading/transporting/idle
}

#[utoipa::path(
    get,
    path = "/api/tracking/load-analysis",
    tag = "Tracking",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_load_analysis(
    pool: web::Data<sqlx::PgPool>,
    query: web::Query<DateVehicleQuery>,
) -> HttpResponse {
    let vid = query.vehicle_id.unwrap_or(0);
    let date = query.date.as_deref().unwrap_or("");
    let now = chrono::Local::now();
    let query_date = if !date.is_empty() {
        date.to_string()
    } else {
        now.format("%Y-%m-%d").to_string()
    };

    // [v2 链路贯通] 优先查询 weighing_data 表获取真实称重数据
    if vid > 0 {
        if let Ok(rows) = sqlx::query(
            "SELECT EXTRACT(HOUR FROM weighing_time)::int as h,
                    AVG(net_weight)::float8 as avg_weight,
                    COUNT(*)::bigint as cnt
             FROM weighing_data
             WHERE vehicle_id = $1 AND DATE(weighing_time) = $2::date
             GROUP BY h
             ORDER BY h",
        )
        .bind(vid)
        .bind(&query_date)
        .fetch_all(pool.get_ref())
        .await
        {
            if !rows.is_empty() {
                let mut hour_map: std::collections::HashMap<i32, (f64, i64)> =
                    std::collections::HashMap::new();
                for r in &rows {
                    let h: i32 = r.get("h");
                    let w: f64 = r.get("avg_weight");
                    let c: i64 = r.get("cnt");
                    hour_map.insert(h, (w, c));
                }

                let base_date = format!("{}T", query_date);
                let data: Vec<LoadAnalysisPoint> = (0..24)
                    .map(|hour| {
                        if let Some(&(w, _c)) = hour_map.get(&hour) {
                            let status = if w > 7000.0 {
                                "transporting"
                            } else if w > 500.0 {
                                "loading"
                            } else if hour >= 17 {
                                "idle"
                            } else {
                                "unloading"
                            };
                            LoadAnalysisPoint {
                                time: format!("{}{:02}:00:00", base_date, hour),
                                weight: (w * 10.0).round() / 10.0,
                                status: status.to_string(),
                            }
                        } else {
                            LoadAnalysisPoint {
                                time: format!("{}{:02}:00:00", base_date, hour),
                                weight: 0.0,
                                status: "idle".to_string(),
                            }
                        }
                    })
                    .collect();
                return ok_data(data);
            }
        }
    }

    // 无真实数据：返回空（不生成 mock）
    ok_data(Vec::<LoadAnalysisPoint>::new())
}

// ============================================================
// 2. 装卸位置 /api/tracking/loading-positions
// ============================================================

#[derive(Serialize)]
struct LoadingPosition {
    id: i32,
    vehicle_name: String,
    location: String,
    latitude: f64,
    longitude: f64,
    load_weight: f64,
    unload_weight: f64,
    operation_type: String, // load/unload
    time: String,
    operator: Option<String>,
}

#[utoipa::path(
    get,
    path = "/api/tracking/loading-positions",
    tag = "Tracking",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_loading_positions(
    pool: web::Data<sqlx::PgPool>,
    query: web::Query<DateRangeQuery>,
) -> HttpResponse {
    let vid = query.vehicle_id.unwrap_or(0);

    // 从 weighing_data 表查询装卸记录，关联车辆表和最近 GPS 位置
    let rows = if vid > 0 {
        sqlx::query(
            "SELECT w.id, COALESCE(v.license_plate, '未知') as plate,
                    COALESCE(v.vehicle_name, '未知') as vname,
                    w.net_weight, w.gross_weight, w.weighing_time,
                    COALESCE(w.operator, '') as op,
                    COALESCE(gh.latitude, 0.0) as lat,
                    COALESCE(gh.longitude, 0.0) as lng
             FROM weighing_data w
             LEFT JOIN vehicles v ON w.vehicle_id = v.vehicle_id
             LEFT JOIN LATERAL (
                 SELECT latitude, longitude FROM vehicle_gps_history
                 WHERE vehicle_id = w.vehicle_id
                   AND timestamp <= w.weighing_time
                 ORDER BY timestamp DESC LIMIT 1
             ) gh ON true
             WHERE w.vehicle_id = $1
             ORDER BY w.weighing_time DESC
             LIMIT 100",
        )
        .bind(vid)
        .fetch_all(pool.get_ref())
        .await
    } else {
        sqlx::query(
            "SELECT w.id, COALESCE(v.license_plate, '未知') as plate,
                    COALESCE(v.vehicle_name, '未知') as vname,
                    w.net_weight, w.gross_weight, w.weighing_time,
                    COALESCE(w.operator, '') as op,
                    COALESCE(gh.latitude, 0.0) as lat,
                    COALESCE(gh.longitude, 0.0) as lng
             FROM weighing_data w
             LEFT JOIN vehicles v ON w.vehicle_id = v.vehicle_id
             LEFT JOIN LATERAL (
                 SELECT latitude, longitude FROM vehicle_gps_history
                 WHERE vehicle_id = w.vehicle_id
                   AND timestamp <= w.weighing_time
                 ORDER BY timestamp DESC LIMIT 1
             ) gh ON true
             ORDER BY w.weighing_time DESC
             LIMIT 100",
        )
        .fetch_all(pool.get_ref())
        .await
    };

    let data: Vec<LoadingPosition> = match rows {
        Ok(rows) => rows
            .iter()
            .map(|r| {
                let net: f64 = r.get("net_weight");
                let gross: f64 = r.get("gross_weight");
                let plate: String = r.get("plate");
                let lat: f64 = r.get("lat");
                let lng: f64 = r.get("lng");
                let wt_str: String = r
                    .get::<chrono::NaiveDateTime, _>("weighing_time")
                    .format("%Y-%m-%dT%H:%M:%S")
                    .to_string();
                let op: String = r.get("op");
                LoadingPosition {
                    id: r.get("id"),
                    vehicle_name: plate,
                    location: if lat != 0.0 {
                        format!("({:.4},{:.4})", lat, lng)
                    } else {
                        String::new()
                    },
                    latitude: lat,
                    longitude: lng,
                    load_weight: if net > 0.0 { gross } else { 0.0 },
                    unload_weight: if net > 0.0 { 0.0 } else { gross },
                    operation_type: if net > 0.0 {
                        "load".into()
                    } else {
                        "unload".into()
                    },
                    time: wt_str,
                    operator: if op.is_empty() { None } else { Some(op) },
                }
            })
            .collect(),
        Err(e) => {
            tracing::warn!("[TRACKING] 查询装卸位置失败: {:?}", e);
            Vec::new()
        },
    };

    ok_data(data)
}

// ============================================================
// 3. 装卸趟次 /api/tracking/loading-trips
// ============================================================

#[derive(Serialize)]
struct LoadingTrip {
    trip_id: i32,
    vehicle_name: String,
    cargo_name: String,
    load_location: String,
    unload_location: String,
    load_time: String,
    unload_time: String,
    weight: f64,
    distance_km: f64,
    duration_min: i32,
    status: String, // completed/in_progress/planned
}

#[utoipa::path(
    get,
    path = "/api/tracking/loading-trips",
    tag = "Tracking",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_loading_trips(
    pool: web::Data<sqlx::PgPool>,
    query: web::Query<DateRangeQuery>,
) -> HttpResponse {
    let vid = query.vehicle_id.unwrap_or(0);

    // 从 orders 表查询装卸趟次
    let sql = format!(
        "SELECT o.order_id, o.order_no,
                COALESCE(v.license_plate, '') as plate,
                COALESCE(o.cargo_type, '') as cargo_type,
                COALESCE(o.origin, '') as origin,
                COALESCE(o.destination, '') as destination,
                COALESCE(o.departure_time::text, '') as load_time,
                COALESCE(o.arrival_time::text, '') as unload_time,
                o.cargo_weight,
                o.order_status
         FROM orders o
         LEFT JOIN vehicles v ON o.vehicle_id = v.vehicle_id
         WHERE {}o.order_status IN (1,2,3,4)
         ORDER BY o.departure_time DESC NULLS LAST
         LIMIT 50",
        if vid > 0 {
            "o.vehicle_id = $1 AND "
        } else {
            ""
        }
    );

    let data: Vec<LoadingTrip> = if vid > 0 {
        match sqlx::query(&sql).bind(vid).fetch_all(pool.get_ref()).await {
            Ok(rows) => rows
                .iter()
                .map(|r| {
                    let status: i32 = r.get("order_status");
                    LoadingTrip {
                        trip_id: r.get("order_id"),
                        vehicle_name: r.get("plate"),
                        cargo_name: r.get("cargo_type"),
                        load_location: r.get("origin"),
                        unload_location: r.get("destination"),
                        load_time: r.get("load_time"),
                        unload_time: r.get("unload_time"),
                        weight: r.get::<f64, _>("cargo_weight"),
                        distance_km: 0.0,
                        duration_min: 0,
                        status: match status {
                            3 | 4 => "completed".into(),
                            2 => "in_progress".into(),
                            _ => "planned".into(),
                        },
                    }
                })
                .collect(),
            Err(e) => {
                tracing::warn!("[TRACKING] 查询装卸趟次失败: {:?}", e);
                Vec::new()
            },
        }
    } else {
        match sqlx::query(&sql).fetch_all(pool.get_ref()).await {
            Ok(rows) => rows
                .iter()
                .map(|r| {
                    let status: i32 = r.get("order_status");
                    LoadingTrip {
                        trip_id: r.get("order_id"),
                        vehicle_name: r.get("plate"),
                        cargo_name: r.get("cargo_type"),
                        load_location: r.get("origin"),
                        unload_location: r.get("destination"),
                        load_time: r.get("load_time"),
                        unload_time: r.get("unload_time"),
                        weight: r.get::<f64, _>("cargo_weight"),
                        distance_km: 0.0,
                        duration_min: 0,
                        status: match status {
                            3 | 4 => "completed".into(),
                            2 => "in_progress".into(),
                            _ => "planned".into(),
                        },
                    }
                })
                .collect(),
            Err(e) => {
                tracing::warn!("[TRACKING] 查询装卸趟次失败: {:?}", e);
                Vec::new()
            },
        }
    };

    ok_data(data)
}

// ============================================================
// 4. 轨迹数据 /api/tracking/track-data
// ============================================================

#[derive(Serialize)]
struct TrackPoint {
    id: i64,
    vehicle_id: i32,
    latitude: f64,
    longitude: f64,
    speed: f64,
    direction: i32,
    timestamp: String,
    address: Option<String>,
    event: Option<String>, // stop/overspeed/alarm/etc.
}

#[utoipa::path(
    get,
    path = "/api/tracking/track-data",
    tag = "Tracking",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_track_data(
    pool: web::Data<sqlx::PgPool>,
    query: web::Query<DateRangeQuery>,
) -> HttpResponse {
    let vid = query.vehicle_id.unwrap_or(0);
    let plate = query.plate_number.clone();

    let vehicle_id = if vid > 0 {
        vid
    } else if let Some(p) = plate {
        match find_vehicle_id_by_plate(pool.get_ref(), &p).await {
            Ok(Some(id)) => id,
            _ => 0,
        }
    } else {
        0
    };

    // 解析日期范围（格式：YYYY-MM-DD）
    let date_filter = query.date_range.as_deref();

    // 只从数据库获取真实轨迹，无数据时返回空
    let real_points = fetch_track_from_db(pool.get_ref(), vehicle_id, date_filter).await;

    if !real_points.is_empty() {
        ok_data(real_points)
    } else {
        // 无真实轨迹数据 → 返回空（不生成假轨迹）
        ok_data(Vec::<TrackPoint>::new())
    }
}

async fn find_vehicle_id_by_plate(
    pool: &sqlx::PgPool,
    plate: &str,
) -> Result<Option<i32>, sqlx::Error> {
    let vehicles: Vec<i32> = sqlx::query_scalar(
        "SELECT vehicle_id FROM vehicles WHERE license_plate = $1 ORDER BY vehicle_id ASC",
    )
    .bind(plate)
    .fetch_all(pool)
    .await?;

    if vehicles.is_empty() {
        Ok(None)
    } else {
        Ok(Some(vehicles[0]))
    }
}

/// 从数据库查询历史轨迹（单车单日表 + vehicle_gps_history 时序表 fallback）
/// date_filter: 可选日期范围 "YYYY-MM-DD" 或 "YYYY-MM-DD~YYYY-MM-DD"
async fn fetch_track_from_db(
    pool: &sqlx::PgPool,
    vehicle_id: i32,
    date_filter: Option<&str>,
) -> Vec<TrackPoint> {
    // 解析日期范围
    let (time_start, time_end) = parse_date_range(date_filter);

    // 转换为 DateTime<Utc>
    let start_dt: Option<chrono::DateTime<chrono::Utc>> = time_start
        .as_ref()
        .and_then(|s| {
            chrono::NaiveDateTime::parse_from_str(
                &format!("{}Z", s.replace("T", " ")),
                "%Y-%m-%d %H:%M:%S%#z",
            )
            .ok()
        })
        .map(|n| chrono::DateTime::from_naive_utc_and_offset(n, chrono::Utc));
    let end_dt: Option<chrono::DateTime<chrono::Utc>> = time_end
        .as_ref()
        .and_then(|s| {
            chrono::NaiveDateTime::parse_from_str(
                &format!("{}Z", s.replace("T", " ")),
                "%Y-%m-%d %H:%M:%S%#z",
            )
            .ok()
        })
        .map(|n| chrono::DateTime::from_naive_utc_and_offset(n, chrono::Utc));

    let rows =
        crate::gps_history::query_gps_tracks(pool, vehicle_id, &start_dt, &end_dt, 500).await;

    let tracks: Vec<TrackPoint> = rows
        .into_iter()
        .enumerate()
        .map(|(idx, row)| TrackPoint {
            id: idx as i64 + 1,
            vehicle_id: row.vehicle_id,
            latitude: row.latitude,
            longitude: row.longitude,
            speed: row.speed,
            direction: row.direction,
            timestamp: if row.timestamp.is_empty() {
                chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string()
            } else {
                row.timestamp
            },
            address: None,
            event: Some("history".into()),
        })
        .collect();

    if !tracks.is_empty() {
        tracing::info!(
            "[TRACKING] vehicle_id={} 从 GPS 历史获取 {} 条轨迹",
            vehicle_id,
            tracks.len()
        );
    }
    tracks
}

/// 解析日期范围字符串
/// 支持格式: "2024-01-15" (单日), "2024-01-15~2024-01-16" (日期范围)
fn parse_date_range(filter: Option<&str>) -> (Option<String>, Option<String>) {
    match filter {
        None => (None, None),
        Some(range) => {
            if let Some((s, e)) = range.split_once('~') {
                (
                    Some(format!("{s}T00:00:00").into()),
                    Some(format!("{e}T23:59:59").into()),
                )
            } else {
                (
                    Some(format!("{range}T00:00:00").into()),
                    Some(format!("{range}T23:59:59").into()),
                )
            }
        },
    }
}

// ============================================================
// 5. 运输作业 /api/tracking/transport-jobs
// ============================================================

#[derive(Serialize)]
struct TransportJob {
    job_id: i32,
    order_no: String,
    vehicle_name: String,
    driver_name: String,
    cargo: String,
    from_addr: String,
    to_addr: String,
    status: String, // pending/transit/delivered/cancelled
    start_time: String,
    end_time: Option<String>,
    progress_pct: i32,
}

#[utoipa::path(
    get,
    path = "/api/tracking/transport-jobs",
    tag = "Tracking",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_transport_jobs(
    pool: web::Data<sqlx::PgPool>,
    query: web::Query<DateRangeQuery>,
) -> HttpResponse {
    let vid = query.vehicle_id.unwrap_or(0);

    // 从 orders 表查询运输作业，关联车辆和司机
    let sql = format!(
        "SELECT o.order_id, o.order_no,
                COALESCE(v.license_plate, '') as plate,
                COALESCE(u.real_name, u.user_name, '') as driver_name,
                COALESCE(o.cargo_type, '') as cargo,
                o.cargo_weight,
                COALESCE(o.origin, '') as origin,
                COALESCE(o.destination, '') as destination,
                o.order_status,
                COALESCE(o.departure_time::text, '') as start_time,
                COALESCE(o.arrival_time::text, '') as end_time
         FROM orders o
         LEFT JOIN vehicles v ON o.vehicle_id = v.vehicle_id
         LEFT JOIN users u ON o.driver_id = u.user_id
         WHERE {}o.order_status IN (1,2,3,4)
         ORDER BY o.departure_time DESC NULLS LAST
         LIMIT 50",
        if vid > 0 {
            "o.vehicle_id = $1 AND "
        } else {
            ""
        }
    );

    let fetch = || async {
        if vid > 0 {
            sqlx::query(&sql).bind(vid).fetch_all(pool.get_ref()).await
        } else {
            sqlx::query(&sql).fetch_all(pool.get_ref()).await
        }
    };

    let data: Vec<TransportJob> = match fetch().await {
        Ok(rows) => rows
            .iter()
            .map(|r| {
                let status: i32 = r.get("order_status");
                let start: String = r.get("start_time");
                let end: String = r.get("end_time");
                let progress = match status {
                    3 | 4 => 100,
                    2 => {
                        if !start.is_empty() && !end.is_empty() {
                            50
                        } else {
                            30
                        }
                    },
                    _ => 0,
                };
                let status_str = match status {
                    1 => "pending",
                    2 => "transit",
                    3 => "delivered",
                    4 => "completed",
                    _ => "pending",
                };
                TransportJob {
                    job_id: r.get("order_id"),
                    order_no: r.get("order_no"),
                    vehicle_name: r.get("plate"),
                    driver_name: r.get("driver_name"),
                    cargo: format!(
                        "{} {:.1}吨",
                        r.get::<String, _>("cargo"),
                        r.get::<f64, _>("cargo_weight") / 1000.0
                    ),
                    from_addr: r.get("origin"),
                    to_addr: r.get("destination"),
                    status: status_str.to_string(),
                    start_time: start,
                    end_time: if end.is_empty() { None } else { Some(end) },
                    progress_pct: progress,
                }
            })
            .collect(),
        Err(e) => {
            tracing::warn!("[TRACKING] 查询运输作业失败: {:?}", e);
            Vec::new()
        },
    };

    ok_data(data)
}

// ============================================================
// 6. 告警事件 /api/tracking/alarm-events
// ============================================================

#[derive(Serialize)]
struct AlarmEvent {
    event_id: i64,
    vehicle_name: String,
    alarm_type: String, // overspeed/fatigue/parking/geofence/disconnect
    level: String,      // info/warning/critical
    message: String,
    latitude: f64,
    longitude: f64,
    timestamp: String,
    handled: bool,
    handler: Option<String>,
}

#[utoipa::path(
    get,
    path = "/api/tracking/alarm-events",
    tag = "Tracking",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_alarm_events(
    pool: web::Data<sqlx::PgPool>,
    query: web::Query<DateRangeQuery>,
) -> HttpResponse {
    let vid = query.vehicle_id.unwrap_or(0);

    // 从 alerts 表查询告警事件
    let sql = format!(
        "SELECT a.id, a.alert_type, a.severity, a.message,
                a.is_processed, a.created_at,
                COALESCE(v.license_plate, '') as plate,
                a.location
         FROM alerts a
         LEFT JOIN vehicles v ON a.vehicle_id = v.vehicle_id
         WHERE {}a.is_processed IS NOT NULL
         ORDER BY a.created_at DESC
         LIMIT 100",
        if vid > 0 {
            "a.vehicle_id = $1 AND "
        } else {
            ""
        }
    );

    let fetch = || async {
        if vid > 0 {
            sqlx::query(&sql).bind(vid).fetch_all(pool.get_ref()).await
        } else {
            sqlx::query(&sql).fetch_all(pool.get_ref()).await
        }
    };

    let data: Vec<AlarmEvent> = match fetch().await {
        Ok(rows) => rows
            .iter()
            .map(|r| {
                let id: i64 = r.get::<i32, _>("id") as i64;
                // location 是 JSONB 列，可为 NULL
                let loc_val: Option<serde_json::Value> = r.try_get("location").ok();
                // 如果 location JSON 中包含坐标则解析
                let (use_lat, use_lng) = if let Some(ref loc) = loc_val {
                    let lat_v = loc.get("latitude").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    let lng_v = loc.get("longitude").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    (lat_v, lng_v)
                } else {
                    (0.0, 0.0)
                };
                let processed: bool = r.get("is_processed");
                let ts: chrono::NaiveDateTime = r.get("created_at");
                AlarmEvent {
                    event_id: id,
                    vehicle_name: r.get("plate"),
                    alarm_type: r.get("alert_type"),
                    level: r.get("severity"),
                    message: r.get("message"),
                    latitude: use_lat,
                    longitude: use_lng,
                    timestamp: ts.format("%Y-%m-%dT%H:%M:%S").to_string(),
                    handled: processed,
                    handler: if processed {
                        Some("系统".into())
                    } else {
                        None
                    },
                }
            })
            .collect(),
        Err(e) => {
            tracing::warn!("[TRACKING] 查询告警事件失败: {:?}", e);
            Vec::new()
        },
    };

    ok_data(data)
}

// ============================================================
// 7. 轨迹回放 /api/tracking/playback
// ============================================================

/// 回放轨迹点（比 track-data 更密集，用于动画播放）
#[derive(Serialize)]
struct PlaybackPoint {
    sequence: i64,
    latitude: f64,
    longitude: f64,
    speed: f64,
    direction: i32,
    timestamp: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    event: Option<String>,
}

#[utoipa::path(
    get,
    path = "/api/tracking/playback",
    tag = "Tracking",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_playback(
    pool: web::Data<sqlx::PgPool>,
    query: web::Query<PlaybackQuery>,
) -> HttpResponse {
    let vid = query.vehicle_id.unwrap_or(0);
    let plate = query.plate_number.clone();

    let vehicle_id = if vid > 0 {
        vid
    } else if let Some(p) = plate {
        match find_vehicle_id_by_plate(pool.get_ref(), &p).await {
            Ok(Some(id)) => id,
            _ => 0,
        }
    } else {
        0
    };

    // 使用单车单日GPS历史表查询（支持精确时间戳范围）
    let start_dt: Option<chrono::DateTime<chrono::Utc>> = query
        .start_time
        .as_ref()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| dt.with_timezone(&chrono::Utc));
    let end_dt: Option<chrono::DateTime<chrono::Utc>> = query
        .end_time
        .as_ref()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| dt.with_timezone(&chrono::Utc));

    let gps_rows =
        crate::gps_history::query_gps_tracks(pool.get_ref(), vehicle_id, &start_dt, &end_dt, 1000)
            .await;

    let real: Vec<PlaybackPoint> = gps_rows
        .into_iter()
        .enumerate()
        .map(|(idx, row)| PlaybackPoint {
            sequence: idx as i64 + 1,
            latitude: row.latitude,
            longitude: row.longitude,
            speed: row.speed,
            direction: row.direction,
            timestamp: if row.timestamp.is_empty() {
                chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string()
            } else {
                row.timestamp
            },
            event: Some("history".into()),
        })
        .collect();

    if !real.is_empty() {
        tracing::info!(
            "[TRACKING-PLAYBACK] vehicle_id={} 获取 {} 条历史轨迹",
            vehicle_id,
            real.len()
        );
    }

    if !real.is_empty() {
        return ok_data(real);
    }

    // 无真实轨迹 → 返回空（不生成假轨迹）
    ok_data(Vec::<PlaybackPoint>::new())
}

// ============================================================
// 通用响应构造
// ============================================================

fn ok_data<T: Serialize>(data: T) -> HttpResponse {
    HttpResponse::Ok().json(serde_json::json!({
        "code": 200,
        "message": "ok",
        "data": data
    }))
}

// ============================================================
// 路由注册
// ============================================================

pub fn configure_tracking_routes(cfg: &mut ServiceConfig) {
    cfg.service(
        web::scope("/api/tracking")
            .route("/load-analysis", web::get().to(get_load_analysis))
            .route("/loading-positions", web::get().to(get_loading_positions))
            .route("/loading-trips", web::get().to(get_loading_trips))
            .route("/track-data", web::get().to(get_track_data))
            .route("/transport-jobs", web::get().to(get_transport_jobs))
            .route("/alarm-events", web::get().to(get_alarm_events))
            .route("/playback", web::get().to(get_playback)),
    );
}
