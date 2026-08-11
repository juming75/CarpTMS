//! /! 应用初始化模块
//!
//! 负责初始化应用所需的各种组件和服务

pub mod database;
pub mod finalize;
pub mod monitoring;
pub mod protocol_handlers;
pub mod redis;
pub mod registry;
pub mod server_starters;
pub mod servers;
pub mod service_container;
pub mod services;
pub mod startup;

use ::redis::Client;
use std::sync::Arc;
use tracing::{error, info, warn};

use crate::init::database::AppConfig;

/// 初始化所有组件
///
/// # 返回值
/// - `Ok((AppConfig, Arc<Client>))` - 初始化成功,返回应用配置和Redis客户端
/// - `Err(std::io::Error)` - 初始化失败
pub async fn init_all() -> std::io::Result<(AppConfig, Arc<Client>)> {
    // 加载环境变量
    dotenvy::dotenv().ok();

    // 初始化监控和追踪
    monitoring::init_monitoring();

    // 加载配置,即使数据库连接失败也会继续
    let app_config: AppConfig = match database::load_config().await {
        Ok(config) => config,
        Err(e) => {
            // 数据库连接失败,返回一个最小的 AppConfig
            warn!(
                "Failed to load configuration: {}, using minimal configuration",
                e
            );

            // 初始化统一配置
            if let Err(e) = crate::config::unified::manager::init_config().await {
                error!("Failed to initialize config: {}", e);
                return Err(std::io::Error::other(format!(
                    "Failed to initialize config: {}",
                    e
                )));
            }

            let unified_config = crate::config::unified::manager::get_config();

            // 创建一个 lazy 连接池（不立即连接，避免 Winsock 服务提供程序问题阻塞服务启动）
            // 即使 DB 暂时不可达，也保证 JT1078 视频服务能监听 9788，让华宝终端可以推流
            let pool = match sqlx::postgres::PgPoolOptions::new()
                .max_connections(unified_config.database.max_connections)
                .min_connections(0)
                .acquire_timeout(std::time::Duration::from_secs(
                    unified_config.database.connect_timeout,
                ))
                .connect_lazy(&unified_config.database.url)
            {
                Ok(pool) => {
                    warn!("⚠️  [DB-FALLBACK] Created lazy pool (no connection test). Video/Auth services will start; DB queries may fail until network is restored.");
                    pool
                },
                Err(e) => {
                    // 创建 lazy pool 也失败（URL 解析错误等），返回错误
                    return Err(std::io::Error::other(format!(
                        "Failed to create lazy pool: {}",
                        e
                    )));
                },
            };

            AppConfig {
                pool: Arc::new(pool),
                read_pool: None,
                config: unified_config,
                central_config: crate::central::config::CentralConfig::default(),
            }
        },
    };

    // 初始化 Redis 客户端
    // P0: Redis Sentinel — 优先检查 sentinel 配置
    let redis_url = if let (Some(addrs), Some(ref master)) = (
        app_config.config.redis.sentinel_addrs.as_ref(),
        app_config.config.redis.sentinel_master_name.as_ref(),
    ) {
        // Sentinel 模式: redis+sentinel://:password@host1:26379,host2:26380?master=xxx
        let sentinel_hosts = addrs.join(",");
        let pass_part = app_config
            .config
            .redis
            .password
            .as_ref()
            .map(|p| format!(":{}@", p))
            .unwrap_or_default();
        let url = format!(
            "redis+sentinel://{}{}?master={}",
            pass_part, sentinel_hosts, master
        );
        info!(
            "Redis Sentinel mode: master={}, sentinels={}",
            master, sentinel_hosts
        );
        url
    } else {
        std::env::var("REDIS_URL").unwrap_or_else(|_| "redis://127.0.0.1:6379".to_string())
    };

    let redis_client = match Client::open(redis_url.as_str()) {
        Ok(client) => {
            if app_config.config.redis.sentinel_addrs.is_some() {
                info!("Redis Sentinel client created (auto-failover enabled)");
            }
            Arc::new(client)
        },
        Err(e) => {
            warn!("Failed to create Redis client: {}, creating fallback", e);
            let fallback = Client::open("redis://127.0.0.1:6379").map_err(|fe| {
                std::io::Error::other(format!(
                    "Redis unavailable: primary URL '{}' failed: {}, fallback also failed: {}",
                    redis_url, e, fe
                ))
            })?;
            warn!("Using fallback Redis client (127.0.0.1:6379)");
            Arc::new(fallback)
        },
    };

    info!("Application initialized successfully");
    Ok((app_config, redis_client))
}

/// 启动所有后台服务
///
/// # 参数
/// - `app_config` - 应用配置
/// - `redis_client` - Redis 客户端
pub async fn start_all_services(app_config: &AppConfig, _redis_client: &Arc<Client>) {
    info!("Starting all background services...");

    // 启动缓存预热
    services::start_cache_preheating(&app_config.pool).await;

    // 启动数据库连接池监控
    services::start_db_pool_monitoring(&app_config.pool).await;

    // 启动业务指标监控
    services::start_business_metrics_monitoring(&app_config.pool).await;

    // 启动告警服务
    services::start_alert_service(&app_config.pool).await;

    // 启动数据同步服务
    services::start_data_sync_service(&app_config.pool).await;

    // 启动性能监控服务
    services::start_performance_monitor(&app_config.pool).await;

    // 启动灾难恢复服务 (模拟实现，需 `simulated` feature)
    #[cfg(feature = "simulated")]
    services::start_disaster_recovery_service(&app_config.pool).await;

    // 启动 GPS 轮询保活服务（15分钟无上报则下发0x8201）
    services::start_gps_polling_service(&app_config.pool);

    info!("All background services started");
}
