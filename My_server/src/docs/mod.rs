//! / API文档模块
//!
//! 历史孤儿 handler（health_check/metrics_endpoint）已删除：
//! 真实健康端点在 health/handlers.rs（带 utoipa 标注并已注册进 ApiDoc）。
//! 本模块保留通用响应信封 schema 供 OpenAPI components 引用。

pub mod openapi;

/// 健康检查响应
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct HealthCheckResponse {
    pub status: String,
    pub version: String,
    pub timestamp: chrono::DateTime<chrono::Utc>,
    pub services: ServiceStatus,
}

/// 服务状态
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct ServiceStatus {
    pub database: bool,
    pub redis: bool,
    pub websocket: bool,
}

/// 通用成功响应
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct SuccessResponse<T> {
    pub success: bool,
    pub data: T,
}

/// 通用错误响应
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct ErrorResponse {
    pub success: bool,
    pub error: String,
    pub error_type: String,
}

/// 分页响应
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct PaginationResponse<T> {
    pub success: bool,
    pub data: Vec<T>,
    pub pagination: PaginationInfo,
}

/// 分页信息
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct PaginationInfo {
    pub page: u32,
    pub page_size: u32,
    pub total: u64,
    pub total_pages: u32,
}
