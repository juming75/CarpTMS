//! TDengine 时序数据库集成
//!
//! [PERF] 用于 GPS 轨迹高性能存储，替代 PostgreSQL 的单车单日表方案。
//! TDengine 专为时序数据优化，支持：
//! - 高写入吞吐（百万级 GPS 点/天）
//! - 高效时间范围查询
//! - 自动数据分区和压缩
//! - 内置数据保留策略
//!
//! ## 架构
//! ```text
//! GPS Location → WriteSide → GpsTrajectoryStore (trait)
//!                                   │
//!                     ┌─────────────┴─────────────┐
//!                     ▼                           ▼
//!              PostgresStore              TDengineStore
//!           (gps_hist_* 表)          (gps_trajectory 超级表)
//! ```
//!
//! ## 配置
//! 通过环境变量 `GPS_STORE_BACKEND` 控制：
//! - `postgres` (默认): 使用 PostgreSQL 单车单日表
//! - `tdengine`: 使用 TDengine 时序数据库

pub mod client;
pub mod gps_store;

pub use client::TDengineClient;
pub use gps_store::{GpsTrajectoryStore, TDengineGpsStore};
