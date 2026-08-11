//! 系统管理域路由
//!
//! 仪表盘、统计、监控、审计、报警、服务控制、系统监控、Feature Flags 等。

pub mod alerts;
pub mod api_version; // Phase4-A3: API 版本发现
pub mod audit;
pub mod dashboard;
pub mod dynamic_rate_config;
pub mod feature_flags;
pub mod monitoring;
pub mod services;
pub mod settings;
pub mod sli_status;
pub mod statistics;
pub mod system_monitor; // Phase4-C4: SLI/SLO 状态端点

use actix_web::web;

/// 配置系统域所有路由（在认证 scope 内调用）
pub fn configure_system_routes(cfg: &mut web::ServiceConfig) {
    cfg.configure(alerts::configure_alert_routes)
        .configure(statistics::configure_statistics_routes)
        .configure(dashboard::configure_dashboard_routes)
        .configure(services::configure_services_control_routes)
        .configure(system_monitor::configure_system_monitor_routes)
        .configure(feature_flags::configure_routes)
        .configure(dynamic_rate_config::configure_dynamic_config_routes)
        .configure(settings::configure_settings_routes);
}
