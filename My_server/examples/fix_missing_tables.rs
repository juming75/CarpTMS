use sqlx::{PgPool, Row};

#[tokio::main]
async fn main() {
    let url = std::env::var("DATABASE_URL")
        .expect("DATABASE_URL must be set (e.g. export DATABASE_URL=postgres://user:pass@host:5432/carptms_db)");
    println!("=== 修复所有缺失表 ===\n");

    match PgPool::connect(&url).await {
        Ok(pool) => {
            let mut ok = 0u32;
            let mut fail = 0u32;

            // ========== 1. organizations 表（组织单位）==========
            println!("[1/5] 创建 organizations 表...");
            match sqlx::query(
                r#"
                CREATE TABLE IF NOT EXISTS organizations (
                    unit_id VARCHAR(50) PRIMARY KEY,
                    name VARCHAR(200) NOT NULL,
                    type VARCHAR(50),
                    parent_id VARCHAR(50),
                    description TEXT,
                    contact_person VARCHAR(100),
                    contact_phone VARCHAR(50),
                    status VARCHAR(20) DEFAULT 'active',
                    create_time TIMESTAMP DEFAULT NOW(),
                    update_time TIMESTAMP
                )
            "#,
            )
            .execute(&pool)
            .await
            {
                Ok(_) => {
                    ok += 1;
                    println!("  OK");
                },
                Err(e) => {
                    fail += 1;
                    println!("  FAIL: {:?}", e);
                },
            }

            // ========== 2. sensor_calibration 表（传感器标定 - 24列完整版）==========
            println!("[2/5] 创建 sensor_calibration 表...");
            match sqlx::query(
                r#"
                CREATE TABLE IF NOT EXISTS sensor_calibration (
                    id SERIAL PRIMARY KEY,
                    sensor_no INTEGER NOT NULL,
                    vehicle_id INTEGER NOT NULL DEFAULT 0,
                    plate_no VARCHAR(20) NOT NULL DEFAULT '',
                    sensor_side VARCHAR(10) NOT NULL,
                    sensor_group INTEGER,
                    self_weight INTEGER,
                    polynomial_json TEXT,
                    linear_segments_json TEXT,
                    is_calibrated BOOLEAN NOT NULL DEFAULT FALSE,
                    create_time TIMESTAMP NOT NULL DEFAULT NOW(),
                    update_time TIMESTAMP,
                    calibration_points TEXT,
                    pa_raw INTEGER,
                    axle_number INTEGER,
                    is_left_wheel BOOLEAN,
                    turn_point INTEGER,
                    polynomial_order INTEGER,
                    r2_score NUMERIC(10,4),
                    rmse NUMERIC(10,2),
                    max_error NUMERIC(10,2),
                    point_count INTEGER,
                    rated_total_weight NUMERIC(10,2),
                    tare_weight NUMERIC(10,2)
                )
            "#,
            )
            .execute(&pool)
            .await
            {
                Ok(_) => {
                    ok += 1;
                    println!("  OK");
                },
                Err(e) => {
                    fail += 1;
                    println!("  FAIL: {:?}", e);
                },
            }

            // ========== 3. calibration_history 表（标定历史）==========
            println!("[3/5] 创建 calibration_history 表...");
            match sqlx::query(
                r#"
                CREATE TABLE IF NOT EXISTS calibration_history (
                    id SERIAL PRIMARY KEY,
                    sensor_no INTEGER,
                    vehicle_id INTEGER,
                    plate_no VARCHAR(20),
                    polynomial_json TEXT,
                    polynomial_order INTEGER,
                    r2_score NUMERIC(10,4),
                    rmse NUMERIC(10,2),
                    max_error NUMERIC(10,2),
                    point_count INTEGER,
                    operation_type VARCHAR(20),
                    operation_type_name VARCHAR(100),
                    operator VARCHAR(100),
                    remark TEXT,
                    is_valid BOOLEAN DEFAULT TRUE,
                    create_time TIMESTAMP DEFAULT NOW(),
                    update_time TIMESTAMP
                )
            "#,
            )
            .execute(&pool)
            .await
            {
                Ok(_) => {
                    ok += 1;
                    println!("  OK");
                },
                Err(e) => {
                    fail += 1;
                    println!("  FAIL: {:?}", e);
                },
            }

            // ========== 4. finance_costs 表（费用）==========
            println!("[4/5] 创建 finance_costs 表...");
            match sqlx::query(
                r#"
                CREATE TABLE IF NOT EXISTS finance_costs (
                    cost_id SERIAL PRIMARY KEY,
                    cost_type VARCHAR(100) NOT NULL,
                    amount DECIMAL(15,2) NOT NULL,
                    description TEXT,
                    cost_date DATE NOT NULL,
                    create_time TIMESTAMP NOT NULL DEFAULT NOW(),
                    update_time TIMESTAMP
                )
            "#,
            )
            .execute(&pool)
            .await
            {
                Ok(_) => {
                    ok += 1;
                    println!("  OK");
                },
                Err(e) => {
                    fail += 1;
                    println!("  FAIL: {:?}", e);
                },
            }

            // ========== 5. finance_invoices 表（发票）==========
            println!("[5/5] 创建 finance_invoices 表...");
            match sqlx::query(
                r#"
                CREATE TABLE IF NOT EXISTS finance_invoices (
                    invoice_id SERIAL PRIMARY KEY,
                    invoice_number VARCHAR(100) NOT NULL UNIQUE,
                    amount DECIMAL(15,2) NOT NULL,
                    invoice_date DATE NOT NULL,
                    description TEXT,
                    create_time TIMESTAMP NOT NULL DEFAULT NOW(),
                    update_time TIMESTAMP
                )
            "#,
            )
            .execute(&pool)
            .await
            {
                Ok(_) => {
                    ok += 1;
                    println!("  OK");
                },
                Err(e) => {
                    fail += 1;
                    println!("  FAIL: {:?}", e);
                },
            }

            // 创建索引
            println!("\n创建索引...");
            let indexes = vec![
                "CREATE INDEX IF NOT EXISTS idx_sc_sensor_no ON sensor_calibration(sensor_no)",
                "CREATE INDEX IF NOT EXISTS idx_sc_vehicle_id ON sensor_calibration(vehicle_id)",
                "CREATE INDEX IF NOT EXISTS idx_sc_plate_no ON sensor_calibration(plate_no)",
                "CREATE INDEX IF NOT EXISTS idx_ch_sensor_no ON calibration_history(sensor_no)",
                "CREATE INDEX IF NOT EXISTS idx_fc_cost_type ON finance_costs(cost_type)",
                "CREATE INDEX IF NOT EXISTS idx_fc_cost_date ON finance_costs(cost_date)",
                "CREATE INDEX IF NOT EXISTS idx_fi_invoice_number ON finance_invoices(invoice_number)",
                "CREATE INDEX IF NOT EXISTS idx_org_parent ON organizations(parent_id)",
            ];
            for idx in &indexes {
                let _ = sqlx::query(idx).execute(&pool).await;
            }
            println!("  {} 索引完成", indexes.len());

            // 最终验证
            println!("\n=== 全部表清单 ===");
            let rows = sqlx::query(
                "SELECT table_name FROM information_schema.tables WHERE table_schema='public' ORDER BY table_name"
            ).fetch_all(&pool).await.unwrap_or_default();
            for row in &rows {
                let t: String = row.get("table_name");
                print!("  {}", t);
            }
            println!("\n共 {} 张表", rows.len());

            println!("\n结果: {} 成功 / {} 失败", ok, fail);
        },
        Err(e) => eprintln!("连接失败: {:?}", e),
    }
}
