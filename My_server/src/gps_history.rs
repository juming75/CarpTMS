//! GPS 历史轨迹 — 单车单日建表模块
//!
//! ## 设计
//! 每辆车每天的数据存储在独立的表中，表名格式: `gps_hist_{vehicle_id}_{YYYYMMDD}`
//! 优点:
//! - 单表数据量小（一天数据），查询极快
//! - 旧数据可直接 DROP TABLE 清理，无需 DELETE/VACUUM
//! - 避免单表无限增长导致的索引膨胀和查询退化
//!
//! ## 兼容性
//! - 已移除旧表 `vehicle_gps_history` 的双写，数据仅存储在单车单日表

use sqlx::PgPool;

/// 生成单车单日表名
///
/// 格式: `gps_hist_{vehicle_id}_{YYYYMMDD}`
/// 例如: `gps_hist_42_20260725`
pub fn table_name(vehicle_id: i32, date: &chrono::NaiveDate) -> String {
    format!("gps_hist_{}_{}", vehicle_id, date.format("%Y%m%d"))
}

/// 验证表名合法性（防止 SQL 注入）
///
/// 表名必须匹配 `gps_hist_{数字}_{8位数字}` 格式
fn validate_table_name(tbl: &str) -> bool {
    if !tbl.starts_with("gps_hist_") {
        return false;
    }
    let suffix = &tbl[9..]; // 去掉 "gps_hist_"
                            // 格式: {vehicle_id}_{YYYYMMDD}
    if let Some(underscore_pos) = suffix.rfind('_') {
        let id_part = &suffix[..underscore_pos];
        let date_part = &suffix[underscore_pos + 1..];
        // vehicle_id 必须全是数字
        if !id_part.is_empty() && id_part.chars().all(|c| c.is_ascii_digit()) {
            // 日期部分必须是8位数字
            if date_part.len() == 8 && date_part.chars().all(|c| c.is_ascii_digit()) {
                return true;
            }
        }
    }
    false
}

/// 从时间戳中提取日期部分
pub fn extract_date(ts: &chrono::DateTime<chrono::Utc>) -> chrono::NaiveDate {
    ts.date_naive()
}

/// 确保单车单日表存在（幂等，CREATE TABLE IF NOT EXISTS）
pub async fn ensure_table(pool: &PgPool, vehicle_id: i32, date: &chrono::NaiveDate) -> String {
    let tbl = table_name(vehicle_id, date);
    // 安全校验：拒绝非法表名，防止 SQL 注入
    if !validate_table_name(&tbl) {
        tracing::warn!(
            "[GPS-HIST] Invalid table name rejected (SQL injection guard): {}",
            tbl
        );
        return tbl;
    }
    let sql = format!(
        r#"CREATE TABLE IF NOT EXISTS "{}" (
            id BIGSERIAL PRIMARY KEY,
            vehicle_id INTEGER NOT NULL,
            phone VARCHAR(32),
            latitude DOUBLE PRECISION NOT NULL,
            longitude DOUBLE PRECISION NOT NULL,
            speed DOUBLE PRECISION DEFAULT 0,
            direction INTEGER DEFAULT 0,
            altitude DOUBLE PRECISION,
            alarm_flag BIGINT DEFAULT 0,
            status INTEGER DEFAULT 1,
            timestamp TIMESTAMPTZ NOT NULL,
            created_at TIMESTAMPTZ DEFAULT NOW()
        )"#,
        tbl
    );
    if let Err(e) = sqlx::query(&sql).execute(pool).await {
        tracing::warn!("[GPS-HIST] Failed to create table '{}': {}", tbl, e);
    }
    tbl
}

/// GPS 历史记录写入参数
#[derive(Debug, Clone)]
pub struct GpsRecord {
    pub vehicle_id: i32,
    pub phone: String,
    pub latitude: f64,
    pub longitude: f64,
    pub speed: f64,
    pub direction: f64,
    pub altitude: f64,
    pub alarm_flag: u32,
    pub status: u32,
    pub timestamp: chrono::DateTime<chrono::Utc>,
}

/// 写入 GPS 历史记录到单车单日表
pub async fn write_gps_record(pool: &PgPool, record: &GpsRecord) {
    let date = extract_date(&record.timestamp);
    let tbl = ensure_table(pool, record.vehicle_id, &date).await;

    // 写入单车单日表
    let sql = format!(
        r#"INSERT INTO "{}" (vehicle_id, phone, latitude, longitude, speed, direction, altitude, alarm_flag, status, timestamp)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)"#,
        tbl
    );
    match sqlx::query(&sql)
        .bind(record.vehicle_id)
        .bind(&record.phone)
        .bind(record.latitude)
        .bind(record.longitude)
        .bind(record.speed)
        .bind(record.direction as i32)
        .bind(record.altitude)
        .bind(record.alarm_flag as i64)
        .bind(record.status as i32)
        .bind(record.timestamp)
        .execute(pool)
        .await
    {
        Ok(_) => {},
        Err(e) => {
            tracing::warn!("[GPS-HIST] Failed to write to '{}': {}", tbl, e);
        },
    }
}

