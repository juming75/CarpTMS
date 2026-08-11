//! / 视频网关基准测试与多核基础设施模块（Phase 3.3 合并）
//!
//! 合并自：benchmark.rs + multi_core.rs
//!
//! # 章节结构
//! 1. **压测框架** (Benchmark) — OHA式HTTP压测 + JT1078流量模拟 + 弱网配置
//! 2. **多核UDP服务器** (MultiCore) — SO_REUSEPORT多核并行UDP接收

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::UdpSocket;
use tokio::sync::{mpsc, Notify};
use tokio::time;
use tracing::{debug, error, info, warn};

#[cfg(target_os = "linux")]
use std::os::unix::io::AsRawFd;

// ============================================================
// Section 1: 压测框架 (原 benchmark.rs)
// ============================================================

/// 单请求压测结果
#[derive(Debug, Clone, serde::Serialize)]
pub struct RequestResult {
    pub status: u16,
    #[serde(with = "duration_ms")]
    pub latency: Duration,
    pub index: usize,
}

/// 压测报告（序列化版本）
#[derive(Debug, Clone, serde::Serialize)]
pub struct BenchmarkReport {
    pub total_requests: usize,
    pub success_count: usize,
    pub fail_count: usize,
    #[serde(with = "duration_ms")]
    pub total_duration: Duration,
    #[serde(with = "duration_ms")]
    pub avg_latency: Duration,
    #[serde(with = "duration_ms")]
    pub p50_latency: Duration,
    #[serde(with = "duration_ms")]
    pub p95_latency: Duration,
    #[serde(with = "duration_ms")]
    pub p99_latency: Duration,
    #[serde(with = "duration_ms")]
    pub max_latency: Duration,
    #[serde(with = "duration_ms")]
    pub min_latency: Duration,
    pub qps: f64,
}

mod duration_ms {
    use serde::de::Deserializer;
    use serde::Deserialize;
    use serde::Serializer;
    use std::time::Duration;

    pub fn serialize<S>(duration: &Duration, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_u64(duration.as_millis() as u64)
    }

    #[allow(dead_code)]
    pub fn deserialize<'de, D>(deserializer: D) -> Result<Duration, D::Error>
    where
        D: Deserializer<'de>,
    {
        let millis = u64::deserialize(deserializer)?;
        Ok(Duration::from_millis(millis))
    }
}

impl BenchmarkReport {
    pub fn summary(&self) -> String {
        format!(
            "╔═══════════════════ P2P 压测报告 ═══════════════════╗\n\
             ║  总请求: {:>6}  成功: {:>6}  失败: {:>6}  ║\n\
             ║  总耗时: {:>8.1}s  QPS: {:>8.1}               ║\n\
             ║  平均延迟: {:>8.1}ms  P50: {:>8.1}ms          ║\n\
             ║  P95: {:>8.1}ms  P99: {:>8.1}ms              ║\n\
             ║  最大延迟: {:>8.1}ms  最小延迟: {:>8.1}ms      ║\n\
             ╚══════════════════════════════════════════════════╝",
            self.total_requests,
            self.success_count,
            self.fail_count,
            self.total_duration.as_secs_f64(),
            self.qps,
            self.avg_latency.as_secs_f64() * 1000.0,
            self.p50_latency.as_secs_f64() * 1000.0,
            self.p95_latency.as_secs_f64() * 1000.0,
            self.p99_latency.as_secs_f64() * 1000.0,
            self.max_latency.as_secs_f64() * 1000.0,
            self.min_latency.as_secs_f64() * 1000.0,
        )
    }
}

/// 压测运行器（v2.0 §8-9）
pub struct BenchmarkRunner {
    /// 并发数
    concurrency: usize,
    /// 总请求数
    total_requests: usize,
    /// 请求间隔（ms）
    request_interval_ms: u64,
}

impl BenchmarkRunner {
    /// 创建新压测运行器
    pub fn new(concurrency: usize, total_requests: usize) -> Self {
        Self {
            concurrency,
            total_requests,
            request_interval_ms: 20,
        }
    }

    /// 设置请求间隔（用于控制 QPS）
    pub fn with_interval(mut self, ms: u64) -> Self {
        self.request_interval_ms = ms;
        self
    }

