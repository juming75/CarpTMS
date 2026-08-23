//! 运输管理域路由
//!
//! 车辆、司机、车组、GPS、轨迹、位置等运输相关路由。

pub mod drivers;
pub mod gps;
pub mod locations;
pub mod schedules;
pub mod tracking;
pub mod vehicle_groups;
pub mod vehicles;

use actix_web::web;

/// 配置运输域所有路由（在认证 scope 内调用）
pub fn configure_transportation_routes(cfg: &mut web::ServiceConfig) {
    cfg.configure(vehicles::configure_vehicle_routes)
        .configure(vehicle_groups::configure_vehicle_group_routes)
        .configure(drivers::configure_driver_routes)
        // 位置域路由：configure_location_routes 内部已包含 /location scope
        // 注册后路径为 /api/location/fences 等
        .configure(locations::configure_location_routes)
        // 排班管理（前端 Scheduling.vue 契约）
        .configure(schedules::configure_schedule_routes);
}
