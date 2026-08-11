//! / 领域实体层,定义核心业务实体

// 车辆实体
pub mod vehicle;

// 用户实体
pub mod user;

// 角色实体
// pub mod role;

// 设备实体
pub mod device;

// 称重数据实体
pub mod weighing_data;

// 订单实体
pub mod order;

// 载重标定实体
pub mod calibration;

// 位置相关实体
pub mod location;

// 财务相关实体
pub mod finance;

// 物流轨迹实体
// pub mod logistics_track;

// 车组实体
pub mod vehicle_group;

// 司机实体
pub mod driver;

// 部门实体
pub mod department;

// 组织单位实体
pub mod organization;

// 统计实体
pub mod statistic;
pub mod statistics;

// 认证实体
pub mod auth;

// OpenAPI 平台实体
pub mod openapi_platform;

// 审计日志实体
pub mod audit_log;

// 补充实体（从 models.rs 迁移）
pub mod extras;

// 车辆终端关联实体（一车多终端）
pub mod vehicle_terminal;
