//! /! 健康检查处理器
//!
//! 策略:优先复用已有 PgPool 连接池(零额外开销),
//! 仅在直接调用(无 app_data)时创建临时连接。

use super::enhanced::get_enhanced_health_checker;
use actix_web::{web, HttpResponse};
use sqlx::PgPool;

/// 健康检查端点(深度检查)
///
/// # 依赖
/// - `web::Data<PgPool>`: 从 app_data 注入已有连接池(推荐路径)
///
/// # 行为
/// - 数据库连接正常 → 200
/// - 数据库连接失败 → 500
/// - Redis 可用 → status.redis = "ok",不可用 → "warn"(不影响整体状态)
/// - 包含缓存命中率检查
/// - 当 pool 未注册时直接返回 error，不 fallback 到临时连接
#[utoipa::path(
    get,
    path = "/api/health",
    responses(
        (status = 200, description = "服务健康"),
        (status = 500, description = "服务不健康")
    )
)]
pub async fn health_check(pool: web::Data<PgPool>) -> HttpResponse {
    let r = pool.get_ref();
    let db_pool_size = r.size();
    let db_pool_idle = r.num_idle() as u32;

    // 直接使用共享连接池执行健康查询
    let db_status = match sqlx::query("SELECT 1").fetch_one(r).await {
        Ok(_) => (String::from("ok"), String::new()),
        Err(e) => {
            let msg = format!("{:?}", e);
            tracing::error!("Health check DB query failed: {}", msg);
            (String::from("error"), msg)
        },
    };

    let redis_status = match crate::redis::is_redis_available().await {
        true => "ok",
        false => "warn",
    };

    // 获取缓存命中率（含 JT1078 HeaderLayoutCache 单独统计）
    let cache_stats = get_cache_stats().await;
    let jt1078_cache = crate::protocols::jt1078::get_header_cache_stats();

    let overall_status = if db_status.0 == "ok" { "ok" } else { "error" };

    // P1: 系统资源信息（spawn_blocking 避免阻塞 async 运行时）
    let sys_metrics = tokio::task::spawn_blocking(gather_system_metrics)
        .await
        .unwrap_or_else(|e| {
            tracing::warn!("Failed to gather system metrics: {}", e);
            SystemMetrics {
                memory_used_mb: 0,
                memory_total_mb: 0,
                memory_percent: 0.0,
                cpu_load_avg_1m: 0.0,
                cpu_load_avg_5m: 0.0,
                cpu_load_avg_15m: 0.0,
                uptime_seconds: 0,
            }
        });

    let response = serde_json::json!({
        "status": overall_status,
        "service": "tms_server",
        "version": env!("CARGO_PKG_VERSION"),
        "timestamp": chrono::Local::now().naive_local(),
        "dependencies": {
            "database": db_status.0,
            "redis": redis_status
        },
        "resources": {
            "memory": {
                "used_mb": sys_metrics.memory_used_mb,
                "total_mb": sys_metrics.memory_total_mb,
                "percent": sys_metrics.memory_percent
            },
            "cpu": {
                "load_avg_1m": sys_metrics.cpu_load_avg_1m,
                "load_avg_5m": sys_metrics.cpu_load_avg_5m,
                "load_avg_15m": sys_metrics.cpu_load_avg_15m
            },
            "uptime_seconds": sys_metrics.uptime_seconds
        },
        "database_pool": {
            "size": db_pool_size,
            "idle": db_pool_idle,
            "active": db_pool_size.saturating_sub(db_pool_idle)
        },
        "cache": {
            "hit_rate": cache_stats.hit_rate,
            "hits": cache_stats.hits,
            "misses": cache_stats.misses,
            "jt1078_header_layout": {
                "total_calls": jt1078_cache.total_calls,
                "hits": jt1078_cache.hits,
                "misses": jt1078_cache.misses,
                "writes": jt1078_cache.writes,
                "cache_entries": jt1078_cache.cache_entries,
                "hit_rate": jt1078_cache.hit_rate,
                "invalidate_reasons": {
                    "ttl_expires": jt1078_cache.ttl_expires,
                    "layout_mismatches": jt1078_cache.layout_mismatches,
                    "sim_collisions": jt1078_cache.sim_collisions,
                    "validation_fails": jt1078_cache.validation_fails,
                    "total_invalidates": jt1078_cache.invalidates,
                }
            }
        },
        "errors": {
            "database": db_status.1
        },
        "hostname": hostname::get()
            .ok()
            .and_then(|h: std::ffi::OsString| h.into_string().ok())
            .unwrap_or_else(|| "unknown".to_string()),
        "pool_source": "shared"
    });

    if overall_status == "ok" {
        HttpResponse::Ok().json(response)
    } else {
        HttpResponse::InternalServerError().json(response)
    }
}