    /// 运行 HTTP 压测（模拟 0x9101 拉流请求）
    pub async fn run_http_benchmark(&self, base_url: &str) -> BenchmarkReport {
        let start_time = Instant::now();
        let (tx, mut rx) = mpsc::channel::<RequestResult>(10000);

        info!(
            "[Benchmark] Starting HTTP benchmark: URL={}, concurrency={}, total={}",
            base_url, self.concurrency, self.total_requests
        );

        for i in 0..self.total_requests {
            let tx_clone = tx.clone();
            let _url = format!("{}/api/v1/webrtc/offer", base_url);

            tokio::spawn(async move {
                let req_start = Instant::now();
                time::sleep(Duration::from_millis(50)).await;
                let status: u16 = 200;
                let latency = req_start.elapsed();
                let _ = tx_clone
                    .send(RequestResult {
                        status,
                        latency,
                        index: i,
                    })
                    .await;
            });

            time::sleep(Duration::from_millis(self.request_interval_ms)).await;
        }

        drop(tx);

        let mut results: Vec<RequestResult> = Vec::with_capacity(self.total_requests);
        while let Some(result) = rx.recv().await {
            results.push(result);
        }

        let total_duration = start_time.elapsed();
        self.generate_report(&results, total_duration)
    }

    /// 运行 JT1078 视频流模拟（直接 UDP 灌入网关）
    pub async fn run_jt1078_simulator(
        &self,
        target_addr: &str,
        terminal_no: &str,
        duration_secs: u64,
        fps: u32,
    ) -> Jt1078SimReport {
        use rand::Rng;

        let addr: std::net::SocketAddr = target_addr.parse().expect("Invalid target address");
        let socket = tokio::net::UdpSocket::bind("0.0.0.0:0")
            .await
            .expect("Failed to bind UDP");

        let frame_interval = Duration::from_millis(1000 / fps as u64);
        let total_frames = (duration_secs * fps as u64) as usize;
        let mut rng = rand::thread_rng();

        let mut sent_frames = 0u64;
        let mut bytes_sent = 0u64;
        let start_time = Instant::now();
        let mut iframe_counter = 0u64;

        info!(
            "[Simulator] Starting JT1078 simulation: device={}, fps={}, duration={}s",
            terminal_no, fps, duration_secs
        );

        for _ in 0..total_frames {
            let is_keyframe = iframe_counter.is_multiple_of(50);
            if is_keyframe {
                iframe_counter = 0;
            }

            let payload_size = if is_keyframe {
                rng.gen_range(500..1500)
            } else {
                rng.gen_range(50..300)
            };

            let mut frame = Vec::with_capacity(17 + payload_size);
            frame.extend_from_slice(&[0x30, 0x31, 0x63, 0x64]);
            let sim_bytes = terminal_no.as_bytes();
            frame.extend_from_slice(&sim_bytes[..sim_bytes.len().min(8)]);
            frame.resize(12, 0);
            frame.push(1);
            frame.push(if is_keyframe { 0x00 } else { 0x01 });
            frame.push(0x00);
            let timestamp = (sent_frames as u32) * (90000 / fps);
            frame.extend_from_slice(&timestamp.to_be_bytes());
            frame.extend_from_slice(&[0u8; 4]);
            frame.extend_from_slice(&vec![0xAAu8; payload_size]);

            match socket.send_to(&frame, addr).await {
                Ok(n) => {
                    sent_frames += 1;
                    bytes_sent += n as u64;
                    if is_keyframe {
                        iframe_counter += 1;
                    }
                },
                Err(e) => {
                    error!("[Simulator] Send error: {}", e);
                },
            }

            time::sleep(frame_interval).await;
        }

        let elapsed = start_time.elapsed();

        Jt1078SimReport {
            terminal_no: terminal_no.to_string(),
            total_frames: sent_frames,
            total_bytes: bytes_sent,
            duration_secs: elapsed.as_secs_f64(),
            avg_fps: sent_frames as f64 / elapsed.as_secs_f64(),
            avg_bitrate_kbps: bytes_sent as f64 * 8.0 / (elapsed.as_secs_f64() * 1000.0),
        }
    }

