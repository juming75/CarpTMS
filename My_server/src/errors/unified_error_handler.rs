use actix_web::body::BoxBody;
use actix_web::{
    body::EitherBody,
    dev::{Service, ServiceRequest, ServiceResponse, Transform},
    http::{header::ContentType, StatusCode},
    Error as ActixError, HttpResponse,
};
use futures_util::future::{ready, Ready};
use serde::{Deserialize, Serialize};
use std::pin::Pin;
use std::task::{Context, Poll};

use crate::errors::{AppError, ErrorCode, ErrorType};

#[derive(Debug, Serialize, Deserialize)]
pub struct ErrorResponse {
    pub code: i32,
    pub message: String,
    pub error_type: String,
    pub error_code: String,
    pub details: Option<serde_json::Value>,
    pub timestamp: String,
    pub request_id: Option<String>,
    pub recovery_suggestion: Option<String>,
}

impl ErrorResponse {
    pub fn from_app_error(error: &AppError, request_id: Option<&str>) -> Self {
        let recovery_suggestion = Self::get_recovery_suggestion(error);

        // P1: 生产/staging 环境下脱敏内部错误消息
        let is_production = std::env::var("PRODUCTION_MODE")
            .map(|v| v.eq_ignore_ascii_case("true") || v == "1")
            .unwrap_or(false)
            || std::env::var("APP_ENV")
                .map(|v| v == "production" || v == "staging")
                .unwrap_or(false);

        let sanitized_message = if is_production {
            match error.error_code {
                ErrorCode::InternalError
                | ErrorCode::DbConnectionError
                | ErrorCode::RedisConnectionError
                | ErrorCode::ServiceUnavailable
                | ErrorCode::GatewayTimeout => {
                    tracing::error!(
                        "[UNIFIED] Internal error sanitized: {} | cause: {:?}",
                        error.message,
                        error.cause
                    );
                    "服务器内部错误，请稍后重试".to_string()
                },
                _ => error.message.clone(),
            }
        } else {
            error.message.clone()
        };

        Self {
            code: error.error_code.clone() as i32,
            message: sanitized_message,
            error_type: format!("{:?}", error.error_type),
            error_code: format!("{:?}", error.error_code),
            details: error
                .details
                .as_ref()
                .map(|d| serde_json::Value::String(d.clone())),
            timestamp: chrono::Utc::now().to_rfc3339(),
            request_id: request_id.map(|s| s.to_string()),
            recovery_suggestion,
        }
    }

    pub fn from_actix_error(error: &ActixError) -> Self {
        let (error_type, error_code, message) = Self::classify_actix_error(error);
        let error_code_str = format!("{:?}", error_code);
        let code_value = error_code.clone() as i32;

        Self {
            code: code_value,
            message,
            error_type: format!("{:?}", error_type),
            error_code: error_code_str,
            details: None,
            timestamp: chrono::Utc::now().to_rfc3339(),
            request_id: None,
            recovery_suggestion: None,
        }
    }

    fn get_recovery_suggestion(error: &AppError) -> Option<String> {
        match error.error_code {
            ErrorCode::Unauthorized => Some("请重新登录".to_string()),
            ErrorCode::TokenExpired => Some("会话已过期，请重新登录".to_string()),
            ErrorCode::DbConnectionError => Some("数据库连接失败，请稍后重试".to_string()),
            ErrorCode::RedisConnectionError => Some("缓存服务不可用，请稍后重试".to_string()),
            ErrorCode::NetworkConnectionError => Some("网络连接失败，请检查网络设置".to_string()),
            ErrorCode::ResourceExhausted => Some("系统资源不足，请稍后重试".to_string()),
            ErrorCode::TooManyRequests => Some("请求过于频繁，请稍后重试".to_string()),
            ErrorCode::ServiceUnavailable => Some("服务暂时不可用，请稍后重试".to_string()),
            ErrorCode::ResourceNotFound => Some("请求的资源不存在".to_string()),
            ErrorCode::InvalidParameters => Some("请检查输入参数是否正确".to_string()),
            _ => None,
        }
    }

    fn classify_actix_error(error: &ActixError) -> (ErrorType, ErrorCode, String) {
        let status = error.as_response_error().status_code();
        match status {
            StatusCode::BAD_REQUEST => (
                ErrorType::Validation,
                ErrorCode::InvalidFormat,
                "请求参数错误".to_string(),
            ),
            StatusCode::UNAUTHORIZED => (
                ErrorType::Permission,
                ErrorCode::Unauthorized,
                "未授权访问".to_string(),
            ),
            StatusCode::FORBIDDEN => (
                ErrorType::Permission,
                ErrorCode::Forbidden,
                "禁止访问".to_string(),
            ),
            StatusCode::NOT_FOUND => (
                ErrorType::Resource,
                ErrorCode::ResourceNotFound,
                "资源不存在".to_string(),
            ),
            StatusCode::PAYLOAD_TOO_LARGE => (
                ErrorType::Validation,
                ErrorCode::InvalidFormat,
                "请求数据过大".to_string(),
            ),
            StatusCode::METHOD_NOT_ALLOWED => (
                ErrorType::Validation,
                ErrorCode::InvalidFormat,
                "请求方法不允许".to_string(),
            ),
            StatusCode::REQUEST_TIMEOUT => (
                ErrorType::Network,
                ErrorCode::NetworkTimeoutError,
                "请求超时".to_string(),
            ),
            StatusCode::TOO_MANY_REQUESTS => (
                ErrorType::System,
                ErrorCode::TooManyRequests,
                "请求过于频繁".to_string(),
            ),
            StatusCode::SERVICE_UNAVAILABLE => (
                ErrorType::System,
                ErrorCode::ServiceUnavailable,
                "服务不可用".to_string(),
            ),
            StatusCode::GATEWAY_TIMEOUT => (
                ErrorType::System,
                ErrorCode::GatewayTimeout,
                "网关超时".to_string(),
            ),
            _ => (
                ErrorType::System,
                ErrorCode::InternalError,
                "内部服务器错误".to_string(),
            ),
        }
    }
}

