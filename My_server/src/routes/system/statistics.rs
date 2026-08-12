use actix_web::{web, HttpRequest, HttpResponse};
use chrono::Utc;
use serde::Deserialize;
use serde_json::json;
use sqlx::Row;
use std::sync::Arc;
use tracing::{debug, info, warn};

use crate::domain::entities::statistic::StatisticQuery;
use crate::domain::use_cases::statistic::StatisticUseCases;
use crate::errors::{success_response, AppResult};
use crate::schemas::{
    DeviceStatistics, StatisticsItem, StatisticsResponse, VehicleStatistics, WeighingStatistics,
};

/// 运输统计查询参数
#[derive(Debug, Deserialize)]
pub struct TransportQuery {
    pub date: Option<String>,
    pub vehicle_id: Option<i32>,
    pub group_by: Option<String>,
    pub shift_type: Option<String>,
    pub cargo_type: Option<String>,
    pub route: Option<String>,
    pub page: Option<i32>,
    pub page_size: Option<i32>,
}

// 获取车辆统计信息
#[utoipa::path(
    get, path = "/statistics/vehicles",
    responses(
        (status = 200, description = "Vehicle statistics fetched successfully", body = ApiResponse<VehicleStatistics>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn get_vehicle_statistics(
    _statistic_use_cases: web::Data<Arc<StatisticUseCases>>,
    pool: web::Data<sqlx::PgPool>,
) -> AppResult<HttpResponse> {
    info!("Fetching vehicle statistics");

    // [Phase3-A2] Redis 缓存 TTL=60s
    let cache_key = "stats:vehicles";
    if let Ok(Some(cached)) = crate::redis::get_cache::<serde_json::Value>(cache_key).await {
        debug!("[Statistics] cache hit: {}", cache_key);
        return Ok(success_response(Some(cached)));
    }

    // 从 vehicles 表查询真实统计数据
    let total_vehicles: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM vehicles")
        .fetch_one(pool.get_ref())
        .await
        .unwrap_or(0);

    // 在线判定统一口径: GPS 心跳新鲜度 < ONLINE_THRESHOLD_SECS (见 domain::iot::online_status)
    // 注意: 整数字段 status 语义是"启用"(建表 DEFAULT 1)，IoT 链路不维护它，不能作在线依据
    let online_vehicles: i64 = sqlx::query_scalar(
        r#"SELECT COUNT(DISTINCT v.vehicle_id) FROM vehicles v
           LEFT JOIN vehicle_locations vl ON v.vehicle_id = vl.vehicle_id
           WHERE v.status = 1 AND
                 (vl.timestamp > NOW() - INTERVAL '60 seconds' OR
                  v.last_gps_time > NOW() - INTERVAL '60 seconds')"#,
    )
    .fetch_one(pool.get_ref())
    .await
    .unwrap_or(0);

    let inactive_vehicles: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM vehicles WHERE status != 1")
            .fetch_one(pool.get_ref())
            .await
            .unwrap_or(0);

    // 按 vehicle_type 分组，关联 vehicle_locations 获取实时数据
    // 注意：vehicle_locations 表可能不存在或为空，需要容错处理
    let vehicles_by_type: Vec<StatisticsItem> = match sqlx::query(
        r#"SELECT v.vehicle_id, v.license_plate, v.status, v.vehicle_type,
                  COALESCE(vl.speed, 0) as speed,
                  COALESCE(vl.longitude, 0) as lng,
                  COALESCE(vl.latitude, 0) as lat,
                  COALESCE(vl.timestamp, v.last_gps_time) as last_update_time
           FROM vehicles v
           LEFT JOIN vehicle_locations vl ON v.vehicle_id = vl.vehicle_id
           ORDER BY v.vehicle_id"#,
    )
    .fetch_all(pool.get_ref())
    .await
    {
        Ok(rows) => {
            rows.into_iter()
                .map(|row| {
                    // 使用 NaiveDateTime 读取无时区的 TIMESTAMP 列，避免类型不匹配
                    let last_update_naive =
                        row.get::<Option<chrono::NaiveDateTime>, _>("last_update_time");
                    let last_update = last_update_naive
                        .map(|dt| chrono::DateTime::<Utc>::from_naive_utc_and_offset(dt, Utc));
                    StatisticsItem {
                        label: row.get::<String, _>("vehicle_type"),
                        value: row.get::<i32, _>("status") as f64,
                        count: 1,
                        timestamp: last_update,
                        details: Some(json!({
                            "id": row.get::<i32, _>("vehicle_id"),
                            "license_plate": row.get::<String, _>("license_plate"),
                            "status": row.get::<i32, _>("status"),
                            "speed": row.get::<f64, _>("speed"),
                            "lng": row.get::<f64, _>("lng"),
                            "lat": row.get::<f64, _>("lat"),
                            "last_update_time": last_update
                        })),
                    }
                })
                .collect()
        },
        Err(e) => {
            warn!(
                "统计查询 vehicle_locations 关联失败(可能表不存在)，降级为简单查询: {}",
                e
            );
            // 降级：只查 vehicles 表，不含位置数据
            let simple_rows = sqlx::query_as::<_, (i32, String, String, i32)>(
                "SELECT vehicle_id, license_plate, COALESCE(vehicle_type,'未知'), COALESCE(status,0) FROM vehicles ORDER BY vehicle_id"
            )
            .fetch_all(pool.get_ref())
            .await
            .unwrap_or_default();

            simple_rows
                .into_iter()
                .map(|(vid, plate, vtype, status)| StatisticsItem {
                    label: vtype,
                    value: status as f64,
                    count: 1,
                    timestamp: None,
                    details: Some(json!({
                        "id": vid,
                        "license_plate": plate,
                        "status": status
                    })),
                })
                .collect()
        },
    };

    // 构建响应
    let response = VehicleStatistics {
        total_vehicles,
        active_vehicles: online_vehicles,
        inactive_vehicles,
        vehicles_by_type,
        vehicles_by_group: vec![], // 后续可通过统计数据计算
        vehicles_with_devices: 0,  // 后续可通过统计数据计算
    };

    // 写入 Redis 缓存, TTL=60s
    let _ = crate::redis::set_cache(cache_key, &response, 60).await;

    Ok(success_response(Some(response)))
}

// 获取设备统计信息
#[utoipa::path(
    get, path = "/statistics/devices",
    responses(
        (status = 200, description = "Device statistics fetched successfully", body = ApiResponse<DeviceStatistics>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn get_device_statistics(
    statistic_use_cases: web::Data<Arc<StatisticUseCases>>,
) -> AppResult<HttpResponse> {
    // 使用StatisticUseCases获取真实数据
    let query = StatisticQuery {
        stat_type: Some("device".to_string()),
        category: None,
        sub_category: None,
        period: Some("day".to_string()),
        start_date: Some(Utc::now()),
        end_date: Some(Utc::now()),
        page: Some(1),
        page_size: Some(100),
    };

    let (statistics, total) = statistic_use_cases.get_by_query(&query).await?;

    // 构建响应
    let response = DeviceStatistics {
        total_devices: total,
        online_devices: statistics.len() as i64,
        offline_devices: total - statistics.len() as i64,
        devices_by_type: vec![],         // 后续可通过统计数据计算
        devices_by_manufacturer: vec![], // 后续可通过统计数据计算
        devices_with_vehicles: 0,        // 后续可通过统计数据计算
    };

    Ok(success_response(Some(response)))
}

// 获取称重数据统计信息
#[utoipa::path(
    get, path = "/statistics/weighing",
    responses(
        (status = 200, description = "Weighing statistics fetched successfully", body = ApiResponse<WeighingStatistics>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn get_weighing_statistics(
    statistic_use_cases: web::Data<Arc<StatisticUseCases>>,
) -> AppResult<HttpResponse> {
    // 使用StatisticUseCases获取真实数据
    let statistic_query = StatisticQuery {
        stat_type: Some("weighing".to_string()),
        category: None,
        sub_category: None,
        period: Some("day".to_string()),
        start_date: Some(Utc::now()),
        end_date: Some(Utc::now()),
        page: Some(1),
        page_size: Some(100),
    };

    let (statistics, total) = statistic_use_cases.get_by_query(&statistic_query).await?;

    // 计算称重统计数据
    let total_weight: f64 = statistics.iter().map(|s| s.value).sum();
    let average_weight = if total > 0 {
        total_weight / total as f64
    } else {
        0.0
    };

    // 构建响应
    let response = WeighingStatistics {
        total_weight,
        total_records: total,
        average_weight,
        daily_weighing: vec![],     // 后续可通过统计数据计算
        vehicles_by_weight: vec![], // 后续可通过统计数据计算
        devices_by_weight: vec![],  // 后续可通过统计数据计算
    };

    Ok(success_response(Some(response)))
}

// 获取安全指数排行
#[utoipa::path(
    get, path = "/statistics/safety-ranking",
    responses(
        (status = 200, description = "Safety ranking fetched successfully", body = ApiResponse<Vec<serde_json::Value>>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn get_safety_ranking(
    statistic_use_cases: web::Data<Arc<StatisticUseCases>>,
) -> AppResult<HttpResponse> {
    info!("Fetching safety ranking");

    // 使用StatisticUseCases获取真实数据
    let query = StatisticQuery {
        stat_type: Some("safety".to_string()),
        category: None,
        sub_category: None,
        period: Some("day".to_string()),
        start_date: Some(Utc::now()),
        end_date: Some(Utc::now()),
        page: Some(1),
        page_size: Some(100),
    };

    let (statistics, _total) = statistic_use_cases.get_by_query(&query).await?;

    // 构建安全排行数据
    let mut ranking: Vec<serde_json::Value> = statistics
        .into_iter()
        .enumerate()
        .map(|(index, stat)| {
            serde_json::json! ({
                "id": index + 1,
                "name": stat.sub_category.unwrap_or_else(|| format!("车队{}队", index + 1)),
                "department": stat.category.unwrap_or("车队".to_string()),
                "score": stat.value.round() as i32
            })
        })
        .collect();

    // 无数据时返回空数组，不使用模拟数据
    if ranking.is_empty() {
        ranking = vec![];
    }

    Ok(success_response(Some(ranking)))
}

/// 获取运输统计数据（从 orders 表查询真实统计数据）
#[utoipa::path(
    get,
    path = "/api/v1/statistics/transport",
    tag = "Statistics",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_transport_statistics(
    _req: HttpRequest,
    query: web::Query<TransportQuery>,
    pool: web::Data<sqlx::PgPool>,
) -> AppResult<HttpResponse> {
    info!("[Statistics] 查询运输统计: {:?}", query);

    let page = query.page.unwrap_or(1).max(1);
    let page_size = query.page_size.unwrap_or(20).min(100);
    let offset = (page - 1) * page_size;

    // 从 orders 表获取运输统计数据
    let (items, total): (Vec<serde_json::Value>, i64) = match sqlx::query(
        "SELECT COUNT(*) as cnt FROM orders WHERE 1=1",
    )
    .fetch_optional(pool.get_ref())
    .await
    {
        Ok(Some(_)) => {
            let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM orders WHERE 1=1")
                .fetch_one(pool.get_ref())
                .await
                .unwrap_or(0);

            let rows = sqlx::query(
                r#"SELECT o.order_id, o.vehicle_id, v.license_plate,
                   o.departure, o.destination, o.status,
                   o.cargo_type, o.weight, o.distance,
                   o.estimated_arrival, o.completed_at, o.created_at
                   FROM orders o
                   LEFT JOIN vehicles v ON o.vehicle_id = v.vehicle_id
                   ORDER BY o.created_at DESC
                   LIMIT $1 OFFSET $2"#,
            )
            .bind(page_size as i64)
            .bind(offset as i64)
            .fetch_all(pool.get_ref())
            .await?;

            let items: Vec<serde_json::Value> = rows.iter().map(|r| {
                json!({
                    "order_id": r.get::<i64, _>("order_id"),
                    "vehicle_id": r.get::<Option<i32>, _>("vehicle_id"),
                    "license_plate": r.get::<Option<String>, _>("license_plate"),
                    "departure": r.get::<String, _>("departure"),
                    "destination": r.get::<String, _>("destination"),
                    "status": r.get::<String, _>("status"),
                    "cargo_type": r.get::<Option<String>, _>("cargo_type"),
                    "weight": r.get::<Option<f64>, _>("weight"),
                    "distance": r.get::<Option<f64>, _>("distance"),
                    "estimated_arrival": r.get::<Option<chrono::NaiveDateTime>, _>("estimated_arrival"),
                    "completed_at": r.get::<Option<chrono::NaiveDateTime>, _>("completed_at"),
                    "created_at": r.get::<Option<chrono::NaiveDateTime>, _>("created_at"),
                })
            }).collect();

            (items, total)
        },
        _ => {
            // orders 表不存在，从 logistics_tracks 回退
            let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM logistics_tracks WHERE 1=1")
                .fetch_one(pool.get_ref())
                .await
                .unwrap_or(0);

            let rows = sqlx::query(
                "SELECT * FROM logistics_tracks ORDER BY created_at DESC LIMIT $1 OFFSET $2",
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

// 获取自定义统计信息 - 简化版本,避免动态查询构建
#[utoipa::path(
    get, path = "/statistics/custom",
    responses(
        (status = 200, description = "Custom statistics fetched successfully", body = ApiResponse<StatisticsResponse>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn get_custom_statistics(
    statistic_use_cases: web::Data<Arc<StatisticUseCases>>,
) -> AppResult<HttpResponse> {
    // 使用StatisticUseCases获取真实数据
    let statistic_query = StatisticQuery {
        stat_type: Some("custom".to_string()),
        category: None,
        sub_category: None,
        period: Some("day".to_string()),
        start_date: Some(Utc::now()),
        end_date: Some(Utc::now()),
        page: Some(1),
        page_size: Some(100),
    };

    let (statistics, total) = statistic_use_cases.get_by_query(&statistic_query).await?;

    // 计算统计数据
    let values: Vec<f64> = statistics.iter().map(|s| s.value).collect();
    let total_value: f64 = values.iter().sum();
    let average_value = if total > 0 {
        total_value / total as f64
    } else {
        0.0
    };

    // 计算最小值和最大值
    let mut min_value = 0.0;
    let mut max_value = 0.0;
    if !values.is_empty() {
        min_value = values[0];
        max_value = values[0];
        for &v in &values[1..] {
            if v < min_value {
                min_value = v;
            }
            if v > max_value {
                max_value = v;
            }
        }
    }

    // 转换为StatisticsItem
    let statistics_items: Vec<StatisticsItem> = statistics
        .into_iter()
        .map(|stat| StatisticsItem {
            label: stat.sub_category.unwrap_or("unknown".to_string()),
            value: stat.value,
            count: 1,
            timestamp: Some(stat.period_start),
            details: None,
        })
        .collect();

    // 构建响应
    let response = StatisticsResponse {
        total: total_value,
        count: total,
        average: average_value,
        min: min_value,
        max: max_value,
        data: statistics_items,
        message: "Custom statistics fetched successfully".to_string(),
    };

    Ok(success_response(Some(response)))
}

/// 获取仪表盘聚合统计（DataVisualization.vue 前端接口）
///
/// [Phase3-A2] Redis 缓存 TTL=60s
#[utoipa::path(
    get,
    path = "/api/v1/statistics",
    tag = "Statistics",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_dashboard_statistics(pool: web::Data<sqlx::PgPool>) -> AppResult<HttpResponse> {
    info!("Fetching dashboard statistics");

    let cache_key = "stats:dashboard";
    if let Ok(Some(cached)) = crate::redis::get_cache::<serde_json::Value>(cache_key).await {
        debug!("[Statistics] cache hit: {}", cache_key);
        return Ok(success_response(Some(cached)));
    }

    let total_vehicles: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM vehicles")
        .fetch_one(pool.get_ref())
        .await
        .unwrap_or(0);

    // 在线判定统一口径: GPS 心跳新鲜度 < ONLINE_THRESHOLD_SECS (见 domain::iot::online_status)
    // 整数字段 status 语义是"启用"，IoT 链路不维护它，不能作在线依据
    let online_vehicles: i64 = sqlx::query_scalar(
        r#"SELECT COUNT(DISTINCT v.vehicle_id) FROM vehicles v
           LEFT JOIN vehicle_locations vl ON v.vehicle_id = vl.vehicle_id
           WHERE v.status = 1 AND
                 (vl.timestamp > NOW() - INTERVAL '60 seconds' OR
                  v.last_gps_time > NOW() - INTERVAL '60 seconds')"#,
    )
    .fetch_one(pool.get_ref())
    .await
    .unwrap_or(0);

    // 离线 = 启用车辆 - 在线 (status 字段不存在 2=离线 的取值)
    let enabled_vehicles: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM vehicles WHERE status = 1")
            .fetch_one(pool.get_ref())
            .await
            .unwrap_or(0);
    let offline_vehicles = enabled_vehicles.saturating_sub(online_vehicles);

    let alarm_vehicles: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM vehicles WHERE status = 3")
        .fetch_one(pool.get_ref())
        .await
        .unwrap_or(0);

    let response = json!({
        "totalVehicles": total_vehicles,
        "onlineVehicles": online_vehicles,
        "offlineVehicles": offline_vehicles,
        "alarmVehicles": alarm_vehicles,
        "todayMileage": 0,
        "todayAlarm": 0,
        "hourlyTrend": [],
        "alarmStats": [],
        "sensorTrend": {}
    });

    // 写入 Redis 缓存, TTL=60s
    let _ = crate::redis::set_cache(cache_key, &response, 60).await;

    Ok(success_response(Some(response)))
}

// ==================== 前端监控大屏补充统计端点 ====================

/// 报警统计查询参数
#[derive(Debug, Deserialize)]
pub struct AlarmStatsQuery {
    pub start_time: Option<String>,
    pub end_time: Option<String>,
    #[serde(rename = "type")]
    pub alert_type: Option<String>,
}

/// 时间区间查询参数
#[derive(Debug, Deserialize)]
pub struct TimeRangeQuery {
    pub start_time: Option<String>,
    pub end_time: Option<String>,
}

/// 单车统计查询参数
#[derive(Debug, Deserialize)]
pub struct VehicleRangeQuery {
    pub vehicle_id: Option<i32>,
    pub start_time: Option<String>,
    pub end_time: Option<String>,
}

/// 传感器趋势查询参数
#[derive(Debug, Deserialize)]
pub struct SensorTrendQuery {
    pub vehicle_id: Option<i32>,
    pub sensor_type: Option<String>,
    pub start_time: Option<String>,
    pub end_time: Option<String>,
}

/// 导出请求体
#[derive(Debug, Deserialize)]
pub struct ExportRequest {
    pub start_time: Option<String>,
    pub end_time: Option<String>,
    #[serde(rename = "type")]
    pub export_type: Option<String>,
}

/// 车辆状态分布（在线口径: GPS 心跳新鲜度 < 60s，与全局统一口径一致）
#[utoipa::path(
    get,
    path = "/api/v1/statistics/vehicle-status",
    tag = "Statistics",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_vehicle_status_statistics(
    pool: web::Data<sqlx::PgPool>,
) -> AppResult<HttpResponse> {
    let online: i64 = sqlx::query_scalar(
        r#"SELECT COUNT(DISTINCT v.vehicle_id) FROM vehicles v
           LEFT JOIN vehicle_locations vl ON v.vehicle_id = vl.vehicle_id
           WHERE v.status = 1 AND
                 (vl.timestamp > NOW() - INTERVAL '60 seconds' OR
                  v.last_gps_time > NOW() - INTERVAL '60 seconds')"#,
    )
    .fetch_one(pool.get_ref())
    .await
    .unwrap_or(0);

    let enabled: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM vehicles WHERE status = 1")
        .fetch_one(pool.get_ref())
        .await
        .unwrap_or(0);
    let disabled: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM vehicles WHERE status = 0")
        .fetch_one(pool.get_ref())
        .await
        .unwrap_or(0);

    Ok(success_response(Some(json!({
        "online": online,
        "offline": enabled.saturating_sub(online),
        "disabled": disabled,
        "total": enabled + disabled
    }))))
}

/// 车辆类型分布
#[utoipa::path(
    get,
    path = "/api/v1/statistics/vehicle-types",
    tag = "Statistics",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_vehicle_type_statistics(pool: web::Data<sqlx::PgPool>) -> AppResult<HttpResponse> {
    let rows = sqlx::query(
        r#"SELECT COALESCE(NULLIF(TRIM(vehicle_type), ''), '未分类') AS vehicle_type, COUNT(*) AS cnt
           FROM vehicles GROUP BY 1 ORDER BY cnt DESC"#,
    )
    .fetch_all(pool.get_ref())
    .await
    .unwrap_or_default();

    let distribution: Vec<serde_json::Value> = rows
        .iter()
        .map(|r| {
            json!({
                "type": r.get::<String, _>("vehicle_type"),
                "count": r.get::<i64, _>("cnt")
            })
        })
        .collect();

    Ok(success_response(Some(
        json!({ "distribution": distribution }),
    )))
}

/// 车辆分组统计
///
/// 注: 当前 schema 中 vehicle_groups 无成员关联表，vehicle_count 暂为 0，
/// 待成员表落地后补充真实值
#[utoipa::path(
    get,
    path = "/api/v1/statistics/vehicle-groups",
    tag = "Statistics",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_vehicle_group_statistics(
    pool: web::Data<sqlx::PgPool>,
) -> AppResult<HttpResponse> {
    let rows = sqlx::query("SELECT group_id, group_name FROM vehicle_groups ORDER BY group_id")
        .fetch_all(pool.get_ref())
        .await
        .unwrap_or_default();

    let groups: Vec<serde_json::Value> = rows
        .iter()
        .map(|r| {
            json!({
                "group_id": r.get::<i32, _>("group_id"),
                "group_name": r.get::<String, _>("group_name"),
                "vehicle_count": 0
            })
        })
        .collect();

    Ok(success_response(Some(json!({
        "groups": groups,
        "note": "车辆分组成员关联表尚未落地，vehicle_count 暂为 0"
    }))))
}

/// 报警统计：按报警类型分组计数，支持时间区间与类型过滤
#[utoipa::path(
    get,
    path = "/api/v1/statistics/alarm-stats",
    tag = "Statistics",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_alarm_statistics(
    pool: web::Data<sqlx::PgPool>,
    query: web::Query<AlarmStatsQuery>,
) -> AppResult<HttpResponse> {
    let mut sql = String::from("SELECT alert_type, COUNT(*) AS cnt FROM alerts WHERE 1=1");
    if query.start_time.is_some() {
        sql.push_str(" AND created_at >= $1::timestamp");
    }
    if query.end_time.is_some() {
        sql.push_str(" AND created_at <= $2::timestamp");
    }
    if query.alert_type.is_some() {
        sql.push_str(" AND alert_type = $3");
    }
    sql.push_str(" GROUP BY alert_type ORDER BY cnt DESC");

    let mut q = sqlx::query(&sql);
    if let Some(s) = &query.start_time {
        q = q.bind(s);
    }
    if let Some(e) = &query.end_time {
        q = q.bind(e);
    }
    if let Some(t) = &query.alert_type {
        q = q.bind(t);
    }

    let rows = q.fetch_all(pool.get_ref()).await.unwrap_or_default();
    let stats: Vec<serde_json::Value> = rows
        .iter()
        .map(|r| {
            json!({
                "type": r.get::<String, _>("alert_type"),
                "count": r.get::<i64, _>("cnt")
            })
        })
        .collect();

    let total: i64 = stats.iter().map(|s| s["count"].as_i64().unwrap_or(0)).sum();
    Ok(success_response(Some(
        json!({ "stats": stats, "total": total }),
    )))
}

/// 24 小时报警趋势（按小时分桶；在线数无历史快照口径，恒为 0）
#[utoipa::path(
    get,
    path = "/api/v1/statistics/hourly-trend",
    tag = "Statistics",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_hourly_trend_statistics(
    pool: web::Data<sqlx::PgPool>,
    query: web::Query<TimeRangeQuery>,
) -> AppResult<HttpResponse> {
    let mut sql = String::from(
        r#"SELECT to_char(date_trunc('hour', created_at), 'YYYY-MM-DD HH24:00') AS hour,
                  COUNT(*) AS cnt
           FROM alerts WHERE 1=1"#,
    );
    if query.start_time.is_some() {
        sql.push_str(" AND created_at >= $1::timestamp");
    }
    if query.end_time.is_some() {
        sql.push_str(" AND created_at <= $2::timestamp");
    }
    sql.push_str(" GROUP BY 1 ORDER BY 1");

    let mut q = sqlx::query(&sql);
    if let Some(s) = &query.start_time {
        q = q.bind(s);
    }
    if let Some(e) = &query.end_time {
        q = q.bind(e);
    }

    let rows = q.fetch_all(pool.get_ref()).await.unwrap_or_default();
    let trend: Vec<serde_json::Value> = rows
        .iter()
        .map(|r| {
            json!({
                "hour": r.get::<String, _>("hour"),
                "alarm": r.get::<i64, _>("cnt"),
                "online": 0
            })
        })
        .collect();

    Ok(success_response(Some(json!({ "trend": trend }))))
}

/// 传感器趋势
///
/// 当前 schema 无独立传感器数据表，按诚实原则返回空序列并注明原因，
/// 前端图表将渲染为空状态而非误导性的假数据
#[utoipa::path(
    get,
    path = "/api/v1/statistics/sensor-trend",
    tag = "Statistics",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_sensor_trend_statistics(
    _pool: web::Data<sqlx::PgPool>,
    query: web::Query<SensorTrendQuery>,
) -> AppResult<HttpResponse> {
    Ok(success_response(Some(json!({
        "vehicleId": query.vehicle_id,
        "sensorType": query.sensor_type,
        "points": [],
        "note": "传感器数据表尚未落地，暂无历史趋势数据"
    }))))
}

/// 里程统计：基于 vehicle_gps_history 相邻点位球面距离（haversine）累加
#[utoipa::path(
    get,
    path = "/api/v1/statistics/mileage-stats",
    tag = "Statistics",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_mileage_statistics(
    pool: web::Data<sqlx::PgPool>,
    query: web::Query<VehicleRangeQuery>,
) -> AppResult<HttpResponse> {
    let mut sql = String::from(
        r#"WITH ordered AS (
               SELECT vehicle_id, latitude, longitude,
                      LAG(latitude) OVER w AS prev_lat,
                      LAG(longitude) OVER w AS prev_lng
               FROM vehicle_gps_history
               WHERE 1=1"#,
    );
    if query.vehicle_id.is_some() {
        sql.push_str(" AND vehicle_id = $1");
    }
    if query.start_time.is_some() {
        sql.push_str(" AND timestamp >= $2::timestamptz");
    }
    if query.end_time.is_some() {
        sql.push_str(" AND timestamp <= $3::timestamptz");
    }
    sql.push_str(
        r#" WINDOW w AS (PARTITION BY vehicle_id ORDER BY timestamp)
           )
           SELECT o.vehicle_id, v.license_plate,
                  ROUND((COALESCE(SUM(
                      6371.0 * 2 * ASIN(SQRT(
                          POWER(SIN(RADIANS(o.latitude - o.prev_lat) / 2), 2) +
                          COS(RADIANS(o.prev_lat)) * COS(RADIANS(o.latitude)) *
                          POWER(SIN(RADIANS(o.longitude - o.prev_lng) / 2), 2)
                      ))
                  ), 0))::numeric, 2)::float8 AS mileage_km
           FROM ordered o
           JOIN vehicles v ON v.vehicle_id = o.vehicle_id
           WHERE o.prev_lat IS NOT NULL
           GROUP BY o.vehicle_id, v.license_plate
           ORDER BY mileage_km DESC
           LIMIT 500"#,
    );

    let mut q = sqlx::query(&sql);
    if let Some(id) = query.vehicle_id {
        q = q.bind(id);
    }
    if let Some(s) = &query.start_time {
        q = q.bind(s);
    }
    if let Some(e) = &query.end_time {
        q = q.bind(e);
    }

    let rows = q.fetch_all(pool.get_ref()).await.unwrap_or_default();
    let vehicles: Vec<serde_json::Value> = rows
        .iter()
        .map(|r| {
            json!({
                "vehicle_id": r.get::<i32, _>("vehicle_id"),
                "license_plate": r.get::<String, _>("license_plate"),
                "mileage_km": r.get::<f64, _>("mileage_km")
            })
        })
        .collect();

    Ok(success_response(Some(json!({ "vehicles": vehicles }))))
}

/// 油耗统计：油位/加油数据源尚未接入，返回空序列并注明原因
#[utoipa::path(
    get,
    path = "/api/v1/statistics/fuel-stats",
    tag = "Statistics",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_fuel_statistics(
    _pool: web::Data<sqlx::PgPool>,
    _query: web::Query<VehicleRangeQuery>,
) -> AppResult<HttpResponse> {
    Ok(success_response(Some(json!({
        "vehicles": [],
        "note": "油位/加油数据源尚未接入，暂无油耗统计数据"
    }))))
}

/// 导出统计报表（CSV）
#[utoipa::path(
    post,
    path = "/api/v1/statistics/export",
    tag = "Statistics",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn export_statistics(
    pool: web::Data<sqlx::PgPool>,
    body: web::Json<ExportRequest>,
) -> AppResult<HttpResponse> {
    let export_type = body.export_type.as_deref().unwrap_or("vehicles");

    let (filename, csv) = match export_type {
        "alarm" | "alarms" => {
            let rows = sqlx::query(
                r#"SELECT alert_type, severity, status, created_at
                   FROM alerts
                   WHERE ($1::timestamp IS NULL OR created_at >= $1::timestamp)
                     AND ($2::timestamp IS NULL OR created_at <= $2::timestamp)
                   ORDER BY created_at DESC LIMIT 10000"#,
            )
            .bind(&body.start_time)
            .bind(&body.end_time)
            .fetch_all(pool.get_ref())
            .await
            .unwrap_or_default();

            let mut buf = String::from("alert_type,severity,status,created_at\n");
            for r in &rows {
                buf.push_str(&format!(
                    "{},{},{},{}\n",
                    r.get::<String, _>("alert_type"),
                    r.get::<String, _>("severity"),
                    r.get::<i32, _>("status"),
                    r.get::<chrono::NaiveDateTime, _>("created_at")
                ));
            }
            ("alarm_statistics.csv", buf)
        },
        _ => {
            // 默认导出车辆概览
            let rows = sqlx::query(
                r#"SELECT v.vehicle_id, v.license_plate, v.vehicle_type, v.status,
                          COALESCE(vl.latitude, 0) AS latitude,
                          COALESCE(vl.longitude, 0) AS longitude
                   FROM vehicles v
                   LEFT JOIN vehicle_locations vl ON vl.vehicle_id = v.vehicle_id
                   ORDER BY v.vehicle_id"#,
            )
            .fetch_all(pool.get_ref())
            .await
            .unwrap_or_default();

            let mut buf =
                String::from("vehicle_id,license_plate,vehicle_type,status,latitude,longitude\n");
            for r in &rows {
                buf.push_str(&format!(
                    "{},{},{},{},{},{}\n",
                    r.get::<i32, _>("vehicle_id"),
                    r.get::<String, _>("license_plate"),
                    r.get::<String, _>("vehicle_type"),
                    r.get::<i32, _>("status"),
                    r.get::<f64, _>("latitude"),
                    r.get::<f64, _>("longitude")
                ));
            }
            ("vehicle_statistics.csv", buf)
        },
    };

    Ok(HttpResponse::Ok()
        .insert_header(("Content-Type", "text/csv; charset=utf-8"))
        .insert_header((
            "Content-Disposition",
            format!("attachment; filename=\"{}\"", filename),
        ))
        .body(csv))
}

/// 统计路由配置
pub fn configure_statistics_routes(cfg: &mut web::ServiceConfig) {
    cfg.route("/statistics", web::get().to(get_dashboard_statistics))
        .route(
            "/statistics/vehicles",
            web::get().to(get_vehicle_statistics),
        )
        .route("/statistics/devices", web::get().to(get_device_statistics))
        .route(
            "/statistics/weighing",
            web::get().to(get_weighing_statistics),
        )
        .route("/statistics/custom", web::get().to(get_custom_statistics))
        .route(
            "/statistics/safety-ranking",
            web::get().to(get_safety_ranking),
        )
        .route(
            "/statistics/transport",
            web::get().to(get_transport_statistics),
        )
        // === 前端监控大屏补充端点 ===
        .route(
            "/statistics/vehicle-status",
            web::get().to(get_vehicle_status_statistics),
        )
        .route(
            "/statistics/vehicle-types",
            web::get().to(get_vehicle_type_statistics),
        )
        .route(
            "/statistics/vehicle-groups",
            web::get().to(get_vehicle_group_statistics),
        )
        .route(
            "/statistics/alarm-stats",
            web::get().to(get_alarm_statistics),
        )
        .route(
            "/statistics/hourly-trend",
            web::get().to(get_hourly_trend_statistics),
        )
        .route(
            "/statistics/sensor-trend",
            web::get().to(get_sensor_trend_statistics),
        )
        .route(
            "/statistics/mileage-stats",
            web::get().to(get_mileage_statistics),
        )
        .route("/statistics/fuel-stats", web::get().to(get_fuel_statistics))
        .route("/statistics/export", web::post().to(export_statistics));
}
