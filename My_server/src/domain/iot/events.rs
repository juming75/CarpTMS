//! IoT 领域事件 — 所有状态变更的唯一事实来源
//!
//! 每个事件代表一个不可变的领域事实，由领域服务发布，
//! 由应用层事件处理器消费（CQRS 读模型更新、WebSocket 推送等）。

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};

use super::models::GpsLocation;
use crate::protocols::jt808::version::Jt808Version;

// ============================================================
// 领域事件枚举
// ============================================================

/// IoT 领域事件 — 设备协议层所有状态变更的统一表示
#[derive(Debug, Clone)]
pub enum IotDomainEvent {
    // ── 设备生命周期 ──
    /// 终端 TCP/UDP 连接建立
    TerminalConnected {
        phone: String,
        addr: SocketAddr,
        version: Jt808Version,
        port: u16,
    },
    /// 终端鉴权完成
    TerminalAuthenticated {
        phone: String,
        method: AuthMethod,
        version: Jt808Version,
    },
    /// 终端连接断开
    TerminalDisconnected {
        phone: String,
        addr: SocketAddr,
        reason: DisconnectReason,
    },
    /// 终端心跳
    TerminalHeartbeat {
        phone: String,
        timestamp: DateTime<Utc>,
    },

    // ── 位置数据 ──
    /// 单条位置上报 (0x0200)
    LocationReceived {
        phone: String,
        location: GpsLocation,
    },
    /// 批量位置上报 (0x0704)
    BatchLocationReceived {
        phone: String,
        locations: Vec<GpsLocation>,
    },

    // ── 视频流 ──
    /// 视频帧到达 (JT1078)
    VideoFrameReceived {
        phone: String,
        channel: u8,
        frame_size: usize,
        source: FrameSource,
    },
    /// 视频流开始
    VideoStreamStarted { phone: String, channel: u8 },
    /// 视频流结束
    VideoStreamStopped {
        phone: String,
        channel: u8,
        reason: String,
    },

    // ── 指令 ──
    /// 指令已发送
    CommandSent {
        phone: String,
        cmd_id: u16,
        flow_no: u16,
    },
    /// 指令已被终端确认
    CommandAcknowledged {
        phone: String,
        cmd_id: u16,
        flow_no: u16,
        result: u8,
    },

    // ── 报警 ──
    /// 报警触发
    AlarmTriggered {
        phone: String,
        alarm_flag: u32,
        location: GpsLocation,
    },
    /// 路径偏离
    RouteDeviated {
        phone: String,
        vehicle_id: i32,
        distance_meters: f64,
        threshold_meters: f64,
    },

    // ── 系统 ──
    /// 协议版本不匹配
    ProtocolVersionMismatch {
        phone: String,
        terminal_version: Jt808Version,
        configured_version: Jt808Version,
    },
    /// 未匹配设备 (phone 无法关联到车辆)
    UnmatchedDevice { phone: String, addr: SocketAddr },
}

impl IotDomainEvent {
    /// 事件名称 (用于日志/指标)
    pub fn event_type(&self) -> &'static str {
        match self {
            Self::TerminalConnected { .. } => "iot.terminal.connected",
            Self::TerminalAuthenticated { .. } => "iot.terminal.authenticated",
            Self::TerminalDisconnected { .. } => "iot.terminal.disconnected",
            Self::TerminalHeartbeat { .. } => "iot.terminal.heartbeat",
            Self::LocationReceived { .. } => "iot.location.received",
            Self::BatchLocationReceived { .. } => "iot.location.batch_received",
            Self::VideoFrameReceived { .. } => "iot.video.frame_received",
            Self::VideoStreamStarted { .. } => "iot.video.stream_started",
            Self::VideoStreamStopped { .. } => "iot.video.stream_stopped",
            Self::CommandSent { .. } => "iot.command.sent",
            Self::CommandAcknowledged { .. } => "iot.command.acknowledged",
            Self::AlarmTriggered { .. } => "iot.alarm.triggered",
            Self::RouteDeviated { .. } => "iot.alarm.route_deviated",
            Self::ProtocolVersionMismatch { .. } => "iot.system.version_mismatch",
            Self::UnmatchedDevice { .. } => "iot.system.unmatched_device",
        }
    }

    /// 关联的设备手机号
    pub fn phone(&self) -> &str {
        match self {
            Self::TerminalConnected { phone, .. }
            | Self::TerminalAuthenticated { phone, .. }
            | Self::TerminalDisconnected { phone, .. }
            | Self::TerminalHeartbeat { phone, .. }
            | Self::LocationReceived { phone, .. }
            | Self::BatchLocationReceived { phone, .. }
            | Self::VideoFrameReceived { phone, .. }
            | Self::VideoStreamStarted { phone, .. }
            | Self::VideoStreamStopped { phone, .. }
            | Self::CommandSent { phone, .. }
            | Self::CommandAcknowledged { phone, .. }
            | Self::AlarmTriggered { phone, .. }
            | Self::RouteDeviated { phone, .. }
            | Self::ProtocolVersionMismatch { phone, .. }
            | Self::UnmatchedDevice { phone, .. } => phone,
        }
    }
}

