//! IoT 基础设施层 — CQRS 写侧实现
//!
//! 提供领域层 trait 的具体实现：
//! - `write_side`: 批量异步 DB 写入 (CQRS 写侧)
//! - `phone_vehicle_cache`: phone → vehicle_id 缓存

pub mod phone_vehicle_cache;
pub mod write_side;
