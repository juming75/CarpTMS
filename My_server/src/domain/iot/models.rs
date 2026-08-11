//! IoT 领域模型 — 值对象与实体
//!
//! 这些类型在领域层内部使用，不依赖任何外部 crate 的具体实现。

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

// ============================================================
// GPS 位置值对象
// ============================================================

/// GPS 位置 — 不可变值对象
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GpsLocation {
    pub latitude: f64,
    pub longitude: f64,
    pub speed: f64,
    pub direction: f64,
    pub altitude: f64,
    pub alarm_flag: u32,
    pub status: u32,
    pub timestamp: DateTime<Utc>,
}

impl GpsLocation {
    /// 坐标有效性校验 (中国境内)
    pub fn is_valid(&self) -> bool {
        let lat = self.latitude;
        let lng = self.longitude;
        !(lat == 0.0 && lng == 0.0)
            && lat >= -90.0 && lat <= 90.0
            && lng >= -180.0 && lng <= 180.0
            && lat >= 18.0 && lat <= 54.0   // 中国纬度范围
            && lng >= 73.0 && lng <= 136.0 // 中国经度范围
    }
}

// ============================================================
// 在线状态
// ============================================================

/// 设备在线状态
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OnlineStatus {
    Online,
    Offline,
    Stopped,
}

impl std::fmt::Display for OnlineStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Online => write!(f, "online"),
            Self::Offline => write!(f, "offline"),
            Self::Stopped => write!(f, "stopped"),
        }
    }
}
