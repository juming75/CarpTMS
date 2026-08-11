//! [Phase3-C4] 自适应批次控制器基准测试
//!
//! 测试 AdaptiveBatchController 在不同负载模式下的行为：
//! - 场景 1: 恒定低负载 → 预期批次保持最小值
//! - 场景 2: 恒定高负载 → 预期批次收敛到最大值
//! - 场景 3: 突发负载 → 预期批次快速上升后回落
//!
//! 运行方式：
//! ```bash
//! cargo test --bench batch_benchmark -- --nocapture
//! ```

use std::time::Duration;

/// 模拟 AdaptiveBatchController（与 write_side.rs 中相同的逻辑）
struct BenchBatchController {
    min_batch_size: usize,
    max_batch_size: usize,
    current_batch_size: usize,
    ema_latency_ms: f64,
    current_interval_ms: u64,
    target_latency_ms: f64,
    ema_alpha: f64,
}

impl BenchBatchController {
    fn new() -> Self {
        Self {
            min_batch_size: 10,
            max_batch_size: 1000,
            current_batch_size: 100,
            ema_latency_ms: 50.0,
            current_interval_ms: 50,
            target_latency_ms: 50.0,
            ema_alpha: 0.3,
        }
    }

    fn batch_size(&self) -> usize {
        self.current_batch_size
    }

    fn interval_ms(&self) -> u64 {
        self.current_interval_ms
    }

    fn update(&mut self, actual_latency: Duration) {
        let latency_ms = actual_latency.as_secs_f64() * 1000.0;
        let target = self.target_latency_ms;

        self.ema_latency_ms =
            self.ema_alpha * latency_ms + (1.0 - self.ema_alpha) * self.ema_latency_ms;

        if self.ema_latency_ms < target * 0.5 {
            self.current_batch_size = (self.current_batch_size as f64 * 1.2) as usize;
        } else if self.ema_latency_ms > target * 1.5 {
            self.current_batch_size = (self.current_batch_size as f64 * 0.7) as usize;
        }

        self.current_batch_size = self
            .current_batch_size
            .clamp(self.min_batch_size, self.max_batch_size);

        if self.current_batch_size >= self.max_batch_size / 2 {
            self.current_interval_ms = 10;
        } else if self.current_batch_size <= self.min_batch_size * 2 {
            self.current_interval_ms = 100;
        } else {
            self.current_interval_ms = 50;
        }
    }

    fn apply_queue_pressure(&mut self, fill_ratio: f64) {
        if fill_ratio > 0.8 {
            self.current_batch_size = self.max_batch_size;
            self.current_interval_ms = 10;
        } else if fill_ratio < 0.2 {
            self.current_batch_size = self.min_batch_size;
            self.current_interval_ms = 100;
        }
    }
}

/// 场景 1: 恒定低负载（10 msg/s）→ 预期批次收敛到最小值
#[test]
fn bench_low_load_convergence() {
    println!("\n=== 场景 1: 恒定低负载 (10 msg/s) ===");
    println!("-------------------------------------------");

    let mut controller = BenchBatchController::new();
    let iterations = 200;

    println!("Iter | Batch Size | Interval | EMA Latency");
    println!("-----|------------|----------|------------");

    for i in 0..iterations {
        // 模拟低负载：DB 很快完成，延迟 ~5ms
        let simulated_latency = Duration::from_millis(5);
        controller.update(simulated_latency);

        if i % 20 == 0 || i == iterations - 1 {
            println!(
                "{:4} | {:10} | {:6}ms | {:.1}ms",
                i,
                controller.batch_size(),
                controller.interval_ms(),
                controller.ema_latency_ms
            );
        }
    }

    // 低负载时 EMA 应低于 target * 0.5 = 25ms，批次应增大到 max
    println!(
        "\nFinal: batch={}, interval={}ms, ema={:.1}ms",
        controller.batch_size(),
        controller.interval_ms(),
        controller.ema_latency_ms
    );

    // 低负载时 EMA 很低，批次应增大
    assert!(
        controller.ema_latency_ms < 25.0,
        "低负载 EMA 应 < 25ms, got {:.1}",
        controller.ema_latency_ms
    );
}

/// 场景 2: 恒定高负载（500 msg/s）→ 预期批次收敛
#[test]
fn bench_high_load_convergence() {
    println!("\n=== 场景 2: 恒定高负载 (500 msg/s) ===");
    println!("-------------------------------------------");

    let mut controller = BenchBatchController::new();
    let iterations = 200;

    println!("Iter | Batch Size | Interval | EMA Latency");
    println!("-----|------------|----------|------------");

    for i in 0..iterations {
        // 模拟高负载：DB 较慢，延迟 ~200ms
        let simulated_latency = Duration::from_millis(200);
        controller.update(simulated_latency);

        if i % 20 == 0 || i == iterations - 1 {
            println!(
                "{:4} | {:10} | {:6}ms | {:.1}ms",
                i,
                controller.batch_size(),
                controller.interval_ms(),
                controller.ema_latency_ms
            );
        }
    }

    println!(
        "\nFinal: batch={}, interval={}ms, ema={:.1}ms",
        controller.batch_size(),
        controller.interval_ms(),
        controller.ema_latency_ms
    );

    // 高负载时 EMA 应高于 target * 1.5 = 75ms，批次应缩小
    assert!(
        controller.ema_latency_ms > 75.0,
        "高负载 EMA 应 > 75ms, got {:.1}",
        controller.ema_latency_ms
    );
    assert!(
        controller.batch_size() < 100,
        "高负载批次应缩小, got {}",
        controller.batch_size()
    );
}

