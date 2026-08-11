use std::error::Error;
use std::fmt;

// 错误类型枚举
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorType {
    // 系统错误
    System,
    // 数据库错误
    Database,
    // Redis错误
    Redis,
    // 网络错误
    Network,
    // 业务逻辑错误
    Business,
    // 权限错误
    Permission,
    // 参数错误
    Validation,
    // 外部服务错误
    ExternalService,
    // 资源错误
    Resource,
    // 未知错误
    Unknown,
}

// 错误代码枚举
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorCode {
    // 系统错误 (1000-1999)
    InternalError = 1000,
    ServiceUnavailable = 1001,
    GatewayTimeout = 1002,
    TooManyRequests = 1003,

    // 数据库错误 (2000-2999)
    DbConnectionError = 2000,
    DbQueryError = 2001,
    DbTransactionError = 2002,
    DbConstraintError = 2003,
    DbTimeoutError = 2004,

    // Redis错误 (3000-3999)
    RedisConnectionError = 3000,
    RedisOperationError = 3001,
    RedisTimeoutError = 3002,

    // 网络错误 (4000-4999)
    NetworkConnectionError = 4000,
    NetworkTimeoutError = 4001,
    NetworkInvalidResponse = 4002,

    // 业务逻辑错误 (5000-5999)
    BusinessLogicError = 5000,
    ResourceNotFound = 5001,
    ResourceConflict = 5002,
    OperationFailed = 5003,

    // 权限错误 (6000-6999)
    Unauthorized = 6000,
    Forbidden = 6001,
    TokenExpired = 6002,
    TokenInvalid = 6003,

    // 参数错误 (7000-7999)
    InvalidParameters = 7000,
    MissingParameters = 7001,
    InvalidFormat = 7002,
    OutOfRange = 7003,

    // 外部服务错误 (8000-8999)
    ExternalServiceError = 8000,
    ExternalServiceTimeout = 8001,
    ExternalServiceUnavailable = 8002,

    // 资源错误 (9000-9999)
    ResourceExhausted = 9000,
    DiskFull = 9001,
    MemoryFull = 9002,

    // 未知错误 (9999)
    UnknownError = 9999,
}

// 错误信息结构体
#[derive(Debug)]
pub struct AppError {
    pub error_type: ErrorType,
    pub error_code: ErrorCode,
    pub message: String,
    pub details: Option<String>,
    pub cause: Option<Box<dyn Error + Send + Sync>>,
    pub timestamp: chrono::DateTime<chrono::Utc>,
}

impl AppError {
    pub fn new(
        error_type: ErrorType,
        error_code: ErrorCode,
        message: &str,
        details: Option<&str>,
        cause: Option<Box<dyn Error + Send + Sync>>,
    ) -> Self {
        Self {
            error_type,
            error_code,
            message: message.to_string(),
            details: details.map(|s| s.to_string()),
            cause,
            timestamp: chrono::Utc::now(),
        }
    }

    pub fn cause_message(&self) -> Option<String> {
        self.cause.as_ref().map(|e| e.to_string())
    }

    pub fn internal_error(message: &str, cause: Option<&str>) -> Self {
        Self::new(
            ErrorType::System,
            ErrorCode::InternalError,
            message,
            None,
            cause.map(|s| Box::new(SimpleError(s.to_string())) as Box<dyn Error + Send + Sync>),
        )
    }

    pub fn internal_error_with_source(message: &str, source: Box<dyn Error + Send + Sync>) -> Self {
        Self::new(
            ErrorType::System,
            ErrorCode::InternalError,
            message,
            None,
            Some(source),
        )
    }

    pub fn db_error(message: &str, cause: Option<&str>) -> Self {
        Self::new(
            ErrorType::Database,
            ErrorCode::DbConnectionError,
            message,
            None,
            cause.map(|s| Box::new(SimpleError(s.to_string())) as Box<dyn Error + Send + Sync>),
        )
    }

    pub fn db_error_with_source(message: &str, source: Box<dyn Error + Send + Sync>) -> Self {
        Self::new(
            ErrorType::Database,
            ErrorCode::DbConnectionError,
            message,
            None,
            Some(source),
        )
    }

    pub fn redis_error(message: &str, cause: Option<&str>) -> Self {
        Self::new(
            ErrorType::Redis,
            ErrorCode::RedisConnectionError,
            message,
            None,
            cause.map(|s| Box::new(SimpleError(s.to_string())) as Box<dyn Error + Send + Sync>),
        )
    }

    pub fn redis_error_with_source(message: &str, source: Box<dyn Error + Send + Sync>) -> Self {
        Self::new(
            ErrorType::Redis,
            ErrorCode::RedisConnectionError,
            message,
            None,
            Some(source),
        )
    }

    pub fn network_error(message: &str, cause: Option<&str>) -> Self {
        Self::new(
            ErrorType::Network,
            ErrorCode::NetworkConnectionError,
            message,
            None,
            cause.map(|s| Box::new(SimpleError(s.to_string())) as Box<dyn Error + Send + Sync>),
        )
    }

