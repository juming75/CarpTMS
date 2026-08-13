//! /! 数据库初始化模块

use tracing::{info, warn};

use crate::central::config::CentralConfig;
use crate::config::unified::manager as config_manager;
use crate::config::unified::UnifiedConfig;
use std::sync::Arc;

/// 应用配置结构体
#[derive(Debug, Clone)]
pub struct AppConfig {
    /// 主库连接池（读写）
    pub pool: Arc<sqlx::PgPool>,
    /// 只读副本连接池（可选，P0 读写分离预留）
    pub read_pool: Option<Arc<sqlx::PgPool>>,
    pub config: UnifiedConfig,
    pub central_config: CentralConfig,
}

/// 加载数据库配置
///
/// # 返回值
/// - `Ok(AppConfig)` - 加载成功,返回应用配置
/// - `Err(anyhow::Error)` - 加载失败
pub async fn load_config() -> anyhow::Result<AppConfig> {
    info!("Loading application configuration...");

    // 初始化统一配置管理
    if let Err(e) = config_manager::init_config().await {
        return Err(anyhow::anyhow!("Failed to initialize config: {}", e));
    }

    // 获取配置
    let unified_config = config_manager::get_config();

    // #region debug-point H2:db-config
    // 打印配置信息（密码脱敏）
    let db_url_display = {
        let url = &unified_config.database.url;
        if let Some(at_pos) = url.find('@') {
            let prefix = &url[..at_pos];
            let suffix = &url[at_pos..];
            format!(
                "{}@{}",
                prefix.split("://").next().unwrap_or("unknown"),
                suffix
            )
        } else {
            "unknown".to_string()
        }
    };
    info!("[DEBUG-DB] Database URL: {}", db_url_display);
    info!(
        "[DEBUG-DB] Pool config: max={}, min={}, timeout={}s",
        unified_config.database.max_connections,
        unified_config.database.min_connections,
        unified_config.database.connect_timeout
    );
    // #endregion

    // 打印配置信息
    info!("Application configuration loaded successfully");
    info!(
        "Server will start on {}:{}",
        unified_config.server.host, unified_config.server.port
    );
    info!(
        "Database pool config: max={}, min={}, acquire_timeout={}s, idle_timeout=300s, max_lifetime=1800s",
        unified_config.database.max_connections,
        unified_config.database.min_connections,
        unified_config.database.connect_timeout
    );

    // 从配置文件读取连接池参数，并添加lc_messages选项来防止GBK编码错误
    let url = if unified_config.database.url.contains('?') {
        format!("{}&options=-c+lc_messages=C", unified_config.database.url)
    } else {
        format!("{}?options=-c+lc_messages=C", unified_config.database.url)
    };

    let pool = match sqlx::postgres::PgPoolOptions::new()
        .max_connections(unified_config.database.max_connections)
        .min_connections(unified_config.database.min_connections)
        .acquire_timeout(std::time::Duration::from_secs(
            unified_config.database.connect_timeout,
        ))
        .idle_timeout(std::time::Duration::from_secs(300))
        .max_lifetime(std::time::Duration::from_secs(1800))
        .connect(&url)
        .await
    {
        Ok(pool) => {
            // #region debug-point H4:pool-ok
            info!("[DEBUG-DB] Database connection established successfully");
            info!(
                "[DEBUG-DB] Pool size={}, idle={}",
                pool.size(),
                pool.num_idle()
            );
            // #endregion
            pool
        },
        Err(e) => {
            // #region debug-point H4:pool-fail
            warn!("[DEBUG-DB] Failed to connect to database: {}", e);
            warn!("[DEBUG-DB] Attempting fallback via DATABASE_URL environment variable...");
            // #endregion

            let fallback_url = std::env::var("DATABASE_URL")
                .unwrap_or_else(|_| {
                    warn!("DATABASE_URL not set and config load failed - cannot start without valid database");
                    String::new()
                });

            if fallback_url.is_empty() {
                // P0修复：不再直接 return Err，而是创建 lazy pool
                // 这样 JT1078 视频服务（9788）能正常监听，华宝终端可以推流
                warn!("[DB-FALLBACK] No fallback DATABASE_URL, creating lazy pool to allow service start");
                let lazy_result = sqlx::postgres::PgPoolOptions::new()
                    .max_connections(unified_config.database.max_connections)
                    .min_connections(0)
                    .acquire_timeout(std::time::Duration::from_secs(
                        unified_config.database.connect_timeout,
                    ))
                    .idle_timeout(std::time::Duration::from_secs(300))
                    .max_lifetime(std::time::Duration::from_secs(1800))
                    .connect_lazy(&url);
                match lazy_result {
                    Ok(p) => p,
                    Err(le) => return Err(anyhow::anyhow!("Failed to create lazy pool: {}", le)),
                }
            } else {
                let fallback_url = if fallback_url.contains('?') {
                    format!("{}&options=-c+lc_messages=C", fallback_url)
                } else {
                    format!("{}?options=-c+lc_messages=C", fallback_url)
                };

                info!(
                    "Trying with fallback connection string: {}:****@{}",
                    fallback_url.split('@').next().unwrap_or("unknown"),
                    fallback_url.split('@').nth(1).unwrap_or("unknown")
                );

                match sqlx::postgres::PgPoolOptions::new()
                    .max_connections(1)
                    .min_connections(0)
                    .acquire_timeout(std::time::Duration::from_secs(5))
                    .connect(&fallback_url)
                    .await
                {
                    Ok(pool) => {
                        info!("Database connection established with fallback URL");
                        pool
                    },
                    Err(e) => {
                        warn!("Failed to connect with fallback URL: {}", e);
                        return Err(anyhow::anyhow!(
                            "Failed to connect to database. Set DATABASE_URL env var or check config/unified.toml"
                        ));
                    },
                }
            }
        },
    };

    // P0: 读写分离 — 如果配置了 DB_READ_URL/DatabaseConfig.read_url，创建只读连接池
    let read_pool = match &unified_config.database.read_url {
        Some(read_url) if !read_url.is_empty() => {
            let read_url_with_lc = if read_url.contains('?') {
                format!("{}&options=-c+lc_messages=C", read_url)
            } else {
                format!("{}?options=-c+lc_messages=C", read_url)
            };
            match sqlx::postgres::PgPoolOptions::new()
                .max_connections(unified_config.database.max_connections)
                .min_connections(std::cmp::max(
                    1,
                    unified_config.database.min_connections / 2,
                ))
                .acquire_timeout(std::time::Duration::from_secs(
                    unified_config.database.connect_timeout,
                ))
                .connect(&read_url_with_lc)
                .await
            {
                Ok(rp) => {
                    info!(
                        "Read replica pool created ({} connections max)",
                        unified_config.database.max_connections
                    );
                    Some(Arc::new(rp))
                },
                Err(e) => {
                    warn!(
                        "Failed to create read replica pool ({}), falling back to single pool",
                        e
                    );
                    None
                },
            }
        },
        _ => None,
    };

    // P0: 自动迁移 — 确保必要的字段存在（幂等操作，不影响已有数据）
    run_auto_migrations(&pool).await;

    let app_config = AppConfig {
        pool: Arc::new(pool),
        read_pool,
        config: unified_config.clone(),
        central_config: crate::central::config::CentralConfig::default(),
    };

    info!("Application configuration loaded successfully");
    Ok(app_config)
}

