//! 仪表盘相关路由

use actix_web::{web, HttpResponse};

/// 获取仪表盘统计数据
pub async fn get_dashboard_stats(pool: web::Data<sqlx::PgPool>) -> HttpResponse {
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();

    let online_vehicles: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM vehicles WHERE status = 1"
    )
    .fetch_one(pool.get_ref())
    .await
    .unwrap_or((0,));

    let today_orders: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM orders WHERE DATE(created_at) = $1"
    )
    .bind(&today)
    .fetch_one(pool.get_ref())
    .await
    .unwrap_or((0,));

    let pending_orders: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM orders WHERE status = 'pending'"
    )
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

    HttpResponse::Ok().json(serde_json::json!({
        "todayOrders": today_orders.0,
        "onlineVehicles": online_vehicles.0,
        "todayIncome": today_income.0.unwrap_or(0.0),
        "pendingOrders": pending_orders.0
    }))
}

/// 获取仪表盘最新动态
pub async fn get_dashboard_dynamics(pool: web::Data<sqlx::PgPool>) -> HttpResponse {
    let dynamics: Vec<(uuid::Uuid, String, String, String, chrono::NaiveDateTime)> = sqlx::query_as(
        r#"SELECT id, title, description, type, created_at
           FROM (
               SELECT id, title, description, 'warning' as type, created_at FROM alerts ORDER BY created_at DESC LIMIT 3
               UNION ALL
               SELECT id, CONCAT('订单 ', order_no), CONCAT('状态: ', status), 'info' as type, created_at FROM orders ORDER BY created_at DESC LIMIT 3
               UNION ALL
               SELECT id, CONCAT('车辆 ', plate_number, ' 上线'), '设备已连接', 'success' as type, updated_at as created_at FROM vehicles WHERE status = 1 ORDER BY updated_at DESC LIMIT 2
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
pub async fn get_dashboard_tasks(pool: web::Data<sqlx::PgPool>) -> HttpResponse {
    let unprocessed_alerts: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM alerts WHERE status = 'pending'"
    )
    .fetch_one(pool.get_ref())
    .await
    .unwrap_or((0,));

    let pending_orders: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM orders WHERE status = 'pending'"
    )
    .fetch_one(pool.get_ref())
    .await
    .unwrap_or((0,));

    let offline_devices: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM vehicles WHERE status = 0"
    )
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