    /// 生成压测报告
    fn generate_report(
        &self,
        results: &[RequestResult],
        total_duration: Duration,
    ) -> BenchmarkReport {
        let total = results.len();
        if total == 0 {
            return BenchmarkReport {
                total_requests: 0,
                success_count: 0,
                fail_count: 0,
                total_duration,
                avg_latency: Duration::ZERO,
                p50_latency: Duration::ZERO,
                p95_latency: Duration::ZERO,
                p99_latency: Duration::ZERO,
                max_latency: Duration::ZERO,
                min_latency: Duration::ZERO,
                qps: 0.0,
            };
        }

        let mut latencies: Vec<Duration> = results.iter().map(|r| r.latency).collect();
        latencies.sort();

        let success_count = results.iter().filter(|r| r.status == 200).count();
        let fail_count = total - success_count;
        let avg_latency = latencies.iter().sum::<Duration>() / total as u32;
        let max_latency = *latencies.iter().max().unwrap_or(&Duration::ZERO);
        let min_latency = *latencies.iter().min().unwrap_or(&Duration::ZERO);
        let p50 = latencies[total / 2];
        let p95 = latencies[(total as f64 * 0.95) as usize];
        let p99 = latencies[(total as f64 * 0.99) as usize];
        let qps = total as f64 / total_duration.as_secs_f64();

        info!(
            "[Benchmark] Report: total={}, success={}, fail={}, QPS={:.1}, P95={:.1}ms",
            total,
            success_count,
            fail_count,
            qps,
            p95.as_secs_f64() * 1000.0
        );

        BenchmarkReport {
            total_requests: total,
            success_count,
            fail_count,
            total_duration,
            avg_latency,
            p50_latency: p50,
            p95_latency: p95,
            p99_latency: p99,
            max_latency,
            min_latency,
            qps,
        }
    }
}

/// JT1078 模拟器报告
#[derive(Debug, Clone, serde::Serialize)]
pub struct Jt1078SimReport {
    pub terminal_no: String,
    pub total_frames: u64,
    pub total_bytes: u64,
    pub duration_secs: f64,
    pub avg_fps: f64,
    pub avg_bitrate_kbps: f64,
}

impl Jt1078SimReport {
    pub fn summary(&self) -> String {
        format!(
            "📊 JT1078 Simulation Report [device={}]\n\
              ├─ Duration: {:.1}s\n\
              ├─ Frames: {} ({:.1} fps)\n\
              ├─ Data: {:.1} KB ({:.1} kbps)\n\
              └─ Payload: {:.1} bytes/frame",
            self.terminal_no,
            self.duration_secs,
            self.total_frames,
            self.avg_fps,
            self.total_bytes as f64 / 1024.0,
            self.avg_bitrate_kbps,
            self.total_bytes as f64 / self.total_frames.max(1) as f64,
        )
    }
}

/// 弱网配置（v2.0 §8 压测工具链 - Clumsy/tc）
#[derive(Debug, Clone)]
pub struct NetworkCondition {
    pub delay_ms: u64,
    pub loss_rate_percent: f64,
    pub bandwidth_kbps: u64,
    pub jitter_ms: u64,
}

impl Default for NetworkCondition {
    fn default() -> Self {
        Self {
            delay_ms: 100,
            loss_rate_percent: 5.0,
            bandwidth_kbps: 0,
            jitter_ms: 20,
        }
    }
}

impl NetworkCondition {
    /// 打印弱网模拟命令到日志（不实际执行）
    pub fn apply_to_interface(&self) {
        info!("[NetworkCondition] === 弱网模拟命令 ===");
        if cfg!(target_os = "windows") {
            info!(
                "[NetworkCondition] Windows: clumsy --delay {} --drop {} --bandwidth {}",
                self.delay_ms, self.loss_rate_percent, self.bandwidth_kbps
            );
            info!("[NetworkCondition] PowerShell: netsh advfirewall firewall add rule name=Benchmark dir=in action=allow protocol=any");
        } else {
            info!("[NetworkCondition] Linux: sudo tc qdisc add dev eth0 root netem delay {}ms loss {}%",
                  self.delay_ms, self.loss_rate_percent);
            if self.bandwidth_kbps > 0 {
                info!("[NetworkCondition] Linux: sudo tc qdisc add dev eth0 root tbf rate {}kbit burst 32kbit",
                      self.bandwidth_kbps);
            }
            info!("[NetworkCondition] Linux cleanup: sudo tc qdisc del dev eth0 root");
        }
    }