    pub fn network_error_with_source(message: &str, source: Box<dyn Error + Send + Sync>) -> Self {
        Self::new(
            ErrorType::Network,
            ErrorCode::NetworkConnectionError,
            message,
            None,
            Some(source),
        )
    }

    pub fn validation_error(message: &str, details: Option<&str>) -> Self {
        Self::new(
            ErrorType::Validation,
            ErrorCode::InvalidParameters,
            message,
            details,
            None,
        )
    }

    pub fn business_error(message: &str, details: Option<&str>) -> Self {
        Self::new(
            ErrorType::Business,
            ErrorCode::BusinessLogicError,
            message,
            details,
            None,
        )
    }

    pub fn permission_error(message: &str) -> Self {
        Self::new(
            ErrorType::Permission,
            ErrorCode::Unauthorized,
            message,
            None,
            None,
        )
    }

    pub fn forbidden_error(message: String) -> Self {
        Self::new(
            ErrorType::Permission,
            ErrorCode::Forbidden,
            &message,
            None,
            None,
        )
    }

    pub fn resource_not_found(message: &str) -> Self {
        Self::new(
            ErrorType::Business,
            ErrorCode::ResourceNotFound,
            message,
            None,
            None,
        )
    }

    pub fn external_service_error(message: &str, cause: Option<&str>) -> Self {
        Self::new(
            ErrorType::ExternalService,
            ErrorCode::ExternalServiceError,
            message,
            None,
            cause.map(|s| Box::new(SimpleError(s.to_string())) as Box<dyn Error + Send + Sync>),
        )
    }

    pub fn external_service_error_with_source(
        message: &str,
        source: Box<dyn Error + Send + Sync>,
    ) -> Self {
        Self::new(
            ErrorType::ExternalService,
            ErrorCode::ExternalServiceError,
            message,
            None,
            Some(source),
        )
    }

    pub fn service_unavailable_error(message: &str, cause: Option<&str>) -> Self {
        Self::new(
            ErrorType::System,
            ErrorCode::ServiceUnavailable,
            message,
            None,
            cause.map(|s| Box::new(SimpleError(s.to_string())) as Box<dyn Error + Send + Sync>),
        )
    }

    pub fn service_unavailable_error_with_source(
        message: &str,
        source: Box<dyn Error + Send + Sync>,
    ) -> Self {
        Self::new(
            ErrorType::System,
            ErrorCode::ServiceUnavailable,
            message,
            None,
            Some(source),
        )
    }

    pub fn validation(message: &str) -> Self {
        Self::validation_error(message, None)
    }

    pub fn bad_request(message: &str) -> Self {
        Self::validation_error(message, None)
    }

    /// 速率限制/请求过多错误（HTTP 429）
    pub fn too_many_requests(message: &str) -> Self {
        Self::new(
            ErrorType::Resource,
            ErrorCode::TooManyRequests,
            message,
            None,
            None,
        )
    }

    /// 账户临时锁定错误（用于暴力破解防护）
    pub fn account_locked(message: &str) -> Self {
        Self::too_many_requests(message)
    }
}

struct SimpleError(String);

impl fmt::Display for SimpleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl fmt::Debug for SimpleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SimpleError({})", self.0)
    }
}

impl Error for SimpleError {}

// SimpleError(String) 自动实现 Send + Sync（String 已满足 trait bound）
// 原来的 unsafe impl 已移除，因为 String: Send + Sync

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "[{}] [{}] {}",
            self.error_type,
            self.error_code.clone() as u32,
            self.message
        )?;
        if let Some(ref cause) = self.cause {
            write!(f, " - Cause: {}", cause)?;
        }
        Ok(())
    }
}

impl std::error::Error for AppError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.cause
            .as_ref()
            .map(|e| e.as_ref() as &(dyn std::error::Error + 'static))
    }
}

// 实现 From trait 用于错误转换
impl From<sqlx::Error> for AppError {
    fn from(error: sqlx::Error) -> Self {
        AppError::db_error_with_source("Database error", Box::new(error))
    }
}

impl From<redis::RedisError> for AppError {
    fn from(error: redis::RedisError) -> Self {
        AppError::redis_error_with_source("Redis error", Box::new(error))
    }
}

impl From<reqwest::Error> for AppError {
    fn from(error: reqwest::Error) -> Self {
        AppError::network_error_with_source("Network error", Box::new(error))
    }
}

impl From<anyhow::Error> for AppError {
    fn from(error: anyhow::Error) -> Self {
        AppError::internal_error("Internal error", Some(&error.to_string()))
    }
}

impl From<crate::utils::encryption::EncryptionError> for AppError {
    fn from(error: crate::utils::encryption::EncryptionError) -> Self {
        AppError::internal_error_with_source("Encryption error", Box::new(error))
    }
}

impl From<validator::ValidationErrors> for AppError {
    fn from(error: validator::ValidationErrors) -> Self {
        AppError::validation(&error.to_string())
    }
}

impl From<jsonwebtoken::errors::Error> for AppError {
    fn from(error: jsonwebtoken::errors::Error) -> Self {
        AppError::permission_error(&error.to_string())
    }
}

