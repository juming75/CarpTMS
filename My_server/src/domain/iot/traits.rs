//! IoT 层间接口 — 依赖反转
//!
//! 领域层定义 trait，基础设施层提供实现。
//! 领域服务仅依赖这些 trait，不依赖具体实现。
//!
//! ## 依赖方向
//! ```text
//! Domain Layer (定义 trait)  ←── Infrastructure Layer (实现 trait)
//! ```
//!
//! ## 存活的 trait
//! - `LocationStore` — 位置存储 (WriteSide 实现)
//! - `PhoneVehicleResolver` — phone→vehicle_id 映射 (PhoneVehicleCache 实现)

use async_trait::async_trait;

use super::models::GpsLocation;

/// 领域层统一结果类型
pub type DomainResult<T> = Result<T, DomainError>;

/// 领域错误
#[derive(Debug, thiserror::Error)]
pub enum DomainError {
    #[error("Device not found: {0}")]
    DeviceNotFound(String),
    #[error("Invalid input: {0}")]
    InvalidInput(String),
    #[error("Authentication failed: {0}")]
    AuthFailed(String),
    #[error("Rate limited: {0}")]
    RateLimited(String),
    #[error("Database error: {0}")]
    Database(String),
    #[error("Internal error: {0}")]
    Internal(String),
    #[error("Validation error: {0}")]
    Validation(String),
}

// ============================================================
// 位置存储 — 领域层定义，基础设施层实现
// ============================================================

/// 位置存储 — 管理 GPS 数据持久化
#[async_trait]
pub trait LocationStore: Send + Sync {
    /// 持久化单条位置 (异步批量写入队列)
    async fn enqueue_location(&self, phone: &str, location: GpsLocation) -> DomainResult<()>;

    /// 持久化批量位置
    async fn enqueue_batch(&self, phone: &str, locations: Vec<GpsLocation>) -> DomainResult<()>;
}

// ============================================================
// Phone → Vehicle 解析器
// ============================================================

/// Phone-Vehicle 解析器 — 将终端手机号映射到车辆 ID
#[async_trait]
pub trait PhoneVehicleResolver: Send + Sync {
    /// 解析 phone → vehicle_id (优先缓存，miss 时查 DB)
    async fn resolve(&self, phone: &str) -> Option<i32>;

    /// 预热缓存 (启动时加载所有映射)
    async fn warm_up(&self) -> DomainResult<()>;
}

// ============================================================
// 输入校验
// ============================================================

/// 校验终端手机号格式
pub fn validate_phone(s: &str) -> DomainResult<&str> {
    // 先调用 validation.rs 的基础校验（空值/长度/数字）
    let _ = crate::domain::iot::validation::validate_phone(s)?;
    // 再去前导零，返回 stripped 版本
    let stripped = s.trim_start_matches('0');
    if stripped.len() >= 10 && stripped.len() <= 20 {
        Ok(stripped)
    } else {
        Err(DomainError::InvalidInput(format!(
            "Phone after stripping leading zeros has invalid length: '{}' (original='{}', stripped_len={})",
            stripped, s, stripped.len()
        )))
    }
}
