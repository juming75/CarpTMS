//! 共享错误类型
//!
//! 服务间通信的统一错误定义。

use thiserror::Error;

/// 共享错误类型
#[derive(Debug, Error)]
pub enum SharedError {
    /// 序列化/反序列化错误
    #[error("Serialization error: {0}")]
    Serialization(#[from] serde_json::Error),

    /// NATS 通信错误
    #[error("NATS error: {0}")]
    Nats(String),

    /// 设备未找到
    #[error("Device not found: {0}")]
    DeviceNotFound(String),

    /// 服务不可用
    #[error("Service unavailable: {0}")]
    ServiceUnavailable(String),

    /// 超时
    #[error("Operation timed out: {0}")]
    Timeout(String),

    /// 内部错误
    #[error("Internal error: {0}")]
    Internal(String),
}

/// 便捷 Result 类型
pub type SharedResult<T> = Result<T, SharedError>;