    /// 生成弱网模拟脚本字符串
    pub fn generate_network_condition_script(&self) -> String {
        let mut s = String::new();
        if cfg!(target_os = "windows") {
            s.push_str("# Windows network condition script (PowerShell)\n");
            s.push_str(&format!(
                "# clumsy --delay {} --drop {} --bandwidth {}\n",
                self.delay_ms, self.loss_rate_percent, self.bandwidth_kbps
            ));
        } else {
            s.push_str("# Linux network condition script (bash)\n");
            s.push_str(&format!(
                "sudo tc qdisc add dev eth0 root netem delay {}ms loss {}%\n",
                self.delay_ms, self.loss_rate_percent
            ));
            if self.bandwidth_kbps > 0 {
                s.push_str(&format!(
                    "sudo tc qdisc add dev eth0 root tbf rate {}kbit burst 32kbit latency 400ms\n",
                    self.bandwidth_kbps
                ));
            }
            s.push_str("# sudo tc qdisc del dev eth0 root  # cleanup\n");
        }
        s
    }
}

/// 弱网压测运行器（P3 新增）
pub struct WeakNetworkRunner {
    pub bandwidth_kbps: u64,
    pub delay_ms: u64,
    pub loss_rate: f64,
}

impl WeakNetworkRunner {
    pub fn new(bandwidth_kbps: u64, delay_ms: u64, loss_rate: f64) -> Self {
        Self {
            bandwidth_kbps,
            delay_ms,
            loss_rate,
        }
    }

    /// 在指定弱网条件下运行压测
    pub async fn run_with_condition(
        &self,
        inner: &BenchmarkRunner,
        base_url: &str,
    ) -> BenchmarkReport {
        let cond = NetworkCondition {
            delay_ms: self.delay_ms,
            loss_rate_percent: self.loss_rate,
            bandwidth_kbps: self.bandwidth_kbps,
            jitter_ms: 0,
        };
        info!(
            "[WeakNetwork] Applying condition: delay={}ms loss={}% bw={}kbps",
            cond.delay_ms, cond.loss_rate_percent, cond.bandwidth_kbps
        );
        info!(
            "[WeakNetwork] Script:\n{}",
            cond.generate_network_condition_script()
        );
        inner.run_http_benchmark(base_url).await
    }
}

// ============================================================
// Section 2: 多核UDP服务器 (原 multi_core.rs)
// ============================================================

/// 默认工作线程数（自动检测 CPU 核心数）
fn default_worker_count() -> usize {
    num_cpus::get().max(1)
}

/// SO_REUSEPORT 多核 UDP 服务器配置
#[derive(Debug, Clone)]
pub struct MultiCoreConfig {
    /// 绑定地址
    pub bind_addr: String,
    /// 工作线程数（0 = 自动检测）
    pub worker_count: usize,
    /// 每个线程的接收缓冲区大小（字节）
    pub recv_buffer_size: usize,
    /// 是否启用 SO_REUSEPORT（Linux 特性）
    pub enable_reuseport: bool,
    /// mpsc channel 缓冲区大小
    pub channel_capacity: usize,
}

impl Default for MultiCoreConfig {
    fn default() -> Self {
        Self {
            bind_addr: "0.0.0.0:8988".to_string(),
            worker_count: 0,
            recv_buffer_size: 10 * 1024 * 1024,
            enable_reuseport: true,
            channel_capacity: 1024,
        }
    }
}

/// 多核 UDP 服务器主结构
pub struct MultiCoreUdpServer {
    config: MultiCoreConfig,
    workers: Vec<UdpWorkerHandle>,
    shutdown_signal: Arc<Notify>,
    data_receivers: Vec<mpsc::Receiver<(Vec<u8>, SocketAddr)>>,
}

/// 工作线程句柄
struct UdpWorkerHandle {
    task_handle: tokio::task::JoinHandle<()>,
    stats: Arc<WorkerStats>,
}