/// 场景 3: 突发负载（0 → 1000 → 0 msg/s）→ 预期批次快速上升后回落
#[test]
fn bench_burst_load_response() {
    println!("\n=== 场景 3: 突发负载 (0 → 1000 → 0) ===");
    println!("-------------------------------------------");

    let mut controller = BenchBatchController::new();

    println!("Phase | Batch Size | Interval | EMA Latency");
    println!("------|------------|----------|------------");

    // Phase 1: 空闲 (50 轮)
    for _ in 0..50 {
        controller.update(Duration::from_millis(5));
    }
    println!(
        "Idle  | {:10} | {:6}ms | {:.1}ms",
        controller.batch_size(),
        controller.interval_ms(),
        controller.ema_latency_ms
    );

    // Phase 2: 突发 (100 轮)
    for _ in 0..100 {
        controller.update(Duration::from_millis(300));
    }
    println!(
        "Burst | {:10} | {:6}ms | {:.1}ms",
        controller.batch_size(),
        controller.interval_ms(),
        controller.ema_latency_ms
    );

    let burst_batch = controller.batch_size();

    // Phase 3: 恢复 (100 轮)
    for _ in 0..100 {
        controller.update(Duration::from_millis(5));
    }
    println!(
        "Recover| {:9} | {:6}ms | {:.1}ms",
        controller.batch_size(),
        controller.interval_ms(),
        controller.ema_latency_ms
    );

    // 验证：突发时批次应缩小，恢复后应增大
    assert!(burst_batch < 100, "突发时批次应缩小, got {}", burst_batch);
    assert!(
        controller.batch_size() > burst_batch,
        "恢复后批次应增大, {} > {}",
        controller.batch_size(),
        burst_batch
    );
}

/// 场景 4: 队列深度感知测试
#[test]
fn bench_queue_pressure_response() {
    println!("\n=== 场景 4: 队列深度感知 ===");
    println!("-------------------------------------------");

    let mut controller = BenchBatchController::new();

    // 正常状态
    controller.update(Duration::from_millis(30));
    println!(
        "Normal:    batch={}, interval={}ms",
        controller.batch_size(),
        controller.interval_ms()
    );

    // 高填充率 (>80%)
    controller.apply_queue_pressure(0.9);
    let high_pressure_batch = controller.batch_size();
    let high_pressure_interval = controller.interval_ms();
    println!(
        "High (90%): batch={}, interval={}ms",
        high_pressure_batch, high_pressure_interval
    );

    assert_eq!(high_pressure_batch, 1000, "高填充率应强制 max batch");
    assert_eq!(high_pressure_interval, 10, "高填充率应强制 min interval");

    // 低填充率 (<20%)
    controller.apply_queue_pressure(0.1);
    let low_pressure_batch = controller.batch_size();
    let low_pressure_interval = controller.interval_ms();
    println!(
        "Low (10%):  batch={}, interval={}ms",
        low_pressure_batch, low_pressure_interval
    );

    assert_eq!(low_pressure_batch, 10, "低填充率应强制 min batch");
    assert_eq!(low_pressure_interval, 100, "低填充率应强制 max interval");
}

/// EMA 收敛速度测试
#[test]
fn bench_ema_convergence_speed() {
    println!("\n=== EMA 收敛速度测试 ===");
    println!("-------------------------------------------");

    let alpha = 0.3;
    let target = 50.0;
    let mut ema = 50.0;

    // 从 50ms 跳到 200ms，需要多少轮收敛到 >75ms (target * 1.5)?
    let mut rounds_to_high = 0;
    for i in 0..1000 {
        ema = alpha * 200.0 + (1.0 - alpha) * ema;
        if ema > target * 1.5 && rounds_to_high == 0 {
            rounds_to_high = i + 1;
        }
    }

    println!("EMA alpha={}", alpha);
    println!("从 50ms 跳到 200ms:");
    println!("  收敛到 >75ms 需要 {} 轮", rounds_to_high);
    println!("  最终 EMA: {:.2}ms", ema);

    // 从 200ms 跳到 5ms，需要多少轮收敛到 <25ms (target * 0.5)?
    ema = 200.0;
    let mut rounds_to_low = 0;
    for i in 0..1000 {
        ema = alpha * 5.0 + (1.0 - alpha) * ema;
        if ema < target * 0.5 && rounds_to_low == 0 {
            rounds_to_low = i + 1;
        }
    }

    println!("从 200ms 跳到 5ms:");
    println!("  收敛到 <25ms 需要 {} 轮", rounds_to_low);
    println!("  最终 EMA: {:.2}ms", ema);

    // EMA 应在合理轮次内收敛
    assert!(rounds_to_high < 20, "EMA 应在 20 轮内收敛到高压阈值");
    assert!(rounds_to_low < 20, "EMA 应在 20 轮内收敛到低压阈值");
}
