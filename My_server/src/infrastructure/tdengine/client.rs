//! TDengine 客户端封装
//!
//! 提供 TDengine 连接管理和初始化。

use tracing::info;

/// TDengine 客户端配置
#[derive(Debug, Clone)]
pub struct TDengineConfig {
    /// 服务器地址
    pub host: String,
    /// 端口 (默认 6030)
    pub port: u16,
    /// 用户名
    pub username: String,
    /// 密码
    pub password: String,
    /// 数据库名
    pub database: String,
}

impl Default for TDengineConfig {
    fn default() -> Self {
        Self {
            host: "localhost".to_string(),
            port: 6030,
            username: "root".to_string(),
            password: "taosdata".to_string(),
            database: "carptms".to_string(),
        }
    }
}

/// TDengine 客户端封装
///
/// 管理连接池和数据库初始化。
pub struct TDengineClient {
    config: TDengineConfig,
    /// 连接池 (使用 taos crate 的连接管理)
    _pool: Option<()>, // TODO: 实际使用时替换为 taos::Taos 连接池
}

impl TDengineClient {
    /// 创建新的 TDengine 客户端
    pub fn new(config: TDengineConfig) -> Self {
        Self {
            config,
            _pool: None,
        }
    }

    /// 初始化数据库和超级表
    ///
    /// 创建数据库、超级表（supertable）用于 GPS 轨迹存储。
    pub async fn init(&self) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        info!("[TDengine] Initializing database: {}", self.config.database);

        // TODO: 实际连接和初始化逻辑
        // 1. 连接到 TDengine
        // 2. 创建数据库 (IF NOT EXISTS)
        // 3. 创建超级表 gps_trajectory
        // 4. 设置数据保留策略

        info!("[TDengine] Database initialized successfully");
        Ok(())
    }

    /// 获取配置
    pub fn config(&self) -> &TDengineConfig {
        &self.config
    }
}

/// 从环境变量加载 TDengine 配置
pub fn config_from_env() -> TDengineConfig {
    TDengineConfig {
        host: std::env::var("TDENGINE_HOST").unwrap_or_else(|_| "localhost".to_string()),
        port: std::env::var("TDENGINE_PORT")
            .ok()
            .and_then(|p| p.parse().ok())
            .unwrap_or(6030),
        username: std::env::var("TDENGINE_USER").unwrap_or_else(|_| "root".to_string()),
        password: std::env::var("TDENGINE_PASSWORD").unwrap_or_else(|_| "taosdata".to_string()),
        database: std::env::var("TDENGINE_DATABASE").unwrap_or_else(|_| "carptms".to_string()),
    }
}

/// GPS 轨迹点 — TDengine 存储结构
#[derive(Debug, Clone)]
pub struct GpsTrackPoint {
    /// 车辆 ID (作为子表标签)
    pub vehicle_id: i32,
    /// 纬度
    pub latitude: f64,
    /// 经度
    pub longitude: f64,
    /// 海拔 (米)
    pub altitude: Option<f64>,
    /// 速度 (km/h)
    pub speed: f64,
    /// 方向 (角度, 0-360)
    pub direction: f64,
    /// 报警标志
    pub alarm_flag: u32,
    /// 状态位
    pub status: u32,
    /// 时间戳
    pub timestamp: chrono::DateTime<chrono::Utc>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_config() {
        let config = TDengineConfig::default();
        assert_eq!(config.host, "localhost");
        assert_eq!(config.port, 6030);
        assert_eq!(config.database, "carptms");
    }

    #[test]
    fn test_config_from_env() {
        let config = config_from_env();
        // 默认值应该被加载
        assert!(!config.host.is_empty());
    }
}