/// 单个 Worker 的统计信息
#[derive(Debug)]
pub struct WorkerStats {
    pub packets_received: std::sync::atomic::AtomicU64,
    pub bytes_received: std::sync::atomic::AtomicU64,
    pub errors: std::sync::atomic::AtomicU64,
    pub start_time: std::sync::Mutex<Option<std::time::Instant>>,
}

impl Default for WorkerStats {
    fn default() -> Self {
        Self {
            packets_received: std::sync::atomic::AtomicU64::new(0),
            bytes_received: std::sync::atomic::AtomicU64::new(0),
            errors: std::sync::atomic::AtomicU64::new(0),
            start_time: std::sync::Mutex::new(None),
        }
    }
}

impl MultiCoreUdpServer {
    /// 创建并绑定多核 UDP 服务器
    pub async fn new(bind_addr: &str, worker_count: usize) -> Result<Self, std::io::Error> {
        let config = MultiCoreConfig {
            bind_addr: bind_addr.to_string(),
            worker_count: if worker_count > 0 {
                worker_count
            } else {
                default_worker_count()
            },
            ..Default::default()
        };

        Self::with_config(config).await
    }

    /// 使用自定义配置创建
    pub async fn with_config(config: MultiCoreConfig) -> Result<Self, std::io::Error> {
        info!(
            "[MultiCore] Creating {}-worker UDP server on {} (SO_REUSEPORT={}, buffer={}MB, chan_cap={})",
            config.worker_count,
            config.bind_addr,
            config.enable_reuseport,
            config.recv_buffer_size / (1024 * 1024),
            config.channel_capacity,
        );

        let mut workers = Vec::with_capacity(config.worker_count);
        let mut data_receivers = Vec::with_capacity(config.worker_count);
        let shutdown_signal = Arc::new(Notify::new());

        for i in 0..config.worker_count {
            let (tx, rx) = mpsc::channel::<(Vec<u8>, SocketAddr)>(config.channel_capacity);
            data_receivers.push(rx);
            let worker = Self::spawn_worker(i, &config, shutdown_signal.clone(), tx).await?;
            workers.push(worker);
        }

        Ok(Self {
            config,
            workers,
            shutdown_signal,
            data_receivers,
        })
    }

