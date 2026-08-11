//! 向后兼容重导出模块
//!
//! 此模块的所有类型和函数已迁移至 `weight_calibration` 子模块。
//! 保留此文件以确保现有引用 `crate::services::weight_calibration_service::*` 继续有效。

pub use super::weight_calibration::*;
