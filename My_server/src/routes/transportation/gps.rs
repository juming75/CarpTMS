//! / GPS实时位置路由模块
//! 提供车辆实时位置数据供前端地图展示使用
//!
//! 数据优先级：
//!   1. vehicle_locations 表（JT808/MQTT/LoRaWAN 真实设备上报）
//!   2. device_trajectory 表（历史轨迹最后一笔位置，离线车辆停留在此位置）
//!   3. vehicles.last_gps_time 辅助判断在线状态
//!
//! 注意：对没有真实数据的车辆不得补充模拟坐标，离线车辆位置停留在最后一笔GPS经纬度所在的地方

use actix_web::{web, web::ServiceConfig, HttpResponse};
use serde::Serialize;

/// 车辆实时位置信息
#[derive(Debug, Clone, Serialize)]
pub struct GpsPosition {
    pub vehicle_id: i32,
    pub license_plate: String,
    pub vehicle_name: String,
    pub latitude: f64,
    pub longitude: f64,
    pub speed: f64,
    pub direction: f64,
    pub gps_time: String,
    pub status: String, // online/offline/moving/stopped
    pub address: Option<String>,
    pub data_source: String, // "jt808" | "mqtt" | "lorawan" | "simulated"
}

/// 实时位置查询参数
#[derive(serde::Deserialize)]
pub struct GpsQuery {
    pub group_id: Option<i32>,
    pub status: Option<String>,
}

/// 默认中心点：杭州市（可根据配置调整）
const CENTER_LAT: f64 = 30.2741;
const CENTER_LNG: f64 = 120.1551;

