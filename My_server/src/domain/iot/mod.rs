//! IoT 设备协议领域层
//!
//! ## 架构定位
//! 位于 DDD 分层架构的核心，定义 JT808/JT1078 协议处理的纯业务逻辑。
//! 不依赖任何基础设施实现（DB/Redis/具体网络库），仅通过 trait 接口声明依赖。
//!
//! ## 模块结构
//! ```text
//! iot/
//! ├── events.rs      — 领域事件定义 (15 种 IotDomainEvent)
//! ├── traits.rs      — 层间接口 (LocationStore + PhoneVehicleResolver)
//! ├── models.rs      — 领域模型 (GpsLocation, OnlineStatus)
//! ├── validation.rs  — 输入校验 (手机号/坐标/速度/通道号)
//! └── bootstrap.rs   — CQRS 启动引导 (全局初始化 + 事件处理器)
//! ```

pub mod bootstrap; // CQRS 启动引导 (全局初始化 + 事件处理器)
pub mod events;
pub mod models;
pub mod online_status;
pub mod traits;
pub mod validation; // 输入校验 (安全性加固) // 统一在线状态判定服务 (ONLINE_THRESHOLD_SECS=60)
