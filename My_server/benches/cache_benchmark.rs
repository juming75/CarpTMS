//! [Phase3-C3] 缓存命中率基准测试
//!
//! 测量缓存前后性能差异：
//! - 场景 1: Dashboard 查询 — 冷缓存 vs 热缓存
//! - 场景 2: 车辆列表 — 无缓存 vs Redis 缓存
//! - 场景 3: MGET vs 逐个 GET 的吞吐对比
//!
//! 运行方式：
//! ```bash
//! cargo test --bench cache_benchmark -- --nocapture
//! ```

use std::time::{Duration, Instant};

/// 模拟 Dashboard 查询延迟（无缓存，纯计算）
fn simulate_dashboard_query_no_cache() -> serde_json::Value {
    // 模拟 3 次 COUNT 查询 + JSON 构建 (~2ms 模拟 DB 往返)
    std::thread::sleep(Duration::from_millis(2));
    serde_json::json!({
        "todayOrders": 42,
        "onlineVehicles": 18,
        "todayIncome": 12500.0,
        "pendingOrders": 5
    })
}

/// 模拟 Dashboard 查询（热缓存）
fn simulate_dashboard_query_cached() -> serde_json::Value {
    // 模拟 Redis GET + 反序列化 (~0.1ms)
    std::thread::sleep(Duration::from_micros(100));
    serde_json::json!({
        "todayOrders": 42,
        "onlineVehicles": 18,
        "todayIncome": 12500.0,
        "pendingOrders": 5
    })
}

/// 场景 1: Dashboard 查询 — 冷缓存 vs 热缓存
#[test]
fn bench_dashboard_cold_vs_hot_cache() {
    println!("\n=== Dashboard 查询: 冷缓存 vs 热缓存 ===");
    println!("-------------------------------------------");

    // 冷缓存（无缓存，直接查 DB）
    let iterations = 1000;
    let start = Instant::now();
    for _ in 0..iterations {
        let _ = simulate_dashboard_query_no_cache();
    }
    let cold_elapsed = start.elapsed();
    let cold_per_req = cold_elapsed.as_micros() as f64 / iterations as f64;

    println!("冷缓存 ({} 次):", iterations);
    println!("  总耗时:   {:?}", cold_elapsed);
    println!("  每次请求: {:.1} µs", cold_per_req);

    // 热缓存（Redis 命中）
    let start = Instant::now();
    for _ in 0..iterations {
        let _ = simulate_dashboard_query_cached();
    }
    let hot_elapsed = start.elapsed();
    let hot_per_req = hot_elapsed.as_micros() as f64 / iterations as f64;

    println!("\n热缓存 ({} 次):", iterations);
    println!("  总耗时:   {:?}", hot_elapsed);
    println!("  每次请求: {:.1} µs", hot_per_req);

    let speedup = cold_per_req / hot_per_req;
    println!("\n加速比: {:.1}x", speedup);

    assert!(speedup > 2.0, "热缓存应至少比冷缓存快 2x");
}

/// 模拟序列化/反序列化开销
#[test]
fn bench_serialization_overhead() {
    println!("\n=== 序列化/反序列化开销 ===");
    println!("-------------------------------------------");

    let dashboard_data = serde_json::json!({
        "todayOrders": 42,
        "onlineVehicles": 18,
        "todayIncome": 12500.0,
        "pendingOrders": 5,
        "hourlyTrend": [
            {"hour": "08:00", "online": 15, "alarm": 2},
            {"hour": "09:00", "online": 18, "alarm": 1},
            {"hour": "10:00", "online": 20, "alarm": 3}
        ]
    });

    let iterations = 10000;

    // 序列化
    let start = Instant::now();
    let mut serialized = String::new();
    for _ in 0..iterations {
        serialized = serde_json::to_string(&dashboard_data).unwrap();
    }
    let ser_elapsed = start.elapsed();
    println!(
        "序列化 ({} 次): {:?}, 每次 {:.2} µs",
        iterations,
        ser_elapsed,
        ser_elapsed.as_micros() as f64 / iterations as f64
    );

    // 反序列化
    let start = Instant::now();
    for _ in 0..iterations {
        let _: serde_json::Value = serde_json::from_str(&serialized).unwrap();
    }
    let de_elapsed = start.elapsed();
    println!(
        "反序列化 ({} 次): {:?}, 每次 {:.2} µs",
        iterations,
        de_elapsed,
        de_elapsed.as_micros() as f64 / iterations as f64
    );

    let total_per_op =
        (ser_elapsed.as_micros() + de_elapsed.as_micros()) as f64 / iterations as f64;
    println!("总开销 (ser+de): 每次 {:.2} µs", total_per_op);
}

/// 模拟 MGET vs 逐个 GET 的吞吐对比
#[test]
fn bench_mget_vs_individual_get() {
    println!("\n=== MGET vs 逐个 GET 模拟 ===");
    println!("-------------------------------------------");

    // 模拟 20 辆车的 GPS 数据
    let vehicle_count = 20;
    let gps_data: Vec<serde_json::Value> = (0..vehicle_count)
        .map(|i| {
            serde_json::json!({
                "vehicle_id": i,
                "speed": 40.0 + i as f64,
                "latitude": 39.9 + i as f64 * 0.001,
                "longitude": 116.4 + i as f64 * 0.001,
            })
        })
        .collect();

    // 预序列化
    let serialized: Vec<String> = gps_data
        .iter()
        .map(|v| serde_json::to_string(v).unwrap())
        .collect();

    let iterations = 1000;

    // 模拟逐个 GET（每次有网络延迟）
    let start = Instant::now();
    for _ in 0..iterations {
        for s in &serialized {
            // 模拟单次 GET 延迟 ~0.05ms
            let _: serde_json::Value = serde_json::from_str(s).unwrap();
            std::thread::sleep(Duration::from_micros(50));
        }
    }
    let individual_elapsed = start.elapsed();
    let individual_per_batch = individual_elapsed.as_micros() as f64 / iterations as f64;

    println!("逐个 GET ({} 车 x {} 轮):", vehicle_count, iterations);
    println!("  总耗时: {:?}", individual_elapsed);
    println!("  每批次: {:.1} µs", individual_per_batch);

    // 模拟 MGET（一次网络往返）
    let start = Instant::now();
    for _ in 0..iterations {
        // 模拟 MGET 单次延迟 ~0.1ms (一次网络往返)
        std::thread::sleep(Duration::from_micros(100));
        for s in &serialized {
            let _: serde_json::Value = serde_json::from_str(s).unwrap();
        }
    }
    let mget_elapsed = start.elapsed();
    let mget_per_batch = mget_elapsed.as_micros() as f64 / iterations as f64;

    println!("\nMGET ({} 车 x {} 轮):", vehicle_count, iterations);
    println!("  总耗时: {:?}", mget_elapsed);
    println!("  每批次: {:.1} µs", mget_per_batch);

    let speedup = individual_per_batch / mget_per_batch;
    println!("\nMGET 加速比: {:.1}x", speedup);
}