impl From<serde_json::Error> for AppError {
    fn from(error: serde_json::Error) -> Self {
        AppError::internal_error_with_source("JSON serialization error", Box::new(error))
    }
}

impl From<crate::domain::iot::traits::DomainError> for AppError {
    fn from(error: crate::domain::iot::traits::DomainError) -> Self {
        use crate::domain::iot::traits::DomainError;
        match error {
            DomainError::DeviceNotFound(msg) => AppError::resource_not_found(&msg),
            DomainError::InvalidInput(msg) => AppError::validation_error(&msg, None),
            DomainError::AuthFailed(msg) => AppError::permission_error(&msg),
            DomainError::RateLimited(msg) => AppError::too_many_requests(&msg),
            DomainError::Database(msg) => AppError::db_error(&msg, None),
            DomainError::Internal(msg) => AppError::internal_error(&msg, None),
            DomainError::Validation(msg) => AppError::validation_error(&msg, None),
        }
    }
}

// 实现 ResponseError trait 用于 Actix Web
impl actix_web::ResponseError for AppError {
    fn status_code(&self) -> actix_web::http::StatusCode {
        match self.error_code {
            ErrorCode::Unauthorized => actix_web::http::StatusCode::UNAUTHORIZED,
            ErrorCode::Forbidden => actix_web::http::StatusCode::FORBIDDEN,
            ErrorCode::TokenExpired => actix_web::http::StatusCode::UNAUTHORIZED,
            ErrorCode::TokenInvalid => actix_web::http::StatusCode::UNAUTHORIZED,
            ErrorCode::InvalidParameters => actix_web::http::StatusCode::BAD_REQUEST,
            ErrorCode::MissingParameters => actix_web::http::StatusCode::BAD_REQUEST,
            ErrorCode::InvalidFormat => actix_web::http::StatusCode::BAD_REQUEST,
            ErrorCode::OutOfRange => actix_web::http::StatusCode::BAD_REQUEST,
            ErrorCode::ResourceNotFound => actix_web::http::StatusCode::NOT_FOUND,
            ErrorCode::ResourceConflict => actix_web::http::StatusCode::CONFLICT,
            ErrorCode::ServiceUnavailable => actix_web::http::StatusCode::SERVICE_UNAVAILABLE,
            ErrorCode::GatewayTimeout => actix_web::http::StatusCode::GATEWAY_TIMEOUT,
            ErrorCode::TooManyRequests => actix_web::http::StatusCode::TOO_MANY_REQUESTS,
            _ => actix_web::http::StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    fn error_response(&self) -> actix_web::HttpResponse {
        // P1: 生产/staging 模式下隐藏内部错误细节，防止泄露 SQL 语句、列名、堆栈等敏感信息
        let is_production = std::env::var("PRODUCTION_MODE")
            .map(|v| v.eq_ignore_ascii_case("true") || v == "1")
            .unwrap_or(false)
            || std::env::var("APP_ENV")
                .map(|v| v == "production" || v == "staging")
                .unwrap_or(false);

        let (message, details) = match self.error_code {
            ErrorCode::InternalError
            | ErrorCode::DbConnectionError
            | ErrorCode::RedisConnectionError
            | ErrorCode::ServiceUnavailable
            | ErrorCode::GatewayTimeout => {
                // 内部错误：记录完整信息到日志，返回通用消息给客户端
                if is_production {
                    tracing::error!("[INTERNAL] {} | cause: {:?}", self.message, self.cause);
                    ("服务器内部错误，请稍后重试".to_string(), None::<String>)
                } else {
                    // 开发环境：暴露详情方便调试
                    (self.message.clone(), self.details.clone())
                }
            },
            _ => {
                // 业务/验证错误：始终返回原始消息（不含敏感信息）
                (self.message.clone(), self.details.clone())
            },
        };

        actix_web::HttpResponse::build(self.status_code())
            .content_type("application/json")
            .json(serde_json::json!({
                "code": self.error_code.clone() as u32,
                "message": message,
                "data": serde_json::Value::Null,
                "details": details,
                "timestamp": self.timestamp,
            }))
    }
}

// 便捷方法:资源未找到错误
impl AppError {
    pub fn not_found_error(message: String) -> Self {
        Self::resource_not_found(&message)
    }
}

impl fmt::Display for ErrorType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorType::System => write!(f, "SYSTEM"),
            ErrorType::Database => write!(f, "DATABASE"),
            ErrorType::Redis => write!(f, "REDIS"),
            ErrorType::Network => write!(f, "NETWORK"),
            ErrorType::Business => write!(f, "BUSINESS"),
            ErrorType::Permission => write!(f, "PERMISSION"),
            ErrorType::Validation => write!(f, "VALIDATION"),
            ErrorType::ExternalService => write!(f, "EXTERNAL_SERVICE"),
            ErrorType::Resource => write!(f, "RESOURCE"),
            ErrorType::Unknown => write!(f, "UNKNOWN"),
        }
    }
}

// 结果类型定义
pub type AppResult<T> = Result<T, AppError>;
