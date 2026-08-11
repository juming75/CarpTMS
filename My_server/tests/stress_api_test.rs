//! [Phase3-C1] API 端点压力测试
//!
//! 使用 reqwest + tokio 构建并发压测，测量 QPS / P50 / P95 / P99 延迟 / 错误率。
//!
//! 运行方式（需要服务器已启动）：
//! ```bash
//! cargo test --test stress_api_test -- --ignored --nocapture
//! ```

use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// 压测配置
struct StressConfig {
    /// 并发数
    concurrency: usize,
    /// 持续时间
    duration: Duration,
    /// 目标 URL
    base_url: String,
    /// Bearer token (可选)
    token: Option<String>,
}

impl Default for StressConfig {
    fn default() -> Self {
        Self {
            concurrency: 50,
            duration: Duration::from_secs(30),
            base_url: "http://localhost:8082".to_string(),
            token: None,
        }
    }
}

/// 单次请求结果
#[derive(Debug, Clone)]
struct RequestResult {
    latency: Duration,
    #[allow(dead_code)]
    status: u16,
    is_error: bool,
}

/// 压测报告
struct StressReport {
    total_requests: u64,
    success_count: u64,
    error_count: u64,
    duration: Duration,
    latencies: Vec<Duration>,
}

impl StressReport {
    fn print_summary(&self, name: &str) {
        let mut sorted = self.latencies.clone();
        sorted.sort();

        let qps = if self.duration.as_secs_f64() > 0.0 {
            self.total_requests as f64 / self.duration.as_secs_f64()
        } else {
            0.0
        };

        let p50 = percentile(&sorted, 50);
        let p95 = percentile(&sorted, 95);
        let p99 = percentile(&sorted, 99);
        let error_rate = if self.total_requests > 0 {
            self.error_count as f64 / self.total_requests as f64 * 100.0
        } else {
            0.0
        };

        println!("\n=== {} ===", name);
        println!("  Duration:       {:?}", self.duration);
        println!("  Total requests: {}", self.total_requests);
        println!("  Success:        {}", self.success_count);
        println!(
            "  Errors:         {} ({:.2}%)",
            self.error_count, error_rate
        );
        println!("  QPS:            {:.1}", qps);
        println!("  P50 latency:    {:?}", p50);
        println!("  P95 latency:    {:?}", p95);
        println!("  P99 latency:    {:?}", p99);
    }
}

/// 计算百分位延迟
fn percentile(sorted: &[Duration], p: u32) -> Duration {
    if sorted.is_empty() {
        return Duration::ZERO;
    }
    let idx = (sorted.len() as f64 * p as f64 / 100.0) as usize;
    sorted[idx.min(sorted.len() - 1)]
}

/// 运行压测场景
async fn run_stress_scenario(config: &StressConfig, path: &str, method: &str) -> StressReport {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .expect("Failed to build HTTP client");

    let url = format!("{}{}", config.base_url, path);
    let (tx, mut rx) = mpsc::channel::<RequestResult>(10000);
    let start = Instant::now();

    // 启动并发 worker
    for _ in 0..config.concurrency {
        let tx = tx.clone();
        let client = client.clone();
        let url = url.clone();
        let method = method.to_string();
        let token = config.token.clone();
        let duration = config.duration;
        let start = start;

        tokio::spawn(async move {
            loop {
                if start.elapsed() >= duration {
                    break;
                }

                let req_start = Instant::now();
                let mut req = match method.as_str() {
                    "GET" => client.get(&url),
                    "POST" => client.post(&url),
                    _ => client.get(&url),
                };

                if let Some(ref t) = token {
                    req = req.bearer_auth(t);
                }

                let result = match req.send().await {
                    Ok(resp) => RequestResult {
                        latency: req_start.elapsed(),
                        status: resp.status().as_u16(),
                        is_error: resp.status().is_server_error(),
                    },
                    Err(_) => RequestResult {
                        latency: req_start.elapsed(),
                        status: 0,
                        is_error: true,
                    },
                };

                if tx.send(result).await.is_err() {
                    break;
                }
            }
        });
    }

    // 等待持续时间结束
    tokio::time::sleep(config.duration).await;
    drop(tx);

    // 收集结果
    let mut latencies = Vec::new();
    let mut success_count = 0u64;
    let mut error_count = 0u64;

    while let Some(result) = rx.recv().await {
        latencies.push(result.latency);
        if result.is_error {
            error_count += 1;
        } else {
            success_count += 1;
        }
    }

    StressReport {
        total_requests: success_count + error_count,
        success_count,
        error_count,
        duration: start.elapsed(),
        latencies,
    }
}

