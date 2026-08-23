//! / 基础设施层,包含外部依赖实现
//!
//! 基础设施层负责：
//! - 数据库访问（repositories）
//! - 事件总线（event_bus）
//! - 消息队列（messaging）
//! - 外部服务集成
//! - 系统监控（monitoring）

pub mod cache;
pub mod cache_warmup;
/// 指令超时重试引擎 — 接入 JT808 消息分发循环
pub mod command_retry;
/// 优雅关闭管理器 — SLA #8 信号处理 + 连接排空 + 状态持久化
pub mod graceful_shutdown;
pub mod database;
pub mod db;
pub mod event_bus;
pub mod geocoding;
pub mod gps_verifier;
pub mod message_router;
#[cfg(test)]
pub mod message_router_test;
pub mod messaging;
pub mod monitoring;
pub mod redis;
pub mod repositories;
pub mod self_heal;
pub mod slow_query_monitor;
pub mod transaction_wrapper;

// NATS 消息中间件桥接层 (为微服务拆分做准备)
pub mod nats_bridge;

// TDengine 时序数据库 (GPS 轨迹高性能存储)
pub mod tdengine;

// Prometheus Alertmanager 告警集成
pub mod alertmanager;

// IoT CQRS 持久化层 (读写分离 + phone→vehicle 缓存)
pub mod persistence;
