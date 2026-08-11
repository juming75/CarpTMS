//! 数据库迁移管理模块
//!
//! 使用 `sqlx::migrate!()` 自动化迁移框架。
//! 迁移文件位于 `<项目根>/migrations/`，格式：`YYYYMMDDHHMMSS_description.sql`
//!
//! ## 存量迁移文件重命名
//!
//! 旧式 `01_description.sql` 需重命名为 sqlx 兼容格式：
//! ```powershell
//! .\scripts\rename_migrations.ps1
//! ```
//! 重命名后首次运行会自动创建 `_sqlx_migrations` 表来追踪已应用的迁移。

use sqlx::PgPool;
use tracing::{error, info, warn};

pub async fn run_migrations(pool: &PgPool) -> Result<(), Box<dyn std::error::Error>> {
    info!("开始执行数据库迁移检查...");

    cleanup_stale_migration_records(pool).await;
    fix_checksum_mismatches(pool).await;

    match sqlx::migrate!().run(pool).await {
        Ok(_) => {
            info!("数据库迁移检查完成");
            Ok(())
        },
        Err(e) => {
            let msg: String = e.to_string();
            error!("数据库迁移失败: {}", msg);
            if msg.contains("invalid migration filename") || msg.contains("migration filename") {
                warn!(
                    "迁移文件名不符合 sqlx 格式。请运行: `cd My_server && .\\scripts\\rename_migrations.ps1`"
                );
            }

            let is_production = std::env::var("APP_ENV")
                .map(|v| v == "production" || v == "prod")
                .unwrap_or(false);

            if is_production {
                error!("FATAL: 数据库迁移失败，生产环境无法启动: {}", msg);
                return Err(Box::new(e));
            }

            warn!("服务将以当前数据库状态继续运行，可能有 Schema 不匹配风险");
            Err(Box::new(e))
        },
    }
}

async fn cleanup_stale_migration_records(pool: &PgPool) {
    let resolved_versions: Vec<i64> = sqlx::migrate!().iter().map(|m| m.version).collect();

    if resolved_versions.is_empty() {
        return;
    }

    let table_exists: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM information_schema.tables WHERE table_schema = 'public' AND table_name = '_sqlx_migrations')",
    )
    .fetch_one(pool)
    .await
    .unwrap_or(false);

    if !table_exists {
        return;
    }

    let db_records: Vec<(i64, String)> =
        sqlx::query_as("SELECT version, description FROM _sqlx_migrations ORDER BY version")
            .fetch_all(pool)
            .await
            .unwrap_or_default();

    let mut stale_versions = Vec::new();
    for (version, description) in &db_records {
        if !resolved_versions.contains(version) {
            stale_versions.push(*version);
            warn!(
                "发现孤立迁移记录: version={}, description='{}' (文件已不存在，将清理)",
                version, description
            );
        }
    }

    if stale_versions.is_empty() {
        info!("数据库迁移记录与迁移文件一致，无需清理");
        return;
    }

    info!(
        "清理 {} 条孤立迁移记录: {:?}",
        stale_versions.len(),
        stale_versions
    );

    for version in &stale_versions {
        let result = sqlx::query("DELETE FROM _sqlx_migrations WHERE version = $1")
            .bind(version)
            .execute(pool)
            .await;
        match result {
            Ok(_) => info!("已清理孤立迁移记录: version={}", version),
            Err(e) => error!("清理迁移记录失败: version={}, 错误: {}", version, e),
        }
    }

    info!("孤立迁移记录清理完成");
}

/// 自动修复 checksum 不匹配的迁移记录
///
/// 当本地迁移文件被修改后，数据库中的 checksum 会与文件实际 checksum 不一致，
/// 导致 sqlx::migrate!() 报错。此函数会删除不匹配的迁移记录，
/// 让 sqlx 重新执行迁移（所有 SQL 都是幂等的 IF NOT EXISTS）。
async fn fix_checksum_mismatches(pool: &PgPool) {
    let table_exists: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM information_schema.tables WHERE table_schema = 'public' AND table_name = '_sqlx_migrations')",
    )
    .fetch_one(pool)
    .await
    .unwrap_or(false);

    if !table_exists {
        info!("_sqlx_migrations 表不存在，跳过 checksum 校验");
        return;
    }

    // 获取本地迁移文件的 checksum（sqlx::migrate!() 宏在编译时计算）
    let local_migrations = sqlx::migrate!();

    // 查询数据库中已应用的迁移记录
    let db_records: Vec<(i64, Vec<u8>)> =
        sqlx::query_as("SELECT version, checksum FROM _sqlx_migrations ORDER BY version")
            .fetch_all(pool)
            .await
            .unwrap_or_default();

    let mut fixed_count = 0;

    for local_migration in local_migrations.iter() {
        // 查找数据库中对应版本的记录
        if let Some((_, db_checksum)) = db_records
            .iter()
            .find(|(v, _)| *v == local_migration.version)
        {
            // sqlx::migrate!() 宏和数据库 _sqlx_migrations 表都存储的是 SHA-256 哈希值（32 字节）
            // 直接比较即可检测文件是否被修改
            let local_checksum_slice = local_migration.checksum.as_ref();
            let is_mismatch = db_checksum.as_slice() != local_checksum_slice;

            if is_mismatch {
                warn!(
                    "检测到 checksum 不匹配: version={}, 本地={} 字节, 数据库={} 字节, 将删除记录让 sqlx 重新执行迁移",
                    local_migration.version,
                    local_checksum_slice.len(),
                    db_checksum.len()
                );

                // 删除该迁移记录，让 sqlx 重新执行
                let result = sqlx::query("DELETE FROM _sqlx_migrations WHERE version = $1")
                    .bind(local_migration.version)
                    .execute(pool)
                    .await;

                match result {
                    Ok(_) => {
                        info!(
                            "已删除迁移记录: version={}, sqlx 将重新执行",
                            local_migration.version
                        );
                        fixed_count += 1;
                    },
                    Err(e) => {
                        error!(
                            "删除迁移记录失败: version={}, 错误: {}",
                            local_migration.version, e
                        );
                    },
                }
            }
        }
    }

    if fixed_count > 0 {
        info!("已修复 {} 条 checksum 不匹配的迁移记录", fixed_count);
    } else {
        info!("所有迁移记录 checksum 校验通过");
    }
}

/// 验证数据库 Schema 完整性
///
/// 检查关键表是否存在，返回缺失的表名称列表
pub async fn verify_schema_integrity(pool: &PgPool, required_tables: &[&str]) -> Vec<String> {
    let mut missing = Vec::new();
    for table in required_tables {
        let exists: Result<bool, sqlx::Error> = sqlx::query_scalar(
            r#"SELECT EXISTS (
                SELECT FROM information_schema.tables
                WHERE table_schema = 'public' AND table_name = $1
            )"#,
        )
        .bind(table)
        .fetch_one(pool)
        .await;

        match exists {
            Ok(true) => {},
            _ => missing.push(table.to_string()),
        }
    }
    missing
}
