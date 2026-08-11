//! JT808 诊断工具：检查车辆数据状态
use sqlx::Row;
fn main() {
    let rt = tokio::runtime::Runtime::new().expect("Failed to create tokio runtime");
    rt.block_on(async {
        let db_url = std::env::var("DATABASE_URL")
            .expect("DATABASE_URL must be set (e.g. export DATABASE_URL=postgres://user:pass@host:5432/carptms_db)");
        let pool = sqlx::PgPool::connect(&db_url).await.expect("Failed to connect to database");

        // 1. 检查车辆信息
        println!("=== 1. VEHICLES ===");
        let rows = sqlx::query("SELECT vehicle_id, license_plate, terminal_no, sim_card_no, last_gps_time, status FROM vehicles ORDER BY vehicle_id")
            .fetch_all(&pool).await.expect("Failed to query vehicles");
        for r in &rows {
            let vid: i32 = r.get("vehicle_id");
            let plate: String = r.get("license_plate");
            let dev: Option<String> = r.get("terminal_no");
            let sim: Option<String> = r.get("sim_card_no");
            let gps: Option<chrono::NaiveDateTime> = r.get("last_gps_time");
            let st: i16 = r.get("status");
            println!("  id={} plate={} dev={:?} sim={:?} gps={:?} status={}", vid, plate, dev, sim, gps, st);
        }

        // 2. 检查位置数据
        println!("\n=== 2. VEHICLE_LOCATIONS ===");
        let locs = sqlx::query("SELECT vehicle_id, latitude, longitude, speed, timestamp FROM vehicle_locations ORDER BY timestamp DESC LIMIT 10")
            .fetch_all(&pool).await.expect("Failed to query vehicle_locations");
        for r in &locs {
            let vid: i32 = r.get("vehicle_id");
            let lat: f64 = r.get("latitude");
            let lng: f64 = r.get("longitude");
            let spd: f64 = r.get("speed");
            let ts: chrono::DateTime<chrono::Utc> = r.get("timestamp");
            println!("  vid={} lat={:.6} lng={:.6} speed={:.1} ts={}", vid, lat, lng, spd, ts);
        }
        if locs.is_empty() { println!("  (empty)"); }

        // 3. 检查无匹配设备数据
        println!("\n=== 3. JT808 UNMATCHED ===");
        let unmatched = sqlx::query("SELECT phone, latitude, longitude, speed, timestamp, received_at FROM jt808_unmatched_devices ORDER BY received_at DESC LIMIT 10")
            .fetch_all(&pool).await.expect("Failed to query jt808_unmatched_devices");
        for r in &unmatched {
            let phone: String = r.get("phone");
            let lat: f64 = r.get("latitude");
            let lng: f64 = r.get("longitude");
            let spd: f64 = r.get("speed");
            let ts: chrono::DateTime<chrono::Utc> = r.get("timestamp");
            let rc: chrono::DateTime<chrono::Utc> = r.get("received_at");
            println!("  phone={} lat={:.6} lng={:.6} speed={:.1} ts={} recv={}", phone, lat, lng, spd, ts, rc);
        }
        if unmatched.is_empty() { println!("  (empty)"); }

        // 4. 检查 devices 和 vehicle_terminals
        println!("\n=== 4. DEVICES ===");
        let devs = sqlx::query("SELECT terminal_no, device_name, vehicle_id FROM devices LIMIT 10")
            .fetch_all(&pool).await.expect("Failed to query devices");
        for r in &devs {
            let did: String = r.get("terminal_no");
            let name: String = r.get("device_name");
            let vid: Option<i32> = r.get("vehicle_id");
            println!("  did={} name={} vid={:?}", did, name, vid);
        }
        if devs.is_empty() { println!("  (empty)"); }
    });
}
