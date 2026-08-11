//! / 基础设施层仓库实现
//! Phase 4.1: sqlx 相关仓储从 domain 迁移至此

pub mod audit_log_repository;
pub mod auth_repository;
pub mod calibration_repository;
pub mod department_repository;
pub mod device_repository;
pub mod driver_repository;
pub mod event_sourced_repositories;
pub mod finance_repository;
pub mod helpers;
pub mod location_repository;
pub mod openapi_platform_repository;
pub mod order_repository;
pub mod organization_repository;
pub mod sqlx_sync_repository;
pub mod statistic_repository;
pub mod statistics_repository;
pub mod user_repository;
pub mod vehicle_event_sourced_repository;
pub mod vehicle_group_repository;
pub mod vehicle_repository;
pub mod weighing_data_repository;

pub use event_sourced_repositories::{
    EventSourcedDeviceRepository, EventSourcedOrderRepository, EventSourcedUserRepository,
};
pub use sqlx_sync_repository::SqlxSyncRepository;
pub use vehicle_event_sourced_repository::EventSourcedVehicleRepository;
