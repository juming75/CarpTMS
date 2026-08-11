//! 中心服务配置模块
//!
//! 仅保留配置结构体定义（CentralConfig, MonitorConfig, AlertThresholds 等）。
//! 原 actix Actor 消息类型（RegisterDevice, DeviceData 等）和
//! CentralService/DeviceManager/ProtocolManager/DataManager 已作为死代码移除。
//! 设备管理功能由 domain/iot 的 EventBus + WriteSide 替代。

pub mod config;
