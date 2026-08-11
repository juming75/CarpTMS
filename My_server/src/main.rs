//! # CarpTMS Server
//!
//! Transportation Management System (TMS) 主服务器
//!
//! ## 智能架构模式
//! 系统默认以单体DDD模式启动，通过智能监控自动决定是否需要切换到微服务架构：
//! - 当数据量、负载、QPS等指标超过阈值时，自动建议切换到微服务
//! - 支持手动覆盖自动决策
//!
//! ## 架构改进 (v1.3)
//! - ServiceContainer 替代 ServerState 30+ 字段，按限界上下文分组
//! - Platform ServiceBus 统一单体和微服务模式的服务发现
//! - BFF 层作为前端专用数据聚合网关
//!
//! ## 服务端口
//! - HTTP API: 8082 | Truck Scale: 9808 | Client API: 9809 | WebSocket: 8089
//!
//! ## 初始化流程
//! main.rs 仅负责早期初始化（panic钩子、.env、日志、指标、特性开关），
//! 所有后续初始化步骤（监控、服务容器、网关等）委托给 `init::startup::run()`。

#![recursion_limit = "512"]

use carptms::init;
use carptms::logging::init_log_manager;
use carptms::tracing::shutdown_tracing;
use carptms::utils::log::{init_logging, load_log_config_from_env};

