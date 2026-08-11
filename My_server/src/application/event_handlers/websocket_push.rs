//! WebSocket 推送事件处理器
//!
//! 监听所有 IoT 领域事件，序列化为 JSON 后推送到 WebSocket 客户端。

use serde::Serialize;
use tracing::{debug, info, warn};

use crate::domain::iot::events::IotDomainEvent;

/// WebSocket 推送处理器 — 将领域事件广播到前端
pub struct WebSocketPushHandler {
    /// JSON 事件广播通道
    tx: tokio::sync::broadcast::Sender<WsEventPayload>,
}

/// WebSocket 推送载荷
#[derive(Debug, Clone, Serialize)]
pub struct WsEventPayload {
    /// 事件类型 (如 "iot.location.received")
    pub event_type: String,
    /// 设备手机号
    pub phone: String,
    /// 事件数据 (JSON 序列化)
    pub data: serde_json::Value,
    /// 时间戳
    pub timestamp: chrono::DateTime<chrono::Utc>,
}

impl WebSocketPushHandler {
    pub fn new(tx: tokio::sync::broadcast::Sender<WsEventPayload>) -> Self {
        Self { tx }
    }

    /// 运行事件消费循环
    pub async fn run(&self, mut events: tokio::sync::broadcast::Receiver<IotDomainEvent>) {
        info!("[WebSocketPushHandler] Started");
        loop {
            match events.recv().await {
                Ok(event) => self.push_event(event).await,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                    warn!("[WebSocketPushHandler] Lagged {} events", n);
                    continue;
                },
                Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                    info!("[WebSocketPushHandler] Event bus closed, exiting");
                    break;
                },
            }
        }
    }

    async fn push_event(&self, event: IotDomainEvent) {
        let event_type = event.event_type().to_string();
        let phone = event.phone().to_string();

        // 将事件数据序列化为 JSON Value — 覆盖所有 15 种领域事件
        let data = match &event {
            // ── 设备生命周期 ──
            IotDomainEvent::TerminalConnected {
                addr,
                version,
                port,
                ..
            } => {
                serde_json::json!({
                    "addr": addr.to_string(),
                    "version": format!("{:?}", version),
                    "port": port,
                })
            },
            IotDomainEvent::TerminalAuthenticated {
                method, version, ..
            } => {
                serde_json::json!({
                    "method": format!("{:?}", method),
                    "version": format!("{:?}", version),
                })
            },
            IotDomainEvent::TerminalDisconnected { addr, reason, .. } => {
                serde_json::json!({
                    "addr": addr.to_string(),
                    "reason": format!("{:?}", reason),
                })
            },
            IotDomainEvent::TerminalHeartbeat { timestamp, .. } => {
                serde_json::json!({
                    "timestamp": timestamp.to_rfc3339(),
                })
            },

            // ── 位置数据 ──
            IotDomainEvent::LocationReceived { location, .. } => {
                serde_json::json!({
                    "lat": location.latitude,
                    "lng": location.longitude,
                    "speed": location.speed,
                    "direction": location.direction,
                    "altitude": location.altitude,
                    "alarm": location.alarm_flag,
                    "status": location.status,
                    "time": location.timestamp.to_rfc3339(),
                })
            },
            IotDomainEvent::BatchLocationReceived { locations, .. } => {
                let last = locations.last();
                serde_json::json!({
                    "count": locations.len(),
                    "last_lat": last.map(|l| l.latitude).unwrap_or(0.0),
                    "last_lng": last.map(|l| l.longitude).unwrap_or(0.0),
                    "last_speed": last.map(|l| l.speed).unwrap_or(0.0),
                    "last_time": last.map(|l| l.timestamp.to_rfc3339()).unwrap_or_default(),
                })
            },

            // ── 视频流 ──
            IotDomainEvent::VideoFrameReceived {
                channel,
                frame_size,
                source,
                ..
            } => {
                serde_json::json!({
                    "channel": channel,
                    "frame_size": frame_size,
                    "source": source.to_string(),
                })
            },
            IotDomainEvent::VideoStreamStarted { channel, .. } => {
                serde_json::json!({
                    "channel": channel,
                })
            },
            IotDomainEvent::VideoStreamStopped {
                channel, reason, ..
            } => {
                serde_json::json!({
                    "channel": channel,
                    "reason": reason,
                })
            },

            // ── 指令 ──
            IotDomainEvent::CommandSent {
                cmd_id, flow_no, ..
            } => {
                serde_json::json!({
                    "cmd_id": format!("0x{:04X}", cmd_id),
                    "flow_no": flow_no,
                })
            },
            IotDomainEvent::CommandAcknowledged {
                cmd_id,
                flow_no,
                result,
                ..
            } => {
                serde_json::json!({
                    "cmd_id": format!("0x{:04X}", cmd_id),
                    "flow_no": flow_no,
                    "result": result,
                    "success": *result == 0,
                })
            },

            // ── 报警 ──
            IotDomainEvent::AlarmTriggered {
                alarm_flag,
                location,
                ..
            } => {
                serde_json::json!({
                    "alarm_flag": format!("0x{:08X}", alarm_flag),
                    "lat": location.latitude,
                    "lng": location.longitude,
                    "speed": location.speed,
                    "time": location.timestamp.to_rfc3339(),
                })
            },
            IotDomainEvent::RouteDeviated {
                vehicle_id,
                distance_meters,
                threshold_meters,
                ..
            } => {
                serde_json::json!({
                    "vehicle_id": vehicle_id,
                    "distance_meters": distance_meters,
                    "threshold_meters": threshold_meters,
                    "message": format!("偏离路线 {:.0}m (阈值 {}m)", distance_meters, threshold_meters),
                })
            },

            // ── 系统 ──
            IotDomainEvent::ProtocolVersionMismatch {
                terminal_version,
                configured_version,
                ..
            } => {
                serde_json::json!({
                    "terminal_version": format!("{:?}", terminal_version),
                    "configured_version": format!("{:?}", configured_version),
                })
            },
            IotDomainEvent::UnmatchedDevice { addr, .. } => {
                serde_json::json!({
                    "addr": addr.to_string(),
                    "status": "pending",
                })
            },
        };

        let payload = WsEventPayload {
            event_type,
            phone,
            data,
            timestamp: chrono::Utc::now(),
        };

        // 广播到 WebSocket (无接收者时忽略)
        match self.tx.send(payload) {
            Ok(n) => debug!("[WebSocketPushHandler] Pushed to {} subscribers", n),
            Err(_) => debug!("[WebSocketPushHandler] No WebSocket subscribers"),
        }
    }
}