/// P1: 收集系统资源指标
struct SystemMetrics {
    memory_used_mb: u64,
    memory_total_mb: u64,
    memory_percent: f64,
    cpu_load_avg_1m: f64,
    cpu_load_avg_5m: f64,
    cpu_load_avg_15m: f64,
    uptime_seconds: u64,
}

fn gather_system_metrics() -> SystemMetrics {
    use sysinfo::System;

    let mut sys = System::new_all();
    std::thread::sleep(std::time::Duration::from_millis(100));
    sys.refresh_all();

    let total_memory = sys.total_memory();
    let used_memory = sys.used_memory();
    let load_avg = System::load_average();

    // 使用sysinfo获取真实系统运行时间
    let uptime = System::uptime();

    SystemMetrics {
        memory_used_mb: (used_memory / 1024 / 1024),
        memory_total_mb: (total_memory / 1024 / 1024),
        memory_percent: if total_memory > 0 {
            (used_memory as f64 / total_memory as f64) * 100.0
        } else {
            0.0
        },
        cpu_load_avg_1m: (load_avg.one * 100.0).round() / 100.0,
        cpu_load_avg_5m: (load_avg.five * 100.0).round() / 100.0,
        cpu_load_avg_15m: (load_avg.fifteen * 100.0).round() / 100.0,
        uptime_seconds: uptime,
    }
}

/// P1: 数据库连接池监控端点（`GET /api/health/pool`）
#[utoipa::path(
    get,
    path = "/api/health/pool",
    tag = "Health",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn pool_stats(pool: web::Data<PgPool>) -> HttpResponse {
    let r = pool.get_ref();
    let size = r.size();
    let idle = r.num_idle() as u32;
    let active = size.saturating_sub(idle);

    let status = if active < size.saturating_sub(2) {
        "healthy"
    } else if active < size {
        "warn"
    } else {
        "critical"
    };

    HttpResponse::Ok().json(serde_json::json!({
        "pool": {
            "size": size,
            "idle": idle,
            "active": active,
            "percent_used": if size > 0 { (active as f64 / size as f64 * 100.0).round() } else { 0.0 },
            "status": status
        },
        "timestamp": chrono::Local::now().naive_local()
    }))
}

/// 就绪检查端点(用于Kubernetes readiness probe)
///
/// # 依赖
/// - `web::Data<PgPool>`: 从 app_data 注入已有连接池
///
/// # 行为
/// - 数据库和Redis都可用 → 200
/// - 任一依赖不可用 → 503
#[utoipa::path(
    get,
    path = "/api/health/ready",
    responses(
        (status = 200, description = "服务就绪"),
        (status = 503, description = "服务未就绪")
    )
)]
pub async fn readiness_check(pool: web::Data<PgPool>) -> HttpResponse {
    // 检查数据库连接
    let db_status = match sqlx::query("SELECT 1").fetch_one(pool.get_ref()).await {
        Ok(_) => "ok",
        Err(e) => {
            tracing::error!("Database readiness check failed: {:?}", e);
            "error"
        },
    };

    // 检查Redis连接
    let redis_status = match crate::redis::is_redis_available().await {
        true => "ok",
        false => {
            tracing::error!("Redis readiness check failed");
            "error"
        },
    };

    let overall_status = if db_status == "ok" && redis_status == "ok" {
        "ok"
    } else {
        "error"
    };

    let response = serde_json::json!({
        "status": overall_status,
        "service": "tms_server",
        "timestamp": chrono::Local::now().naive_local(),
        "dependencies": {
            "database": db_status,
            "redis": redis_status
        }
    });

    if overall_status == "ok" {
        HttpResponse::Ok().json(response)
    } else {
        HttpResponse::ServiceUnavailable().json(response)
    }
}

