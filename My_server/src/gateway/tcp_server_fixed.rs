//! / 统一网关模块（v2.0 - 零拷贝+指标+统一调度）
//!
//! ## 合并前架构（3个独立线程）
//! ```
//! start_jt808_gateway()
//!   ├── thread1: socket2 raw TCP → 手动 buf→parse→handle_jt808_frame
//!   └── thread2: socket2 raw UDP → 手动 recv→route→VideoStreamManager
//! ```
//!
//! ## 合并后架构（统一调度）
//! ```
//! start_jt808_gateway()
//!   └── UnifiedGateway::spawn(config)
//!       ├── tokio TCP: TcpListener::bind → FramedRead<Jt808Codec> → mpsc
//!       ├── tokio UDP: UdpSocket + SO_REUSEADDR → mpsc
//!       └── VideoGatewayMetrics (Prometheus 指标)
//! ```
//!
//! ## 零拷贝对比
//! | 操作 | v1.0 (Vec<u8>) | v2.0 (BytesMut+FramedRead) |
//! |------|---------------|---------------------------|
//! | 帧提取 | buffer.drain(0..end) O(n) 复制 | src.split_to(len) O(1) 引用切割 |
//! | 解码 | 手动逐字节查找 0x7E | Jt808Codec::decode() 自动处理 |
//! | 反转义 | 不处理 | 完整 unescape() 反转义 |
//! | 保护 | 无 | 2MB 最大帧长度 (防 DoS) |

use futures::StreamExt;
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::{mpsc, Mutex as TokioMutex};
use tokio_util::codec::FramedRead;
use tracing::{debug, error, info, trace, warn};

use crate::device_connection::DeviceConnectionManager;
use crate::video::metrics::VideoGatewayMetrics;
use crate::video::tcp_codec::Jt808Codec;

// ============================================================
// 背压日志配置 (P1 #7 — 独立 config.toml 驱动)
// ============================================================

/// 日志级别枚举（与 tracing::Level 对齐，增加 Off 选项）
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BackpressureLogLevel {
    Off,
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

impl Default for BackpressureLogLevel {
    fn default() -> Self {
        Self::Warn
    }
}

impl BackpressureLogLevel {
    /// 根据配置级别输出日志（核心分发方法）
    ///
    /// 仅当日志级别 >= 配置级别时才输出。
    /// 例如：配置为 Warn，则 warn!/error! 会输出，info!/debug!/trace! 被跳过。
    fn log(&self, message: &str) {
        match self {
            Self::Off => {},
            Self::Error => error!("{}", message),
            Self::Warn => warn!("{}", message),
            Self::Info => info!("{}", message),
            Self::Debug => debug!("{}", message),
            Self::Trace => trace!("{}", message),
        }
    }
}

/// 背压日志级别配置（每个日志点独立配置）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackpressureLogLevels {
    /// 背压触发时（使用率超过阈值）
    #[serde(default = "default_level_triggered")]
    pub triggered: BackpressureLogLevel,
    /// 背压恢复时（使用率低于恢复阈值）
    #[serde(default = "default_level_recovered")]
    pub recovered: BackpressureLogLevel,
    /// 持续背压中（周期性输出水位）
    #[serde(default = "default_level_stuck")]
    pub stuck: BackpressureLogLevel,
    /// 正常状态下（周期性输出水位）
    #[serde(default = "default_level_normal")]
    pub normal: BackpressureLogLevel,
    /// 发送路径每帧日志
    #[serde(default = "default_level_send_path")]
    pub send_path: BackpressureLogLevel,
    /// 入队完成每帧日志
    #[serde(default = "default_level_enqueue")]
    pub enqueue: BackpressureLogLevel,
}

impl Default for BackpressureLogLevels {
    fn default() -> Self {
        Self {
            triggered: default_level_triggered(),
            recovered: default_level_recovered(),
            stuck: default_level_stuck(),
            normal: default_level_normal(),
            send_path: default_level_send_path(),
            enqueue: default_level_enqueue(),
        }
    }
}

/// 背压日志采样间隔配置
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackpressureLogSampling {
    /// 持续背压中日志采样间隔（每 N 帧输出一次）
    #[serde(default = "default_stuck_interval")]
    pub stuck_interval: u64,
    /// 正常水位日志采样间隔（每 N 帧输出一次）
    #[serde(default = "default_normal_interval")]
    pub normal_interval: u64,
}

impl Default for BackpressureLogSampling {
    fn default() -> Self {
        Self {
            stuck_interval: default_stuck_interval(),
            normal_interval: default_normal_interval(),
        }
    }
}

/// 背压日志完整配置
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackpressureLogConfig {
    /// 总开关
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// 各日志点级别
    #[serde(default)]
    pub levels: BackpressureLogLevels,
    /// 采样间隔
    #[serde(default)]
    pub sampling: BackpressureLogSampling,
}

impl Default for BackpressureLogConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            levels: BackpressureLogLevels::default(),
            sampling: BackpressureLogSampling::default(),
        }
    }
}

impl BackpressureLogConfig {
    /// 配置文件路径
    const CONFIG_PATH: &'static str = "config/backpressure.toml";

