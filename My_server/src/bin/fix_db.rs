use dotenvy::dotenv;
use sqlx::postgres::PgPoolOptions;
use std::path::Path;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    dotenv().ok();

    let database_url = std::env::var("DATABASE_URL")
        .expect("DATABASE_URL must be set (e.g. export DATABASE_URL=postgres://user:pass@host:5432/carptms_db)");

    tracing::info!(database = %database_url, "数据库连接");

    let pool = PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(5))
        .connect(&database_url)
        .await?;

    tracing::info!("数据库连接成功");

    let migrations_dir = Path::new("migrations");
    let scripts = [
        ("修复 drivers 表", "20260101000034_fix_drivers_table.sql"),
        (
            "修复综合数据库表",
            "20260101000035_comprehensive_db_fix.sql",
        ),
        (
            "创建组织模板表",
            "20260101000036_create_group_templates.sql",
        ),
    ];

    tracing::info!("开始执行数据库修复脚本...");
    for (label, filename) in &scripts {
        let path = migrations_dir.join(filename);
        match tokio::fs::read_to_string(&path).await {
            Ok(sql) => {
                tracing::info!("=== {} ===", label);
                execute_sql_batch(&sql, &pool).await;
            },
            Err(e) => {
                tracing::warn!("跳过 {}: 文件 {} 不存在 ({})", label, path.display(), e);
            },
        }
    }

    tracing::info!("数据库修复脚本执行完成");

    pool.close().await;
    Ok(())
}

async fn execute_sql_batch(sql: &str, pool: &sqlx::PgPool) {
    let statements: Vec<&str> = sql.split(';').collect();
    let mut executed = 0;
    let mut errors = 0;

    for statement in statements {
        let stmt = statement.trim();
        if stmt.is_empty() || stmt.starts_with("--") || stmt.starts_with("SELECT") {
            continue;
        }

        match sqlx::query(stmt).execute(pool).await {
            Ok(_) => {
                executed += 1;
            },
            Err(e) => {
                if e.to_string().contains("already exists")
                    || e.to_string().contains("duplicate key")
                    || (e.to_string().contains("column") && e.to_string().contains("exists"))
                {
                    tracing::warn!(
                        stmt = %&stmt[..30.min(stmt.len())],
                        "已跳过（已存在）"
                    );
                } else {
                    tracing::error!(error = %e, "SQL执行错误");
                    errors += 1;
                }
            },
        }
    }

    tracing::info!(executed = executed, errors = errors, "SQL批处理完成");
}