// ============================================================
// 事件总线 (轻量级 broadcast)
// ============================================================

/// IoT 领域事件总线
///
/// 基于 tokio::broadcast 实现，支持多消费者（CQRS 写侧、WebSocket 推送、指标收集等）。
/// 容量默认 8192，满时旧事件被淘汰（背压保护）。
///
/// ## 背压监控
/// `events_published` / `events_dropped` 原子计数器可通过 `metrics()` 查询，
/// 慢消费者会收到 `RecvError::Lagged` 而非静默丢失。
pub struct IotEventBus {
    tx: tokio::sync::broadcast::Sender<IotDomainEvent>,
    /// 成功发布的事件总数
    events_published: AtomicU64,
    /// 发布失败（无接收者）的事件总数
    events_dropped: AtomicU64,
}

impl IotEventBus {
    /// 创建事件总线
    pub fn new(capacity: usize) -> Self {
        let (tx, _) = tokio::sync::broadcast::channel(capacity);
        Self {
            tx,
            events_published: AtomicU64::new(0),
            events_dropped: AtomicU64::new(0),
        }
    }

    /// 发布事件 (非阻塞，满时丢弃最旧事件)
    pub fn publish(&self, event: IotDomainEvent) {
        match self.tx.send(event) {
            Ok(_id) => {
                self.events_published.fetch_add(1, Ordering::Relaxed);
            },
            Err(_) => {
                // 无接收者 — 记录丢弃指标
                let dropped = self.events_dropped.fetch_add(1, Ordering::Relaxed) + 1;
                if dropped % 1000 == 1 {
                    tracing::warn!(
                        "[EventBus] No receivers — {} events dropped so far",
                        dropped
                    );
                }
            },
        }
    }

    /// 订阅事件
    pub fn subscribe(&self) -> tokio::sync::broadcast::Receiver<IotDomainEvent> {
        self.tx.subscribe()
    }

    /// 获取发送端 (用于跨任务的共享)
    pub fn sender(&self) -> tokio::sync::broadcast::Sender<IotDomainEvent> {
        self.tx.clone()
    }

    /// 获取背压指标: (published, dropped)
    pub fn metrics(&self) -> (u64, u64) {
        (
            self.events_published.load(Ordering::Relaxed),
            self.events_dropped.load(Ordering::Relaxed),
        )
    }

    /// 获取接收者数量
    pub fn receiver_count(&self) -> usize {
        self.tx.receiver_count()
    }
}

impl Default for IotEventBus {
    fn default() -> Self {
        Self::new(8192)
    }
}

// ============================================================
// 辅助类型
// ============================================================

/// 鉴权方式
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum AuthMethod {
    /// 标准鉴权码匹配
    AuthCode,
    /// 自动注册白名单
    AutoRegister,
}

/// 断开原因
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum DisconnectReason {
    /// 对端正常关闭
    PeerClosed,
    /// 读超时
    ReadTimeout,
    /// 读错误
    ReadError(String),
    /// 服务端主动关闭
    ServerClose(String),
    /// 背压超限
    BackpressureExceeded,
    /// 终端主动注销 (0x0900)
    DeviceDeregister,
}

/// 帧来源
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FrameSource {
    /// 8988 TCP (统一网关)
    Tcp8988,
    /// 9788 TCP (JT1078 专用)
    Tcp9788,
    /// 9789 TCP (JT1078 备用)
    Tcp9789,
    /// 8988 UDP (统一网关)
    Udp8988,
    /// 9788 UDP (JT1078 专用)
    Udp9788,
}