    /// 从 config/backpressure.toml 加载配置，失败时返回默认值
    pub fn load() -> Self {
        match std::fs::read_to_string(Self::CONFIG_PATH) {
            Ok(content) => match toml::from_str::<BackpressureLogConfig>(&content) {
                Ok(config) => {
                    debug!(
                        "[TCP-Backpressure-Config] Loaded from {} (enabled={}, triggered={:?}, recovered={:?})",
                        Self::CONFIG_PATH, config.enabled,
                        config.levels.triggered, config.levels.recovered
                    );
                    config
                },
                Err(e) => {
                    warn!(
                        "[TCP-Backpressure-Config] Failed to parse {}: {}, using defaults",
                        Self::CONFIG_PATH,
                        e
                    );
                    Self::default()
                },
            },
            Err(_) => {
                // 文件不存在时静默使用默认值（开发环境常见）
                Self::default()
            },
        }
    }
}

// ---- serde 默认值函数 ----

fn default_true() -> bool {
    true
}
fn default_level_triggered() -> BackpressureLogLevel {
    BackpressureLogLevel::Warn
}
fn default_level_recovered() -> BackpressureLogLevel {
    BackpressureLogLevel::Warn
}
fn default_level_stuck() -> BackpressureLogLevel {
    BackpressureLogLevel::Trace
}
fn default_level_normal() -> BackpressureLogLevel {
    BackpressureLogLevel::Trace
}
fn default_level_send_path() -> BackpressureLogLevel {
    BackpressureLogLevel::Trace
}
fn default_level_enqueue() -> BackpressureLogLevel {
    BackpressureLogLevel::Trace
}
fn default_stuck_interval() -> u64 {
    100
}
fn default_normal_interval() -> u64 {
    500
}

// ============================================================
// TCP 背压配置 (P1 #7)
// ============================================================

/// TCP 背压策略配置
#[derive(Clone, Debug)]
pub struct TcpBackpressureConfig {
    /// 通道容量（默认 10000，保持原有大缓冲设计）
    pub channel_capacity: usize,
    /// 背压阈值：通道使用率超过此值时触发背压
    /// 0.8 = 80% 容量（8000/10000）
    pub backpressure_threshold: f32,
    /// 背压恢复阈值：使用率低于此值时恢复正常
    /// 0.5 = 50% 容量（5000/10000）
    pub recovery_threshold: f32,
    /// 背压模式：true=使用 try_send 非阻塞（溢出则丢弃/跳过），
    ///          false=使用 send().await 阻塞等待（原有行为）
    pub use_nonblocking_send: bool,
}

impl Default for TcpBackpressureConfig {
    fn default() -> Self {
        Self {
            channel_capacity: 10000,
            backpressure_threshold: 0.8,
            recovery_threshold: 0.5,
            use_nonblocking_send: false,
        }
    }
}

/// TCP 背压控制器（每连接独立状态）
///
/// 实现基于水位线的背压控制：
/// - 当通道使用率 > 背压阈值时，进入"背压模式"
/// - 背压模式下使用 try_send 非阻塞发送，溢出帧被丢弃
/// - 当使用率 < 恢复阈值时，退出背压模式
///
/// 使用原子状态机避免锁竞争（热路径）
/// 日志级别由 config/backpressure.toml 驱动，支持运行时动态调整
#[derive(Debug)]
pub struct TcpBackpressureController {
    config: TcpBackpressureConfig,
    /// 日志配置（从 config/backpressure.toml 加载）
    log_config: BackpressureLogConfig,
    /// 当前积压帧数
    pending: std::sync::atomic::AtomicU64,
    /// 是否处于背压模式
    in_backpressure: std::sync::atomic::AtomicBool,
    /// 累计背压事件数
    backpressure_events: std::sync::atomic::AtomicU64,
}

impl TcpBackpressureController {
    pub fn new(config: TcpBackpressureConfig) -> Self {
        let log_config = BackpressureLogConfig::load();
        Self {
            config,
            log_config,
            pending: std::sync::atomic::AtomicU64::new(0),
            in_backpressure: std::sync::atomic::AtomicBool::new(false),
            backpressure_events: std::sync::atomic::AtomicU64::new(0),
        }
    }

    /// 使用自定义日志配置创建（用于测试）
    pub fn with_log_config(
        config: TcpBackpressureConfig,
        log_config: BackpressureLogConfig,
    ) -> Self {
        Self {
            config,
            log_config,
            pending: std::sync::atomic::AtomicU64::new(0),
            in_backpressure: std::sync::atomic::AtomicBool::new(false),
            backpressure_events: std::sync::atomic::AtomicU64::new(0),
        }
    }

    /// 获取日志配置引用
    pub fn log_config(&self) -> &BackpressureLogConfig {
        &self.log_config
    }

