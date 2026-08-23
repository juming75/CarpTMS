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

    // 3. [问题B修复] 补齐 terminal_no_stripped / sim_card_no_stripped 生成列 + 索引
    //    背景：migration 20260807000000 因历史迁移(20240101000003 driver_name)失败被中断，
    //    导致这两列在库中不存在 → JT1078 命令下发查 terminal_no_stripped 报
    //    `column "terminal_no_stripped" does not exist` → 0x9101 无法下发 → 视频不通。
    //    这里在启动时幂等补建。注意：sqlx::query 只接受单条语句，必须逐条 execute；
    //    DO $$ 块整体算一条语句，可单独执行。
    info!("[AUTO-MIGRATE] Ensuring phone lookup generated columns (terminal_no_stripped/sim_card_no_stripped)...");

    // 3a. 用单个 DO 块补建 4 个生成列（幂等，判断存在才建）
    let do_cols_sql = r#"
DO $$
BEGIN
    -- 先确保原列存在
    ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS terminal_no VARCHAR(100);
    ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS sim_card_no VARCHAR(50);
    ALTER TABLE vehicle_terminals ADD COLUMN IF NOT EXISTS terminal_no VARCHAR(100);
    ALTER TABLE vehicle_terminals ADD COLUMN IF NOT EXISTS sim_card_no VARCHAR(30);

    -- vehicles 生成列
    IF NOT EXISTS (
        SELECT 1 FROM information_schema.columns
        WHERE table_name='vehicles' AND column_name='terminal_no_stripped'
    ) THEN
        ALTER TABLE vehicles ADD COLUMN terminal_no_stripped VARCHAR(100)
            GENERATED ALWAYS AS (ltrim(terminal_no, '0')) STORED;
    END IF;
    IF NOT EXISTS (
        SELECT 1 FROM information_schema.columns
        WHERE table_name='vehicles' AND column_name='sim_card_no_stripped'
    ) THEN
        ALTER TABLE vehicles ADD COLUMN sim_card_no_stripped VARCHAR(50)
            GENERATED ALWAYS AS (ltrim(REPLACE(REPLACE(sim_card_no, '-', ''), ' ', ''), '0')) STORED;
    END IF;

    -- vehicle_terminals 生成列
    IF NOT EXISTS (
        SELECT 1 FROM information_schema.columns
        WHERE table_name='vehicle_terminals' AND column_name='terminal_no_stripped'
    ) THEN
        ALTER TABLE vehicle_terminals ADD COLUMN terminal_no_stripped VARCHAR(100)
            GENERATED ALWAYS AS (ltrim(terminal_no, '0')) STORED;
    END IF;
    IF NOT EXISTS (
        SELECT 1 FROM information_schema.columns
        WHERE table_name='vehicle_terminals' AND column_name='sim_card_no_stripped'
    ) THEN
        ALTER TABLE vehicle_terminals ADD COLUMN sim_card_no_stripped VARCHAR(30)
            GENERATED ALWAYS AS (ltrim(REPLACE(REPLACE(sim_card_no, '-', ''), ' ', ''), '0')) STORED;
    END IF;
END $$;
"#;
    match sqlx::query(do_cols_sql).execute(pool).await {
        Ok(_) => info!("[AUTO-MIGRATE] Phone lookup generated columns ensured"),
        Err(e) => warn!("[AUTO-MIGRATE] Failed to ensure generated columns: {}", e),
    }

    // 3b. 逐条创建索引（幂等）
    let indexes = [
        "CREATE INDEX IF NOT EXISTS idx_vehicles_terminal_no_stripped ON vehicles(terminal_no_stripped)",
        "CREATE INDEX IF NOT EXISTS idx_vehicles_sim_card_no_stripped ON vehicles(sim_card_no_stripped)",
        "CREATE INDEX IF NOT EXISTS idx_vehicle_terminals_terminal_no_stripped ON vehicle_terminals(terminal_no_stripped)",
        "CREATE INDEX IF NOT EXISTS idx_vehicle_terminals_sim_card_no_stripped ON vehicle_terminals(sim_card_no_stripped)",
    ];
    let mut all_ok = true;
    for sql in indexes {
        if let Err(e) = sqlx::query(sql).execute(pool).await {
            all_ok = false;
            warn!("[AUTO-MIGRATE] Failed to create index: {} | {}", e, sql);
        }
    }
    if all_ok {
        info!("[AUTO-MIGRATE] Phone lookup indexes ensured");
    }

    // 4. 修复 SMALLINT → INTEGER 类型不匹配问题
    //    问题：vehicle_locations.direction 和 vehicles.status 列在旧迁移中定义为 SMALLINT
    //    但 Rust 代码期望 i32 (INT4)，导致 GPS 实时接口报类型不匹配错误
    info!("[AUTO-MIGRATE] Fixing SMALLINT → INTEGER column types...");
    let fix_column_types = r#"
