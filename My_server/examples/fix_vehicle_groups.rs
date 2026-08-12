use sqlx::{PgPool, Row};

#[tokio::main]
async fn main() {
    let url = std::env::var("DATABASE_URL")
        .expect("DATABASE_URL must be set (e.g. export DATABASE_URL=postgres://user:pass@host:5432/carptms_db)");
    println!("=== 修复 vehicle_groups 缺失列 ===\n");

    match PgPool::connect(&url).await {
        Ok(pool) => {
            // 添加 parent_id 列
            println!("[1] 添加 parent_id 列...");
            match sqlx::query(
                "ALTER TABLE vehicle_groups ADD COLUMN IF NOT EXISTS parent_id INTEGER",
            )
            .execute(&pool)
            .await
            {
                Ok(_) => println!("  OK"),
                Err(e) => println!("  FAIL: {:?}", e),
            }

            // 添加外键索引
            println!("[2] 创建索引...");
            match sqlx::query(
                "CREATE INDEX IF NOT EXISTS idx_vg_parent ON vehicle_groups(parent_id)",
            )
            .execute(&pool)
            .await
            {
                Ok(_) => println!("  OK"),
                Err(e) => println!("  FAIL: {:?}", e),
            }

            // 验证
            println!("\n[3] 验证表结构:");
            let cols = sqlx::query(
                "SELECT column_name FROM information_schema.columns WHERE table_name='vehicle_groups' ORDER BY ordinal_position"
            ).fetch_all(&pool).await.unwrap_or_default();
            for c in &cols {
                let n: String = c.get("column_name");
                print!(" {} ", n);
            }
            println!("\n共 {} 列", cols.len());

            // 测试查询
            println!("\n[4] 测试分页查询:");
            match sqlx::query(
                r#"SELECT vg.*,
                   COALESCE(parent.group_name, '') as parent_name
            FROM vehicle_groups vg
            LEFT JOIN vehicle_groups parent ON vg.parent_id = parent.group_id
            ORDER BY vg.group_id LIMIT 10"#,
            )
            .fetch_all(&pool)
            .await
            {
                Ok(rows) => println!("  OK: {} rows (无 panic)", rows.len()),
                Err(e) => println!("  FAIL: {:?}", e),
            }
        },
        Err(e) => eprintln!("连接失败: {:?}", e),
    }
}