    /// 检查并更新背压状态（热路径调用，O(1) 原子操作）
    pub fn check_and_update(&self) -> bool {
        let pending = self.pending.load(std::sync::atomic::Ordering::Relaxed);
        let usage = pending as f32 / self.config.channel_capacity as f32;

        if self
            .in_backpressure
            .load(std::sync::atomic::Ordering::Relaxed)
        {
            // 当前在背压模式，检查是否恢复
            if usage < self.config.recovery_threshold {
                self.in_backpressure
                    .store(false, std::sync::atomic::Ordering::Relaxed);
                let total_events = self
                    .backpressure_events
                    .load(std::sync::atomic::Ordering::Relaxed);
                if self.log_config.enabled {
                    let msg = format!(
                        "[TCP-Backpressure] ✅ RECOVERED: usage {:.1}% < recovery threshold {:.1}%, exiting backpressure mode (pending={}/{}, total_bp_events={})",
                        usage * 100.0, self.config.recovery_threshold * 100.0,
                        pending, self.config.channel_capacity, total_events
                    );
                    self.log_config.levels.recovered.log(&msg);
                }
                return false; // 已退出背压
            }
            // 仍在背压，输出周期性日志（按采样间隔限频）
            let interval = self.log_config.sampling.stuck_interval;
            if interval > 0 && pending > 0 && pending % interval == 0 {
                if self.log_config.enabled {
                    let msg = format!(
                        "[TCP-Backpressure] ⏳ STUCK in backpressure: usage {:.1}% pending={}/{} events={}",
                        usage * 100.0, pending, self.config.channel_capacity,
                        self.backpressure_events.load(std::sync::atomic::Ordering::Relaxed)
                    );
                    self.log_config.levels.stuck.log(&msg);
                }
            }
            return true; // 仍在背压
        } else {
            // 正常模式，检查是否触发背压
            if usage > self.config.backpressure_threshold {
                self.in_backpressure
                    .store(true, std::sync::atomic::Ordering::Relaxed);
                let total_events = self
                    .backpressure_events
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                    + 1;
                if self.log_config.enabled {
                    let mode = if self.config.use_nonblocking_send {
                        "nonblocking(try_send)"
                    } else {
                        "blocking(send.await)"
                    };
                    let msg = format!(
                        "[TCP-Backpressure] ⚡ TRIGGERED: usage {:.1}% > threshold {:.1}%, entering backpressure mode (pending={}/{}, bp_event#{}, mode={})",
                        usage * 100.0, self.config.backpressure_threshold * 100.0,
                        pending, self.config.channel_capacity, total_events, mode
                    );
                    self.log_config.levels.triggered.log(&msg);
                }
                return true; // 进入背压
            }
            // 正常状态下周期性输出通道水位
            let interval = self.log_config.sampling.normal_interval;
            if interval > 0 && pending > 0 && pending % interval == 0 {
                if self.log_config.enabled {
                    let msg = format!(
                        "[TCP-Backpressure] 💧 NORMAL: usage {:.1}% pending={}/{} (no backpressure)",
                        usage * 100.0, pending, self.config.channel_capacity
                    );
                    self.log_config.levels.normal.log(&msg);
                }
            }
            return false; // 保持正常
        }
    }

    /// 记录入队帧（发送前调用）
    pub fn record_enqueue(&self) {
        self.pending
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// 记录出队帧（接收端消费时调用）
    pub fn record_dequeue(&self) {
        self.pending
            .fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn is_in_backpressure(&self) -> bool {
        self.in_backpressure
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn pending_count(&self) -> u64 {
        self.pending.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn total_backpressure_events(&self) -> u64 {
        self.backpressure_events
            .load(std::sync::atomic::Ordering::Relaxed)
    }
}

// ============================================================
// 配置
// ============================================================

/// 统一网关配置
#[derive(Clone)]
pub struct UnifiedGatewayConfig {
    pub addr: SocketAddr,
    pub max_connections: usize,
    pub client_timeout: Duration,
    pub max_frame_length: usize,
    pub udp_buffer_size: usize,
    /// TLS 监听地址（None = 不启用 TLS，Phase 0.3）
    pub tls_addr: Option<SocketAddr>,
    /// TLS 服务端配置（与 tls_addr 配套，必须同时设置才生效）
    pub tls_config: Option<Arc<rustls::ServerConfig>>,
}

impl std::fmt::Debug for UnifiedGatewayConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UnifiedGatewayConfig")
            .field("addr", &self.addr)
            .field("max_connections", &self.max_connections)
            .field("client_timeout", &self.client_timeout)
            .field("max_frame_length", &self.max_frame_length)
            .field("udp_buffer_size", &self.udp_buffer_size)
            .field("tls_addr", &self.tls_addr)
            .field("tls_enabled", &self.tls_config.is_some())
            .finish()
    }
}

impl Default for UnifiedGatewayConfig {
    fn default() -> Self {
        // [本地测试] JT808 网关端口支持环境变量 JT808_PORT（默认 8988）
        // 终端 JT808 信令 + JT1078 视频帧（demux）都走此端口。
        // 本机调试对齐 xiaoyu 时，可设 JT808_PORT=1078 让 1078 端口同时收信令和视频。
        let port: u16 = std::env::var("JT808_PORT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(8988);
        let addr = format!("0.0.0.0:{}", port)
            .parse()
            .expect("invalid JT808 gateway addr");
        Self {
            addr,
            max_connections: 1000,
            client_timeout: Duration::from_secs(300),
            max_frame_length: 2 * 1024 * 1024, // 2MB
            udp_buffer_size: 8192,
            tls_addr: None,
            tls_config: None,
        }
    }
}

// ============================================================
// 每连接状态 — 替代 jt808.rs 中的 stream_read/stream_write Arc 模式
// ============================================================

/// TCP 连接句柄（共享读写能力）
///
/// 写半部使用 trait 对象，以同时支持明文 TCP（OwnedWriteHalf）与
/// TLS（tokio_rustls::WriteHalf）两种传输（Phase 0.3）
pub struct GatewayConnection {
    pub addr: SocketAddr,
    /// 写入半部（Arc<Mutex> 允许跨 spawn 任务写入响应）
    write_half: Arc<TokioMutex<Box<dyn AsyncWrite + Unpin + Send>>>,
}

impl std::fmt::Debug for GatewayConnection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GatewayConnection")
            .field("addr", &self.addr)
            .finish()
    }
}

impl GatewayConnection {
    /// 发送响应数据到终端
    pub async fn send(&self, data: &[u8]) -> Result<(), std::io::Error> {
        let mut writer = self.write_half.lock().await;
        writer.write_all(data).await
    }

