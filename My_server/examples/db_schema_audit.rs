use sqlx::{PgPool, Row};

#[tokio::main]
async fn main() {
    let db_url = std::env::var("DATABASE_URL")
        .expect("DATABASE_URL must be set (e.g. export DATABASE_URL=postgres://user:pass@host:5432/carptms_db)");
    println!("=== CarpTMS 数据库字段全面排查 ===\n");

    match PgPool::connect(&db_url).await {
        Ok(pool) => {
            // 获取所有表
            println!("--- 1. 所有用户表 ---");
            let rows = sqlx::query(
                r#"SELECT table_name FROM information_schema.tables 
                   WHERE table_schema = 'public' AND table_type = 'BASE TABLE'
                   ORDER BY table_name"#,
            )
            .fetch_all(&pool)
            .await
            .unwrap_or_default();

            for row in &rows {
                let name: String = row.get("table_name");
                println!("  - {}", name);
            }
            println!("\n共 {} 张表\n", rows.len());

            // 定义检查项
            check_table(
                &pool,
                "users",
                &[
                    ("user_id",),
                    ("user_name",),
                    ("password",),
                    ("password_hash",),
                    ("real_name",),
                    ("phone",),
                    ("email",),
                    ("user_group_id",),
                    ("status",),
                    ("last_login_time",),
                    ("create_time",),
                    ("update_time",),
                    ("password_changed_at",),
                ],
                &[
                    "实体UserAuth通过SQL映射: password AS password_hash",
                    "user_repository映射: real_name->full_name, phone->phone_number",
                ],
            )
            .await;

            check_table(
                &pool,
                "vehicles",
                &[
                    ("vehicle_id",),
                    ("vehicle_name",),
                    ("license_plate",),
                    ("vehicle_type",),
                    ("vehicle_color",),
                    ("vehicle_brand",),
                    ("vehicle_model",),
                    ("engine_no",),
                    ("frame_no",),
                    ("register_date",),
                    ("inspection_date",),
                    ("insurance_date",),
                    ("seating_capacity",),
                    ("load_capacity",),
                    ("vehicle_length",),
                    ("vehicle_width",),
                    ("vehicle_height",),
                    ("device_id",),
                    ("terminal_type",),
                    ("communication_type",),
                    ("sim_card_no",),
                    ("install_date",),
                    ("install_address",),
                    ("install_technician",),
                    ("own_no",),
                    ("own_name",),
                    ("own_phone",),
                    ("own_id_card",),
                    ("own_address",),
                    ("own_email",),
                    ("group_id",),
                    ("operation_status",),
                    ("operation_route",),
                    ("operation_area",),
                    ("operation_company",),
                    ("driver_name",),
                    ("driver_phone",),
                    ("driver_license_no",),
                    ("purchase_price",),
                    ("annual_fee",),
                    ("insurance_fee",),
                    ("remark",),
                    ("status",),
                    ("create_user_id",),
                    ("update_user_id",),
                    ("create_time",),
                    ("update_time",),
                ],
                &[],
            )
            .await;

            check_table(
                &pool,
                "drivers",
                &[
                    ("driver_id",),
                    ("driver_name",),
                    ("license_number",),
                    ("phone_number",),
                    ("email",),
                    ("status",),
                    ("create_time",),
                    ("update_time",),
                    ("license_no",),
                    ("license_type",),
                    ("license_expiry",),
                    ("id_card",),
                    ("address",),
                    ("emergency_contact",),
                    ("emergency_phone",),
                    ("hire_date",),
                ],
                &[],
            )
            .await;

            check_table(
                &pool,
                "orders",
                &[
                    ("order_id",),
                    ("order_no",),
                    ("vehicle_id",),
                    ("driver_id",),
                    ("customer_name",),
                    ("customer_phone",),
                    ("origin",),
                    ("destination",),
                    ("cargo_type",),
                    ("cargo_weight",),
                    ("cargo_volume",),
                    ("cargo_count",),
                    ("order_amount",),
                    ("order_status",),
                    ("departure_time",),
                    ("arrival_time",),
                    ("remark",),
                    ("create_user_id",),
                    ("create_time",),
                    ("update_time",),
                ],
                &[],
            )
            .await;

            check_table(
                &pool,
                "location_places",
                &[
                    ("place_id",),
                    ("place_name",),
                    ("address",),
                    ("contact_person",),
                    ("contact_phone",),
                    ("contact_email",),
                    ("latitude",),
                    ("longitude",),
                    ("description",),
                    ("created_at",),
                    ("updated_at",),
                ],
                &["已修复: id->place_id, name->place_name"],
            )
            .await;

            check_table(
                &pool,
                "location_routes",
                &[
                    ("route_id",),
                    ("route_name",),
                    ("start_point",),
                    ("start_latitude",),
                    ("start_longitude",),
                    ("end_point",),
                    ("end_latitude",),
                    ("end_longitude",),
                    ("waypoints",),
                    ("distance",),
                    ("estimated_duration",),
                    ("description",),
                    ("created_at",),
                    ("updated_at",),
                ],
                &["已修复: id->route_id, name->route_name"],
            )
            .await;

            check_table(
                &pool,
                "location_positions",
                &[
                    ("position_id",),
                    ("position_name",),
                    ("latitude",),
                    ("longitude",),
                    ("vehicle_id",),
                    ("speed",),
                    ("heading",),
                    ("description",),
                    ("created_at",),
                    ("updated_at",),
                ],
                &["已修复: id->position_id, name->position_name"],
            )
            .await;

            check_table(
                &pool,
                "devices",
                &[
                    ("device_id",),
                    ("device_name",),
                    ("device_type",),
                    ("device_model",),
                    ("manufacturer",),
                    ("serial_number",),
                    ("communication_type",),
                    ("sim_card_no",),
                    ("ip_address",),
                    ("port",),
                    ("mac_address",),
                    ("install_date",),
                    ("install_address",),
                    ("install_technician",),
                    ("status",),
                    ("remark",),
                    ("create_user_id",),
                    ("create_time",),
                    ("update_time",),
                    ("update_user_id",),
                ],
                &[],
            )
            .await;

            check_table(
                &pool,
                "departments",
                &[
                    ("department_id",),
                    ("department_name",),
                    ("parent_department_id",),
                    ("manager_id",),
                    ("phone",),
                    ("description",),
                    ("create_time",),
                    ("update_time",),
                ],
                &[],
            )
            .await;

            check_table(
                &pool,
                "order_items",
                &[
                    ("item_id",),
                    ("order_id",),
                    ("item_name",),
                    ("item_description",),
                    ("quantity",),
                    ("unit_price",),
                    ("total_price",),
                    ("create_time",),
                    ("update_time",),
                ],
                &[],
            )
            .await;

            check_table(
                &pool,
                "user_groups",
                &[
                    ("group_id",),
                    ("group_name",),
                    ("description",),
                    ("create_time",),
                ],
                &[],
            )
            .await;

            check_table(
                &pool,
                "weighing_data",
                &[
                    ("id",),
                    ("vehicle_id",),
                    ("weight",),
                    ("unit",),
                    ("type",),
                    ("operator",),
                    ("time",),
                    ("remark",),
                ],
                &[],
            )
            .await;

            check_table(
                &pool,
                "audit_logs",
                &[
                    ("id",),
                    ("user_id",),
                    ("action",),
                    ("resource",),
                    ("ip_address",),
                    ("user_agent",),
                    ("created_at",),
                ],
                &[],
            )
            .await;

            check_table(
                &pool,
                "logistics_tracks",
                &[
                    ("track_id",),
                    ("order_id",),
                    ("vehicle_id",),
                    ("track_time",),
                    ("latitude",),
                    ("longitude",),
                    ("address",),
                    ("status",),
                    ("remark",),
                    ("create_time",),
                    ("created_at",),
                ],
                &[],
            )
            .await;

            check_table(
                &pool,
                "report_templates",
                &[
                    ("id",),
                    ("name",),
                    ("template_type",),
                    ("content",),
                    ("created_at",),
                    ("updated_at",),
                ],
                &[],
            )
            .await;

            check_table(
                &pool,
                "alarms",
                &[
                    ("id",),
                    ("vehicle_id",),
                    ("alarm_type",),
                    ("alarm_level",),
                    ("alarm_content",),
                    ("status",),
                    ("timestamp",),
                    ("created_at",),
                    ("updated_at",),
                ],
                &[],
            )
            .await;

            check_table(
                &pool,
                "vehicle_groups",
                &[
                    ("group_id",),
                    ("group_name",),
                    ("description",),
                    ("leader_id",),
                    ("status",),
                    ("create_time",),
                    ("update_time",),
                ],
                &[],
            )
            .await;

            check_table(
                &pool,
                "calibrations",
                &[
                    ("id",),
                    ("device_id",),
                    ("calibration_type",),
                    ("before_value",),
                    ("after_value",),
                    ("operator",),
                    ("calibration_date",),
                    ("remark",),
                    ("create_time",),
                    ("update_time",),
                ],
                &[],
            )
            .await;

            println!("\n{}", "=".repeat(60));
            println!("=== 排查完成 ===");
            println!("[MISSING] = 代码需要但数据库缺少 -> 需 ALTER TABLE ADD");
            println!("[EXTRA]   = 数据库有但代码未使用 -> 可能无害");
        },
        Err(e) => {
            eprintln!("连接失败: {:?}", e);
            std::process::exit(1);
        },
    }
}

