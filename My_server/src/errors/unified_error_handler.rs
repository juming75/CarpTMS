use actix_web::{
    dev::{Service, ServiceRequest, ServiceResponse, Transform},
    http::{header::ContentType, StatusCode},
    Error as ActixError, HttpResponse,
};
use futures_util::future::{ready, Ready};
use serde::Serialize;
use std::pin::Pin;
use std::task::{Context, Poll};

use crate::errors::{AppError, ErrorCode, ErrorType};

// 统一错误响应格式
#[derive(Debug, Serialize)]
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
        
        Self {
            code: error.error_code as i32,
            message: error.message.clone(),
            error_type: format!("{:?}", error.error_type),
            error_code: format!("{:?}", error.error_code),
            details: error.details.clone(),
            timestamp: chrono::Utc::now().to_rfc3339(),
            request_id: request_id.map(|s| s.to_string()),
            recovery_suggestion,
        }
    }

    pub fn from_actix_error(error: &ActixError) -> Self {
        let (error_type, error_code, message) = Self::classify_actix_error(error);
        
        Self {
            code: error_code as i32,
            message,
            error_type: format!("{:?}", error_type),
            error_code: format!("{:?}", error_code),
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
        if error.is::<actix_web::error::JsonPayloadError>() {
            return (ErrorType::Validation, ErrorCode::InvalidFormat, "JSON 格式错误".to_string());
        }
        
        if error.is::<actix_web::error::UrlencodedError>() {
            return (ErrorType::Validation, ErrorCode::InvalidFormat, "URL 编码错误".to_string());
        }
        
        if error.is::<actix_web::error::QueryPayloadError>() {
            return (ErrorType::Validation, ErrorCode::InvalidParameters, "查询参数错误".to_string());
        }
        
        if error.is::<actix_web::http::error::ParseError>() {
            return (ErrorType::Validation, ErrorCode::InvalidFormat, "请求解析错误".to_string());
        }
        
        (ErrorType::System, ErrorCode::InternalError, "内部服务器错误".to_string())
    }
}

// 统一错误响应转换
pub fn error_response(error: &AppError, request_id: Option<&str>) -> HttpResponse {
    let error_response = ErrorResponse::from_app_error(error, request_id);
    let status_code = match error.error_type {
        ErrorType::Permission => StatusCode::UNAUTHORIZED,
        ErrorType::Validation => StatusCode::BAD_REQUEST,
        ErrorType::Business => StatusCode::CONFLICT,
        ErrorType::Resource => StatusCode::NOT_FOUND,
        ErrorType::System | ErrorType::Database | ErrorType::Redis => StatusCode::INTERNAL_SERVER_ERROR,
        ErrorType::Network | ErrorType::ExternalService => StatusCode::SERVICE_UNAVAILABLE,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };

    HttpResponse::build(status_code)
        .content_type(ContentType::json())
        .json(error_response)
}

// 统一错误处理中间件
pub struct ErrorHandlingMiddleware;

impl<S, B> Transform<S, ServiceRequest> for ErrorHandlingMiddleware
where
    S: Service<ServiceRequest, Response = ServiceResponse<B>, Error = ActixError>,
    S::Future: 'static,
    B: 'static,
{
    type Response = ServiceResponse<B>;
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
    type Response = ServiceResponse<B>;
    type Error = ActixError;
    type Future = Pin<Box<dyn std::future::Future<Output = Result<Self::Response, Self::Error>>>>;

    fn poll_ready(&self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.service.poll_ready(cx)
    }

    fn call(&self, req: ServiceRequest) -> Self::Future {
        let request_id = req.headers().get("X-Request-ID").map(|h| h.to_str().unwrap_or(""));
        let fut = self.service.call(req);

        Box::pin(async move {
            match fut.await {
                Ok(res) => Ok(res),
                Err(e) => {
                    // 记录错误日志
                    log::error!("Request failed: {:?}", e);
                    
                    // 检查是否是 AppError
                    if let Some(app_error) = e.as_error::<AppError>() {
                        let response = error_response(app_error, request_id);
                        Ok(ServiceResponse::new(
                            response.into_body(),
                        ))
                    } else {
                        // 处理其他错误
                        let error_response = ErrorResponse::from_actix_error(&e);
                        Ok(ServiceResponse::new(
                            HttpResponse::InternalServerError()
                                .content_type(ContentType::json())
                                .json(error_response),
                        ))
                    }
                }
            }
        })
    }
}

// 统一 API 响应
#[derive(Debug, Serialize, Deserialize)]
pub struct ApiResponse<T> {
    pub code: i32,
    pub message: String,
    pub data: Option<T>,
    pub error: Option<ErrorResponse>,
}

impl<T> ApiResponse<T> {
    pub fn success(data: T) -> Self {
        Self {
            code: 200,
            message: "success".to_string(),
            data: Some(data),
            error: None,
        }
    }

    pub fn success_with_message(message: &str, data: T) -> Self {
        Self {
            code: 200,
            message: message.to_string(),
            data: Some(data),
            error: None,
        }
    }

    pub fn error(error: &AppError, request_id: Option<&str>) -> Self {
        Self {
            code: error.error_code as i32,
            message: error.message.clone(),
            data: None,
            error: Some(ErrorResponse::from_app_error(error, request_id)),
        }
    }

    pub fn from_error(error: &AppError, request_id: Option<&str>) -> HttpResponse {
        let response = Self::error(error, request_id);
        HttpResponse::build(Self::status_code_from_error_code(error.error_code))
            .content_type(ContentType::json())
            .json(response)
    }

    fn status_code_from_error_code(error_code: ErrorCode) -> StatusCode {
        match error_code {
            ErrorCode::Unauthorized | ErrorCode::TokenExpired | ErrorCode::TokenInvalid => {
                StatusCode::UNAUTHORIZED
            }
            ErrorCode::Forbidden => StatusCode::FORBIDDEN,
            ErrorCode::InvalidParameters | ErrorCode::MissingParameters | ErrorCode::InvalidFormat => {
                StatusCode::BAD_REQUEST
            }
            ErrorCode::ResourceNotFound => StatusCode::NOT_FOUND,
            ErrorCode::ResourceConflict => StatusCode::CONFLICT,
            ErrorCode::TooManyRequests => StatusCode::TOO_MANY_REQUESTS,
            ErrorCode::ServiceUnavailable | ErrorCode::GatewayTimeout => {
                StatusCode::SERVICE_UNAVAILABLE
            }
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }
}