    /// 显式关闭连接的写半部，防止 CLOSE_WAIT 堆积导致 socket 句柄耗尽 (error 10106)
    /// 必须在连接结束时调用，即使 read_half 已返回 None
    pub async fn shutdown(&self) {
        let mut writer = self.write_half.lock().await;
        let _ = writer.shutdown().await;
    }
}

// ============================================================
// 帧事件类型
// ============================================================

/// TCP 解码后的帧事件
#[derive(Debug)]
pub struct TcpFrameEvent {
    pub frame: Vec<u8>,
    pub conn: Arc<GatewayConnection>,
    pub total_bytes_received: u64,
}

/// UDP 数据报事件
#[derive(Debug)]
pub struct UdpDatagramEvent {
    pub data: Vec<u8>,
    pub src_addr: SocketAddr,
}

// ============================================================
// 统一网关
// ============================================================

/// 统一网关（TCP + UDP 共享端口 8988）
///
/// # 使用方式
/// ```ignore
/// let gateway = UnifiedGateway::new(UnifiedGatewayConfig::default());
/// let (tcp_rx, udp_rx) = gateway.spawn().await?;
/// // tcp_rx: 接收 TCP 解码帧
/// // udp_rx: 接收 UDP 数据报
/// ```
pub struct UnifiedGateway {
    config: UnifiedGatewayConfig,
    metrics: Arc<VideoGatewayMetrics>,
}

impl UnifiedGateway {
    pub fn new(config: UnifiedGatewayConfig) -> Self {
        Self {
            config,
            metrics: VideoGatewayMetrics::global(),
        }
    }

