//! 设备管理域路由
//!
//! 设备、事件、JT808 指令等设备管理相关路由。

pub mod devices;
pub mod events;
pub mod jt808_command;

use actix_web::web;

/// 配置设备域所有路由（在认证 scope 内调用）
pub fn configure_device_routes(cfg: &mut web::ServiceConfig) {
    cfg.configure(devices::configure_devices_routes)
        .configure(events::configure_events_routes)
        .configure(jt808_command::configure_jt808_command_routes);
}
