//! Prometheus Alertmanager 集成
//!
//! [PERF] 将 CarpTMS 告警事件转发到 Prometheus Alertmanager，
//! 利用 Alertmanager 的分组、去重、路由和通知能力。
//!
//! ## 架构
//! ```text
//! IotDomainEvent::AlarmTriggered
//!     │
//!     ├──► AlarmHandler (本地持久化到 alarm_logs)
//!     │
//!     └──► AlertmanagerBridge ──► Prometheus Alertmanager
//!                                   │
//!                                   ├── Email 通知
//!                                   ├── Slack/钉钉 通知
//!                                   ├── PagerDuty 紧急通知
//!                                   └── Webhook 自定义通知
//! ```
//!
//! ## 配置
//! 通过环境变量控制：
//! - `ALERTMANAGER_URL`: Alertmanager 地址 (默认: http://localhost:9093)
//! - `ALERTMANAGER_ENABLED`: 是否启用 (默认: false)

use serde::Serialize;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tracing::{debug, error, info, warn};

/// Alertmanager 配置
#[derive(Debug, Clone)]
pub struct AlertmanagerConfig {
    /// Alertmanager API 地址
    pub url: String,
    /// 是否启用
    pub enabled: bool,
    /// 请求超时
    pub timeout: Duration,
    /// 默认标签 (附加到所有告警)
    pub default_labels: HashMap<String, String>,
}

impl Default for AlertmanagerConfig {
    fn default() -> Self {
        let mut default_labels = HashMap::new();
        default_labels.insert("source".to_string(), "carptms".to_string());
        default_labels.insert("service".to_string(), "iot-gateway".to_string());

        Self {
            url: "http://localhost:9093".to_string(),
            enabled: false,
            timeout: Duration::from_secs(5),
            default_labels,
        }
    }
}

/// Alertmanager 告警载荷
#[derive(Debug, Clone, Serialize)]
struct AlertmanagerAlert {
    /// 告警标签 (用于分组和路由)
    labels: HashMap<String, String>,
    /// 告警注解 (人类可读信息)
    annotations: HashMap<String, String>,
    /// 开始时间 (RFC3339)
    starts_at: String,
    /// 结束时间 (可选, RFC3339)
    #[serde(skip_serializing_if = "Option::is_none")]
    ends_at: Option<String>,
}

/// Alertmanager 客户端
///
/// 负责将 CarpTMS 告警事件转换为 Alertmanager 格式并发送。
pub struct AlertmanagerClient {
    config: AlertmanagerConfig,
    http_client: reqwest::Client,
}

impl AlertmanagerClient {
    /// 创建新的 Alertmanager 客户端
    pub fn new(config: AlertmanagerConfig) -> Self {
        let http_client = reqwest::Client::builder()
            .timeout(config.timeout)
            .build()
            .unwrap_or_default();

        Self {
            config,
            http_client,
        }
    }

    /// 从环境变量加载配置
    pub fn from_env() -> Self {
        let url = std::env::var("ALERTMANAGER_URL")
            .unwrap_or_else(|_| "http://localhost:9093".to_string());
        let enabled = std::env::var("ALERTMANAGER_ENABLED")
            .map(|v| v == "true" || v == "1")
            .unwrap_or(false);

        let config = AlertmanagerConfig {
            url,
            enabled,
            ..Default::default()
        };

        Self::new(config)
    }

    /// 发送 IoT 告警到 Alertmanager
    ///
    /// # Arguments
    /// * `phone` - 设备手机号
    /// * `alarm_flag` - 报警标志位
    /// * `latitude` - 纬度
    /// * `longitude` - 经度
    pub async fn send_iot_alarm(
        &self,
        phone: &str,
        alarm_flag: u32,
        latitude: f64,
        longitude: f64,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        if !self.config.enabled {
            debug!("[Alertmanager] Disabled, skipping alarm for {}", phone);
            return Ok(());
        }

        let mut labels = self.config.default_labels.clone();
        labels.insert("alertname".to_string(), "iot_device_alarm".to_string());
        labels.insert(
            "severity".to_string(),
            self.alarm_severity(alarm_flag).to_string(),
        );
        labels.insert("device_phone".to_string(), phone.to_string());
        labels.insert("alarm_flag".to_string(), format!("0x{:08X}", alarm_flag));

        let mut annotations = HashMap::new();
        annotations.insert("summary".to_string(), format!("IoT 设备报警: {}", phone));
        annotations.insert(
            "description".to_string(),
            format!(
                "设备 {} 触发报警，标志位: 0x{:08X}，位置: ({:.6}, {:.6})",
                phone, alarm_flag, latitude, longitude
            ),
        );
        annotations.insert(
            "location".to_string(),
            format!("{:.6},{:.6}", latitude, longitude),
        );

        let alert = AlertmanagerAlert {
            labels,
            annotations,
            starts_at: chrono::Utc::now().to_rfc3339(),
            ends_at: None,
        };

        self.send_alert(alert).await
    }