/// 自动迁移：确保数据库中必要的字段存在
/// 这是幂等操作，使用 ALTER TABLE ... ADD COLUMN IF NOT EXISTS 语法
async fn run_auto_migrations(pool: &sqlx::PgPool) {
    info!("[AUTO-MIGRATE] Running auto-migrations...");

    // 1. 补充 vehicle_terminals 表的必要字段
    let migrations = vec![
        ("manufacturer_id", "ALTER TABLE vehicle_terminals ADD COLUMN IF NOT EXISTS manufacturer_id VARCHAR(50)"),
        ("terminal_model", "ALTER TABLE vehicle_terminals ADD COLUMN IF NOT EXISTS terminal_model VARCHAR(100)"),
    ];

    for (name, sql) in &migrations {
        match sqlx::query(*sql).execute(pool).await {
            Ok(_) => info!("[AUTO-MIGRATE] Column '{}' ensured in vehicle_terminals", name),
            Err(e) => warn!("[AUTO-MIGRATE] Failed to ensure column '{}': {}", name, e),
        }
    }

    // 2. 创建索引（如果不存在）
    let index_sql = "CREATE INDEX IF NOT EXISTS idx_vehicle_terminals_manufacturer_id ON vehicle_terminals(manufacturer_id)";
    match sqlx::query(index_sql).execute(pool).await {
        Ok(_) => info!("[AUTO-MIGRATE] Index idx_vehicle_terminals_manufacturer_id ensured"),
        Err(e) => warn!("[AUTO-MIGRATE] Failed to create index: {}", e),
    }

    info!("[AUTO-MIGRATE] Auto-migrations completed");
}
