//! NATS 事件桥接器 — 将本地 IotEventBus 事件同步到 NATS
//!
//! ## 设计原则
//! - **非阻塞**: NATS 故障不影响本地事件处理
//! - **自动重连**: 指数退避重连（1s → 2s → 4s → ... → 60s max）
//! - **主题映射**: event_type 直接映射为 NATS subject (e.g. `iot.location.received`)
//! - **JSON 序列化**: 事件序列化为 JSON 后发布到 NATS

use serde::Serialize;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast;
use tracing::{debug, info, warn};

use crate::domain::iot::events::{IotDomainEvent, IotEventBus};

/// NATS 桥接器配置
#[derive(Debug, Clone)]
pub struct NatsBridgeConfig {
    /// NATS 服务器地址 (e.g. "nats://localhost:4222")
    pub server_url: String,
    /// 可选的连接用户名
    pub username: Option<String>,
    /// 可选的连接密码
    pub password: Option<String>,
    /// 事件前缀 (默认 "iot")
    pub subject_prefix: String,
    /// 是否启用桥接
    pub enabled: bool,
}

impl Default for NatsBridgeConfig {
    fn default() -> Self {
        Self {
            server_url: "nats://localhost:4222".to_string(),
            username: None,
            password: None,
            subject_prefix: "iot".to_string(),
            enabled: false,
        }
    }
}

/// NATS 事件桥接器
///
/// 订阅本地 IotEventBus，将事件转发到 NATS 对应主题。
/// 为未来微服务拆分提供事件总线桥接能力。
pub struct NatsEventBridge {
    config: NatsBridgeConfig,
    event_bus: Arc<IotEventBus>,
}

/// NATS 事件载荷 — 发布到 NATS 的 JSON 结构
#[derive(Debug, Clone, Serialize)]
struct NatsEventPayload {
    /// 事件类型 (e.g. "iot.location.received")
    event_type: String,
    /// 设备手机号
    phone: String,
    /// 事件时间戳 (ISO 8601)
    timestamp: String,
    /// 事件数据 (JSON 序列化)
    data: serde_json::Value,
}

impl NatsEventBridge {
    /// 创建新的 NATS 事件桥接器
    pub fn new(config: NatsBridgeConfig, event_bus: Arc<IotEventBus>) -> Self {
        Self { config, event_bus }
    }

    /// 启动桥接器 — 作为独立 tokio 任务运行
    ///
    /// 如果 NATS 不可用，会自动重连（指数退避）。
    /// 本地事件不会因 NATS 故障而阻塞。
    pub async fn run(&self) {
        if !self.config.enabled {
            info!("[NatsBridge] Disabled by config, skipping");
            return;
        }

        info!(
            "[NatsBridge] Starting with server: {}",
            self.config.server_url
        );

        let mut backoff_secs = 1u64;
        let max_backoff = 60u64;

        loop {
            match self.connect_and_bridge().await {
                Ok(()) => {
                    info!("[NatsBridge] Connection closed gracefully");
                    break;
                },
                Err(e) => {
                    warn!(
                        "[NatsBridge] Connection error: {}. Reconnecting in {}s",
                        e, backoff_secs
                    );
                    tokio::time::sleep(Duration::from_secs(backoff_secs)).await;
                    backoff_secs = (backoff_secs * 2).min(max_backoff);
                },
            }
        }
    }

    /// 连接 NATS 并开始桥接事件
    async fn connect_and_bridge(&self) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        // 构建 NATS 连接选项
        let mut opts = async_nats::ConnectOptions::new().ping_interval(Duration::from_secs(20));

        // 添加认证（如果配置了）
        if let (Some(user), Some(pass)) = (&self.config.username, &self.config.password) {
            opts = opts.user_and_password(user.clone(), pass.clone());
        }

        // 连接 NATS
        let client = opts.connect(&self.config.server_url).await?;
        info!("[NatsBridge] Connected to NATS: {}", self.config.server_url);

        // 订阅本地事件总线
        let mut rx = self.event_bus.subscribe();

