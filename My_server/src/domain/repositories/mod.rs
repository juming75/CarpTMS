//! 领域层仓库接口定义
//!
//! 注意：此模块仅导出 trait 接口，具体实现位于 `crate::infrastructure::repositories::*`
//! PgVehicleRepository 等具体类型请从 infrastructure 层直接导入
//! Phase 4.1: SqlxSyncRepository 移至 infrastructure/repositories

pub mod sync;
pub mod vehicle_repository;

pub use crate::infrastructure::repositories::SqlxSyncRepository;
pub use sync::SyncRepository;
pub use vehicle_repository::VehicleRepository;