async fn check_table(pool: &PgPool, table_name: &str, expected_cols: &[(&str,)], notes: &[&str]) {
    println!("\n{}", "=".repeat(60));
    println!("表: {}", table_name);

    let rows = sqlx::query(
        r#"SELECT column_name, data_type FROM information_schema.columns 
           WHERE table_schema = 'public' AND table_name = $1 
           ORDER BY ordinal_position"#,
    )
    .bind(table_name)
    .fetch_all(pool)
    .await
    .unwrap_or_default();

    if rows.is_empty() {
        println!("  !! 表不存在!");
        return;
    }

    let mut actual_names = Vec::new();
    for row in &rows {
        let name: String = row.get("column_name");
        actual_names.push(name);
    }

    println!("\n  列检查:");
    let mut missing = Vec::new();
    let mut extra = Vec::new();

    for (col,) in expected_cols {
        if actual_names.iter().any(|a| a == col) {
            println!("  [OK]   {}", col);
        } else {
            println!("  [MISSING] {} <- 代码需要!", col);
            missing.push(*col);
        }
    }

    for ac in &actual_cols_from_rows(&rows) {
        if !expected_cols.iter().any(|(e,)| *e == ac.as_str()) {
            extra.push(ac.clone());
        }
    }

    for e in &extra {
        println!("  [EXTRA] {}", e);
    }

    if !notes.is_empty() {
        println!("\n  备注:");
        for note in notes {
            println!("    * {}", note);
        }
    }

    println!(
        "\n  结果: {} 缺失 / {} 多余 / 共 {} 实际列",
        missing.len(),
        extra.len(),
        rows.len()
    );
}

fn actual_cols_from_rows(rows: &[sqlx::postgres::PgRow]) -> Vec<String> {
    rows.iter()
        .map(|r| r.get::<String, _>("column_name"))
        .collect()
}
