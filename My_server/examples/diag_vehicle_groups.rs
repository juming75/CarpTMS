use sqlx::{PgPool, Row};

#[tokio::main]
async fn main() {
    let url = std::env::var("DATABASE_URL")
        .expect("DATABASE_URL must be set (e.g. export DATABASE_URL=postgres://user:pass@host:5432/carptms_db)");
    println!("=== 诊断 vehicle_groups 500 错误 ===\n");

    match PgPool::connect(&url).await {
        Ok(pool) => {
            // 1. 检查表结构
            println!("[1] vehicle_groups 表列:");
            let cols = sqlx::query(
                "SELECT column_name, data_type, is_nullable FROM information_schema.columns WHERE table_name='vehicle_groups' ORDER BY ordinal_position"
            ).fetch_all(&pool).await.unwrap_or_default();
            for c in &cols {
                let name: String = c.get("column_name");
                let dtype: String = c.get("data_type");
                let nullable: String = c.get("is_nullable");
                println!(
                    "  {} {} {}",
                    name,
                    dtype,
                    if nullable == "YES" {
                        "NULL"
                    } else {
                        "NOT NULL"
                    }
                );
            }

            // 2. 测试查询
            println!("\n[2] 测试 SELECT COUNT(*) FROM vehicle_groups:");
            match sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM vehicle_groups")
                .fetch_one(&pool)
                .await
            {
                Ok(n) => println!("  OK: count={}", n),
                Err(e) => println!("  FAIL: {:?}", e),
            }

            // 3. 测试分页查询 (模拟代码中的查询)
            println!("\n[3] 测试分页查询:");
            match sqlx::query(
                r#"SELECT vg.*,
                   COALESCE(parent.group_name, '') as parent_name,
                   (SELECT COUNT(*) FROM vehicles v WHERE v.group_id = vg.group_id) as vehicle_count
            FROM vehicle_groups vg
            LEFT JOIN vehicle_groups parent ON vg.parent_id = parent.group_id
            ORDER BY vg.group_id LIMIT 10 OFFSET 0"#,
            )
            .fetch_all(&pool)
            .await
            {
                Ok(rows) => {
                    println!("  OK: {} rows", rows.len());
                    for row in &rows {
                        let gid: i32 = row.get("group_id");
                        let gname: String = row.get("group_name");
                        println!("    group_id={} group_name={}", gid, gname);
                        // 测试 create_time 类型
                        match row.try_get::<chrono::NaiveDateTime, _>("create_time") {
                            Ok(dt) => println!("      create_time(NaiveDateTime)={}", dt),
                            Err(e1) => {
                                println!("      create_time NOT NaiveDateTime: {:?}", e1);
                                match row.try_get::<chrono::DateTime<chrono::Utc>, _>("create_time")
                                {
                                    Ok(dt_utc) => println!(
                                        "      create_time IS DateTime<Utc>={}",
                                        dt_utc.naive_utc()
                                    ),
                                    Err(e2) => println!(
                                        "      create_time also not DateTime<Utc>: {:?}",
                                        e2
                                    ),
                                }
                            },
                        }
                    }
                },
                Err(e) => println!("  FAIL: {:?}", e),
            }
        },
        Err(e) => eprintln!("连接失败: {:?}", e),
    }
}