    /// 启动统一网关，返回帧接收通道
    ///
    /// - `tcp_rx`: JT808 帧事件流（已通过 Jt808Codec 解码的完整帧）
    /// - `udp_rx`: UDP 数据报流（主要用于 JT1078 视频帧）
    pub async fn spawn(
        self,
    ) -> Result<
        (
            mpsc::Receiver<TcpFrameEvent>,
            mpsc::Receiver<UdpDatagramEvent>,
        ),
        std::io::Error,
    > {
        let (tcp_tx, tcp_rx) = mpsc::channel::<TcpFrameEvent>(10000);
        let (udp_tx, udp_rx) = mpsc::channel::<UdpDatagramEvent>(10000);

        let config = self.config.clone();
        let metrics = self.metrics.clone();

        // ── TCP 监听器 ──
        // Use socket2 with SO_REUSEADDR to avoid Windows TIME_WAIT 10048 error
        let std_listener = crate::utils::socket_helper::bind_tcp_listener(config.addr)?;
        let tcp_listener = crate::utils::socket_helper::std_to_tokio_tcp(std_listener)?;
        info!(
            "[UnifiedGW] TCP listening on {} (zero-copy FramedRead+Jt808Codec)",
            config.addr
        );

        let tcp_config = config.clone();
        let tcp_metrics = metrics.clone();
        let tcp_sender = tcp_tx.clone();
        tokio::spawn(async move {
            run_tcp_listener(tcp_listener, tcp_config, tcp_metrics, tcp_sender).await;
        });

        // ── TLS 监听器（Phase 0.3：JT808 over TLS）──
        // tls_addr 与 tls_config 必须同时设置才启用；帧与明文 TCP 汇入同一 tcp_rx 通道
        match (config.tls_addr, config.tls_config.clone()) {
            (Some(tls_addr), Some(tls_cfg)) => {
                let tls_listener = TcpListener::bind(tls_addr).await?;
                info!(
                    "[UnifiedGW] TLS listening on {} (rustls, TLS 1.2+1.3)",
                    tls_addr
                );
                let acceptor = crate::security::tls::build_acceptor(tls_cfg);
                let tls_config = config.clone();
                let tls_metrics = metrics.clone();
                let tls_sender = tcp_tx.clone();
                tokio::spawn(async move {
                    run_tls_listener(tls_listener, acceptor, tls_config, tls_metrics, tls_sender)
                        .await;
                });
            },
            (Some(_), None) => {
                warn!("[UnifiedGW] tls_addr set but tls_config missing — TLS listener skipped");
            },
            (None, Some(_)) => {
                warn!("[UnifiedGW] tls_config set but tls_addr missing — TLS listener skipped");
            },
            (None, None) => {},
        }

        // ── UDP 监听器（SO_REUSEADDR 与 TCP 共享端口）──
        let udp_socket = bind_udp_with_reuse(config.addr)?;
        info!(
            "[UnifiedGW] UDP listening on {} (SO_REUSEADDR for port sharing with TCP)",
            config.addr
        );

        let udp_config = config;
        let udp_metrics = metrics;
        let udp_sender = udp_tx;
        tokio::spawn(async move {
            run_udp_listener(udp_socket, udp_config, udp_metrics, udp_sender).await;
        });

        Ok((tcp_rx, udp_rx))
    }
}

// ============================================================
// TCP 监听循环（FramedRead + Jt808Codec）
// ============================================================

async fn run_tcp_listener(
    listener: TcpListener,
    config: UnifiedGatewayConfig,
    metrics: Arc<VideoGatewayMetrics>,
    sender: mpsc::Sender<TcpFrameEvent>,
) {
    loop {
        match listener.accept().await {
            Ok((stream, addr)) => {
                metrics.tcp_active_connections.inc();
                // [DIAG] 记录所有 TCP 连接尝试（含 SYN 后未完成数据的连接）
                let peer_ip = addr.ip().to_string();
                let peer_port = addr.port();
                info!(
                    "[UnifiedGW-TCP] NEW CONNECTION from {}:{} (listener=0.0.0.0:8988)",
                    peer_ip, peer_port
                );

                let sender_clone = sender.clone();
                let metrics_clone = metrics.clone();
                let max_frame_length = config.max_frame_length;
                let client_timeout = config.client_timeout;

                tokio::spawn(async move {
                    let connect_time = std::time::Instant::now();
                    debug!(
                        "[UnifiedGW-TCP] {}:{} spawn handler, timeout={:.0}s, max_frame={}",
                        peer_ip, peer_port,
                        client_timeout.as_secs(),
                        max_frame_length
                    );
                    if let Err(e) = handle_tcp_connection(
                        stream,
                        addr,
                        max_frame_length,
                        client_timeout,
                        sender_clone,
                        metrics_clone,
                    )
                    .await
                    {
                        warn!(
                            "[UnifiedGW-TCP] {}:{} connection error: {} (after {:.1}s)",
                            peer_ip, peer_port, e,
                            connect_time.elapsed().as_secs_f64()
                        );
                    }
                });
            },
            Err(e) => {
                error!("[UnifiedGW-TCP] Accept error: {}", e);
                tokio::time::sleep(Duration::from_secs(1)).await;
            },
        }
    }
}

// ============================================================
// TLS 监听循环（Phase 0.3：JT808 over TLS）
// ============================================================

async fn run_tls_listener(
    listener: TcpListener,
    acceptor: tokio_rustls::TlsAcceptor,
    config: UnifiedGatewayConfig,
    metrics: Arc<VideoGatewayMetrics>,
    sender: mpsc::Sender<TcpFrameEvent>,
) {
    loop {
        match listener.accept().await {
            Ok((stream, addr)) => {
                metrics.tcp_active_connections.inc();
                info!("[UnifiedGW-TLS] New TLS connection from {}", addr);

                let acceptor = acceptor.clone();
                let sender_clone = sender.clone();
                let metrics_clone = metrics.clone();
                let max_frame_length = config.max_frame_length;
                let client_timeout = config.client_timeout;

                tokio::spawn(async move {
                    // TLS 握手（失败不影响监听循环）
                    let tls_stream = match acceptor.accept(stream).await {
                        Ok(s) => s,
                        Err(e) => {
                            metrics_clone.tcp_active_connections.dec();
                            warn!("[UnifiedGW-TLS] {} handshake failed: {}", addr, e);
                            return;
                        },
                    };
                    let (read_half, write_half) = tokio::io::split(tls_stream);
                    if let Err(e) = handle_stream_connection(
                        read_half,
                        write_half,
                        addr,
                        max_frame_length,
                        client_timeout,
                        sender_clone,
                        metrics_clone,
                    )
                    .await
                    {
                        warn!("[UnifiedGW-TLS] {} connection error: {}", addr, e);
                    }
                });
            },
            Err(e) => {
                error!("[UnifiedGW-TLS] Accept error: {}", e);
                tokio::time::sleep(Duration::from_secs(1)).await;
            },
        }
    }
}

/// 处理单个 TCP 连接（明文，薄包装后复用通用流处理）
async fn handle_tcp_connection(
    stream: TcpStream,
    addr: SocketAddr,
    max_frame_length: usize,
    client_timeout: Duration,
    sender: mpsc::Sender<TcpFrameEvent>,
    metrics: Arc<VideoGatewayMetrics>,
) -> Result<(), std::io::Error> {
    // 分离读写半部：read → FramedRead, write → GatewayConnection
    let (read_half, write_half) = stream.into_split();
    handle_stream_connection(
        read_half,
        write_half,
        addr,
        max_frame_length,
        client_timeout,
        sender,
        metrics,
    )
    .await
}

/// 处理单个传输连接（明文 TCP 与 TLS 共用，Phase 0.3）
async fn handle_stream_connection<R, W>(
    read_half: R,
    write_half: W,
    addr: SocketAddr,
    max_frame_length: usize,
    client_timeout: Duration,
    sender: mpsc::Sender<TcpFrameEvent>,
    metrics: Arc<VideoGatewayMetrics>,
) -> Result<(), std::io::Error>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let conn = Arc::new(GatewayConnection {
        addr,
        write_half: Arc::new(TokioMutex::new(Box::new(write_half)
            as Box<dyn AsyncWrite + Unpin + Send>)),
    });

    // [P1 #7] 创建每连接独立的背压控制器
    let bp_controller = Arc::new(TcpBackpressureController::new(
        TcpBackpressureConfig::default(),
    ));

