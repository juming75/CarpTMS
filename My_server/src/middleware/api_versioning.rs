//! [Phase4-A1] API 版本协商中间件
//!
//! 支持两种版本来源：
//! 1. URL 路径: `/api/v1/...`
//! 2. Accept Header: `application/vnd.carptms.v1+json`
//!
//! 对无版本前缀的请求默认视为 V1（向后兼容）。
//! 响应头添加 `X-API-Version` 和 `X-API-Deprecated`。

use actix_web::{
    dev::{Service, ServiceRequest, ServiceResponse, Transform},
    Error, HttpMessage, HttpRequest,
};
use futures::future::LocalBoxFuture;
use std::fmt;
use std::future::{ready, Ready};

// ============================================================
// API 版本定义
// ============================================================

/// API 版本枚举
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ApiVersion {
    /// V1 — 当前稳定版本
    V1,
    /// V2 — 未来扩展（预留）
    V2,
}

impl ApiVersion {
    /// 从 URL 路径中提取版本号
    ///
    /// 匹配模式: `/api/v{N}/...` → 返回 Some(ApiVersion)
    /// 无版本前缀: `/api/...` → 返回 None（默认 V1）
    pub fn from_path(path: &str) -> Option<Self> {
        // 匹配 /api/v1/ 或 /api/v2/ 模式
        let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
        // 路径格式: ["api", "v1", ...]
        if segments.len() >= 2 && segments[0] == "api" {
            return Self::from_version_segment(segments[1]);
        }
        None
    }

    /// 从版本段 (如 "v1", "v2") 解析
    pub fn from_version_segment(segment: &str) -> Option<Self> {
        match segment {
            "v1" => Some(ApiVersion::V1),
            "v2" => Some(ApiVersion::V2),
            _ => None,
        }
    }

    /// 从 Accept Header 解析
    ///
    /// 格式: `application/vnd.carptms.v{N}+json`
    pub fn from_accept_header(accept: &str) -> Option<Self> {
        // 匹配 application/vnd.carptms.v1+json
        let prefix = "application/vnd.carptms.";
        if let Some(rest) = accept.strip_prefix(prefix) {
            // rest = "v1+json" 或 "v2+json"
            if let Some(version_str) = rest.split('+').next() {
                return Self::from_version_segment(version_str);
            }
        }
        None
    }

    /// 从请求中提取版本（路径优先，Header 次之，默认 V1）
    pub fn from_request(req: &HttpRequest) -> Self {
        let path = req.path();

        // 1. 尝试从 URL 路径提取
        if let Some(version) = Self::from_path(path) {
            return version;
        }

        // 2. 尝试从 Accept header 提取
        if let Some(accept) = req.headers().get("Accept").and_then(|v| v.to_str().ok()) {
            if let Some(version) = Self::from_accept_header(accept) {
                return version;
            }
        }

        // 3. 默认 V1
        ApiVersion::V1
    }

    /// 版本是否为当前活跃版本
    pub fn is_current(&self) -> bool {
        matches!(self, ApiVersion::V1)
    }

    /// 版本是否已废弃
    pub fn is_deprecated(&self) -> bool {
        false // V1 当前未废弃
    }

    /// 版本字符串
    pub fn as_str(&self) -> &'static str {
        match self {
            ApiVersion::V1 => "v1",
            ApiVersion::V2 => "v2",
        }
    }
}

impl fmt::Display for ApiVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

// ============================================================
// 请求扩展：存储解析后的 API 版本
// ============================================================

/// 请求扩展中的 API 版本标记
#[derive(Debug, Clone)]
pub struct RequestApiVersion(pub ApiVersion);

// ============================================================
// Actix-web 中间件
// ============================================================

/// API 版本协商中间件
///
/// 功能:
/// 1. 从 URL 路径或 Accept Header 提取 API 版本
/// 2. 将 `RequestApiVersion` 注入 request extensions
/// 3. 响应头添加 `X-API-Version` 和 `X-API-Deprecated`
pub struct ApiVersioningMiddleware;

impl ApiVersioningMiddleware {
    pub fn new() -> Self {
        Self
    }
}

impl Default for ApiVersioningMiddleware {
    fn default() -> Self {
        Self::new()
    }
}

