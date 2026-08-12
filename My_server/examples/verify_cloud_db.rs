use sqlx::{PgPool, Row};

#[tokio::main]
async fn main() {
    let url = std::env::var("DATABASE_URL")
        .expect("DATABASE_URL must be set (e.g. export DATABASE_URL=postgres://user:pass@host:5432/carptms_db)");
    println!("=== 验证电信云数据库中的关键表 ===\n");

    match PgPool::connect(&url).await {
        Ok(pool) => {
            let check_tables = vec![
                "organizations",
                "sensor_calibration",
                "calibration_history",
                "finance_costs",
                "finance_invoices",
                "users",
                "departments",
                "vehicle_groups",
                "location_places",
            ];

            for t in &check_tables {
                let row = sqlx::query(
                    "SELECT EXISTS(SELECT 1 FROM information_schema.tables WHERE table_schema='public' AND table_name=$1)"
                ).bind(t).fetch_one(&pool).await;
                match row {
                    Ok(r) => {
                        let exists: bool = r.get("exists");
                        println!("  {} {}", if exists { "OK" } else { "MISSING" }, t);
                    },
                    Err(e) => println!("  ERR {}: {:?}", t, e),
                }
            }

            // 快速测试 organizations 查询
            println!("\n--- 测试 SELECT COUNT(*) FROM organizations ---");
            match sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM organizations")
                .fetch_one(&pool)
                .await
            {
                Ok(count) => println!("  OK: organizations count = {}", count),
                Err(e) => println!("  FAIL: {:?}", e),
            }

            // 测试 sensor_calibration 查询
            println!("\n--- 测试 SELECT COUNT(*) FROM sensor_calibration ---");
            match sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM sensor_calibration")
                .fetch_one(&pool)
                .await
            {
                Ok(count) => println!("  OK: sensor_calibration count = {}", count),
                Err(e) => println!("  FAIL: {:?}", e),
            }
        },
        Err(e) => eprintln!("连接失败: {:?}", e),
    }
}