impl FrameSource {
    pub fn is_tcp(&self) -> bool {
        matches!(self, Self::Tcp8988 | Self::Tcp9788 | Self::Tcp9789)
    }

    pub fn is_udp(&self) -> bool {
        matches!(self, Self::Udp8988 | Self::Udp9788)
    }

    pub fn port(&self) -> u16 {
        match self {
            Self::Tcp8988 | Self::Udp8988 => 8988,
            Self::Tcp9788 | Self::Udp9788 => 9788,
            Self::Tcp9789 => 9789,
        }
    }
}

impl std::fmt::Display for FrameSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Tcp8988 => write!(f, "TCP:8988"),
            Self::Tcp9788 => write!(f, "TCP:9788"),
            Self::Tcp9789 => write!(f, "TCP:9789"),
            Self::Udp8988 => write!(f, "UDP:8988"),
            Self::Udp9788 => write!(f, "UDP:9788"),
        }
    }
}

// ============================================================
// 测试
// ============================================================

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::SocketAddr;

    fn test_event(phone: &str) -> IotDomainEvent {
        IotDomainEvent::TerminalHeartbeat {
            phone: phone.to_string(),
            timestamp: Utc::now(),
        }
    }

    fn test_location_event(phone: &str) -> IotDomainEvent {
        IotDomainEvent::LocationReceived {
            phone: phone.to_string(),
            location: GpsLocation {
                latitude: 39.9,
                longitude: 116.4,
                speed: 60.0,
                direction: 90.0,
                altitude: 50.0,
                alarm_flag: 0,
                status: 1,
                timestamp: Utc::now(),
            },
        }
    }

    // ── 基本发布/订阅 ──

    #[test]
    fn test_publish_subscribe() {
        let bus = IotEventBus::new(64);
        let mut rx = bus.subscribe();

        bus.publish(test_event("13800138000"));

        let event = rx.try_recv().unwrap();
        assert_eq!(event.phone(), "13800138000");
        assert_eq!(event.event_type(), "iot.terminal.heartbeat");
    }

    #[test]
    fn test_multiple_subscribers() {
        let bus = IotEventBus::new(64);
        let mut rx1 = bus.subscribe();
        let mut rx2 = bus.subscribe();

        bus.publish(test_event("phone_a"));

        assert_eq!(rx1.try_recv().unwrap().phone(), "phone_a");
        assert_eq!(rx2.try_recv().unwrap().phone(), "phone_a");
        assert_eq!(bus.receiver_count(), 2);
    }

    // ── 指标计数 ──

    #[test]
    fn test_metrics_published_count() {
        let bus = IotEventBus::new(64);
        let _rx = bus.subscribe(); // 防止 dropped

        for i in 0..10 {
            bus.publish(test_event(&format!("phone_{}", i)));
        }

        let (published, dropped) = bus.metrics();
        assert_eq!(published, 10);
        assert_eq!(dropped, 0);
    }

    #[test]
    fn test_metrics_no_receiver() {
        let bus = IotEventBus::new(64);
        // 无订阅者 — 发布应计入 dropped
        bus.publish(test_event("lonely_phone"));

        let (published, dropped) = bus.metrics();
        assert_eq!(published, 0);
        assert_eq!(dropped, 1);
    }

    // ── 背压检测 ──

    #[test]
    fn test_backpressure_lagged() {
        // 容量为 4 的小总线
        let bus = IotEventBus::new(4);
        let mut rx = bus.subscribe();

        // 发布 8 个事件 (超过容量 4)
        for i in 0..8 {
            bus.publish(test_event(&format!("phone_{}", i)));
        }

        let (published, _dropped) = bus.metrics();
        assert_eq!(published, 8);

        // 接收者应收到 Lagged 错误
        match rx.try_recv() {
            Err(tokio::sync::broadcast::error::TryRecvError::Lagged(n)) => {
                assert!(n > 0, "lagged count should be positive");
            },
            other => panic!(
                "expected Lagged error, got: {:?}",
                other.map(|e| e.phone().to_string())
            ),
        }
    }

    #[test]
    fn test_backpressure_newest_events_survive() {
        // 容量 2: 发布 3 个后，最新的 2 个应可读取
        let bus = IotEventBus::new(2);
        let mut rx = bus.subscribe();

        bus.publish(test_event("old"));
        bus.publish(test_event("mid"));
        bus.publish(test_event("new"));

        // 第一个 recv 可能是 Lagged(1) — 表示 "old" 被淘汰
        // Lagged 后仍可继续读取 buffer 中剩余的最新事件
        let mut found_new = false;
        for _ in 0..5 {
            match rx.try_recv() {
                Ok(event) if event.phone() == "new" => {
                    found_new = true;
                    break;
                },
                Ok(_) => continue, // 跳过被淘汰的旧事件
                Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => continue, // Lagged 后继续读
                Err(_) => break, // Empty 或 Closed
            }
        }
        assert!(found_new, "newest event should be receivable after lagged");
    }

    // ── event_type / phone 覆盖 ──

    #[test]
    fn test_event_type_coverage() {
        let addr: SocketAddr = "127.0.0.1:8988".parse().unwrap();
        let events = vec![
            (
                IotDomainEvent::TerminalConnected {
                    phone: "a".into(),
                    addr,
                    version: Jt808Version::V2011,
                    port: 8988,
                },
                "iot.terminal.connected",
            ),
            (
                IotDomainEvent::TerminalAuthenticated {
                    phone: "a".into(),
                    method: AuthMethod::AuthCode,
                    version: Jt808Version::V2019,
                },
                "iot.terminal.authenticated",
            ),
            (
                IotDomainEvent::TerminalDisconnected {
                    phone: "a".into(),
                    addr,
                    reason: DisconnectReason::PeerClosed,
                },
                "iot.terminal.disconnected",
            ),
            (test_event("a"), "iot.terminal.heartbeat"),
            (test_location_event("a"), "iot.location.received"),
            (
                IotDomainEvent::BatchLocationReceived {
                    phone: "a".into(),
                    locations: vec![],
                },
                "iot.location.batch_received",
            ),
            (
                IotDomainEvent::VideoFrameReceived {
                    phone: "a".into(),
                    channel: 1,
                    frame_size: 1024,
                    source: FrameSource::Tcp8988,
                },
                "iot.video.frame_received",
            ),
            (
                IotDomainEvent::VideoStreamStarted {
                    phone: "a".into(),
                    channel: 1,
                },
                "iot.video.stream_started",
            ),
            (
                IotDomainEvent::VideoStreamStopped {
                    phone: "a".into(),
                    channel: 1,
                    reason: "done".into(),
                },
                "iot.video.stream_stopped",
            ),
            (
                IotDomainEvent::CommandSent {
                    phone: "a".into(),
                    cmd_id: 0x8001,
                    flow_no: 1,
                },
                "iot.command.sent",
            ),
            (
                IotDomainEvent::CommandAcknowledged {
                    phone: "a".into(),
                    cmd_id: 0x8001,
                    flow_no: 1,
                    result: 0,
                },
                "iot.command.acknowledged",
            ),
            (
                IotDomainEvent::AlarmTriggered {
                    phone: "a".into(),
                    alarm_flag: 1,
                    location: GpsLocation {
                        latitude: 0.0,
                        longitude: 0.0,
                        speed: 0.0,
                        direction: 0.0,
                        altitude: 0.0,
                        alarm_flag: 0,
                        status: 0,
                        timestamp: Utc::now(),
                    },
                },
                "iot.alarm.triggered",
            ),
            (
                IotDomainEvent::RouteDeviated {
                    phone: "a".into(),
                    vehicle_id: 1,
                    distance_meters: 500.0,
                    threshold_meters: 300.0,
                },
                "iot.alarm.route_deviated",
            ),
            (
                IotDomainEvent::ProtocolVersionMismatch {
                    phone: "a".into(),
                    terminal_version: Jt808Version::V2019,
                    configured_version: Jt808Version::V2011,
                },
                "iot.system.version_mismatch",
            ),
            (
                IotDomainEvent::UnmatchedDevice {
                    phone: "a".into(),
                    addr,
                },
                "iot.system.unmatched_device",
            ),
        ];

        assert_eq!(events.len(), 15, "should cover all 15 event types");
        for (event, expected_type) in events {
            assert_eq!(
                event.event_type(),
                expected_type,
                "event_type mismatch for {}",
                expected_type
            );
            assert_eq!(event.phone(), "a", "phone mismatch for {}", expected_type);
        }
    }

    // ── Default 实现 ──

    #[test]
    fn test_default_capacity() {
        let bus = IotEventBus::default();
        let (published, dropped) = bus.metrics();
        assert_eq!(published, 0);
        assert_eq!(dropped, 0);
    }
}