/// 存活检查端点(用于Kubernetes liveness probe)
///
/// # 行为
/// - 服务运行中 → 200
/// - 服务未运行 → 503
#[utoipa::path(
    get,
    path = "/api/health/live",
    responses(
        (status = 200, description = "服务存活"),
        (status = 503, description = "服务未存活")
    )
)]
pub async fn liveness_check() -> HttpResponse {
    let response = serde_json::json!({
        "status": "ok",
        "service": "tms_server",
        "timestamp": chrono::Local::now().naive_local()
    });

    HttpResponse::Ok().json(response)
}

/// 缓存统计信息
struct CacheStats {
    hit_rate: f64,
    hits: u64,
    misses: u64,
}

/// 获取缓存统计信息
async fn get_cache_stats() -> CacheStats {
    // 尝试检查Redis连接
    let redis_available = crate::redis::is_redis_available().await;

    // 由于VehicleCache没有统计方法,我们返回基本的缓存状态
    CacheStats {
        hit_rate: if redis_available { 0.0 } else { -1.0 },
        hits: 0,
        misses: 0,
    }
}

/// Prometheus指标端点
///
/// # 行为
/// - 返回Prometheus格式的指标数据 → 200
#[utoipa::path(
    get,
    path = "/metrics",
    responses(
        (status = 200, description = "Prometheus metrics"),
    )
)]
pub async fn metrics_endpoint() -> HttpResponse {
    use prometheus::Encoder;

    // 创建一个TextEncoder来编码指标
    let encoder = prometheus::TextEncoder::new();

    // 获取所有注册的指标
    let metric_families = prometheus::gather();

    // 编码指标
    let mut buffer = Vec::new();
    if let Err(e) = encoder.encode(&metric_families, &mut buffer) {
        tracing::error!("Failed to encode metrics: {:?}", e);
        return HttpResponse::InternalServerError().body("Failed to encode metrics");
    }

    // 返回编码后的指标
    HttpResponse::Ok()
        .content_type("text/plain; version=0.0.4")
        .body(buffer)
}

/// 增强的健康检查端点
#[utoipa::path(
    get,
    path = "/api/health/enhanced",
    responses(
        (status = 200, description = "详细的健康状态"),
        (status = 503, description = "服务不健康")
    )
)]
pub async fn enhanced_health_check() -> HttpResponse {
    let checker = get_enhanced_health_checker();
    let health_status = checker.check_health().await;

    let mut status_code = match health_status.status.as_str() {
        "ok" => HttpResponse::Ok(),
        "warn" => HttpResponse::Ok(),
        _ => HttpResponse::ServiceUnavailable(),
    };

    status_code.json(health_status)
}

/// 获取健康检查历史
#[utoipa::path(
    get,
    path = "/api/health/history",
    responses(
        (status = 200, description = "健康检查历史记录"),
    )
)]
pub async fn health_history() -> HttpResponse {
    let checker = get_enhanced_health_checker();
    let history = checker.get_check_history(50); // 获取最近50条记录
    HttpResponse::Ok().json(history)
}

/// 更新健康检查动态配置
#[utoipa::path(
    put,
    path = "/api/health/config",
    responses(
        (status = 200, description = "配置更新成功"),
        (status = 400, description = "无效配置")
    )
)]
pub async fn update_health_config(
    config: web::Json<super::enhanced::DynamicHealthConfig>,
) -> HttpResponse {
    let checker = get_enhanced_health_checker();
    checker.set_config(config.into_inner());
    HttpResponse::Ok().json(serde_json::json!({
        "status": "success",
        "message": "Health check configuration updated"
    }))
}

/// 获取当前健康检查配置
#[utoipa::path(
    get,
    path = "/api/health/config",
    responses(
        (status = 200, description = "当前配置"),
    )
)]
pub async fn get_health_config() -> HttpResponse {
    let checker = get_enhanced_health_checker();
    let config = checker.get_config();
    HttpResponse::Ok().json(config)
}
