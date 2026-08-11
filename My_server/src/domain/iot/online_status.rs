//! 统一在线状态判定服务
//!
//! 消除原先散布在 dashboard / vehicles / video / bff / statistics 等 5+ 处的
//! 独立在线状态判定逻辑，提供单一真实来源。
//!
//! ## 判定策略
//! 综合三个信号源，任一为"在线"即判定在线（OR 策略）：
//! 1. **DCM 连接状态** — TCP 连接是否存活（最实时）
//! 2. **GPS 心跳** — `last_gps_time` 距当前不超过阈值（60 秒）
//! 3. **DB 记录** — `vehicle_locations.update_time` 距当前不超过阈值
//!
//! ## 统一阈值
//! `ONLINE_THRESHOLD_SECS = 60`（与原始 dashboard/vehicles 一致）
//! 原先 bff/services.rs 使用 180 秒是 bug，统一后修正。

use chrono::{DateTime, NaiveDateTime, Utc};

/// 在线判定阈值（秒）
pub const ONLINE_THRESHOLD_SECS: i64 = 60;

/// 统一在线状态服务
///
/// 无状态，所有方法均为纯函数（除 DCM 查询外），可直接构造无需 DI。
pub struct OnlineStatusService;

impl OnlineStatusService {
    pub fn new() -> Self {
        Self
    }

    /// 综合判定：是否在线
    ///
    /// 三个信号源任一为 true 即返回 true：
    /// - `dcm_connected`: TCP 连接存活（来自 DeviceConnectionManager）
    /// - `gps_fresh`: GPS 心跳新鲜（`last_gps_time` 或 `vehicle_locations.update_time`）
    #[inline]
    pub fn is_online(&self, dcm_connected: bool, last_gps_time: Option<NaiveDateTime>) -> bool {
        dcm_connected || self.is_gps_fresh(last_gps_time)
    }

    /// 纯 GPS 心跳判定
    ///
    /// `last_gps_time` 距当前不超过 `ONLINE_THRESHOLD_SECS` 即视为在线。
    #[inline]
    pub fn is_gps_fresh(&self, last_gps_time: Option<NaiveDateTime>) -> bool {
        match last_gps_time {
            Some(t) => {
                let elapsed = Utc::now().naive_utc() - t;
                elapsed.num_seconds() < ONLINE_THRESHOLD_SECS
            },
            None => false,
        }
    }

    /// 纯 GPS 心跳判定（DateTime<Utc> 版本）
    #[inline]
    pub fn is_gps_fresh_utc(&self, last_gps_time: Option<DateTime<Utc>>) -> bool {
        match last_gps_time {
            Some(t) => {
                let elapsed = Utc::now() - t;
                elapsed.num_seconds() < ONLINE_THRESHOLD_SECS
            },
            None => false,
        }
    }

    /// DCM 连接判定（便捷方法，直接查询全局单例）
    #[inline]
    pub fn is_connected(&self, terminal_no: &str) -> bool {
        crate::device_connection::DeviceConnectionManager::global().is_connected(terminal_no)
    }

    /// 综合判定（便捷方法，自动查询 DCM）
    ///
    /// 传入 `terminal_no` 和 `last_gps_time`，自动查询 DCM 连接状态并综合判定。
    pub fn is_online_by_terminal(
        &self,
        terminal_no: &str,
        last_gps_time: Option<NaiveDateTime>,
    ) -> bool {
        let dcm_connected = self.is_connected(terminal_no);
        self.is_online(dcm_connected, last_gps_time)
    }

    /// 将在线状态映射为运营状态字符串
    ///
    /// - 在线 + 速度 > 0.5 → "行驶" / "moving"
    /// - 在线 + 速度 ≤ 0.5 → "停车" / "stopped"
    /// - 离线 → "离线" / "offline"
    pub fn operational_status(&self, is_online: bool, speed: f64) -> &'static str {
        if is_online {
            if speed > 0.5 {
                "moving"
            } else {
                "stopped"
            }
        } else {
            "offline"
        }
    }
}

impl Default for OnlineStatusService {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    #[test]
    fn test_gps_fresh_within_threshold() {
        let svc = OnlineStatusService::new();
        let recent = Utc::now().naive_utc() - Duration::seconds(30);
        assert!(svc.is_gps_fresh(Some(recent)));
    }

    #[test]
    fn test_gps_stale_beyond_threshold() {
        let svc = OnlineStatusService::new();
        let old = Utc::now().naive_utc() - Duration::seconds(120);
        assert!(!svc.is_gps_fresh(Some(old)));
    }

    #[test]
    fn test_gps_none_is_offline() {
        let svc = OnlineStatusService::new();
        assert!(!svc.is_gps_fresh(None));
    }

    #[test]
    fn test_dcm_connected_overrides_stale_gps() {
        let svc = OnlineStatusService::new();
        let old = Utc::now().naive_utc() - Duration::seconds(120);
        // DCM 连接中，即使 GPS 过期也应判定在线
        assert!(svc.is_online(true, Some(old)));
    }

    #[test]
    fn test_both_offline() {
        let svc = OnlineStatusService::new();
        let old = Utc::now().naive_utc() - Duration::seconds(120);
        assert!(!svc.is_online(false, Some(old)));
    }

    #[test]
    fn test_operational_status_moving() {
        let svc = OnlineStatusService::new();
        assert_eq!(svc.operational_status(true, 30.0), "moving");
    }

    #[test]
    fn test_operational_status_stopped() {
        let svc = OnlineStatusService::new();
        assert_eq!(svc.operational_status(true, 0.0), "stopped");
    }

    #[test]
    fn test_operational_status_offline() {
        let svc = OnlineStatusService::new();
        assert_eq!(svc.operational_status(false, 0.0), "offline");
    }
}
