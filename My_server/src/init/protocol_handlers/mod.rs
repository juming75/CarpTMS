//! 协议处理器模块 — 从 finalize.rs 拆分出来的各协议栈实现
//!
//! Phase 1: 协议处理器迁移
//! - mqtt.rs: MQTT Broker + 设备认证 + 消息路由 + 位置持久化
//! - gb28181.rs: GB28181 SIP + RTP 媒体流服务器
//! - jt808.rs: JT808 GPS 网关 + 帧解析 + 位置持久化
//! - lorawan.rs: LoRaWAN 网关
//!
//! 注: JT1078 视频流服务器已迁移至 `video::jt1078::server`

pub mod gb28181;
pub mod jt808;
pub mod lorawan;
pub mod mqtt;