/// 场景 1: 车辆列表查询（100 并发 x 30 秒）
#[tokio::test]
#[ignore] // 需要服务器运行: cargo test --test stress_api_test -- --ignored
async fn stress_vehicle_list() {
    println!("[Phase3-C1] Starting vehicle list stress test...");

    // 先登录获取 token
    let client = reqwest::Client::new();
    let login_resp = client
        .post("http://localhost:8082/api/auth/login")
        .json(&serde_json::json!({"username": "admin", "password": "admin123"}))
        .send()
        .await;

    let token = match login_resp {
        Ok(resp) => {
            let body: serde_json::Value = resp.json().await.unwrap_or_default();
            body.get("access_token")
                .or_else(|| body.get("token"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
        },
        Err(_) => None,
    };

    let config = StressConfig {
        concurrency: 100,
        duration: Duration::from_secs(30),
        base_url: "http://localhost:8082".to_string(),
        token,
    };

    let report = run_stress_scenario(&config, "/api/vehicles?page=1&page_size=20", "GET").await;
    report.print_summary("Vehicle List (100 concurrency, 30s)");
}

/// 场景 2: Dashboard 统计查询（50 并发 x 30 秒）
#[tokio::test]
#[ignore]
async fn stress_dashboard_stats() {
    println!("[Phase3-C1] Starting dashboard stats stress test...");

    let config = StressConfig {
        concurrency: 50,
        duration: Duration::from_secs(30),
        base_url: "http://localhost:8082".to_string(),
        token: None,
    };

    let report = run_stress_scenario(&config, "/api/dashboard/stats", "GET").await;
    report.print_summary("Dashboard Stats (50 concurrency, 30s)");
}

/// 场景 3: 混合读写（70% 读 + 30% 模拟写）
#[tokio::test]
#[ignore]
async fn stress_mixed_read_write() {
    println!("[Phase3-C1] Starting mixed read/write stress test...");

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();

    let (tx, mut rx) = mpsc::channel::<RequestResult>(10000);
    let duration = Duration::from_secs(30);
    let concurrency = 50;
    let start = Instant::now();

    for _ in 0..concurrency {
        let tx = tx.clone();
        let client = client.clone();
        let start = start;

        tokio::spawn(async move {
            let mut counter = 0u64;
            loop {
                if start.elapsed() >= duration {
                    break;
                }
                counter += 1;

                let req_start = Instant::now();
                // 70% 读, 30% 写模拟
                let is_read = (counter % 10) < 7;

                let result = if is_read {
                    match client
                        .get("http://localhost:8082/api/dashboard/stats")
                        .send()
                        .await
                    {
                        Ok(resp) => RequestResult {
                            latency: req_start.elapsed(),
                            status: resp.status().as_u16(),
                            is_error: resp.status().is_server_error(),
                        },
                        Err(_) => RequestResult {
                            latency: req_start.elapsed(),
                            status: 0,
                            is_error: true,
                        },
                    }
                } else {
                    // 模拟写：发送健康检查（安全的 POST 端点）
                    match client.post("http://localhost:8082/api/health").send().await {
                        Ok(resp) => RequestResult {
                            latency: req_start.elapsed(),
                            status: resp.status().as_u16(),
                            is_error: resp.status().is_server_error(),
                        },
                        Err(_) => RequestResult {
                            latency: req_start.elapsed(),
                            status: 0,
                            is_error: true,
                        },
                    }
                };

                if tx.send(result).await.is_err() {
                    break;
                }

                // 避免过快请求
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        });
    }

    tokio::time::sleep(duration).await;
    drop(tx);

    let mut latencies = Vec::new();
    let mut success_count = 0u64;
    let mut error_count = 0u64;

    while let Some(result) = rx.recv().await {
        latencies.push(result.latency);
        if result.is_error {
            error_count += 1;
        } else {
            success_count += 1;
        }
    }

    let report = StressReport {
        total_requests: success_count + error_count,
        success_count,
        error_count,
        duration: start.elapsed(),
        latencies,
    };
    report.print_summary("Mixed Read/Write (50 concurrency, 30s, 70/30)");
}