DO $$
BEGIN
    -- 修复 vehicle_locations.direction 列
    IF EXISTS (
        SELECT 1 
        FROM information_schema.columns 
        WHERE table_name = 'vehicle_locations' 
        AND column_name = 'direction'
        AND data_type = 'smallint'
    ) THEN
        ALTER TABLE vehicle_locations ALTER COLUMN direction TYPE INTEGER USING direction::INTEGER;
        RAISE NOTICE 'Fixed vehicle_locations.direction from SMALLINT to INTEGER';
    END IF;
    
    -- 修复 vehicles.status 列
    IF EXISTS (
        SELECT 1 
        FROM information_schema.columns 
        WHERE table_name = 'vehicles' 
        AND column_name = 'status'
        AND data_type = 'smallint'
    ) THEN
        ALTER TABLE vehicles ALTER COLUMN status TYPE INTEGER USING status::INTEGER;
        RAISE NOTICE 'Fixed vehicles.status from SMALLINT to INTEGER';
    END IF;
    
    -- 修复 vehicle_terminals.status 列
    IF EXISTS (
        SELECT 1 
        FROM information_schema.columns 
        WHERE table_name = 'vehicle_terminals' 
        AND column_name = 'status'
        AND data_type = 'smallint'
    ) THEN
        ALTER TABLE vehicle_terminals ALTER COLUMN status TYPE INTEGER USING status::INTEGER;
        RAISE NOTICE 'Fixed vehicle_terminals.status from SMALLINT to INTEGER';
    END IF;
    
    -- 同时确保 vehicle_locations.created_at 列存在
    IF NOT EXISTS (
        SELECT 1 
        FROM information_schema.columns 
        WHERE table_name = 'vehicle_locations' 
        AND column_name = 'created_at'
    ) THEN
        ALTER TABLE vehicle_locations ADD COLUMN created_at TIMESTAMPTZ NOT NULL DEFAULT NOW();
        RAISE NOTICE 'Added vehicle_locations.created_at column';
    END IF;
    
    -- 确保 vehicle_locations.update_time 列存在
    IF NOT EXISTS (
        SELECT 1 
        FROM information_schema.columns 
        WHERE table_name = 'vehicle_locations' 
        AND column_name = 'update_time'
    ) THEN
        ALTER TABLE vehicle_locations ADD COLUMN update_time TIMESTAMPTZ NOT NULL DEFAULT NOW();
        RAISE NOTICE 'Added vehicle_locations.update_time column';
    END IF;
EXCEPTION WHEN undefined_table THEN NULL;
END $$;
"#;
    match sqlx::query(fix_column_types).execute(pool).await {
        Ok(_) => info!("[AUTO-MIGRATE] Column types ensured (direction, status, created_at)"),
        Err(e) => warn!("[AUTO-MIGRATE] Failed to fix column types: {}", e),
    }

    // 5. 创建 openapi_platforms 表（如果不存在）
    info!("[AUTO-MIGRATE] Ensuring openapi_platforms table exists...");
    let create_openapi_table = r#"
