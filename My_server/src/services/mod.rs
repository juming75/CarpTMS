pub mod alarm;
/// 离线终端 JT808 指令缓冲 — SLA #8 终端重连补偿
pub mod command_buffer;
pub mod connection_snapshot;
pub mod platform_integration;
pub mod reconnection;
pub mod route_deviation;
pub mod sensor;
/// 流状态持久化 — SLA #8 重启后恢复视频流上下文
pub mod state_persistence;
pub mod trajectory;
pub mod weight_calibration;
pub mod weight_calibration_service;