pub fn error_response(error: &AppError, request_id: Option<&str>) -> HttpResponse {
    let error_response = ErrorResponse::from_app_error(error, request_id);
    let status_code = match error.error_type {
        ErrorType::Permission => StatusCode::UNAUTHORIZED,
        ErrorType::Validation => StatusCode::BAD_REQUEST,
        ErrorType::Business => StatusCode::CONFLICT,
        ErrorType::Resource => StatusCode::NOT_FOUND,
        ErrorType::System | ErrorType::Database | ErrorType::Redis => {
            StatusCode::INTERNAL_SERVER_ERROR
        },
        ErrorType::Network | ErrorType::ExternalService => StatusCode::SERVICE_UNAVAILABLE,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };

    HttpResponse::build(status_code)
        .content_type(ContentType::json())
        .json(error_response)
}

pub struct ErrorHandlingMiddleware;

impl<S, B> Transform<S, ServiceRequest> for ErrorHandlingMiddleware
where
    S: Service<ServiceRequest, Response = ServiceResponse<B>, Error = ActixError>,
    S::Future: 'static,
    B: 'static,
{
    type Response = ServiceResponse<EitherBody<BoxBody, B>>;
    type Error = ActixError;
    type InitError = ();
    type Transform = ErrorHandlingService<S>;
    type Future = Ready<Result<Self::Transform, Self::InitError>>;

    fn new_transform(&self, service: S) -> Self::Future {
        ready(Ok(ErrorHandlingService { service }))
    }
}

pub struct ErrorHandlingService<S> {
    service: S,
}

impl<S, B> Service<ServiceRequest> for ErrorHandlingService<S>
where
    S: Service<ServiceRequest, Response = ServiceResponse<B>, Error = ActixError>,
    S::Future: 'static,
    B: 'static,
{
    type Response = ServiceResponse<EitherBody<BoxBody, B>>;
    type Error = ActixError;
    type Future = Pin<Box<dyn std::future::Future<Output = Result<Self::Response, Self::Error>>>>;

    fn poll_ready(&self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.service.poll_ready(cx)
    }

    fn call(&self, req: ServiceRequest) -> Self::Future {
        let request_id = req
            .headers()
            .get("X-Request-ID")
            .map(|h| h.to_str().unwrap_or("").to_string());
        let (http_req, payload) = req.into_parts();
        let req = ServiceRequest::from_parts(http_req.clone(), payload);
        let fut = self.service.call(req);

        Box::pin(async move {
            match fut.await {
                Ok(res) => Ok(res.map_into_right_body()),
                Err(e) => {
                    tracing::error!("Request failed: {:?}", e);

                    if let Some(app_error) = e.as_error::<AppError>() {
                        let response = error_response(app_error, request_id.as_deref());
                        Ok(ServiceResponse::new(
                            http_req,
                            response.map_into_left_body(),
                        ))
                    } else {
                        let error_response = ErrorResponse::from_actix_error(&e);
                        Ok(ServiceResponse::new(
                            http_req,
                            HttpResponse::InternalServerError()
                                .content_type(ContentType::json())
                                .json(error_response)
                                .map_into_left_body(),
                        ))
                    }
                },
            }
        })
    }
}

/// 将 ErrorCode 映射为 HTTP StatusCode（保留为模块公共函数供中间件和测试使用）
pub fn status_code_from_error_code(error_code: ErrorCode) -> StatusCode {
    match error_code {
        ErrorCode::Unauthorized | ErrorCode::TokenExpired | ErrorCode::TokenInvalid => {
            StatusCode::UNAUTHORIZED
        },
        ErrorCode::Forbidden => StatusCode::FORBIDDEN,
        ErrorCode::InvalidParameters | ErrorCode::MissingParameters | ErrorCode::InvalidFormat => {
            StatusCode::BAD_REQUEST
        },
        ErrorCode::ResourceNotFound => StatusCode::NOT_FOUND,
        ErrorCode::ResourceConflict => StatusCode::CONFLICT,
        ErrorCode::TooManyRequests => StatusCode::TOO_MANY_REQUESTS,
        ErrorCode::ServiceUnavailable | ErrorCode::GatewayTimeout => {
            StatusCode::SERVICE_UNAVAILABLE
        },
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}
