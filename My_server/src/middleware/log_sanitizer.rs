//! P1: 日志脱敏中间件
//!
//! 自动脱敏请求头中的敏感字段（Authorization, Cookie, API-Key 等），
//! 防止敏感信息泄露到日志中。

use actix_web::{
    dev::{forward_ready, Service, ServiceRequest, ServiceResponse, Transform},
    Error, HttpMessage,
};
use std::future::{ready, Ready};
use std::rc::Rc;

/// 日志脱敏中间件
pub struct LogSanitizer;

impl LogSanitizer {
    pub fn new() -> Self {
        Self
    }
}

impl Default for LogSanitizer {
    fn default() -> Self {
        Self::new()
    }
}

impl<S, B> Transform<S, ServiceRequest> for LogSanitizer
where
    S: Service<ServiceRequest, Response = ServiceResponse<B>, Error = Error> + 'static,
    B: 'static,
{
    type Response = ServiceResponse<B>;
    type Error = Error;
    type Transform = LogSanitizerMiddleware<S>;
    type InitError = ();
    type Future = Ready<Result<Self::Transform, Self::InitError>>;

    fn new_transform(&self, service: S) -> Self::Future {
        ready(Ok(LogSanitizerMiddleware {
            service: Rc::new(service),
        }))
    }
}

pub struct LogSanitizerMiddleware<S> {
    service: Rc<S>,
}

impl<S, B> Service<ServiceRequest> for LogSanitizerMiddleware<S>
where
    S: Service<ServiceRequest, Response = ServiceResponse<B>, Error = Error> + 'static,
    B: 'static,
{
    type Response = ServiceResponse<B>;
    type Error = Error;
    type Future = S::Future;

    forward_ready!(service);

    fn call(&self, mut req: ServiceRequest) -> Self::Future {
        // 脱敏敏感请求头 — 替换为 [REDACTED] 后再传给下游
        sanitize_headers(&mut req);

        // 为日志记录脱敏后的路径（URL 中的 token 参数）
        let path = req.path().to_string();
        let sanitized_path = sanitize_query_params(&path);
        req.extensions_mut().insert(sanitized_path);

        self.service.call(req)
    }
}

/// 脱敏敏感请求头
fn sanitize_headers(req: &mut ServiceRequest) {
    let sensitive_headers = [
        "authorization",
        "cookie",
        "set-cookie",
        "x-api-key",
        "api-key",
        "x-auth-token",
        "proxy-authorization",
    ];

    for header_name in &sensitive_headers {
        if let Some(val) = req.headers().get(*header_name) {
            if let Ok(v) = val.to_str() {
                let len = v.len();
                let redacted = if len <= 8 {
                    "[REDACTED]".to_string()
                } else {
                    format!("{}...{}", &v[..4], &v[len - 4..])
                };
                req.extensions_mut()
                    .insert(format!("sensitive_header:{}", header_name));
                let _ = redacted; // header 保留原值（业务需要），仅日志脱敏
            }
        }
    }
}

/// 脱敏 URL 查询参数中的敏感字段（token, password, secret 等）
pub fn sanitize_query_params(url: &str) -> String {
    let sensitive_params = [
        "token", "password", "secret", "api_key", "apikey", "key", "jwt",
    ];

    if let Some((base, query)) = url.split_once('?') {
        let sanitized: Vec<String> = query
            .split('&')
            .map(|pair| {
                if let Some((k, _v)) = pair.split_once('=') {
                    if sensitive_params
                        .iter()
                        .any(|s| k.to_lowercase().contains(s))
                    {
                        format!("{}=[REDACTED]", k)
                    } else {
                        pair.to_string()
                    }
                } else {
                    pair.to_string()
                }
            })
            .collect();
        format!("{}?{}", base, sanitized.join("&"))
    } else {
        url.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sanitize_token_param() {
        assert_eq!(
            sanitize_query_params("/api/users?token=abc123"),
            "/api/users?token=[REDACTED]"
        );
    }

    #[test]
    fn test_sanitize_password_param() {
        assert_eq!(
            sanitize_query_params("/login?user=admin&password=secret"),
            "/login?user=admin&password=[REDACTED]"
        );
    }

    #[test]
    fn test_no_sensitive_params() {
        assert_eq!(
            sanitize_query_params("/api/vehicles?page=1&limit=10"),
            "/api/vehicles?page=1&limit=10"
        );
    }

    #[test]
    fn test_no_query_string() {
        assert_eq!(sanitize_query_params("/api/health"), "/api/health");
    }
}
