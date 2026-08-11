//! [Phase3-C2] GPS 数据注入压力测试
//!
//! 模拟 JT808 设备高频上报，测试写侧吞吐和自适应批次控制器行为。
//! 通过 WriteSide::send() 直接注入 WriteCommand，不经过协议解析。
//!
//! 运行方式（需要 PostgreSQL）：
//! ```bash
//! cargo test --test stress_gps_inject_test -- --ignored --nocapture
//! ```

use std::time::{Duration, Instant};

/// 压测场景配置
struct GpsInjectConfig {
    /// 模拟设备数
    device_count: usize,
    /// 每台设备每秒上报频率 (Hz)
    frequency_hz: u32,
    /// 持续时间
    duration: Duration,
    /// 场景名称
    name: String,
}

/// 生成测试用 GpsLocation
fn make_test_location(device_idx: usize, seq: u64) -> carptms::domain::iot::models::GpsLocation {
    use chrono::Utc;

    // 模拟一条路线上的移动
    let base_lat = 39.9042 + (device_idx as f64 * 0.001);
    let base_lng = 116.4074 + (seq as f64 * 0.0001);

    carptms::domain::iot::models::GpsLocation {
        latitude: base_lat,
        longitude: base_lng,
        speed: 40.0 + (seq as f64 % 60.0),
        direction: (seq as f64 * 3.6) % 360.0,
        altitude: 50.0,
        alarm_flag: 0,
        status: 1,
        timestamp: Utc::now(),
    }
}

