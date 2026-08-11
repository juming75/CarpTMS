//! IoT 事件处理器集合
//!
//! 每个处理器订阅 IotEventBus，消费特定类型的领域事件，
//! 执行对应的副作用（DB 写入、WebSocket 推送、指标收集等）。

pub mod alarm;
pub mod location_persist;
pub mod online_status;
pub mod websocket_push;