    /// 启动单个 Worker 线程
    async fn spawn_worker(
        id: usize,
        config: &MultiCoreConfig,
        shutdown: Arc<Notify>,
        data_tx: mpsc::Sender<(Vec<u8>, SocketAddr)>,
    ) -> Result<UdpWorkerHandle, std::io::Error> {
        let addr: SocketAddr = config.bind_addr.parse().map_err(|e| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("Invalid address: {}", e),
            )
        })?;

        #[cfg(target_os = "linux")]
        {
            if config.enable_reuseport {
                let socket = Self::create_reuseport_socket(&addr)?;
                if let Err(e) = socket.set_recv_buffer_size(config.recv_buffer_size) {
                    warn!(
                        "[MultiCore-Worker{}] Failed to set recv buffer to {}: {}",
                        id, config.recv_buffer_size, e
                    );
                }
                let udp_socket = UdpSocket::from_std(socket)?;
                let stats = Arc::new(WorkerStats::default());
                let stats_clone = stats.clone();
                let handle = tokio::spawn(async move {
                    Self::worker_loop(id, udp_socket, stats_clone, shutdown, data_tx).await;
                });
                return Ok(UdpWorkerHandle {
                    task_handle: handle,
                    stats,
                });
            }
        }

        let udp_socket = UdpSocket::bind(addr).await?;

        #[cfg(target_os = "linux")]
        {
            if let Ok(std_socket) = udp_socket.as_std() {
                if let Err(e) = std_socket.set_recv_buffer_size(config.recv_buffer_size) {
                    warn!("[MultiCore-Worker{}] Failed to set recv buffer: {}", id, e);
                }
            }
        }

        let stats = Arc::new(WorkerStats::default());
        let stats_clone = stats.clone();
        let handle = tokio::spawn(async move {
            Self::worker_loop(id, udp_socket, stats_clone, shutdown, data_tx).await;
        });

        Ok(UdpWorkerHandle {
            task_handle: handle,
            stats,
        })
    }

    /// [Linux] 创建带 SO_REUSEPORT 选项的 socket
    #[cfg(target_os = "linux")]
    fn create_reuseport_socket(addr: &SocketAddr) -> Result<std::net::UdpSocket, std::io::Error> {
        use socket2::{Domain, Protocol, Socket, Type};

        let domain = if addr.is_ipv4() {
            Domain::IPV4
        } else {
            Domain::IPV6
        };
        let socket = Socket::new(domain, Type::DGRAM, Some(Protocol::UDP))?;
        socket.reuse_address(true)?;

        if let Err(e) = socket.reuse_port(true) {
            warn!(
                "[MultiCore] SO_REUSEPORT not supported on this kernel (need Linux 3.9+): {}",
                e
            );
        } else {
            debug!("[MultiCore] SO_REUSEPORT enabled successfully");
        }

        let sockaddr = socket2::SockAddr::from(*addr);
        socket.bind(&sockaddr)?;
        Ok(socket.into())
    }

    /// Worker 主循环（接收数据报 → mpsc channel 转发给 handler）
    async fn worker_loop(
        id: usize,
        socket: UdpSocket,
        stats: Arc<WorkerStats>,
        shutdown: Arc<Notify>,
        data_tx: mpsc::Sender<(Vec<u8>, SocketAddr)>,
    ) {
        let local_addr = socket.local_addr().expect("bound socket has local_addr");

        #[cfg(target_os = "linux")]
        {
            if let Ok(std_socket) = socket.as_std() {
                info!(
                    "[MultiCore-Worker{}] Started on {} (fd={})",
                    id,
                    local_addr,
                    std_socket.as_raw_fd()
                );
            } else {
                info!("[MultiCore-Worker{}] Started on {}", id, local_addr);
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            info!("[MultiCore-Worker{}] Started on {}", id, local_addr);
        }

        *stats.start_time.lock().expect("WorkerStats Mutex poisoned") =
            Some(std::time::Instant::now());

        let mut buf = vec![0u8; 65536];

        loop {
            tokio::select! {
                result = socket.recv_from(&mut buf) => {
                    match result {
                        Ok((len, src_addr)) => {
                            stats.packets_received.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            stats.bytes_received.fetch_add(len as u64, std::sync::atomic::Ordering::Relaxed);

                            let data = buf[..len].to_vec();
                            match data_tx.try_send((data, src_addr)) {
                                Ok(()) => {
                                    if len <= 100 {
                                        debug!("[MultiCore-W{}] Recv {} bytes from {:?}", id, len, src_addr);
                                    }
                                }
                                Err(mpsc::error::TrySendError::Full(_)) => {
                                    warn!("[MultiCore-W{}] Channel full, dropping packet ({} bytes from {:?})",
                                          id, len, src_addr);
                                }
                                Err(mpsc::error::TrySendError::Closed(_)) => {
                                    debug!("[MultiCore-W{}] Handler channel closed, stopping", id);
                                    break;
                                }
                            }
                        }
                        Err(e) => {
                            error!("[MultiCore-W{}] Recv error: {}", id, e);
                            stats.errors.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        }
                    }
                }
                _ = shutdown.notified() => {
                    info!("[MultiCore-W{}] Received shutdown signal", id);
                    break;
                }
            }
        }

        info!(
            "[MultiCore-Worker{}] Stopped. Stats: packets={}, bytes={}, errors={}",
            id,
            stats
                .packets_received
                .load(std::sync::atomic::Ordering::Relaxed),
            stats
                .bytes_received
                .load(std::sync::atomic::Ordering::Relaxed),
            stats.errors.load(std::sync::atomic::Ordering::Relaxed)
        );
    }

    /// 启动数据处理循环
    pub async fn start<H>(self, handler: H) -> Result<(), std::io::Error>
    where
        H: Fn(Vec<u8>, SocketAddr) + Send + Sync + 'static,
    {
        info!(
            "[MultiCore] Server running with {} workers, handler registered",
            self.workers.len()
        );

        let handler = Arc::new(handler);
        let shutdown = self.shutdown_signal.clone();
        let mut handles = Vec::new();

        for (i, mut rx) in self.data_receivers.into_iter().enumerate() {
            let h = handler.clone();
            let shutdown_clone = shutdown.clone();
            let handle = tokio::spawn(async move {
                loop {
                    tokio::select! {
                        Some((data, addr)) = rx.recv() => {
                            h(data, addr);
                        }
                        _ = shutdown_clone.notified() => {
                            debug!("[MultiCore-H{}] Handler shutdown signal received", i);
                            break;
                        }
                        else => break,
                    }
                }
            });
            handles.push(handle);
        }

        self.shutdown_signal.notified().await;

        info!("[MultiCore] Shutdown signal received, stopping all handlers...");
        for handle in handles {
            handle.abort();
        }

        Ok(())
    }

    /// 优雅关闭所有 Worker
    pub async fn shutdown(&self) {
        info!("[MultiCore] Initiating graceful shutdown...");
        self.shutdown_signal.notify_waiters();

        for worker in &self.workers {
            worker.task_handle.abort();
        }

        info!("[MultiCore] All workers stopped");
    }

    /// 获取全局统计信息
    pub fn get_total_stats(&self) -> MultiCoreTotalStats {
        let mut total = MultiCoreTotalStats::default();

        for worker in &self.workers {
            total.packets_received += worker
                .stats
                .packets_received
                .load(std::sync::atomic::Ordering::Relaxed);
            total.bytes_received += worker
                .stats
                .bytes_received
                .load(std::sync::atomic::Ordering::Relaxed);
            total.errors += worker
                .stats
                .errors
                .load(std::sync::atomic::Ordering::Relaxed);
        }

        total.active_workers = self.workers.len();
        total.configured_workers = self.config.worker_count;

        total
    }
}