/// 查询 GPS 历史轨迹
///
/// 使用 UNION ALL 一次性查询所有相关单车单日表，避免逐日遍历
pub async fn query_gps_tracks(
    pool: &PgPool,
    vehicle_id: i32,
    start_time: &Option<chrono::DateTime<chrono::Utc>>,
    end_time: &Option<chrono::DateTime<chrono::Utc>>,
    limit: i64,
) -> Vec<GpsTrackRow> {
    // 确定查询的日期范围
    let start_date = start_time
        .map(|t| t.date_naive())
        .unwrap_or_else(|| chrono::Utc::now().date_naive() - chrono::Duration::days(7));
    let end_date = end_time
        .map(|t| t.date_naive())
        .unwrap_or_else(|| chrono::Utc::now().date_naive());

    // 一次性查询所有匹配的表名
    let pattern = format!("gps_hist_{}_%", vehicle_id);
    let check_sql = "SELECT tablename FROM pg_tables WHERE tablename LIKE $1 AND tablename ~ $2";
    let table_pattern = format!(r"^gps_hist_{}_\d{{8}}$", vehicle_id);
    let table_names: Vec<String> = match sqlx::query_as::<_, (String,)>(check_sql)
        .bind(&pattern)
        .bind(&table_pattern)
        .fetch_all(pool)
        .await
    {
        Ok(rows) => rows
            .into_iter()
            .map(|(name,)| name)
            .filter(|n| validate_table_name(n))
            .collect(),
        Err(e) => {
            tracing::warn!("[GPS-HIST] Failed to list tables: {}", e);
            return Vec::new();
        },
    };

    // 筛选日期范围内的表
    let start_str = start_date.format("%Y%m%d").to_string();
    let end_str = end_date.format("%Y%m%d").to_string();
    let mut valid_tables: Vec<String> = table_names
        .into_iter()
        .filter(|tbl| {
            // 提取表名中的日期部分: gps_hist_{vehicle_id}_{YYYYMMDD}
            if let Some(date_str) = tbl.rsplit('_').next() {
                date_str >= start_str.as_str() && date_str <= end_str.as_str()
            } else {
                false
            }
        })
        .collect();
    valid_tables.sort();

    if valid_tables.is_empty() {
        return Vec::new();
    }

    // 使用 UNION ALL 一次性查询所有表
    let union_parts: Vec<String> = valid_tables
        .iter()
        .map(|tbl| {
            format!(
                r#"SELECT vehicle_id, latitude, longitude, speed, direction,
                          COALESCE(timestamp::text, NOW()::text) as ts
                   FROM "{}"
                   WHERE vehicle_id = $1
                   AND ($2::timestamptz IS NULL OR timestamp >= $2::timestamptz)
                   AND ($3::timestamptz IS NULL OR timestamp <= $3::timestamptz)"#,
                tbl
            )
        })
        .collect();

    let sql = format!(
        "{} ORDER BY timestamp DESC LIMIT {}",
        union_parts.join(" UNION ALL "),
        limit
    );

    match sqlx::query_as::<_, (i32, f64, f64, Option<f64>, Option<i32>, Option<String>)>(&sql)
        .bind(vehicle_id)
        .bind(start_time)
        .bind(end_time)
        .fetch_all(pool)
        .await
    {
        Ok(rows) => {
            let mut all_rows: Vec<GpsTrackRow> = rows
                .into_iter()
                .map(|(vid, lat, lng, speed, dir, ts)| GpsTrackRow {
                    vehicle_id: vid,
                    latitude: lat,
                    longitude: lng,
                    speed: speed.unwrap_or(0.0),
                    direction: dir.unwrap_or(0),
                    timestamp: ts.unwrap_or_default(),
                })
                .collect();
            all_rows.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
            all_rows
        },
        Err(e) => {
            tracing::warn!("[GPS-HIST] UNION ALL query failed: {}", e);
            Vec::new()
        },
    }
}

/// GPS 轨迹行数据
#[derive(Debug, Clone)]
pub struct GpsTrackRow {
    pub vehicle_id: i32,
    pub latitude: f64,
    pub longitude: f64,
    pub speed: f64,
    pub direction: i32,
    pub timestamp: String,
}

/// 查询最近的 GPS 位置（用于装卸货位置关联）
///
/// 从单车单日表中获取指定时间之前的最新位置
pub async fn query_nearest_location(
    pool: &PgPool,
    vehicle_id: i32,
    before_time: &chrono::NaiveDateTime,
) -> Option<(f64, f64)> {
    let date = before_time.date();
    let tbl = format!("gps_hist_{}_{}", vehicle_id, date.format("%Y%m%d"));

    // 安全校验：拒绝非法表名
    if !validate_table_name(&tbl) {
        tracing::warn!(
            "[GPS-HIST] Invalid table name in nearest location query: {}",
            tbl
        );
        return None;
    }

    // 先查单车单日表
    let check_sql = format!(
        "SELECT EXISTS (SELECT FROM pg_tables WHERE tablename = '{}')",
        tbl
    );
    let exists: bool = sqlx::query_scalar(&check_sql)
        .fetch_one(pool)
        .await
        .unwrap_or(false);

    if exists {
        let sql = format!(
            r#"SELECT latitude, longitude FROM "{}"
               WHERE vehicle_id = $1 AND timestamp <= $2
               ORDER BY timestamp DESC LIMIT 1"#,
            tbl
        );
        if let Ok(Some((lat, lng))) = sqlx::query_as::<_, (f64, f64)>(&sql)
            .bind(vehicle_id)
            .bind(before_time)
            .fetch_optional(pool)
            .await
        {
            return Some((lat, lng));
        }
    }

    // 回退到旧表
    let sql = r#"SELECT latitude, longitude FROM vehicle_gps_history
                 WHERE vehicle_id = $1 AND timestamp <= $2
                 ORDER BY timestamp DESC LIMIT 1"#;
    if let Ok(Some((lat, lng))) = sqlx::query_as::<_, (f64, f64)>(sql)
        .bind(vehicle_id)
        .bind(before_time)
        .fetch_optional(pool)
        .await
    {
        return Some((lat, lng));
    }

    None
}