    // 🔥 v2.0: FramedRead + Jt808Codec 零拷贝解码器
    let codec = Jt808Codec::with_max_length(max_frame_length);
    let mut framed = FramedRead::new(read_half, codec);

    let mut total_bytes = 0u64;

    loop {
        match tokio::time::timeout(client_timeout, framed.next()).await {
            Ok(Some(Ok(frame))) => {
                total_bytes += frame.len() as u64;
                debug!(
                    "[UnifiedGW-TCP] {} decoded frame: {} bytes (zero-copy, total={})",
                    addr,
                    frame.len(),
                    total_bytes
                );

                // [TRACE] 轻量级帧头快速 peek：输出 msg_id、phone、flow_no（不做完整解析）
                // 传输层与业务层可通过 flow_no 对照，确认 0x0200 等指令未丢包
                if frame.len() >= 13 && frame[0] == 0x7E {
                    let msg_id = u16::from_be_bytes([frame[1], frame[2]]);
                    let (phone_bcd, flow_offset) = if frame.len() >= 17 && (frame[4] & 0x40) != 0 {
                        // V2019: 版本标识位=1，phone 20B，偏移从 6~16
                        (&frame[6..16], 17usize)
                    } else {
                        // V2011/2013: phone 6B，偏移 4~10
                        (&frame[4..10], 11usize)
                    };
                    let phone_hex: String =
                        phone_bcd.iter().map(|b| format!("{:02X}", b)).collect();
                    let flow_no = if frame.len() >= flow_offset + 2 {
                        u16::from_be_bytes([frame[flow_offset], frame[flow_offset + 1]])
                    } else {
                        0
                    };
                    trace!(
                        "[UnifiedGW-TCP] {} <<< frame peek: msg_id=0x{:04X}{} phone_bcd={} flow_no={} bytes={}",
                        addr,
                        msg_id,
                        if msg_id == 0x0200 { " (0x0200 位置信息)" }
                        else if msg_id == 0x0704 { " (0x0704 批量位置)" }
                        else if msg_id == 0x0100 { " (0x0100 注册)" }
                        else if msg_id == 0x0102 { " (0x0102 鉴权)" }
                        else { "" },
                        phone_hex,
                        flow_no,
                        frame.len()
                    );
                }

                metrics.tcp_jt808_frames_decoded.inc();

                // 发送帧事件到业务处理器（含背压控制）
                let event = TcpFrameEvent {
                    frame,
                    conn: conn.clone(),
                    total_bytes_received: total_bytes,
                };

                // [P1 #7] 背压感知发送
                let in_bp = bp_controller.check_and_update();
                if in_bp {
                    metrics.record_tcp_backpressure();
                    let pending = bp_controller.pending_count();
                    let log_cfg = bp_controller.log_config();
                    if log_cfg.enabled {
                        let msg = format!(
                            "[UnifiedGW-TCP] {} backpressure active: pending={} usage={:.1}% mode={}",
                            addr, pending,
                            pending as f32 / bp_controller.config.channel_capacity as f32 * 100.0,
                            if bp_controller.config.use_nonblocking_send { "nonblocking" } else { "blocking" }
                        );
                        log_cfg.levels.send_path.log(&msg);
                    }
                    if bp_controller.config.use_nonblocking_send {
                        // 非阻塞模式：尝试 try_send，溢出则丢弃
                        match sender.try_send(event) {
                            Ok(()) => {
                                if log_cfg.enabled {
                                    let msg = format!(
                                        "[UnifiedGW-TCP] {} try_send succeeded in backpressure (pending={})",
                                        addr, bp_controller.pending_count()
                                    );
                                    log_cfg.levels.send_path.log(&msg);
                                }
                            },
                            Err(_e) => {
                                if log_cfg.enabled {
                                    let msg = format!(
                                        "[UnifiedGW-TCP] {} try_send FAILED in backpressure — frame dropped (pending={}/{})",
                                        addr, pending, bp_controller.config.channel_capacity
                                    );
                                    log_cfg.levels.send_path.log(&msg);
                                }
                                warn!(
                                    "[UnifiedGW-TCP] {} backpressure: frame dropped (channel full, pending={})",
                                    addr, pending
                                );
                                continue;
                            },
                        }
                    } else {
                        // 阻塞模式：等待通道空间（原有行为 + 背压日志）
                        if log_cfg.enabled {
                            let msg = format!(
                                "[UnifiedGW-TCP] {} blocking send.await in backpressure mode (pending={}/{})",
                                addr, pending, bp_controller.config.channel_capacity
                            );
                            log_cfg.levels.send_path.log(&msg);
                        }
                        if sender.send(event).await.is_err() {
                            if log_cfg.enabled {
                                let msg = format!(
                                    "[UnifiedGW-TCP] {} send.await channel closed during backpressure (pending={})",
                                    addr, pending
                                );
                                log_cfg.levels.send_path.log(&msg);
                            }
                            warn!(
                                "[UnifiedGW-TCP] {} frame channel closed during backpressure, disconnecting",
                                addr
                            );
                            break;
                        }
                    }
                } else {
                    // 正常模式：原有 send().await 行为
                    let log_cfg = bp_controller.log_config();
                    if log_cfg.enabled {
                        let msg = format!(
                            "[UnifiedGW-TCP] {} normal send (pending={}/{})",
                            addr,
                            bp_controller.pending_count(),
                            bp_controller.config.channel_capacity
                        );
                        log_cfg.levels.send_path.log(&msg);
                    }
                    if sender.send(event).await.is_err() {
                        if log_cfg.enabled {
                            let msg = format!(
                                "[UnifiedGW-TCP] {} normal send channel closed, disconnecting",
                                addr
                            );
                            log_cfg.levels.send_path.log(&msg);
                        }
                        warn!(
                            "[UnifiedGW-TCP] {} frame channel closed, disconnecting",
                            addr
                        );
                        break;
                    }
                }
                bp_controller.record_enqueue();
                let pending = bp_controller.pending_count();
                let log_cfg = bp_controller.log_config();
                if log_cfg.enabled {
                    let msg = format!(
                        "[UnifiedGW-TCP] {} frame enqueued: pending={}/{} bp={} events={}",
                        addr,
                        pending,
                        bp_controller.config.channel_capacity,
                        bp_controller.is_in_backpressure(),
                        bp_controller.total_backpressure_events()
                    );
                    log_cfg.levels.enqueue.log(&msg);
                }
                metrics.update_tcp_pending_frames(pending);
            },
            Ok(Some(Err(e))) => {
                // Codec 解码错误
                metrics.tcp_decode_errors.inc();
                warn!("[UnifiedGW-TCP] {} decode error: {}", addr, e);

                // 严重错误（超大帧/无效数据）断开连接
                let err_str = e.to_string();
                if err_str.contains("oversized") || err_str.contains("invalid") {
                    error!(
                        "[UnifiedGW-TCP] {} fatal decode error, closing connection",
                        addr
                    );
                    break;
                }
                // 【FIX】"bytes remaining on stream"是Codec正常返回部分帧后的状态
                // 不应断开连接，继续处理后续帧
                if err_str.contains("bytes remaining") {
                    info!(
                        "[UnifiedGW-TCP] {} partial decode, continuing to process remaining bytes",
                        addr
                    );
                    continue;
                }
                // 其他非致命错误：丢弃当前帧，继续接收
                continue;
            },
            Ok(None) => {
                // TCP 连接正常关闭
                info!(
                    "[UnifiedGW-TCP] {} connection closed by peer (received {} bytes, {} frames decoded)",
                    addr, total_bytes, metrics.tcp_jt808_frames_decoded.get()
                );
                break;
            },
            Err(_timeout) => {
                // 客户端超时
                warn!(
                    "[UnifiedGW-TCP] {} client timeout after {:.0}s (received {} bytes, {} frames) — likely SYN-only or no-data connection",
                    addr,
                    client_timeout.as_secs(),
                    total_bytes,
                    metrics.tcp_jt808_frames_decoded.get()
                );
                break;
            },
        }
    }

