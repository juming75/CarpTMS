//! 仪表盘相关路由

use actix_web::{web, HttpResponse};
use tracing::debug;

/// 计算环比变化百分比：(当期-前期)/前期*100，前期为 0 时返回 None
fn change_pct(current: f64, previous: f64) -> Option<f64> {
    if previous.abs() < f64::EPSILON {
        return None;
    }
    let pct = (current - previous) / previous * 100.0;
    Some((pct * 10.0).round() / 10.0)
}

/// 获取仪表盘统计数据
///
/// [Phase3-A1] Redis 缓存 TTL=10s，写侧事务提交后主动失效
#[utoipa::path(
    get,
    path = "/api/v1/dashboard/stats",
    tag = "Dashboard",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_dashboard_stats(pool: web::Data<sqlx::PgPool>) -> HttpResponse {
    let cache_key = "dashboard:stats";

    // 尝试从 Redis 读取缓存
    if let Ok(Some(cached)) = crate::redis::get_cache::<serde_json::Value>(cache_key).await {
        debug!("[Dashboard] cache hit: {}", cache_key);
        return HttpResponse::Ok().json(cached);
    }

    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let yesterday = (chrono::Utc::now() - chrono::Duration::days(1))
        .format("%Y-%m-%d")
        .to_string();

    // 在线判定统一阈值: ONLINE_THRESHOLD_SECS = 60 (见 domain::iot::online_status)
    // 优先检查 vehicle_locations.timestamp（实时位置表，比 vehicles.last_gps_time 更新更频繁）
    let online_vehicles: (i64,) = sqlx::query_as(
        r#"SELECT COUNT(DISTINCT v.vehicle_id) FROM vehicles v
           LEFT JOIN vehicle_locations vl ON v.vehicle_id = vl.vehicle_id
           WHERE v.status = 1 AND 
                 (vl.timestamp > NOW() - INTERVAL '60 seconds' OR 
                  v.last_gps_time > NOW() - INTERVAL '60 seconds')"#,
    )
    .fetch_one(pool.get_ref())
    .await
    .unwrap_or((0,));

    let today_orders: (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM orders WHERE DATE(created_at) = $1")
            .bind(&today)
            .fetch_one(pool.get_ref())
            .await
            .unwrap_or((0,));

    let pending_orders: (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM orders WHERE status = 'pending'")
            .fetch_one(pool.get_ref())
            .await
            .unwrap_or((0,));

    let today_income: (Option<f64>,) = sqlx::query_as(
        "SELECT COALESCE(SUM(total_amount), 0) FROM orders WHERE DATE(created_at) = $1 AND status != 'cancelled'"
    )
    .bind(&today)
    .fetch_one(pool.get_ref())
    .await
    .unwrap_or((Some(0.0),));

    // === 对比统计：昨日同口径数据，用于计算环比变化 ===
    let yesterday_orders: (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM orders WHERE DATE(created_at) = $1")
            .bind(&yesterday)
            .fetch_one(pool.get_ref())
            .await
            .unwrap_or((0,));

    let yesterday_income: (Option<f64>,) = sqlx::query_as(
        "SELECT COALESCE(SUM(total_amount), 0) FROM orders WHERE DATE(created_at) = $1 AND status != 'cancelled'"
    )
    .bind(&yesterday)
    .fetch_one(pool.get_ref())
    .await
    .unwrap_or((Some(0.0),));

    // 昨日上报过位置的车辆数（与当前在线数对比的唯一可用历史口径）
    let yesterday_active_vehicles: (i64,) = sqlx::query_as(
        "SELECT COUNT(DISTINCT vehicle_id) FROM vehicle_locations WHERE timestamp >= $1::date AND timestamp < ($1::date + INTERVAL '1 day')"
    )
    .bind(&yesterday)
    .fetch_one(pool.get_ref())
    .await
    .unwrap_or((0,));

    let today_income_val = today_income.0.unwrap_or(0.0);
    let changes = serde_json::json!({
        "todayOrders": change_pct(today_orders.0 as f64, yesterday_orders.0 as f64),
        "onlineVehicles": change_pct(online_vehicles.0 as f64, yesterday_active_vehicles.0 as f64),
        "todayIncome": change_pct(today_income_val, yesterday_income.0.unwrap_or(0.0)),
        // 待处理订单为存量指标，无昨日同口径基线，不下发变化率
        "pendingOrders": null
    });

    let body = serde_json::json!({
        "todayOrders": today_orders.0,
        "onlineVehicles": online_vehicles.0,
        "todayIncome": today_income_val,
        "pendingOrders": pending_orders.0,
        "changes": changes
    });

    // 写入 Redis 缓存, TTL=10s
    let _ = crate::redis::set_cache(cache_key, &body, 10).await;

    HttpResponse::Ok().json(body)
}

/// 获取仪表盘最新动态
#[utoipa::path(
    get,
    path = "/api/v1/dashboard/dynamics",
    tag = "Dashboard",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_dashboard_dynamics(pool: web::Data<sqlx::PgPool>) -> HttpResponse {
    let dynamics: Vec<(uuid::Uuid, String, String, String, chrono::NaiveDateTime)> = sqlx::query_as(
        r#"SELECT id, title, description, type, created_at
           FROM (
               SELECT id, title, description, 'warning' as type, created_at FROM alerts ORDER BY created_at DESC LIMIT 3
               UNION ALL
               SELECT id, CONCAT('订单 ', order_no), CONCAT('状态: ', status), 'info' as type, created_at FROM orders ORDER BY created_at DESC LIMIT 3
               UNION ALL
               SELECT id, CONCAT('车辆 ', license_plate, ' 上线'), '设备已连接', 'success' as type, updated_at as created_at FROM vehicles WHERE status = 1 ORDER BY updated_at DESC LIMIT 2
           ) sub
           ORDER BY created_at DESC
           LIMIT 10"#
    )
    .fetch_all(pool.get_ref())
    .await
    .unwrap_or_default();

    let result: Vec<serde_json::Value> = dynamics
        .into_iter()
        .map(|(id, title, description, dtype, time)| {
            serde_json::json!({
                "id": id.to_string(),
                "title": title,
                "description": description,
                "time": time.format("%Y-%m-%d %H:%M:%S").to_string(),
                "type": dtype
            })
        })
        .collect();

    HttpResponse::Ok().json(result)
}

/// 获取仪表盘待处理事项
#[utoipa::path(
    get,
    path = "/api/v1/dashboard/tasks",
    tag = "Dashboard",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_dashboard_tasks(pool: web::Data<sqlx::PgPool>) -> HttpResponse {
    let unprocessed_alerts: (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM alerts WHERE status = 'pending'")
            .fetch_one(pool.get_ref())
            .await
            .unwrap_or((0,));

    let pending_orders: (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM orders WHERE status = 'pending'")
            .fetch_one(pool.get_ref())
            .await
            .unwrap_or((0,));

    let offline_devices: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM vehicles WHERE status = 0")
        .fetch_one(pool.get_ref())
        .await
        .unwrap_or((0,));

    let tasks = serde_json::json!([
        {
            "id": "1",
            "title": format!("处理 {} 条未处理告警", unprocessed_alerts.0),
            "priority": if unprocessed_alerts.0 > 10 { "high" } else { "medium" },
            "status": "pending",
            "count": unprocessed_alerts.0
        },
        {
            "id": "2",
            "title": format!("审核 {} 个待处理订单", pending_orders.0),
            "priority": "medium",
            "status": "pending",
            "count": pending_orders.0
        },
        {
            "id": "3",
            "title": format!("检查 {} 台离线设备", offline_devices.0),
            "priority": "low",
            "status": "pending",
            "count": offline_devices.0
        }
    ]);

    HttpResponse::Ok().json(tasks)
}

/// 配置仪表盘路由
pub fn configure_dashboard_routes(cfg: &mut web::ServiceConfig) {
    cfg.route("/dashboard/stats", web::get().to(get_dashboard_stats))
        .route("/dashboard/dynamics", web::get().to(get_dashboard_dynamics))
        .route("/dashboard/tasks", web::get().to(get_dashboard_tasks));
}