/// 主函数 - 启动CarpTMS服务器
#[actix_rt::main]
async fn main() -> std::io::Result<()> {
    // ===== 步骤0: 全局 panic 钩子 =====
    // 捕获未处理的 panic，记录日志后优雅退出
    std::panic::set_hook(Box::new(|panic_info| {
        let msg = if let Some(s) = panic_info.payload().downcast_ref::<&str>() {
            s.to_string()
        } else if let Some(s) = panic_info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "Unknown panic".to_string()
        };
        let location = panic_info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown location".to_string());
        eprintln!("[PANIC] {} at {}", msg, location);
        tracing::error!("[PANIC] {} at {}", msg, location);
    }));

    // ===== 步骤1: 加载 .env 文件 =====
    // [P0修复] Windows服务启动时工作目录可能不正确，尝试多个路径加载.env
    let env_loaded = dotenvy::dotenv().is_ok()
        || dotenvy::from_path("D:/carptms/.env").is_ok()
        || dotenvy::from_path(".env").is_ok()
        || dotenvy::from_path("../.env").is_ok()
        || dotenvy::from_path("../../My_server/.env").is_ok();

    if !env_loaded {
        eprintln!("[WARN] Failed to load .env file from any known path");
    } else {
        eprintln!("[INFO] Successfully loaded .env file");
    }

    // [方案A] 强制设置日志级别和目录默认值
    // ⚠️ 用户规范：日志只保留5类有价值信息，其他一律 warn 级别抑制
    if std::env::var("RUST_LOG").is_err() {
        eprintln!(
            "[INFO] RUST_LOG not set, forcing to selective level (warn + 5 valuable categories)"
        );
        std::env::set_var(
            "RUST_LOG",
            "warn,\
             carptms::video=info,\
             carptms::protocols::jt1078=info,\
             carptms::protocols::jt808=info,\
             carptms::init::protocol_handlers=info,\
             carptms::gateway::tcp_server_fixed=info,\
             carptms::routes::auth=info,\
             carptms::middleware::auth=info,\
             carptms::security=info,\
             carptms::services::alarm=info,\
             carptms::errors=info,\
             carptms::routes::video=info,\
             carptms::video::jt1078=info",
        );
    }

    if std::env::var("LOG_DIRECTORY").is_err() {
        eprintln!("[INFO] LOG_DIRECTORY not set, forcing to 'D:/CarpTMS/My_server/logs'");
        std::env::set_var("LOG_DIRECTORY", "D:/CarpTMS/My_server/logs");
    }

    // ===== 步骤2: 初始化追踪和日志 =====
    let log_config = load_log_config_from_env();
    eprintln!(
        "[DEBUG] Log directory: {}",
        log_config.log_directory.display()
    );
    eprintln!("[DEBUG] RUST_LOG level: {:?}", std::env::var("RUST_LOG"));

    if let Err(e) = init_logging(log_config).await {
        eprintln!("[ERROR] Failed to initialize logging: {}", e);
    } else {
        eprintln!("[INFO] Logging system initialized successfully");
    }
    let _ = init_log_manager(10000);

    // ===== 步骤3: 初始化监控指标和特性开关 =====
    carptms::metrics::init_metrics();

    let feature_flags = std::sync::Arc::new(carptms::feature_flags::FeatureFlagManager::new());
    tracing::info!(
        "Feature flags initialized ({} features)",
        feature_flags.get_all_flags().await.len()
    );

    // 初始化内存监控和限制
    let memory_monitor_config = carptms::performance::MemoryMonitorConfig {
        warning_threshold: 80.0,
        critical_threshold: 90.0,
        check_interval: std::time::Duration::from_secs(60),
        memory_limit: Some(32 * 1024 * 1024 * 1024),
        enable_memory_limit: false,
        history_retention: std::time::Duration::from_secs(24 * 60 * 60),
        alert_cooldown: std::time::Duration::from_secs(5 * 60),
    };

    let memory_limit_service =
        carptms::performance::MemoryLimitService::new(memory_monitor_config, None);
    memory_limit_service.start();
    tracing::info!("Memory limit service started (warning: 80%, critical: 90%, limit: 32GB)");

    // 初始化资源告警服务
    let resource_alert_config = carptms::performance::ResourceAlertConfig {
        cpu_threshold: 80.0,
        memory_threshold: 85.0,
        disk_threshold: 90.0,
        check_interval: std::time::Duration::from_secs(60),
        cooldown_period: std::time::Duration::from_secs(300),
    };

    let resource_alert_service =
        carptms::performance::ResourceAlertService::new(resource_alert_config);
    tokio::spawn(async move {
        resource_alert_service.start().await;
    });
    tracing::info!("Resource alert service started");

    tracing::info!("Starting CarpTMS server...");

    // ===== 步骤4: 生产环境安全检查 =====
    if let Err(e) = carptms::config::secret_manager::validate_production_config() {
        tracing::error!("{}", e);
        return Err(std::io::Error::other(e));
    }

    let is_production = std::env::var("APP_ENV").unwrap_or_default() == "production"
        || std::env::var("PRODUCTION_MODE").unwrap_or_default() == "true";
    let is_staging = std::env::var("APP_ENV").unwrap_or_default() == "staging";
    // P1: staging 环境也视为类生产，执行相同的安全检查
    if is_production || is_staging {
        let env_label = if is_staging { "staging" } else { "production" };
        let log_level = std::env::var("RUST_LOG").unwrap_or_else(|_| "info".to_string());
        if log_level == "debug" || log_level == "trace" || log_level == "info" {
            tracing::warn!(
                "{} WARNING: RUST_LOG={} is too verbose for {}. \
                 Consider using 'warn' or 'error' to avoid exposing sensitive data in logs.",
                env_label.to_uppercase(),
                log_level,
                env_label
            );
        }
    } else {
        tracing::info!("Development mode detected — relaxed security checks");
    }

    // ===== 步骤5: 加载配置并初始化 =====
    let (app_config, redis_client) = init::init_all()
        .await
        .map_err(|e| std::io::Error::other(format!("Failed to initialize: {}", e)))?;

    // ===== 步骤6-14: 委托给 startup 模块 =====
    // 包含：监控系统、自愈引擎、JWT检查、基础设施、ServiceContainer、
    // 服务注册表、蓝绿部署、后台任务、边缘计算、传感器、服务网格、
    // 缓存预热、平台服务总线、HTTPS检查、API Gateway
    init::startup::run(&app_config, &redis_client).await?;

    // ===== 步骤15: 关闭 — 保存连接快照 =====
    tracing::info!("Server shutting down, saving connection snapshot...");
    carptms::services::connection_snapshot::save_snapshot().await;
    tracing::info!("Connection snapshot saved to Redis");

    shutdown_tracing();
    tracing::info!("Server shutdown complete");

    Ok(())
}