    metrics.tcp_active_connections.dec();
    info!(
        "[UnifiedGW-TCP] {} disconnected (total: {} bytes)",
        addr, total_bytes
    );

    // 显式关闭写半部，防止 CLOSE_WAIT 堆积导致 socket 句柄耗尽 (error 10106)
    // 即使有其他 Arc<GatewayConnection> 引用（如未处理的 TcpFrameEvent），也能确保 socket 被正确关闭
    conn.shutdown().await;

    // 连接断开时仅清理当前 IP 映射，避免误删同一 terminal_no 的其他活跃连接
    // GPS 主连接与 JT1078 独立视频连接可能来自同一公网 IP（NAT 后），
    // 按 IP 完整 unregister 会误删控制通道，导致后续 0x9101 报 Command channel closed
    let ip_str = addr.ip().to_string();
    if let Some(phone) = DeviceConnectionManager::global().remove_ip_mapping(&ip_str) {
        if DeviceConnectionManager::global().is_connected(&phone) {
            info!(
                "[UnifiedGW-TCP] {} removed IP mapping for device {} (ip={}), control connection still active",
                addr, phone, ip_str
            );
        } else {
            info!(
                "[UnifiedGW-TCP] {} cleaning up DCM registration for device {} (ip={})",
                addr, phone, ip_str
            );
            DeviceConnectionManager::global().unregister(&phone);
            // [IoT-CQRS] 设备完全断开连接 → 通过事件总线更新 online_status (消除直接 SQL 双写)
            if let Some(bus) = crate::domain::iot::bootstrap::try_event_bus() {
                bus.publish(
                    crate::domain::iot::events::IotDomainEvent::TerminalDisconnected {
                        phone: phone.clone(),
                        addr,
                        reason: crate::domain::iot::events::DisconnectReason::PeerClosed,
                    },
                );
            }
        }
    } else {
        debug!(
            "[UnifiedGW-TCP] {} no DCM registration found for ip={}, device may not have authenticated",
            addr, ip_str
        );
    }

    Ok(())
}

// ============================================================
// UDP 监听循环（SO_REUSEADDR 端口共享）
// ============================================================

/// 使用标准库创建 UDP socket（与 TCP 共享端口）
fn bind_udp_with_reuse(addr: SocketAddr) -> Result<UdpSocket, std::io::Error> {
    // Use socket2 with SO_REUSEADDR to avoid Windows TIME_WAIT 10048 error
    let std_sock = crate::utils::socket_helper::bind_udp_socket(addr)?;
    crate::utils::socket_helper::std_to_tokio_udp(std_sock)
}

