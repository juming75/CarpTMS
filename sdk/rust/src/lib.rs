//! CarpTMS Rust SDK
//!
//! 封装与 CarpTMS 后端 REST API 的交互，提供车辆管理、实时位置、
//! 视频流、JT808 指令下发与历史轨迹查询等能力。
//!
//! # 示例
//! ```no_run
//! use carptms_sdk::CarpTmsClient;
//!
//! # async fn run() -> carptms_sdk::Result<()> {
//! let client = CarpTmsClient::new("http://115.231.221.70:8082");
//! client.login("admin", "password").await?;
//! let vehicles = client.get_vehicles(1, 20).await?;
//! println!("车辆数: {}", vehicles.len());
//! # Ok(())
//! # }
//! ```

pub mod client;
pub mod error;
pub mod types;

#[cfg(feature = "realtime")]
pub mod realtime;

pub use client::CarpTmsClient;
pub use error::{CarpTmsError, Result};
pub use types::*;
