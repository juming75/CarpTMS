//! 车辆仓库接口定义（统一接口）
//!
//! 已统一为使用领域用例层的接口定义，删除了重复的 CQRS 层接口。
//! 使用 `crate::domain::use_cases::vehicle::repository::VehicleRepository` 作为标准接口。

pub use crate::domain::use_cases::vehicle::repository::VehicleRepository;
