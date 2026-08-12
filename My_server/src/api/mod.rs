pub mod alarms;
pub mod cache;
pub mod sensors;
pub mod trajectory;

use actix_web::web;

/// 配置 API 层域路由（报警/缓存/传感器/轨迹）
///
/// 挂载于 /api 与 /api/v1 scope 内（带 JWT 认证），内部使用相对路径。
pub fn configure_api_routes(cfg: &mut web::ServiceConfig) {
    cfg.configure(alarms::configure_alarm_routes)
        .configure(cache::configure_cache_routes)
        .configure(sensors::configure_sensor_routes)
        .configure(trajectory::configure_trajectory_routes);
}
