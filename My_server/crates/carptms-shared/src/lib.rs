//! # CarpTMS Shared Types
//!
//! 服务间共享的类型定义，被 device-gateway、data-service、video-service 共同依赖。
//!
//! ## 模块结构
//!
//! - `events` — 服务间事件消息类型 (CloudEvents 兼容)
//! - `nats` — NATS subject 常量与路由键
//! - `protocol` — 协议层共享类型 (设备标识、位置数据)
//! - `service` — ServiceRole 枚举 + 服务发现 trait
//! - `errors` — 共享错误类型

pub mod errors;
pub mod events;
pub mod nats;
pub mod protocol;
pub mod service;

// Re-export 常用类型
pub use errors::SharedError;
pub use events::{IotEvent, IotEventType};
pub use nats::NatsSubjects;
pub use protocol::{DeviceId, GpsPoint};
pub use service::ServiceRole;