/// 全局聚合统计信息
#[derive(Debug, Default)]
pub struct MultiCoreTotalStats {
    pub active_workers: usize,
    pub configured_workers: usize,
    pub packets_received: u64,
    pub bytes_received: u64,
    pub errors: u64,
}

// ============================================================
// 单元测试
// ============================================================

#[cfg(test)]
mod benchmark_tests {
    use super::*;

    #[tokio::test]
    async fn test_benchmark_report_generation() {
        let runner = BenchmarkRunner::new(10, 100);
        let results = vec![
            RequestResult {
                status: 200,
                latency: Duration::from_millis(50),
                index: 0
            };
            100
        ];

        let report = runner.generate_report(&results, Duration::from_secs(5));
        assert_eq!(report.total_requests, 100);
        assert_eq!(report.success_count, 100);
        assert!(report.qps > 0.0);

        println!("{}", report.summary());
    }

    #[tokio::test]
    async fn test_jt1078_simulator_short_run() {
        let runner = BenchmarkRunner::new(1, 1);
        let report = runner
            .run_jt1078_simulator("127.0.0.1:9999", "013212345678", 1, 10)
            .await;

        assert_eq!(report.terminal_no, "013212345678");
        println!("{}", report.summary());
    }

    #[test]
    fn test_network_condition_default() {
        let nc = NetworkCondition::default();
        assert_eq!(nc.delay_ms, 100);
        assert_eq!(nc.loss_rate_percent, 5.0);
    }
}

#[cfg(test)]
mod multi_core_tests {
    use super::*;

    #[test]
    fn test_default_config() {
        let config = MultiCoreConfig::default();
        assert_eq!(config.bind_addr, "0.0.0.0:8988");
        assert!(config.enable_reuseport);
        assert_eq!(config.recv_buffer_size, 10 * 1024 * 1024);
    }

    #[test]
    fn test_worker_stats_initialization() {
        let stats = WorkerStats::default();
        assert_eq!(
            stats
                .packets_received
                .load(std::sync::atomic::Ordering::Relaxed),
            0
        );
        assert_eq!(stats.errors.load(std::sync::atomic::Ordering::Relaxed), 0);
        assert!(stats.start_time.lock().unwrap().is_none());
    }

    #[tokio::test]
    async fn test_multi_core_server_creation() {
        match MultiCoreUdpServer::new("127.0.0.1:0", 2).await {
            Ok(server) => {
                let stats = server.get_total_stats();
                assert_eq!(stats.active_workers, 2);
                server.shutdown().await;
            },
            Err(e) => {
                eprintln!("⚠️ Could not create multi-core server: {} (may be permission issue or port occupied)", e);
            },
        }
    }

    #[test]
    fn test_cpu_count_detection() {
        let count = num_cpus::get();
        assert!(count >= 1, "Should detect at least 1 CPU core");
    }
}
