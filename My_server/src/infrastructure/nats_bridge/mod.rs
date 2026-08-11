//! NATS 消息中间件桥接层
//!
//! [PERF] 为微服务拆分做准备：将本地 IotEventBus 事件同步到 NATS，
//! 使未来拆分独立服务时只需切换消费者来源，无需修改业务代码。
//!
//! ## 架构
//! ```text
//! IotEventBus (tokio::broadcast)
//!     │
//!     ├──► Local handlers (OnlineStatus, LocationPersist, WS push...)
//!     │
//!     └──► NatsEventBridge ──► NATS Server
//!                               │
//!                               ├── iot.terminal.connected
//!                               ├── iot.location.received
//!                               ├── iot.alarm.triggered
//!                               └── ... (15 subjects)
//! ```
//!
//! ## 容错
//! - NATS 不可用时自动重连（指数退避）
//! - 本地事件不会因 NATS 故障而阻塞
//! - 可通过配置禁用 NATS 桥接

pub mod event_bridge;

pub use event_bridge::{NatsBridgeConfig, NatsEventBridge};