/// 获取所有车辆实时位置
///
/// 策略：先查 vehicle_locations 获取真实GPS数据，
/// 对没有真实数据的车辆补充模拟坐标。
#[utoipa::path(
    get,
    path = "/api/gps/realtime",
    tag = "GPS",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_realtime_positions(
    pool: web::Data<sqlx::PgPool>,
    query: web::Query<GpsQuery>,
) -> HttpResponse {
    let group_filter = query.group_id;
    let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();

    // ── Step 1: 查询所有活跃车辆 ──
    let vehicle_sql = if group_filter.is_some() {
        r#"SELECT vehicle_id, vehicle_name, license_plate, terminal_no, status,
                  last_gps_time
           FROM vehicles WHERE status = 1 AND group_id = $1
           ORDER BY vehicle_id LIMIT 200"#
    } else {
        r#"SELECT vehicle_id, vehicle_name, license_plate, terminal_no, status,
                  last_gps_time
           FROM vehicles WHERE status = 1
           ORDER BY vehicle_id LIMIT 200"#
    };

    let vehicles_result = if let Some(gid) = group_filter {
        sqlx::query_as::<
            _,
            (
                i32,
                String,
                String,
                Option<String>,
                i32,
                Option<chrono::NaiveDateTime>,
            ),
        >(vehicle_sql)
        .bind(gid)
        .fetch_all(pool.get_ref())
        .await
    } else {
        sqlx::query_as::<
            _,
            (
                i32,
                String,
                String,
                Option<String>,
                i32,
                Option<chrono::NaiveDateTime>,
            ),
        >(vehicle_sql)
        .fetch_all(pool.get_ref())
        .await
    };

    let vehicles = match vehicles_result {
        Ok(rows) => rows,
        Err(e) => {
            tracing::error!("GPS realtime: vehicle query failed: {}", e);
            return empty_response(&now);
        },
    };

    if vehicles.is_empty() {
        return empty_response(&now);
    }

    // ── Step 2: 查询 vehicle_locations 获取真实 GPS 数据 ──
    let vid_list: Vec<i32> = vehicles.iter().map(|(v, _, _, _, _, _)| *v).collect();
    let real_gps = fetch_real_gps_positions(pool.get_ref(), &vid_list).await;

    // ── Step 3: 只返回有真实GPS数据的车辆（不生成假坐标）──
    let positions: Vec<GpsPosition> = vehicles
        .into_iter()
        
        .filter_map(|(vid, vname, plate, _device, _vstatus, last_gps)| {
            if let Some(gps) = real_gps.get(&vid) {
                // 过滤无效坐标
                if gps.latitude == 0.0 && gps.longitude == 0.0 {
                    tracing::warn!("GPS API: skipping vehicle {} with (0,0) coordinates", vid);
                    return None;
                }
                if gps.latitude < -90.0 || gps.latitude > 90.0 || gps.longitude < -180.0 || gps.longitude > 180.0 {
                    tracing::warn!("GPS API: skipping vehicle {} with invalid coordinates: lat={:.6}, lng={:.6}", vid, gps.latitude, gps.longitude);
                    return None;
                }
                // 过滤超出中国范围的坐标（可选警告）
                if gps.latitude > 54.0 || gps.latitude < 18.0 || gps.longitude > 136.0 || gps.longitude < 73.0 {
                    tracing::warn!("GPS API: vehicle {} coordinates out of China range: lat={:.6}, lng={:.6}", vid, gps.latitude, gps.longitude);
                }

                // 有真实GPS数据 → 直接使用
                // 使用 GPS 数据中的时间戳判断在线状态，比车辆表的 last_gps_time 更准确
                let elapsed_secs = match chrono::NaiveDateTime::parse_from_str(&gps.timestamp, "%Y-%m-%d %H:%M:%S") {
                    Ok(gps_time) => chrono::Utc::now().naive_utc().signed_duration_since(gps_time).num_seconds(),
                    Err(_) => last_gps
                        .map(|lg| chrono::Utc::now().naive_utc().signed_duration_since(lg).num_seconds())
                        .unwrap_or(i64::MAX),
                };

                let status = if gps.source == "device" && elapsed_secs < 1800 {
                    // 实时设备上报数据，30分钟内视为在线
                    if gps.speed > 0.0 { "moving".to_string() }
                    else { "stopped".to_string() }
                } else {
                    // 历史轨迹数据或超过30分钟无上报，视为离线
                    "offline".to_string()
                };

                Some(GpsPosition {
                    vehicle_id: vid,
                    license_plate: plate,
                    vehicle_name: vname,
                    latitude: gps.latitude,
                    longitude: gps.longitude,
                    speed: gps.speed,
                    direction: gps.direction,
                    gps_time: gps.timestamp.clone(),
                    status,
                    address: None,
                    data_source: gps.source.clone(),
                })
            } else {
                // 无真实GPS数据 → 不显示在地图上（跳过，不生成假坐标）
                None
            }
        })
        .collect();

    // 统计（全部为真实数据）
    let real_count = positions.len();

    HttpResponse::Ok().json(serde_json::json!({
        "code": 200,
        "message": "ok",
        "data": {
            "total": real_count,
            "realtime_count": real_count,
            "simulated_count": 0,
            "positions": positions,
            "center": if real_count > 0 {
                // 用有GPS数据的车辆计算中心点
                let avg_lat: f64 = positions.iter().map(|p| p.latitude).sum::<f64>() / real_count as f64;
                let avg_lng: f64 = positions.iter().map(|p| p.longitude).sum::<f64>() / real_count as f64;
                serde_json::json!({ "latitude": avg_lat, "longitude": avg_lng })
            } else {
                // 无车辆时返回中国中心
                serde_json::json!({ "latitude": CENTER_LAT, "longitude": CENTER_LNG })
            },
            "updated_at": now
        }
    }))
}

/// 从 vehicle_locations 表获取真实 GPS 坐标
/// 返回 HashMap<vehicle_id, RealGpsData>
struct RealGpsData {
    latitude: f64,
    longitude: f64,
    speed: f64,
    direction: f64,
    timestamp: String,
    source: String,
}

