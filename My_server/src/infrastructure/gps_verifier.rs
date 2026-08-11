//! P1: GPS 数据验证服务（坐标转换 + 时间同步）
//!
//! 接入主流程：后台定期验证设备上报的 GPS 数据质量。

use std::sync::Arc;
use tokio::sync::RwLock;

use crate::platform::data_sync_verification::wgs84_to_gcj02;
use crate::platform::data_sync_verification::{DataSyncManager, GpsPosition};

/// 后台 GPS 验证服务
pub struct GpsVerificationService {
    manager: Arc<RwLock<DataSyncManager>>,
}

impl Default for GpsVerificationService {
    fn default() -> Self {
        Self::new()
    }
}

impl GpsVerificationService {
    pub fn new() -> Self {
        Self {
            manager: Arc::new(RwLock::new(DataSyncManager::new())),
        }
    }

    /// 验证设备上报的 GPS 数据（供 JT808/MQTT 等协议层调用）
    pub async fn verify_position(&self, terminal_no: &str, lng: f64, lat: f64, seq: u32) -> String {
        let pos = GpsPosition {
            longitude: lng,
            latitude: lat,
            altitude: None,
            speed: None,
            heading: None,
            timestamp: chrono::Utc::now(),
        };

        // 坐标转换验证
        let (gcj_lng, gcj_lat) = wgs84_to_gcj02(lng, lat);
        let deviation_m = ((gcj_lng - lng).powi(2) + (gcj_lat - lat).powi(2)).sqrt() * 111_000.0;

        let mgr = self.manager.read().await;
        let result = mgr.verify_sync_status(terminal_no, &pos, seq).await;

        format!(
            "device={} sync_status={:?} time_ok={} coord_deviation={:.1}m seq_continuous={}",
            terminal_no,
            result.sync_status,
            result.time_deviation_ms.unwrap_or(0) < 5000,
            deviation_m,
            result.sequence_continuous
        )
    }

    /// 获取验证器引用（供 JT808 handler 调用）
    pub fn manager(&self) -> Arc<RwLock<DataSyncManager>> {
        self.manager.clone()
    }
}