CREATE TABLE IF NOT EXISTS openapi_platforms (
    id SERIAL PRIMARY KEY,
    name VARCHAR(100) NOT NULL,
    url VARCHAR(255) NOT NULL,
    api_key VARCHAR(255) NOT NULL,
    app_secret VARCHAR(255) NOT NULL DEFAULT '',
    auth_type VARCHAR(50) NOT NULL DEFAULT 'bearer',
    push_endpoint VARCHAR(500) NOT NULL DEFAULT '',
    event_types TEXT NOT NULL DEFAULT '[]',
    status VARCHAR(50) NOT NULL DEFAULT 'active',
    push_mode VARCHAR(50) NOT NULL DEFAULT 'scheduled',
    vehicle_ids TEXT NOT NULL DEFAULT '[]',
    push_time VARCHAR(20) NOT NULL DEFAULT '23:00',
    push_interval_minutes INTEGER NOT NULL DEFAULT 60,
    test_days INTEGER NOT NULL DEFAULT 1,
    test_end_date DATE,
    last_push_time TIMESTAMP,
    push_status VARCHAR(50) NOT NULL DEFAULT 'idle',
    created_at TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TIMESTAMP
);
"#;
    match sqlx::query(create_openapi_table).execute(pool).await {
        Ok(_) => {
            info!("[AUTO-MIGRATE] openapi_platforms table ensured");
            // 创建索引
            let idx_sqls = [
                "CREATE INDEX IF NOT EXISTS idx_openapi_platforms_auth_type ON openapi_platforms(auth_type)",
                "CREATE INDEX IF NOT EXISTS idx_openapi_platforms_push_mode ON openapi_platforms(push_mode)",
                "CREATE INDEX IF NOT EXISTS idx_openapi_platforms_status_push_status ON openapi_platforms(status, push_status)",
            ];
            for idx_sql in idx_sqls {
                if let Err(e) = sqlx::query(idx_sql).execute(pool).await {
                    warn!("[AUTO-MIGRATE] Failed to create openapi_platforms index: {}", e);
                }
            }
        },
        Err(e) => warn!("[AUTO-MIGRATE] Failed to create openapi_platforms table: {}", e),
    }

    // 6. 确保 drivers.driver_name 列存在（处理迁移幂等性）
    info!("[AUTO-MIGRATE] Ensuring drivers.driver_name column exists...");
    let ensure_driver_name = r#"
DO $$
BEGIN
    -- 确保 drivers 表存在
    IF NOT EXISTS (SELECT 1 FROM information_schema.tables WHERE table_name = 'drivers') THEN
        CREATE TABLE drivers (
            driver_id SERIAL PRIMARY KEY,
            driver_name VARCHAR(100) NOT NULL DEFAULT '',
            phone_number VARCHAR(20),
            email VARCHAR(255),
            license_number VARCHAR(50) NOT NULL DEFAULT '',
            license_no VARCHAR(50),
            license_type VARCHAR(50),
            license_expiry DATE,
            id_card VARCHAR(50),
            address TEXT,
            emergency_contact VARCHAR(100),
            emergency_phone VARCHAR(20),
            hire_date DATE,
            status INTEGER NOT NULL DEFAULT 1,
            organization_id INTEGER,
            create_time TIMESTAMP NOT NULL DEFAULT NOW(),
            update_time TIMESTAMP,
            CONSTRAINT uq_drivers_license UNIQUE (license_number)
        );
        RAISE NOTICE 'Created drivers table';
    END IF;
    
    -- 确保 driver_name 列存在
    IF NOT EXISTS (
        SELECT 1 FROM information_schema.columns 
        WHERE table_name = 'drivers' AND column_name = 'driver_name'
    ) THEN
        ALTER TABLE drivers ADD COLUMN driver_name VARCHAR(100) NOT NULL DEFAULT '';
        RAISE NOTICE 'Added driver_name column to drivers';
    END IF;
    
    -- 确保 license_number 列存在
    IF NOT EXISTS (
        SELECT 1 FROM information_schema.columns 
        WHERE table_name = 'drivers' AND column_name = 'license_number'
    ) THEN
        ALTER TABLE drivers ADD COLUMN license_number VARCHAR(50) NOT NULL DEFAULT '';
        RAISE NOTICE 'Added license_number column to drivers';
    END IF;
    
    -- 确保 create_time 列存在
    IF NOT EXISTS (
        SELECT 1 FROM information_schema.columns 
        WHERE table_name = 'drivers' AND column_name = 'create_time'
    ) THEN
        ALTER TABLE drivers ADD COLUMN create_time TIMESTAMP NOT NULL DEFAULT NOW();
        RAISE NOTICE 'Added create_time column to drivers';
    END IF;
EXCEPTION WHEN undefined_table THEN NULL;
END $$;
"#;
    match sqlx::query(ensure_driver_name).execute(pool).await {
        Ok(_) => info!("[AUTO-MIGRATE] drivers table columns ensured"),
        Err(e) => warn!("[AUTO-MIGRATE] Failed to ensure drivers columns: {}", e),
    }

    info!("[AUTO-MIGRATE] Auto-migrations completed");
}
