use sqlx::{PgPool, Row};

#[tokio::main]
async fn main() {
    let url = std::env::var("DATABASE_URL")
        .expect("DATABASE_URL must be set (e.g. export DATABASE_URL=postgres://user:pass@host:5432/carptms_db)");
    println!("=== 初始化 carptms_db + 设置默认密码 ===\n");

    match PgPool::connect(&url).await {
        Ok(pool) => {
            // ========== 1. 创建所有表 ==========
            println!("[1/4] 创建表结构...");
            create_tables(&pool).await;

            // ========== 2. 插入默认用户 admin/admin123 ==========
            println!("\n[2/4] 插入默认管理员...");
            let hash =
                "$argon2id$v=19$m=19456,t=2,p=1$LfYCxmbsnH+mziMLsQxJ2w$eyVfAZxG/VeyKkIg22feQdT/+H";
            match sqlx::query(
                r#"INSERT INTO users (user_name, password, real_name, status, create_time)
                   VALUES ('admin', $1, '系统管理员', 1, NOW())
                   ON CONFLICT DO NOTHING"#,
            )
            .bind(hash)
            .execute(&pool)
            .await
            {
                Ok(r) => println!("  admin 用户: {} 行", r.rows_affected()),
                Err(e) => println!("  失败: {:?}", e),
            }

            // ========== 3. 验证 ==========
            println!("\n[3/4] 验证...");
            match sqlx::query(
                "SELECT user_id, user_name, real_name, status FROM users WHERE user_name = 'admin'",
            )
            .fetch_one(&pool)
            .await
            {
                Ok(row) => {
                    let id: i32 = row.get("user_id");
                    let name: String = row.get("user_name");
                    let real: Option<String> = row.get("real_name");
                    let status: i16 = row.get("status");
                    println!(
                        "  user_id={}, name={}, real_name={:?}, status={}",
                        id, name, real, status
                    );
                },
                Err(e) => println!("  验证失败: {:?}", e),
            }

            // List all tables
            println!("\n[4/4] 表清单:");
            let rows = sqlx::query(
                "SELECT table_name FROM information_schema.tables WHERE table_schema='public' ORDER BY table_name"
            ).fetch_all(&pool).await.unwrap_or_default();
            for row in &rows {
                let t: String = row.get("table_name");
                print!("  {}", t);
            }
            println!("\n共 {} 张表", rows.len());

            println!("\n=== 完成: 账户=admin / 密码=admin123 ===");
        },
        Err(e) => eprintln!("连接失败: {:?}", e),
    }
}

