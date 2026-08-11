//! 服务间事件消息类型 (CloudEvents 兼容)
//!
//! 所有跨服务通信的事件都使用统一的信封格式。

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// 事件信封 — CloudEvents v1.0 兼容格式
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventEnvelope {
    /// CloudEvents spec version
    pub specversion: String,
    /// 事件类型 (如 "carptms.device.connected")
    pub r#type: String,
    /// 事件来源服务
    pub source: String,
    /// 事件唯一 ID
    pub id: String,
    /// 事件时间
    pub time: DateTime<Utc>,
    /// 数据载荷
    pub data: serde_json::Value,
    /// 可选: 关联 trace_id (全链路追踪)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trace_id: Option<String>,
}

impl EventEnvelope {
    /// 创建新的事件信封
    pub fn new(event_type: &str, source: &str, data: serde_json::Value) -> Self {
        Self {
            specversion: "1.0".to_string(),
            r#type: event_type.to_string(),
            source: source.to_string(),
            id: Uuid::new_v4().to_string(),
            time: Utc::now(),
            data,
            trace_id: None,
        }
    }

    /// 附加 trace_id
    pub fn with_trace_id(mut self, trace_id: String) -> Self {
        self.trace_id = Some(trace_id);
        self
    }
}

/// IoT 事件类型枚举
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IotEventType {
    // 设备生命周期
    DeviceConnected,
    DeviceDisconnected,
    DeviceAuthenticated,
    DeviceHeartbeat,

    // 位置与数据
    DeviceLocation,
    DeviceAlarm,
    DeviceRawData,

    // 指令
    CommandSend,
    CommandResult,

    // 视频
    VideoStreamStart,
    VideoStreamStop,
    VideoRecordingComplete,

    // 业务
    DispatchCreated,
    DispatchUpdated,
    AlarmAcknowledged,
}

impl IotEventType {
    /// 转换为 NATS subject 后缀
    pub fn as_subject(&self) -> &'static str {
        match self {
            Self::DeviceConnected => "device.connected",
            Self::DeviceDisconnected => "device.disconnected",
            Self::DeviceAuthenticated => "device.authenticated",
            Self::DeviceHeartbeat => "device.heartbeat",
            Self::DeviceLocation => "device.location",
            Self::DeviceAlarm => "device.alarm",
            Self::DeviceRawData => "device.raw_data",
            Self::CommandSend => "command.send",
            Self::CommandResult => "command.result",
            Self::VideoStreamStart => "video.stream.started",
            Self::VideoStreamStop => "video.stream.stopped",
            Self::VideoRecordingComplete => "video.recording.complete",
            Self::DispatchCreated => "dispatch.created",
            Self::DispatchUpdated => "dispatch.updated",
            Self::AlarmAcknowledged => "alarm.acknowledged",
        }
    }

    /// 从 NATS subject 解析事件类型
    pub fn from_subject(subject: &str) -> Option<Self> {
        match subject {
            "device.connected" => Some(Self::DeviceConnected),
            "device.disconnected" => Some(Self::DeviceDisconnected),
            "device.authenticated" => Some(Self::DeviceAuthenticated),
            "device.heartbeat" => Some(Self::DeviceHeartbeat),
            "device.location" => Some(Self::DeviceLocation),
            "device.alarm" => Some(Self::DeviceAlarm),
            "device.raw_data" => Some(Self::DeviceRawData),
            "command.send" => Some(Self::CommandSend),
            "command.result" => Some(Self::CommandResult),
            "video.stream.started" => Some(Self::VideoStreamStart),
            "video.stream.stopped" => Some(Self::VideoStreamStop),
            "video.recording.complete" => Some(Self::VideoRecordingComplete),
            "dispatch.created" => Some(Self::DispatchCreated),
            "dispatch.updated" => Some(Self::DispatchUpdated),
            "alarm.acknowledged" => Some(Self::AlarmAcknowledged),
            _ => None,
        }
    }
}

/// IoT 事件 — 统一事件数据
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IotEvent {
    /// 事件类型
    pub event_type: IotEventType,
    /// 设备标识 (手机号/终端ID)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_id: Option<String>,
    /// 事件数据
    pub payload: serde_json::Value,
    /// 事件时间
    pub timestamp: DateTime<Utc>,
    /// 来源服务
    pub source: String,
}

impl IotEvent {
    /// 创建新的 IoT 事件
    pub fn new(event_type: IotEventType, source: &str, payload: serde_json::Value) -> Self {
        Self {
            event_type,
            device_id: None,
            payload,
            timestamp: Utc::now(),
            source: source.to_string(),
        }
    }

    /// 附加设备标识
    pub fn with_device_id(mut self, device_id: String) -> Self {
        self.device_id = Some(device_id);
        self
    }

    /// 转换为 EventEnvelope
    pub fn into_envelope(self) -> EventEnvelope {
        let data = serde_json::to_value(&self).unwrap_or_default();
        EventEnvelope::new(self.event_type.as_subject(), &self.source, data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_event_type_roundtrip() {
        let event_type = IotEventType::DeviceConnected;
        let subject = event_type.as_subject();
        assert_eq!(subject, "device.connected");
        let parsed = IotEventType::from_subject(subject).unwrap();
        assert_eq!(parsed, event_type);
    }

    #[test]
    fn test_event_envelope_creation() {
        let event = IotEvent::new(
            IotEventType::DeviceLocation,
            "device-gateway",
            serde_json::json!({"lat": 30.0, "lng": 120.0}),
        )
        .with_device_id("浙GA1234".to_string());

        let envelope = event.into_envelope();
        assert_eq!(envelope.r#type, "device.location");
        assert_eq!(envelope.source, "device-gateway");
        assert_eq!(envelope.specversion, "1.0");
    }
}
