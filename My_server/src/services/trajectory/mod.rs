//! / 轨迹服务模块
// 提供历史轨迹查询和回放功能

pub mod exporter;
pub mod parking_detector;
pub mod service;
pub mod trajectory_simplifier;

pub use exporter::{ExportFormat, TrajectoryExporter};
pub use parking_detector::{ParkingDetector, ParkingRecord};
pub use service::{TrajectoryQueryParams, TrajectoryService, TrajectoryType};
pub use trajectory_simplifier::{SimplificationMethod, TrajectorySimplifier};