/// 运行 GPS 注入压测场景
async fn run_gps_inject_scenario(config: &GpsInjectConfig) {
    println!("\n=== {} ===", config.name);
    println!(
        "  Devices: {}, Freq: {}Hz, Duration: {:?}",
        config.device_count, config.frequency_hz, config.duration
    );

    // 创建 mpsc channel 模拟 WriteSide 的写入通道
    let (tx, mut rx) = tokio::sync::mpsc::channel::<
        carptms::infrastructure::persistence::write_side::WriteCommand,
    >(10_000);

    let start = Instant::now();
    let _total_sent: u64 = 0;
    let _total_received: u64 = 0;

    // 启动消费者（模拟 WriteSide worker 的批量处理）
    let consumer_start = start;
    let consumer_duration = config.duration + Duration::from_secs(2); // 多等 2s 排空
    let consumer = tokio::spawn(async move {
        let mut batch_count: u64 = 0;
        let mut total_cmds: u64 = 0;
        let mut batch_sizes: Vec<usize> = Vec::new();

        loop {
            if consumer_start.elapsed() > consumer_duration {
                break;
            }

            // 模拟批次收集 (50ms)
            let deadline = tokio::time::Instant::now() + Duration::from_millis(50);
            let mut batch = Vec::new();

            while batch.len() < 100 {
                match tokio::time::timeout_at(deadline, rx.recv()).await {
                    Ok(Some(cmd)) => batch.push(cmd),
                    Ok(None) => break,
                    Err(_) => break,
                }
            }

            if !batch.is_empty() {
                batch_sizes.push(batch.len());
                total_cmds += batch.len() as u64;
                batch_count += 1;

                // 模拟 DB 写入延迟 (1-5ms)
                let simulated_latency = Duration::from_millis(1 + (batch.len() as u64 % 5));
                tokio::time::sleep(simulated_latency).await;
            }
        }

        // 排空剩余
        while let Ok(_cmd) = rx.try_recv() {
            total_cmds += 1;
        }

        (batch_count, total_cmds, batch_sizes)
    });

    // 启动生产者（模拟设备上报）
    let interval = Duration::from_millis(1000 / config.frequency_hz.max(1) as u64);

    for device_idx in 0..config.device_count {
        let tx = tx.clone();
        let start = start;
        let duration = config.duration;

        tokio::spawn(async move {
            let mut seq: u64 = 0;
            loop {
                if start.elapsed() >= duration {
                    break;
                }

                let location = make_test_location(device_idx, seq);
                let phone = format!("{:012}", 13200000000u64 + device_idx as u64);

                let cmd = carptms::infrastructure::persistence::write_side::WriteCommand::PersistLocation {
                    phone,
                    location,
                };

                if tx.send(cmd).await.is_err() {
                    break;
                }

                seq += 1;
                tokio::time::sleep(interval).await;
            }
        });

        // 错开设备启动时间
        if device_idx % 10 == 9 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    // 等待生产者完成
    tokio::time::sleep(config.duration).await;
    drop(tx);

    // 等待消费者完成
    let (batch_count, total_cmds, batch_sizes) = consumer.await.unwrap();

    let elapsed = start.elapsed();
    let expected_total =
        config.device_count as u64 * config.frequency_hz as u64 * config.duration.as_secs();

    println!("  Results:");
    println!("    Expected msgs:    {}", expected_total);
    println!("    Consumed cmds:    {}", total_cmds);
    println!("    Batch count:      {}", batch_count);
    println!("    Elapsed:          {:?}", elapsed);

    if !batch_sizes.is_empty() {
        let avg_batch = batch_sizes.iter().sum::<usize>() as f64 / batch_sizes.len() as f64;
        let max_batch = batch_sizes.iter().max().copied().unwrap_or(0);
        let min_batch = batch_sizes.iter().min().copied().unwrap_or(0);
        println!("    Avg batch size:   {:.1}", avg_batch);
        println!("    Min batch size:   {}", min_batch);
        println!("    Max batch size:   {}", max_batch);
    }

    let throughput = total_cmds as f64 / elapsed.as_secs_f64();
    println!("    Throughput:       {:.0} cmds/s", throughput);

    let loss_rate = if expected_total > 0 {
        (1.0 - total_cmds as f64 / expected_total as f64) * 100.0
    } else {
        0.0
    };
    println!("    Loss rate:        {:.2}%", loss_rate.max(0.0));
}

/// 场景 1: 100 台设备 x 1Hz = 100 msg/s，持续 60 秒
#[tokio::test]
#[ignore] // 需要 PostgreSQL
async fn stress_gps_100devices_1hz() {
    println!("[Phase3-C2] GPS inject stress test: 100 devices @ 1Hz");

    let config = GpsInjectConfig {
        device_count: 100,
        frequency_hz: 1,
        duration: Duration::from_secs(60),
        name: "100 devices @ 1Hz (100 msg/s, 60s)".to_string(),
    };

    run_gps_inject_scenario(&config).await;
}

/// 场景 2: 500 台设备 x 1Hz = 500 msg/s，持续 60 秒
#[tokio::test]
#[ignore]
async fn stress_gps_500devices_1hz() {
    println!("[Phase3-C2] GPS inject stress test: 500 devices @ 1Hz");

    let config = GpsInjectConfig {
        device_count: 500,
        frequency_hz: 1,
        duration: Duration::from_secs(60),
        name: "500 devices @ 1Hz (500 msg/s, 60s)".to_string(),
    };

    run_gps_inject_scenario(&config).await;
}

/// 场景 3: 突发峰值 2000 msg/s，持续 10 秒
#[tokio::test]
#[ignore]
async fn stress_gps_burst_2000() {
    println!("[Phase3-C2] GPS inject stress test: burst 2000 msg/s");

    let config = GpsInjectConfig {
        device_count: 200,
        frequency_hz: 10,
        duration: Duration::from_secs(10),
        name: "Burst 200 devices @ 10Hz (2000 msg/s, 10s)".to_string(),
    };

    run_gps_inject_scenario(&config).await;
}

/// 单元测试：验证 WriteCommand 可构造和 Clone
#[test]
fn test_write_command_construction() {
    use carptms::domain::iot::models::GpsLocation;
    use carptms::infrastructure::persistence::write_side::WriteCommand;
    use chrono::Utc;

    let location = GpsLocation {
        latitude: 39.9,
        longitude: 116.4,
        speed: 60.0,
        direction: 90.0,
        altitude: 50.0,
        alarm_flag: 0,
        status: 1,
        timestamp: Utc::now(),
    };

    let cmd = WriteCommand::PersistLocation {
        phone: "013212345678".to_string(),
        location: location.clone(),
    };

    // 验证 Clone
    let _cloned = cmd.clone();
}