    /// 发送路径偏离告警
    pub async fn send_route_deviation(
        &self,
        phone: &str,
        vehicle_id: i32,
        distance_meters: f64,
        threshold_meters: f64,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        if !self.config.enabled {
            return Ok(());
        }

        let mut labels = self.config.default_labels.clone();
        labels.insert("alertname".to_string(), "route_deviation".to_string());
        labels.insert("severity".to_string(), "warning".to_string());
        labels.insert("device_phone".to_string(), phone.to_string());
        labels.insert("vehicle_id".to_string(), vehicle_id.to_string());

        let mut annotations = HashMap::new();
        annotations.insert("summary".to_string(), format!("车辆路径偏离: {}", phone));
        annotations.insert(
            "description".to_string(),
            format!(
                "车辆 {} (ID: {}) 偏离预设路径 {:.1}m，阈值: {:.1}m",
                phone, vehicle_id, distance_meters, threshold_meters
            ),
        );

        let alert = AlertmanagerAlert {
            labels,
            annotations,
            starts_at: chrono::Utc::now().to_rfc3339(),
            ends_at: None,
        };

        self.send_alert(alert).await
    }

    /// 发送设备离线告警
    pub async fn send_device_offline(
        &self,
        phone: &str,
        duration_secs: u64,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        if !self.config.enabled {
            return Ok(());
        }

        let mut labels = self.config.default_labels.clone();
        labels.insert("alertname".to_string(), "device_offline".to_string());
        labels.insert("severity".to_string(), "warning".to_string());
        labels.insert("device_phone".to_string(), phone.to_string());

        let mut annotations = HashMap::new();
        annotations.insert("summary".to_string(), format!("设备离线: {}", phone));
        annotations.insert(
            "description".to_string(),
            format!("设备 {} 已离线 {} 秒", phone, duration_secs),
        );

        let alert = AlertmanagerAlert {
            labels,
            annotations,
            starts_at: chrono::Utc::now().to_rfc3339(),
            ends_at: None,
        };

        self.send_alert(alert).await
    }

    /// 发送告警到 Alertmanager
    async fn send_alert(
        &self,
        alert: AlertmanagerAlert,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let url = format!("{}/api/v1/alerts", self.config.url);
        let alerts = vec![alert];

        match self.http_client.post(&url).json(&alerts).send().await {
            Ok(response) => {
                if response.status().is_success() {
                    info!("[Alertmanager] Alert sent successfully");
                    Ok(())
                } else {
                    let status = response.status();
                    let body = response.text().await.unwrap_or_default();
                    warn!("[Alertmanager] Failed to send alert: {} - {}", status, body);
                    Err(format!("Alertmanager returned {}: {}", status, body).into())
                }
            },
            Err(e) => {
                error!("[Alertmanager] Request failed: {}", e);
                Err(e.into())
            },
        }
    }

    /// 根据报警标志位确定严重级别
    fn alarm_severity(&self, alarm_flag: u32) -> &'static str {
        // 紧急报警位 (bit 0-3)
        if alarm_flag & 0x0000_000F != 0 {
            "critical"
        }
        // 重要报警位 (bit 4-7)
        else if alarm_flag & 0x0000_00F0 != 0 {
            "warning"
        }
        // 一般报警位
        else {
            "info"
        }
    }

    /// 检查 Alertmanager 是否可用
    pub async fn health_check(&self) -> bool {
        if !self.config.enabled {
            return false;
        }

        let url = format!("{}/api/v1/status", self.config.url);
        match self.http_client.get(&url).send().await {
            Ok(response) => response.status().is_success(),
            Err(_) => false,
        }
    }
}

/// 全局 Alertmanager 客户端实例
static GLOBAL_ALERTMANAGER: tokio::sync::OnceCell<Arc<AlertmanagerClient>> =
    tokio::sync::OnceCell::const_new();

/// 初始化全局 Alertmanager 客户端
pub async fn init_global_alertmanager() -> Arc<AlertmanagerClient> {
    GLOBAL_ALERTMANAGER
        .get_or_init(|| async {
            let client = AlertmanagerClient::from_env();
            if client.config.enabled {
                info!("[Alertmanager] Initialized with URL: {}", client.config.url);
            } else {
                info!("[Alertmanager] Disabled");
            }
            Arc::new(client)
        })
        .await
        .clone()
}

/// 获取全局 Alertmanager 客户端
pub fn global_alertmanager() -> Option<Arc<AlertmanagerClient>> {
    GLOBAL_ALERTMANAGER.get().cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_config() {
        let config = AlertmanagerConfig::default();
        assert!(!config.enabled);
        assert_eq!(config.url, "http://localhost:9093");
        assert!(config.default_labels.contains_key("source"));
    }

    #[test]
    fn test_alarm_severity() {
        let client = AlertmanagerClient::new(AlertmanagerConfig::default());

        assert_eq!(client.alarm_severity(0x0000_0001), "critical"); // 紧急报警
        assert_eq!(client.alarm_severity(0x0000_0010), "warning"); // 重要报警
        assert_eq!(client.alarm_severity(0x0000_0100), "info"); // 一般报警
        assert_eq!(client.alarm_severity(0x0000_0000), "info"); // 无报警
    }

    #[tokio::test]
    async fn test_disabled_client() {
        let client = AlertmanagerClient::new(AlertmanagerConfig::default());
        // 禁用时应该直接返回 Ok
        let result = client
            .send_iot_alarm("13800138000", 0x0001, 30.0, 120.0)
            .await;
        assert!(result.is_ok());
    }
}