impl<S, B> Transform<S, ServiceRequest> for ApiVersioningMiddleware
where
    S: Service<ServiceRequest, Response = ServiceResponse<B>, Error = Error> + 'static,
    S::Future: 'static,
    B: 'static,
{
    type Response = ServiceResponse<B>;
    type Error = Error;
    type Transform = ApiVersioningMiddlewareService<S>;
    type InitError = ();
    type Future = Ready<Result<Self::Transform, Self::InitError>>;

    fn new_transform(&self, service: S) -> Self::Future {
        ready(Ok(ApiVersioningMiddlewareService { service }))
    }
}

pub struct ApiVersioningMiddlewareService<S> {
    service: S,
}

impl<S, B> Service<ServiceRequest> for ApiVersioningMiddlewareService<S>
where
    S: Service<ServiceRequest, Response = ServiceResponse<B>, Error = Error> + 'static,
    S::Future: 'static,
    B: 'static,
{
    type Response = ServiceResponse<B>;
    type Error = Error;
    type Future = LocalBoxFuture<'static, Result<Self::Response, Self::Error>>;

    fn poll_ready(
        &self,
        ctx: &mut core::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Self::Error>> {
        self.service.poll_ready(ctx)
    }

    fn call(&self, req: ServiceRequest) -> Self::Future {
        // 提取 API 版本
        let version = ApiVersion::from_request(req.request());

        // 注入 request extensions
        req.extensions_mut().insert(RequestApiVersion(version));

        // 调用下游服务
        let fut = self.service.call(req);

        Box::pin(async move {
            let mut res = fut.await?;

            // 添加版本响应头
            res.headers_mut().insert(
                actix_web::http::header::HeaderName::from_static("x-api-version"),
                actix_web::http::header::HeaderValue::from_str(version.as_str())
                    .unwrap_or_else(|_| actix_web::http::header::HeaderValue::from_static("v1")),
            );

            if version.is_deprecated() {
                res.headers_mut().insert(
                    actix_web::http::header::HeaderName::from_static("x-api-deprecated"),
                    actix_web::http::header::HeaderValue::from_static("true"),
                );
            } else {
                res.headers_mut().insert(
                    actix_web::http::header::HeaderName::from_static("x-api-deprecated"),
                    actix_web::http::header::HeaderValue::from_static("false"),
                );
            }

            Ok(res)
        })
    }
}

// ============================================================
// 便捷函数
// ============================================================

/// 从 HttpRequest 中获取 API 版本（需先经过中间件）
pub fn get_api_version(req: &HttpRequest) -> ApiVersion {
    req.extensions()
        .get::<RequestApiVersion>()
        .map(|v| v.0)
        .unwrap_or(ApiVersion::V1)
}

// ============================================================
// 单元测试
// ============================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_version_from_path_v1() {
        assert_eq!(
            ApiVersion::from_path("/api/v1/vehicles"),
            Some(ApiVersion::V1)
        );
        assert_eq!(
            ApiVersion::from_path("/api/v1/orders/123"),
            Some(ApiVersion::V1)
        );
    }

    #[test]
    fn test_version_from_path_v2() {
        assert_eq!(
            ApiVersion::from_path("/api/v2/vehicles"),
            Some(ApiVersion::V2)
        );
    }

    #[test]
    fn test_version_from_path_no_version() {
        assert_eq!(ApiVersion::from_path("/api/vehicles"), None);
        assert_eq!(ApiVersion::from_path("/api/health"), None);
    }

    #[test]
    fn test_version_from_accept_header() {
        assert_eq!(
            ApiVersion::from_accept_header("application/vnd.carptms.v1+json"),
            Some(ApiVersion::V1)
        );
        assert_eq!(
            ApiVersion::from_accept_header("application/vnd.carptms.v2+json"),
            Some(ApiVersion::V2)
        );
    }

    #[test]
    fn test_version_from_accept_header_invalid() {
        assert_eq!(ApiVersion::from_accept_header("application/json"), None);
        assert_eq!(ApiVersion::from_accept_header("text/html"), None);
    }

    #[test]
    fn test_version_is_current() {
        assert!(ApiVersion::V1.is_current());
        assert!(!ApiVersion::V2.is_current());
    }

    #[test]
    fn test_version_display() {
        assert_eq!(format!("{}", ApiVersion::V1), "v1");
        assert_eq!(format!("{}", ApiVersion::V2), "v2");
    }

    #[test]
    fn test_version_segment() {
        assert_eq!(ApiVersion::from_version_segment("v1"), Some(ApiVersion::V1));
        assert_eq!(ApiVersion::from_version_segment("v2"), Some(ApiVersion::V2));
        assert_eq!(ApiVersion::from_version_segment("v3"), None);
        assert_eq!(ApiVersion::from_version_segment("latest"), None);
    }
}
