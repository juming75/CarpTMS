//! 服务角色与发现 trait
//!
//! 定义服务启动时的角色选择和基本能力。

use serde::{Deserialize, Serialize};

/// 服务角色 — 启动时通过环境变量 `SERVICE_ROLE` 选择
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ServiceRole {
    /// 单体模式 (默认, 兼容现有部署)
    Monolith,
    /// 设备接入服务
    DeviceGateway,
    /// 数据处理服务
    DataService,
    /// 视频服务
    VideoService,
}

impl ServiceRole {
    /// 从环境变量解析
    pub fn from_env() -> Self {
        match std::env::var("SERVICE_ROLE")
            .unwrap_or_default()
            .to_lowercase()
            .as_str()
        {
            "device-gateway" | "device_gateway" => Self::DeviceGateway,
            "data-service" | "data_service" => Self::DataService,
            "video-service" | "video_service" => Self::VideoService,
            _ => Self::Monolith,
        }
    }

    /// 是否为单体模式
    pub fn is_monolith(&self) -> bool {
        matches!(self, Self::Monolith)
    }

    /// 是否为微服务模式 (任意拆分服务)
    pub fn is_microservice(&self) -> bool {
        !self.is_monolith()
    }

    /// 服务默认 HTTP 端口
    pub fn default_http_port(&self) -> u16 {
        match self {
            Self::Monolith => 8082,
            Self::DeviceGateway => 8082,
            Self::DataService => 8083,
            Self::VideoService => 8084,
        }
    }

    /// 服务标识字符串
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Monolith => "carptms-monolith",
            Self::DeviceGateway => "carptms-device-gateway",
            Self::DataService => "carptms-data-service",
            Self::VideoService => "carptms-video-service",
        }
    }

    /// 需要启用的模块列表
    pub fn enabled_modules(&self) -> &[&str] {
        match self {
            Self::Monolith => &[
                "protocols",
                "device_connection",
                "devices",
                "sensors",
                "video",
                "websocket",
                "domain",
                "application",
                "dispatch",
                "truck_scale",
                "gps_history",
                "infrastructure",
            ],
            Self::DeviceGateway => &["protocols", "device_connection", "devices", "sensors"],
            Self::DataService => &[
                "domain",
                "application",
                "dispatch",
                "truck_scale",
                "gps_history",
                "infrastructure::repositories",
            ],
            Self::VideoService => &["video", "websocket"],
        }
    }
}

impl std::fmt::Display for ServiceRole {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

/// 服务实例信息 (用于服务发现)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceInstance {
    /// 服务角色
    pub role: ServiceRole,
    /// 实例 ID (hostname + pid)
    pub instance_id: String,
    /// HTTP API 地址
    pub http_addr: String,
    /// 启动时间
    pub started_at: chrono::DateTime<chrono::Utc>,
    /// 额外元数据
    pub metadata: std::collections::HashMap<String, String>,
}

impl ServiceInstance {
    /// 创建当前实例信息
    pub fn current(role: ServiceRole, http_port: u16) -> Self {
        let hostname = hostname::get()
            .map(|h| h.to_string_lossy().to_string())
            .unwrap_or_else(|_| "unknown".to_string());
        let pid = std::process::id();

        Self {
            role,
            instance_id: format!("{}-{}", hostname, pid),
            http_addr: format!("0.0.0.0:{}", http_port),
            started_at: chrono::Utc::now(),
            metadata: std::collections::HashMap::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_service_role_from_env() {
        // 默认应为 Monolith
        std::env::remove_var("SERVICE_ROLE");
        assert_eq!(ServiceRole::from_env(), ServiceRole::Monolith);
        assert!(ServiceRole::Monolith.is_monolith());
    }

    #[test]
    fn test_service_role_ports() {
        assert_eq!(ServiceRole::Monolith.default_http_port(), 8082);
        assert_eq!(ServiceRole::DataService.default_http_port(), 8083);
        assert_eq!(ServiceRole::VideoService.default_http_port(), 8084);
    }

    #[test]
    fn test_enabled_modules() {
        let modules = ServiceRole::DeviceGateway.enabled_modules();
        assert!(modules.contains(&"protocols"));
        assert!(modules.contains(&"device_connection"));
        assert!(!modules.contains(&"video"));
    }
}
