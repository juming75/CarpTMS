//! JT1078 视频协议完整实现
//!
//! 整合了原先散布在多个位置的 JT1078 相关代码：
//! - `stream` — 流处理器（协议解析 + 分包重组 + RTP 转换）
//! - `commands` — HTTP API（音视频请求 / 拍照 / 资源查询等命令下发）
//! - `device` — 设备注册与管理
//! - `server` — TCP/UDP 视频端口服务器启动
//!
//! 纯协议定义（帧头/帧结构/加密/命令枚举）保留在 `protocols/jt1078.rs`。

/// HTTP 命令 API — 音视频请求 / 拍照 / 资源查询
pub mod commands;
/// 设备注册与管理
pub mod device;
/// TCP/UDP 视频端口服务器
pub(crate) mod server;
/// 流处理器 — 协议解析 + 分包重组 + RTP
pub mod stream;

// Re-export 公共 API，保持向后兼容
pub use commands::{
    check_server_host_on_startup, configure_jt1078_command_routes, get_server_ip_public,
};
pub(crate) use server::start_jt1078_video_server;
pub use stream::Jt1078StreamHandler;
