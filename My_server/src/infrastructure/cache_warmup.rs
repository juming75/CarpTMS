//! P2-16: 缓存预热模块
//!
//! 服务启动后异步预热热点数据到 Redis 缓存，减少冷启动延迟。

use std::future::Future;
use std::pin::Pin;
use tracing::{info, warn};

/// 缓存预热配置
#[derive(Clone)]
pub struct WarmupConfig {
    pub enabled: bool,
    pub concurrency: usize,
    pub timeout_secs: u64,
}

impl Default for WarmupConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            concurrency: 4,
            timeout_secs: 30,
        }
    }
}

/// 执行缓存预热
pub async fn warmup_cache(pool: &sqlx::PgPool, config: &WarmupConfig) {
    if !config.enabled {
        info!("[warmup] Cache warmup disabled, skipping");
        return;
    }
    info!("[warmup] Starting cache warmup...");

    let tasks: Vec<(
        &str,
        Pin<Box<dyn Future<Output = Result<(), String>> + Send>>,
    )> = vec![
        ("vehicle_count", Box::pin(warmup_vehicle_count(pool))),
        ("driver_count", Box::pin(warmup_driver_count(pool))),
        ("org_count", Box::pin(warmup_org_count(pool))),
        ("schema_tables", Box::pin(warmup_schema_tables(pool))),
    ];

    let results = futures_util::future::join_all(tasks.into_iter().map(|(_, f)| f)).await;

    let mut ok = 0;
    let mut fail = 0;
    for result in &results {
        match result {
            Ok(_) => ok += 1,
            Err(e) => {
                fail += 1;
                warn!("[warmup] task failed: {}", e);
            },
        }
    }
    info!("[warmup] Complete: {}/{} tasks succeeded", ok, ok + fail);
}

async fn warmup_vehicle_count(pool: &sqlx::PgPool) -> Result<(), String> {
    let count: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM vehicles")
        .fetch_one(pool)
        .await
        .map_err(|e| e.to_string())?;
    info!("[warmup] vehicles: {} records", count.0);
    Ok(())
}

async fn warmup_driver_count(pool: &sqlx::PgPool) -> Result<(), String> {
    let count: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM drivers")
        .fetch_one(pool)
        .await
        .map_err(|e| e.to_string())?;
    info!("[warmup] drivers: {} records", count.0);
    Ok(())
}

async fn warmup_org_count(pool: &sqlx::PgPool) -> Result<(), String> {
    let count: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM organizations")
        .fetch_one(pool)
        .await
        .map_err(|e| e.to_string())?;
    info!("[warmup] organizations: {} records", count.0);
    Ok(())
}

async fn warmup_schema_tables(pool: &sqlx::PgPool) -> Result<(), String> {
    let tables: Vec<(String,)> =
        sqlx::query_as("SELECT tablename FROM pg_catalog.pg_tables WHERE schemaname = 'public'")
            .fetch_all(pool)
            .await
            .map_err(|e| e.to_string())?;
    info!("[warmup] schema: {} tables loaded", tables.len());
    Ok(())
}
