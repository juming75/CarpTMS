use sqlx::PgPool;

#[tokio::main]
async fn main() {
    let db_url = std::env::var("DATABASE_URL")
        .expect("DATABASE_URL must be set (e.g. export DATABASE_URL=postgres://user:pass@host:5432/carptms_db)");
    println!("=== CarpTMS 数据库字段全面修复 ===\n");

    match PgPool::connect(&db_url).await {
        Ok(pool) => {
            let mut total_fixed = 0u32;
            let mut total_errors = 0u32;

            // ========== 1. drivers 表 (最严重：14列缺失) ==========
            println!("[1/9] 修复 drivers 表...");
            let driver_fixes = &[
                // RENAME: id -> driver_id, name -> driver_name, phone -> phone_number
                ("ALTER TABLE drivers RENAME COLUMN id TO driver_id", true),
                ("ALTER TABLE drivers RENAME COLUMN name TO driver_name", true),
                ("ALTER TABLE drivers RENAME COLUMN phone TO phone_number", false), // 可能不存在
                // ADD missing columns
                ("ALTER TABLE drivers ADD COLUMN IF NOT EXISTS email VARCHAR(255)", false),
                ("ALTER TABLE drivers ADD COLUMN IF NOT EXISTS create_time TIMESTAMP DEFAULT NOW()", false),
                ("ALTER TABLE drivers ADD COLUMN IF NOT EXISTS update_time TIMESTAMP", false),
                ("ALTER TABLE drivers ADD COLUMN IF NOT EXISTS license_no VARCHAR(50)", false),
                ("ALTER TABLE drivers ADD COLUMN IF NOT EXISTS license_type VARCHAR(30)", false),
                ("ALTER TABLE drivers ADD COLUMN IF NOT EXISTS license_expiry DATE", false),
                ("ALTER TABLE drivers ADD COLUMN IF NOT EXISTS id_card VARCHAR(18)", false),
                ("ALTER TABLE drivers ADD COLUMN IF NOT EXISTS address VARCHAR(500)", false),
                ("ALTER TABLE drivers ADD COLUMN IF NOT EXISTS emergency_contact VARCHAR(100)", false),
                ("ALTER TABLE drivers ADD COLUMN IF NOT EXISTS emergency_phone VARCHAR(50)", false),
                ("ALTER TABLE drivers ADD COLUMN IF NOT EXISTS hire_date DATE", false),
                // Rename created_at/updated_at to create_time/update_time
                ("ALTER TABLE drivers RENAME COLUMN created_at TO create_time", true),
                ("ALTER TABLE drivers RENAME COLUMN updated_at TO update_time", true),
            ];
            for (sql, critical) in driver_fixes {
                match execute_sql(&pool, sql).await {
                    Ok(_) => {
                        total_fixed += 1;
                        println!("  OK: {}", truncate_sql(sql));
                    },
                    Err(e) => {
                        if *critical {
                            total_errors += 1;
                            println!("  FAIL [CRITICAL]: {}", e);
                        } else {
                            println!("  SKIP (may exist): {}", truncate_sql(sql));
                        }
                    },
                }
            }

            // ========== 2. location_routes 表 (7列缺失) ==========
            println!("\n[2/9] 修复 location_routes 表...");
            let route_fixes = &[
                ("ALTER TABLE location_routes ADD COLUMN IF NOT EXISTS start_point VARCHAR(255)", false),
                ("ALTER TABLE location_routes ADD COLUMN IF NOT EXISTS start_latitude DOUBLE PRECISION", false),
                ("ALTER TABLE location_routes ADD COLUMN IF NOT EXISTS start_longitude DOUBLE PRECISION", false),
                ("ALTER TABLE location_routes ADD COLUMN IF NOT EXISTS end_point VARCHAR(255)", false),
                ("ALTER TABLE location_routes ADD COLUMN IF NOT EXISTS end_latitude DOUBLE PRECISION", false),
                ("ALTER TABLE location_routes ADD COLUMN IF NOT EXISTS end_longitude DOUBLE PRECISION", false),
                ("ALTER TABLE location_routes ADD COLUMN IF NOT EXISTS estimated_duration INTEGER", false),
                // Copy data from start_location/end_location to start_point/end_point
                ("UPDATE location_routes SET start_point = start_location WHERE start_point IS NULL AND start_location IS NOT NULL", false),
                ("UPDATE location_routes SET end_point = end_location WHERE end_point IS NULL AND end_location IS NOT NULL", false),
            ];
            for (sql, _) in route_fixes {
                match execute_sql(&pool, sql).await {
                    Ok(_) => {
                        total_fixed += 1;
                        println!("  OK: {}", truncate_sql(sql));
                    },
                    Err(e) => {
                        println!("  SKIP: {} ({})", truncate_sql(sql), e);
                    },
                }
            }

            // ========== 3. weighing_data 表 (6列缺失) ==========
            println!("\n[3/9] 修复 weighing_data 表...");
            let weigh_fixes = &[
                ("ALTER TABLE weighing_data ADD COLUMN IF NOT EXISTS weight DOUBLE PRECISION", false),
                ("ALTER TABLE weighing_data ADD COLUMN IF NOT EXISTS unit VARCHAR(20) DEFAULT 'kg'", false),
                ("ALTER TABLE weighing_data ADD COLUMN IF NOT EXISTS type VARCHAR(50)", false),
                ("ALTER TABLE weighing_data ADD COLUMN IF NOT EXISTS operator VARCHAR(100)", false),
                ("ALTER TABLE weighing_data ADD COLUMN IF NOT EXISTS time TIMESTAMP", false),
                ("ALTER TABLE weighing_data ADD COLUMN IF NOT EXISTS remark TEXT", false),
                // Migrate from net_weight -> weight
                ("UPDATE weighing_data SET weight = net_weight WHERE weight IS NULL AND net_weight IS NOT NULL", false),
                ("UPDATE weighing_data SET time = weighing_time WHERE time IS NULL AND weighing_time IS NOT NULL", false),
            ];
            for (sql, _) in weigh_fixes {
                match execute_sql(&pool, sql).await {
                    Ok(_) => {
                        total_fixed += 1;
                        println!("  OK: {}", truncate_sql(sql));
                    },
                    Err(e) => {
                        println!("  SKIP: {} ({})", truncate_sql(sql), e);
                    },
                }
            }

            // ========== 4. report_templates 表 (4列缺失) ==========
            println!("\n[4/9] 修复 report_templates 表...");
            let rt_fixes = &[
                ("ALTER TABLE report_templates ADD COLUMN IF NOT EXISTS template_type VARCHAR(50)", false),
                ("ALTER TABLE report_templates ADD COLUMN IF NOT EXISTS content TEXT", false),
                ("ALTER TABLE report_templates ADD COLUMN IF NOT EXISTS created_at TIMESTAMP DEFAULT NOW()", false),
                ("ALTER TABLE report_templates ADD COLUMN IF NOT EXISTS updated_at TIMESTAMP", false),
                ("UPDATE report_templates SET template_type = type WHERE template_type IS NULL AND type IS NOT NULL", false),
                ("UPDATE report_templates SET content = config WHERE content IS NULL AND config IS NOT NULL", false),
                ("UPDATE report_templates SET created_at = create_time WHERE created_at IS NULL AND create_time IS NOT NULL", false),
                ("UPDATE report_templates SET updated_at = update_time WHERE updated_at IS NULL AND update_time IS NOT NULL", false),
            ];
            for (sql, _) in rt_fixes {
                match execute_sql(&pool, sql).await {
                    Ok(_) => {
                        total_fixed += 1;
                        println!("  OK: {}", truncate_sql(sql));
                    },
                    Err(e) => {
                        println!("  SKIP: {} ({})", truncate_sql(sql), e);
                    },
                }
            }

            // ========== 5. users 表 (1列缺失) ==========
            println!("\n[5/9] 修复 users 表...");
            match execute_sql(
                &pool,
                "ALTER TABLE users ADD COLUMN IF NOT EXISTS last_login_time TIMESTAMP",
            )
            .await
            {
                Ok(_) => {
                    total_fixed += 1;
                    println!("  OK: ADD last_login_time");
                },
                Err(e) => {
                    println!("  SKIP: last_login_time ({})", e);
                },
            }

            // ========== 6. audit_logs 表 (1列缺失) ==========
            println!("\n[6/9] 修复 audit_logs 表...");
            match execute_sql(&pool, "ALTER TABLE audit_logs ADD COLUMN IF NOT EXISTS created_at TIMESTAMP DEFAULT NOW()").await {
                Ok(_) => { total_fixed += 1; println!("  OK: ADD created_at"); }
                Err(e) => { println!("  SKIP: created_at ({})", e); }
            }

            // ========== 7. logistics_tracks 表 (1列缺失) ==========
            println!("\n[7/9] 修复 logistics_tracks 表...");
            match execute_sql(
                &pool,
                "ALTER TABLE logistics_tracks ADD COLUMN IF NOT EXISTS created_at TIMESTAMP",
            )
            .await
            {
                Ok(_) => {
                    total_fixed += 1;
                    println!("  OK: ADD created_at");
                },
                Err(e) => {
                    println!("  SKIP: created_at ({})", e);
                },
            }

            // ========== 8. vehicle_groups 表 (2列缺失) ==========
            println!("\n[8/9] 修复 vehicle_groups 表...");
            let vg_fixes = &[
                "ALTER TABLE vehicle_groups ADD COLUMN IF NOT EXISTS leader_id INTEGER",
                "ALTER TABLE vehicle_groups ADD COLUMN IF NOT EXISTS status INTEGER DEFAULT 1",
            ];
            for sql in vg_fixes {
                match execute_sql(&pool, sql).await {
                    Ok(_) => {
                        total_fixed += 1;
                        println!("  OK: {}", truncate_sql(sql));
                    },
                    Err(e) => {
                        println!("  SKIP: {} ({})", truncate_sql(sql), e);
                    },
                }
            }

            // ========== 9. 创建缺失的表 ==========
            println!("\n[9/9] 创建缺失的表...");

            // alarms table
            let alarm_create = r#"CREATE TABLE IF NOT EXISTS alarms (
                id SERIAL PRIMARY KEY,
                vehicle_id INTEGER NOT NULL,
                alarm_type VARCHAR(50) NOT NULL,
                alarm_level VARCHAR(20) NOT NULL,
                alarm_content TEXT,
                status VARCHAR(20) DEFAULT 'active',
                timestamp TIMESTAMP WITH TIME ZONE DEFAULT NOW(),
                created_at TIMESTAMP WITH TIME ZONE DEFAULT NOW(),
                updated_at TIMESTAMP WITH TIME ZONE
            )"#;
            match execute_sql(&pool, alarm_create).await {
                Ok(_) => {
                    total_fixed += 1;
                    println!("  OK: CREATE TABLE alarms");
                },
                Err(e) => {
                    println!("  SKIP: CREATE alarms ({})", e);
                },
            }

            // calibrations table
            let calib_create = r#"CREATE TABLE IF NOT EXISTS calibrations (
                id SERIAL PRIMARY KEY,
                device_id VARCHAR(100) NOT NULL,
                calibration_type VARCHAR(50) NOT NULL,
                before_value DOUBLE PRECISION,
                after_value DOUBLE PRECISION,
                operator VARCHAR(100),
                calibration_date TIMESTAMP DEFAULT NOW(),
                remark TEXT,
                create_time TIMESTAMP DEFAULT NOW(),
                update_time TIMESTAMP
            )"#;
            match execute_sql(&pool, calib_create).await {
                Ok(_) => {
                    total_fixed += 1;
                    println!("  OK: CREATE TABLE calibrations");
                },
                Err(e) => {
                    println!("  SKIP: CREATE calibrations ({})", e);
                },
            }

            // 汇总
            println!("\n{}", "=".repeat(60));
            println!("=== 修复完成 ===");
            println!("成功执行: {} 条 SQL", total_fixed);
            if total_errors > 0 {
                println!("关键错误: {} 条", total_errors);
            } else {
                println!("关键错误: 0");
            }
        },
        Err(e) => {
            eprintln!("连接失败: {:?}", e);
            std::process::exit(1);
        },
    }
}

async fn execute_sql(pool: &PgPool, sql: &str) -> Result<u64, String> {
    sqlx::query(sql)
        .execute(pool)
        .await
        .map(|r| r.rows_affected())
        .map_err(|e| format!("{:?}", e))
}

fn truncate_sql(sql: &str) -> String {
    if sql.len() > 70 {
        format!("{}...", &sql[..67])
    } else {
        sql.to_string()
    }
}
