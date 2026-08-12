//! # CarpTMS Server Library
//!
//! Transportation Management System (TMS) 核心库
//!
//! ## 模块组织结构（按限界上下文分组）
//!
//! ```
//! lib.rs
//! ├── 启动与配置层
//! │   ├── config          — 配置管理（统一/架构/密钥/热重载）
//! │   ├── config_center   — 配置中心
//! │   ├── init            — 初始化流程 + ServiceContainer
//! │   ├── bootstrap       — 启动引导
//! │   └── feature_flags   — 特性开关
//! │
//! ├── 平台基础设施层
//! │   ├── platform        — 平台服务（服务总线/缓存/安全/协议）
//! │   ├── database        — 数据库迁移
//! │   ├── redis           — Redis 连接
//! │   ├── cache           — 缓存策略
//! │   ├── di              — 依赖注入
//! │   └── sync            — 数据同步
//! │
//! ├── 核心业务域
//! │   ├── domain          — 领域模型（实体/聚合/仓库接口）
//! │   ├── application     — 应用服务（命令/查询/DTO）
//! │   └── infrastructure  — 基础设施（仓库实现/事件总线/自愈）
//! │
//! ├── 运输管理域
//! │   ├── dispatch        — 统一调度
//! │   ├── truck_scale     — 地磅称重
//! │   └── map_service     — 地图服务
//! │
//! ├── IoT 设备域
//! │   ├── devices         — 设备管理
//! │   ├── protocols       — 协议栈（JT808/JT1078/GB28181）
//! │   ├── device_connection  — 设备连接管理
//! │   └── sensors         — 传感器（目录）
//! │
//! ├── 视频域
//! │   └── video           — 视频服务（RTMP/HLS/FLV/GB28181）
//! │
//! ├── 监控与运维域
//! │   ├── metrics         — Prometheus 指标
//! │   ├── telemetry       — OpenTelemetry 追踪
//! │   ├── tracing         — 日志追踪
//! │   ├── logging         — 日志管理
//! │   ├── health          — 健康检查
//! │   ├── alert           — 告警服务
//! │   ├── performance     — 性能监控
//! │   └── monitoring      — 智能架构切换监控
//! │
//! ├── 安全域
//! │   ├── security        — 安全模块
//! │   └── middleware       — 中间件（限流/认证/审计）
//! │
//! ├── 部署与高可用域
//! │   ├── disaster_recovery — 灾备恢复
//! │   ├── deployment        — 蓝绿部署
//! │   ├── load_balancing    — 负载均衡
//! │   ├── service_discovery — 服务发现
//! │   ├── microservices     — 微服务定义
//! │   └── central           — 中心配置
//! │
//! ├── 集成域
//! │   ├── gateway         — API 网关
//! │   ├── bff             — 前端后端 (BFF) 层
//! │
//! ├── 公共模块
//! │   ├── errors          — 统一错误类型
//! │   ├── events          — 领域事件
//! │   ├── models          — 共享数据模型
//! │   ├── schemas         — 验证模式
//! │   ├── utils           — 工具函数
//! │   └── services        — 通用服务
//! │
//! └── 特性模块
//!     ├── ai              — AI 推理 (feature = "ai")
//!     ├── ml              — 机器学习
//!     └── blockchain      — 区块链存证（目录）
//! ```

// ============================================================
// 启动与配置层
// ============================================================
pub mod bootstrap;
pub mod config;
pub mod config_center;
pub mod feature_flags;
pub mod init;

// ============================================================
// 平台基础设施层
// ============================================================
pub mod background;
pub mod cache;
pub mod database;
pub mod di;
pub mod platform;
pub mod redis;
pub mod sync;
// [v2 架构归档] message_queue/ 已移除 → infrastructure/messaging/ 提供完整替代实现
//   详见 docs/ARCHITECTURE_DECISIONS.md ADR-013
//   - message_queue::MessageQueue → infrastructure::messaging::MessageQueue (泛型 send<M: Message>)
//   - message_queue::EventPublisher → events::EventBus
//   - message_queue::EventConsumer → events::EventBus
//   - 原模块仅含 trait 定义无实现，无外部调用者

// ============================================================
// DDD 基础抽象层 → 已整合至 domain::ddd（原 shared/ 模块完全未使用，已移除）
// ============================================================

// ============================================================
// 核心业务域 (DDD)
// ============================================================
pub mod application;
pub mod domain;
pub mod infrastructure;

// ============================================================
// 运输管理域
// ============================================================
pub mod dispatch;
pub mod map_service;
pub mod truck_scale;

// ============================================================
// IoT 设备域
// ============================================================
pub mod device_connection;
pub mod devices;
pub mod edge;
pub mod gps;
pub mod gps_history;
pub mod protocols;
pub mod sensors;

// ============================================================
// 视频域
// ============================================================
pub mod video;
pub mod websocket;

// ============================================================
// 监控与运维域
// ============================================================
// [v2 架构重组] alert/logging/metrics/telemetry/tracing 已整合至 monitoring/ 目录
// 以下 re-export 保持向后兼容，推荐使用 crate::monitoring::xxx 路径
pub mod monitoring;
pub use monitoring::{alert, logging, metrics, telemetry, tracing};
pub mod health;
pub mod performance;

// ============================================================
// 安全域
// ============================================================
pub mod middleware;
pub mod security;

// ============================================================
// 多租户数据隔离 (Phase 8.9)
// ============================================================
pub mod tenant;

// ============================================================
// 部署与高可用域
// ============================================================
pub mod central;
#[cfg(feature = "simulated")]
pub mod deployment;
#[cfg(feature = "simulated")]
pub mod disaster_recovery;
pub mod load_balancing;
pub mod microservices;

// ============================================================
// 集成域
// ============================================================
pub mod bff;
pub mod gateway;

// ============================================================
// 公共模块
// ============================================================
pub mod api;
pub mod docs;
pub mod errors;
pub mod events;
pub mod models;
pub mod schemas;
pub mod services;
pub mod utils;

// ============================================================
// 特性模块 (Feature-gated)
// ============================================================
#[cfg(feature = "ai")]
pub mod ai;
#[cfg(feature = "simulated")]
pub mod blockchain;
pub mod ml;

// ============================================================
// 路由层 (单独一组，因为依赖所有上层模块)
// ============================================================
pub mod routes;

// ============================================================
// 应用入口辅助
// ============================================================
// [已迁移] pub mod app; → config/cors.rs（app/ vs application/ 命名现已统一）