async fn run_udp_listener(
    socket: UdpSocket,
    config: UnifiedGatewayConfig,
    metrics: Arc<VideoGatewayMetrics>,
    sender: mpsc::Sender<UdpDatagramEvent>,
) {
    let mut buf = vec![0u8; config.udp_buffer_size];

    loop {
        match socket.recv_from(&mut buf).await {
            Ok((n, src_addr)) => {
                metrics.udp_frames_total.inc();
                let data = buf[..n].to_vec();

                // [DIAG] UDP 首包以 info 级别输出（确保 RUST_LOG=warn 时也能看到）
                info!(
                    "[UnifiedGW-UDP] Received {} bytes from {} (first: 0x{:02X}{:02X}{:02X}{:02X})",
                    n,
                    src_addr,
                    data.get(0).copied().unwrap_or(0),
                    data.get(1).copied().unwrap_or(0),
                    data.get(2).copied().unwrap_or(0),
                    data.get(3).copied().unwrap_or(0),
                );

                let event = UdpDatagramEvent { data, src_addr };
                if sender.send(event).await.is_err() {
                    warn!("[UnifiedGW-UDP] channel closed, stopping UDP listener");
                    break;
                }
            },
            Err(e) => {
                error!("[UnifiedGW-UDP] recv_from error: {}", e);
                break;
            },
        }
    }
}

// ============================================================
// 工具函数 — 兼容旧代码的 TCP/UDP 检测
// ============================================================

/// JT1078 起始标识符 "01cd" (0x30 0x31 0x63 0x64)
pub const JT1078_START_FLAG: [u8; 4] = [0x30, 0x31, 0x63, 0x64];

/// 检测数据是否为 JT1078 视频帧
pub fn is_jt1078_frame(data: &[u8]) -> bool {
    data.len() >= 17 && data[0..4] == JT1078_START_FLAG
}

/// 检测数据是否为 JT808 帧（以 0x7E 起始）
pub fn is_jt808_frame(data: &[u8]) -> bool {
    data.len() >= 2 && data[0] == 0x7E
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncReadExt;

    /// 获取一个空闲 loopback 端口（绑定后立即释放，测试中竞态窗口可忽略）
    async fn free_loopback_addr() -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local_addr");
        drop(listener);
        addr
    }

    /// 端到端：JT808 帧经 TLS 传输 → UnifiedGateway 解码 → 帧内容一致
    /// 并验证 GatewayConnection.send() 回写路径（Box<dyn AsyncWrite> 对 TLS 生效）
    #[tokio::test]
    async fn test_jt808_frame_over_tls() {
        // 1. 自签名证书 + 服务端/客户端配置
        let cert = crate::security::tls::generate_self_signed("localhost").expect("生成证书");
        let server_cfg =
            crate::security::tls::build_server_config(&cert.cert_pem, &cert.key_pem)
                .expect("构建 ServerConfig");
        let client_cfg =
            crate::security::tls::build_client_config_trusting(&cert.cert_pem)
                .expect("构建 ClientConfig");

        // 2. 网关：明文端口 + TLS 端口（均使用空闲端口，避免并行测试冲突）
        let plain_addr = free_loopback_addr().await;
        let tls_addr = free_loopback_addr().await;
        let config = UnifiedGatewayConfig {
            addr: plain_addr,
            tls_addr: Some(tls_addr),
            tls_config: Some(server_cfg),
            client_timeout: Duration::from_secs(10),
            ..Default::default()
        };

        let gateway = UnifiedGateway::new(config);
        let (mut tcp_rx, _udp_rx) = gateway.spawn().await.expect("启动网关");

        // 3. 编码一帧 0x0102 鉴权消息（V2013）
        let frame = crate::protocols::jt808::encode_jt808_frame(
            "13800138000",
            1,
            0x0102,
            &[0xAB, 0xCD, 0xEF, 0x01],
            crate::protocols::jt808::Jt808Version::V2013,
        )
        .expect("编码 JT808 帧");

        // 4. TLS 客户端连接并发送帧
        let stream = tokio::net::TcpStream::connect(tls_addr)
            .await
            .expect("TCP 连接");
        let connector = tokio_rustls::TlsConnector::from(client_cfg);
        let server_name = "localhost".try_into().expect("ServerName");
        let mut tls = connector
            .connect(server_name, stream)
            .await
            .expect("TLS 握手");
        tls.write_all(&frame).await.expect("发送帧");

        // 5. 验证网关解码出的帧与发送内容一致（timeout 防挂起）
        let event = tokio::time::timeout(Duration::from_secs(5), tcp_rx.recv())
            .await
            .expect("接收超时")
            .expect("通道已关闭");
        assert_eq!(event.frame, frame, "TLS 链路上的 JT808 帧应完整解码");

        // 6. 验证回写路径：conn.send() 经 TLS 写半部回到客户端
        let response = [0x7Eu8, 0x42];
        event.conn.send(&response).await.expect("回写响应");
        let mut resp = [0u8; 2];
        tokio::time::timeout(Duration::from_secs(5), tls.read_exact(&mut resp))
            .await
            .expect("读取响应超时")
            .expect("读取响应");
        assert_eq!(resp, response, "TLS 回写路径应透传字节");
    }
}