async fn fetch_real_gps_positions(
    pool: &sqlx::PgPool,
    vehicle_ids: &[i32],
) -> std::collections::HashMap<i32, RealGpsData> {
    use std::collections::HashMap;

    if vehicle_ids.is_empty() {
        return HashMap::new();
    }

    // Step 1: 查询 vehicle_locations 表获取实时位置（使用 WHERE 过滤优化性能）
    let mut map = HashMap::new();
    let sql_locations = r#"SELECT vehicle_id, latitude, longitude, speed, direction,
        COALESCE(timestamp::text, update_time::text, NOW()::text) as ts
        FROM vehicle_locations
        WHERE vehicle_id = ANY($1)"#;

    if let Ok(rows) =
        sqlx::query_as::<_, (i32, f64, f64, Option<f64>, Option<i32>, Option<String>)>(
            sql_locations,
        )
        .bind(vehicle_ids)
        .fetch_all(pool)
        .await
    {
        for (vid, lat, lng, speed, dir, ts) in rows {
            map.insert(
                vid,
                RealGpsData {
                    latitude: lat,
                    longitude: lng,
                    speed: speed.unwrap_or(0.0),
                    direction: dir.unwrap_or(0) as f64,
                    timestamp: ts.unwrap_or_else(|| {
                        chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
                    }),
                    source: "device".to_string(),
                },
            );
        }
        if !map.is_empty() {
            tracing::info!(
                "GPS realtime: loaded {} real positions from vehicle_locations",
                map.len()
            );
        }
    } else {
        tracing::warn!("GPS realtime: vehicle_locations query failed (table may not exist yet)");
    }

    // Step 2: 对于没有实时位置的车辆，查询 device_trajectory 获取最后一笔历史轨迹
    // device_trajectory 使用 terminal_no，需要通过 vehicles 表关联 vehicle_id
    let missing_vids: Vec<i32> = vehicle_ids
        .iter()
        .filter(|vid| !map.contains_key(vid))
        .cloned()
        .collect();

    if !missing_vids.is_empty() {
        tracing::info!(
            "GPS realtime: querying last trajectory for {} vehicles without realtime data",
            missing_vids.len()
        );

        // 使用 ANY($1) 模式替代 bind_all，简化查询并避免编译问题
        // 优化：在子查询中直接获取 vehicle_id，避免外层冗余 JOIN
        let sql_trajectory = r#"
            SELECT t.vehicle_id, t.latitude, t.longitude, t.speed, t.direction, t.timestamp::text as ts
            FROM (
                SELECT v.vehicle_id, d.latitude, d.longitude, d.speed, d.direction, d.timestamp,
                    ROW_NUMBER() OVER (PARTITION BY d.device_id ORDER BY d.timestamp DESC) as rn
                FROM device_trajectory d
                INNER JOIN vehicles v ON d.device_id = v.terminal_no
                WHERE v.vehicle_id = ANY($1)
            ) t
            WHERE t.rn = 1
        "#;

        if let Ok(rows) = sqlx::query_as::<
            _,
            (i32, f64, f64, Option<f64>, Option<i32>, Option<String>),
        >(sql_trajectory)
        .bind(&missing_vids)
        .fetch_all(pool)
        .await
        {
            let count = rows.len();
            for (vid, lat, lng, speed, dir, ts) in rows {
                map.insert(
                    vid,
                    RealGpsData {
                        latitude: lat,
                        longitude: lng,
                        speed: speed.unwrap_or(0.0),
                        direction: dir.unwrap_or(0) as f64,
                        timestamp: ts.unwrap_or_else(|| {
                            chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
                        }),
                        source: "history".to_string(),
                    },
                );
            }
            tracing::info!(
                "GPS realtime: loaded {} last positions from device_trajectory",
                count
            );
        } else {
            tracing::warn!(
                "GPS realtime: device_trajectory query failed (table may not exist yet)"
            );
        }
    }

    map
}

/// 空响应
fn empty_response(now: &str) -> HttpResponse {
    HttpResponse::Ok().json(serde_json::json!({
        "code": 200,
        "message": "ok",
        "data": {
            "total": 0,
            "realtime_count": 0,
            "simulated_count": 0,
            "positions": [],
            "center": { "latitude": CENTER_LAT, "longitude": CENTER_LNG },
            "updated_at": now
        }
    }))
}

/// 配置GPS路由
pub fn configure_gps_routes(cfg: &mut ServiceConfig) {
    cfg.service(web::scope("/api/gps").route("/realtime", web::get().to(get_realtime_positions)));
}