async fn create_tables(pool: &PgPool) {
    let sqls = vec![
        // users
        r#"CREATE TABLE IF NOT EXISTS users (
            user_id SERIAL PRIMARY KEY,
            user_name VARCHAR(50) UNIQUE NOT NULL,
            password TEXT NOT NULL,
            real_name VARCHAR(100),
            phone VARCHAR(20),
            email VARCHAR(255),
            user_group_id INTEGER,
            status SMALLINT DEFAULT 1,
            last_login_time TIMESTAMP,
            create_time TIMESTAMP DEFAULT NOW(),
            update_time TIMESTAMP,
            password_changed_at TIMESTAMP
        )"#,
        // departments
        r#"CREATE TABLE IF NOT EXISTS departments (
            department_id SERIAL PRIMARY KEY,
            department_name VARCHAR(100) NOT NULL,
            parent_department_id INTEGER,
            manager_id INTEGER,
            phone VARCHAR(20),
            description TEXT,
            create_time TIMESTAMP DEFAULT NOW(),
            update_time TIMESTAMP
        )"#,
        // user_groups
        r#"CREATE TABLE IF NOT EXISTS user_groups (
            group_id SERIAL PRIMARY KEY,
            group_name VARCHAR(100) NOT NULL,
            description TEXT,
            create_time TIMESTAMP DEFAULT NOW()
        )"#,
        // vehicles
        r#"CREATE TABLE IF NOT EXISTS vehicles (
            vehicle_id SERIAL PRIMARY KEY,
            vehicle_name VARCHAR(100) NOT NULL,
            license_plate VARCHAR(20),
            vehicle_type VARCHAR(50),
            vehicle_color VARCHAR(30),
            vehicle_brand VARCHAR(50),
            vehicle_model VARCHAR(50),
            engine_no VARCHAR(50),
            frame_no VARCHAR(50),
            register_date DATE,
            inspection_date DATE,
            insurance_date DATE,
            seating_capacity INTEGER,
            load_capacity DOUBLE PRECISION,
            vehicle_length DOUBLE PRECISION,
            vehicle_width DOUBLE PRECISION,
            vehicle_height DOUBLE PRECISION,
            device_id VARCHAR(100),
            terminal_type VARCHAR(30),
            communication_type VARCHAR(20),
            sim_card_no VARCHAR(20),
            install_date DATE,
            install_address VARCHAR(500),
            install_technician VARCHAR(50),
            own_no VARCHAR(20),
            own_name VARCHAR(50),
            own_phone VARCHAR(20),
            own_id_card VARCHAR(18),
            own_address VARCHAR(500),
            own_email VARCHAR(100),
            group_id INTEGER,
            operation_status INTEGER,
            operation_route VARCHAR(200),
            operation_area VARCHAR(200),
            operation_company VARCHAR(100),
            driver_name VARCHAR(50),
            driver_phone VARCHAR(20),
            driver_license_no VARCHAR(20),
            purchase_price DOUBLE PRECISION,
            annual_fee DOUBLE PRECISION,
            insurance_fee DOUBLE PRECISION,
            remark TEXT,
            status INTEGER DEFAULT 1,
            create_user_id INTEGER,
            update_user_id INTEGER,
            create_time TIMESTAMP DEFAULT NOW(),
            update_time TIMESTAMP
        )"#,
        // drivers
        r#"CREATE TABLE IF NOT EXISTS drivers (
            driver_id SERIAL PRIMARY KEY,
            driver_name VARCHAR(100) NOT NULL,
            license_number VARCHAR(50),
            phone_number VARCHAR(20),
            email VARCHAR(100),
            status INTEGER DEFAULT 1,
            create_time TIMESTAMP DEFAULT NOW(),
            update_time TIMESTAMP,
            license_no VARCHAR(50),
            license_type VARCHAR(30),
            license_expiry DATE,
            id_card VARCHAR(18),
            address VARCHAR(500),
            emergency_contact VARCHAR(50),
            emergency_phone VARCHAR(20),
            hire_date DATE
        )"#,
        // orders
        r#"CREATE TABLE IF NOT EXISTS orders (
            order_id SERIAL PRIMARY KEY,
            order_no VARCHAR(50) UNIQUE NOT NULL,
            vehicle_id INTEGER,
            driver_id INTEGER,
            customer_name VARCHAR(100),
            customer_phone VARCHAR(20),
            origin TEXT,
            destination TEXT,
            cargo_type VARCHAR(50),
            cargo_weight DOUBLE PRECISION,
            cargo_volume DOUBLE PRECISION,
            cargo_count INTEGER,
            order_amount DOUBLE PRECISION,
            order_status SMALLINT DEFAULT 0,
            departure_time TIMESTAMP,
            arrival_time TIMESTAMP,
            remark TEXT,
            create_user_id INTEGER,
            create_time TIMESTAMP DEFAULT NOW(),
            update_time TIMESTAMP
        )"#,
        // order_items
        r#"CREATE TABLE IF NOT EXISTS order_items (
            item_id SERIAL PRIMARY KEY,
            order_id INTEGER REFERENCES orders(order_id),
            item_name VARCHAR(200) NOT NULL,
            item_description TEXT,
            quantity INTEGER DEFAULT 1,
            unit_price DOUBLE PRECISION,
            total_price DOUBLE PRECISION,
            create_time TIMESTAMP DEFAULT NOW(),
            update_time TIMESTAMP
        )"#,
        // devices
        r#"CREATE TABLE IF NOT EXISTS devices (
            device_id VARCHAR(100) PRIMARY KEY,
            device_name VARCHAR(100) NOT NULL,
            device_type VARCHAR(50),
            device_model VARCHAR(100),
            manufacturer VARCHAR(100),
            serial_number VARCHAR(100),
            communication_type VARCHAR(20),
            sim_card_no VARCHAR(20),
            ip_address VARCHAR(45),
            port INTEGER,
            mac_address VARCHAR(17),
            install_date DATE,
            install_address VARCHAR(500),
            install_technician VARCHAR(50),
            status SMALLINT DEFAULT 1,
            remark TEXT,
            create_user_id INTEGER,
            create_time TIMESTAMP DEFAULT NOW(),
            update_time TIMESTAMP,
            update_user_id INTEGER
        )"#,
        // location_places
        r#"CREATE TABLE IF NOT EXISTS location_places (
            place_id SERIAL PRIMARY KEY,
            place_name VARCHAR(200) NOT NULL,
            address VARCHAR(500) NOT NULL DEFAULT '',
            contact_person VARCHAR(100),
            contact_phone VARCHAR(50),
            contact_email VARCHAR(100),
            latitude DOUBLE PRECISION,
            longitude DOUBLE PRECISION,
            description TEXT,
            created_at TIMESTAMP WITH TIME ZONE DEFAULT NOW(),
            updated_at TIMESTAMP WITH TIME ZONE
        )"#,
        // location_routes
        r#"CREATE TABLE IF NOT EXISTS location_routes (
            route_id SERIAL PRIMARY KEY,
            route_name VARCHAR(200) NOT NULL,
            start_point VARCHAR(255),
            start_latitude DOUBLE PRECISION,
            start_longitude DOUBLE PRECISION,
            end_point VARCHAR(255),
            end_latitude DOUBLE PRECISION,
            end_longitude DOUBLE PRECISION,
            waypoints JSONB,
            distance DOUBLE PRECISION,
            estimated_duration INTEGER,
            description TEXT,
            created_at TIMESTAMP WITH TIME ZONE DEFAULT NOW(),
            updated_at TIMESTAMP WITH TIME ZONE
        )"#,
        // location_positions
        r#"CREATE TABLE IF NOT EXISTS location_positions (
            position_id SERIAL PRIMARY KEY,
            position_name VARCHAR(200) NOT NULL,
            latitude DOUBLE PRECISION,
            longitude DOUBLE PRECISION,
            vehicle_id INTEGER,
            speed DOUBLE PRECISION,
            heading DOUBLE PRECISION,
            description TEXT,
            created_at TIMESTAMP WITH TIME ZONE DEFAULT NOW(),
            updated_at TIMESTAMP WITH TIME ZONE
        )"#,
        // weighing_data
        r#"CREATE TABLE IF NOT EXISTS weighing_data (
            id SERIAL PRIMARY KEY,
            vehicle_id INTEGER,
            weight DOUBLE PRECISION,
            unit VARCHAR(20) DEFAULT 'kg',
            type VARCHAR(50),
            operator VARCHAR(100),
            time TIMESTAMP,
            remark TEXT
        )"#,
        // audit_logs
        r#"CREATE TABLE IF NOT EXISTS audit_logs (
            id BIGSERIAL PRIMARY KEY,
            user_id INTEGER,
            action VARCHAR(200) NOT NULL,
            resource VARCHAR(200),
            ip_address VARCHAR(45),
            user_agent TEXT,
            created_at TIMESTAMP WITH TIME ZONE DEFAULT NOW()
        )"#,
        // logistics_tracks
        r#"CREATE TABLE IF NOT EXISTS logistics_tracks (
            track_id SERIAL PRIMARY KEY,
            order_id INTEGER,
            vehicle_id INTEGER,
            track_time TIMESTAMP,
            latitude DOUBLE PRECISION,
            longitude DOUBLE PRECISION,
            address VARCHAR(500),
            status INTEGER,
            remark TEXT,
            create_time TIMESTAMP DEFAULT NOW(),
            created_at TIMESTAMP WITH TIME ZONE
        )"#,
        // report_templates
        r#"CREATE TABLE IF NOT EXISTS report_templates (
            id SERIAL PRIMARY KEY,
            name VARCHAR(200) NOT NULL,
            template_type VARCHAR(50),
            content TEXT,
            created_at TIMESTAMP WITH TIME ZONE DEFAULT NOW(),
            updated_at TIMESTAMP WITH TIME ZONE
        )"#,
        // alarms
        r#"CREATE TABLE IF NOT EXISTS alarms (
            id SERIAL PRIMARY KEY,
            vehicle_id INTEGER NOT NULL,
            alarm_type VARCHAR(50) NOT NULL,
            alarm_level VARCHAR(20) NOT NULL,
            alarm_content TEXT,
            status VARCHAR(20) DEFAULT 'active',
            timestamp TIMESTAMP WITH TIME ZONE DEFAULT NOW(),
            created_at TIMESTAMP WITH TIME ZONE DEFAULT NOW(),
            updated_at TIMESTAMP WITH TIME ZONE
        )"#,
        // vehicle_groups
        r#"CREATE TABLE IF NOT EXISTS vehicle_groups (
            group_id SERIAL PRIMARY KEY,
            group_name VARCHAR(100) NOT NULL,
            description TEXT,
            leader_id INTEGER,
            status INTEGER DEFAULT 1,
            create_time TIMESTAMP DEFAULT NOW(),
            update_time TIMESTAMP
        )"#,
        // calibrations
        r#"CREATE TABLE IF NOT EXISTS calibrations (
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
        )"#,
    ];

    for sql in &sqls {
        match sqlx::query(sql).execute(pool).await {
            Ok(_) => { /* ok */ },
            Err(e) => eprintln!("  SQL错误: {:?}", e),
        }
    }
    println!("  {} 条 CREATE TABLE 执行完成", sqls.len());
}