        // 事件桥接循环
        loop {
            match rx.recv().await {
                Ok(event) => {
                    let subject = self.event_to_subject(&event);
                    let payload = self.serialize_event(&event);

                    // 发布到 NATS（非阻塞，失败时记录日志）
                    let payload_json = match serde_json::to_vec(&payload) {
                        Ok(j) => j,
                        Err(e) => {
                            warn!("[NatsBridge] Failed to serialize event: {}", e);
                            continue;
                        },
                    };

                    if let Err(e) = client.publish(subject, payload_json.into()).await {
                        debug!("[NatsBridge] Failed to publish to NATS: {}", e);
                        // 不中断循环，继续尝试
                    }
                },
                Err(broadcast::error::RecvError::Lagged(n)) => {
                    warn!("[NatsBridge] Lagged {} events (local bus overload)", n);
                    continue;
                },
                Err(broadcast::error::RecvError::Closed) => {
                    info!("[NatsBridge] Local event bus closed, exiting");
                    return Ok(());
                },
            }
        }
    }

    /// 将事件映射为 NATS subject
    ///
    /// 例如: `iot.location.received`, `iot.alarm.triggered`
    fn event_to_subject(&self, event: &IotDomainEvent) -> String {
        // event_type 已经返回 "iot.xxx.yyy" 格式，直接使用
        event.event_type().to_string()
    }

    /// 序列化事件为 NATS 载荷
    fn serialize_event(&self, event: &IotDomainEvent) -> NatsEventPayload {
        NatsEventPayload {
            event_type: event.event_type().to_string(),
            phone: event.phone().to_string(),
            timestamp: chrono::Utc::now().to_rfc3339(),
            data: self.event_to_json(event),
        }
    }

    /// 将事件转换为 JSON Value
    fn event_to_json(&self, event: &IotDomainEvent) -> serde_json::Value {
        match event {
            IotDomainEvent::TerminalConnected {
                phone,
                addr,
                version,
                port,
            } => {
                serde_json::json!({
                    "phone": phone,
                    "addr": addr.to_string(),
                    "version": format!("{:?}", version),
                    "port": port,
                })
            },
            IotDomainEvent::TerminalAuthenticated {
                phone,
                method,
                version,
            } => {
                serde_json::json!({
                    "phone": phone,
                    "method": format!("{:?}", method),
                    "version": format!("{:?}", version),
                })
            },
            IotDomainEvent::TerminalDisconnected {
                phone,
                addr,
                reason,
            } => {
                serde_json::json!({
                    "phone": phone,
                    "addr": addr.to_string(),
                    "reason": format!("{:?}", reason),
                })
            },
            IotDomainEvent::TerminalHeartbeat { phone, timestamp } => {
                serde_json::json!({
                    "phone": phone,
                    "timestamp": timestamp.to_rfc3339(),
                })
            },
            IotDomainEvent::LocationReceived { phone, location } => {
                serde_json::json!({
                    "phone": phone,
                    "latitude": location.latitude,
                    "longitude": location.longitude,
                    "speed": location.speed,
                    "direction": location.direction,
                    "altitude": location.altitude,
                    "timestamp": location.timestamp.to_rfc3339(),
                })
            },
            IotDomainEvent::BatchLocationReceived { phone, locations } => {
                serde_json::json!({
                    "phone": phone,
                    "count": locations.len(),
                    "locations": locations.iter().map(|loc| {
                        serde_json::json!({
                            "lat": loc.latitude,
                            "lng": loc.longitude,
                            "speed": loc.speed,
                            "ts": loc.timestamp.to_rfc3339(),
                        })
                    }).collect::<Vec<_>>(),
                })
            },
            IotDomainEvent::VideoFrameReceived {
                phone,
                channel,
                frame_size,
                source,
            } => {
                serde_json::json!({
                    "phone": phone,
                    "channel": channel,
                    "frame_size": frame_size,
                    "source": format!("{:?}", source),
                })
            },
            IotDomainEvent::VideoStreamStarted { phone, channel } => {
                serde_json::json!({
                    "phone": phone,
                    "channel": channel,
                })
            },
            IotDomainEvent::VideoStreamStopped {
                phone,
                channel,
                reason,
            } => {
                serde_json::json!({
                    "phone": phone,
                    "channel": channel,
                    "reason": reason,
                })
            },
            IotDomainEvent::CommandSent {
                phone,
                cmd_id,
                flow_no,
            } => {
                serde_json::json!({
                    "phone": phone,
                    "cmd_id": cmd_id,
                    "flow_no": flow_no,
                })
            },
            IotDomainEvent::CommandAcknowledged {
                phone,
                cmd_id,
                flow_no,
                result,
            } => {
                serde_json::json!({
                    "phone": phone,
                    "cmd_id": cmd_id,
                    "flow_no": flow_no,
                    "result": result,
                })
            },
            IotDomainEvent::AlarmTriggered {
                phone,
                alarm_flag,
                location,
            } => {
                serde_json::json!({
                    "phone": phone,
                    "alarm_flag": alarm_flag,
                    "latitude": location.latitude,
                    "longitude": location.longitude,
                })
            },
            IotDomainEvent::RouteDeviated {
                phone,
                vehicle_id,
                distance_meters,
                threshold_meters,
            } => {
                serde_json::json!({
                    "phone": phone,
                    "vehicle_id": vehicle_id,
                    "distance_meters": distance_meters,
                    "threshold_meters": threshold_meters,
                })
            },
            IotDomainEvent::ProtocolVersionMismatch {
                phone,
                terminal_version,
                configured_version,
            } => {
                serde_json::json!({
                    "phone": phone,
                    "terminal_version": format!("{:?}", terminal_version),
                    "configured_version": format!("{:?}", configured_version),
                })
            },
            IotDomainEvent::UnmatchedDevice { phone, addr } => {
                serde_json::json!({
                    "phone": phone,
                    "addr": addr.to_string(),
                })
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_config() {
        let config = NatsBridgeConfig::default();
        assert!(!config.enabled);
        assert_eq!(config.server_url, "nats://localhost:4222");
    }

    #[test]
    fn test_event_to_subject() {
        let bus = Arc::new(IotEventBus::new(64));
        let bridge = NatsEventBridge::new(NatsBridgeConfig::default(), bus);

        let event = IotDomainEvent::TerminalHeartbeat {
            phone: "13800138000".to_string(),
            timestamp: chrono::Utc::now(),
        };

        let subject = bridge.event_to_subject(&event);
        assert_eq!(subject, "iot.terminal.heartbeat");
    }

    #[test]
    fn test_serialize_event() {
        let bus = Arc::new(IotEventBus::new(64));
        let bridge = NatsEventBridge::new(NatsBridgeConfig::default(), bus);

        let event = IotDomainEvent::LocationReceived {
            phone: "13800138000".to_string(),
            location: crate::domain::iot::models::GpsLocation {
                latitude: 30.123456,
                longitude: 120.654321,
                speed: 60.5,
                direction: 180.0,
                altitude: 100.0,
                alarm_flag: 0,
                status: 0,
                timestamp: chrono::Utc::now(),
            },
        };

        let payload = bridge.serialize_event(&event);
        assert_eq!(payload.event_type, "iot.location.received");
        assert_eq!(payload.phone, "13800138000");
        assert!(payload.data.get("latitude").is_some());
    }
}
