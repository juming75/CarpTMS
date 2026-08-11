//! 载重标定参数计算服务
//!
//! 提供传感器标定、重量计算、标定表管理等功能
//!
//! 模块结构:
//! - types.rs: 数据类型定义（多项式系数、标定点、标定表等）
//! - math.rs: 多项式系数计算与重量计算函数
//! - service.rs: 标定服务主体（标定表管理、传感器系数计算）

pub mod math;
pub mod service;
pub mod types;

pub use math::*;
pub use service::WeightCalibrationService;
pub use types::*;
