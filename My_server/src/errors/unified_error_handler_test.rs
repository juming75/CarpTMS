//! 统一错误处理模块测试

use super::*;
use crate::bff::ApiResponse;
use crate::errors::{AppError, ErrorCode, ErrorType};
use actix_web::http::StatusCode;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_error_response_from_app_error() {
        // 创建一个测试用的 AppError
        let app_error = AppError::new(
            ErrorType::Permission,
            ErrorCode::Unauthorized,
            "用户未登录",
            None,
            None,
        );

        let error_response = ErrorResponse::from_app_error(&app_error, Some("test-request-id"));

        // 验证响应字段
        assert_eq!(error_response.code, ErrorCode::Unauthorized as i32);
        assert_eq!(error_response.message, "用户未登录");
        assert_eq!(error_response.error_type, "Permission");
        assert_eq!(error_response.error_code, "Unauthorized");
        assert_eq!(
            error_response.request_id,
            Some("test-request-id".to_string())
        );
        assert_eq!(
            error_response.recovery_suggestion,
            Some("请重新登录".to_string())
        );
    }

    #[test]
    fn test_error_response_from_app_error_no_request_id() {
        let app_error = AppError::new(
            ErrorType::Validation,
            ErrorCode::InvalidParameters,
            "参数无效",
            None,
            None,
        );

        let error_response = ErrorResponse::from_app_error(&app_error, None);

        assert_eq!(error_response.code, ErrorCode::InvalidParameters as i32);
        assert_eq!(error_response.request_id, None);
        assert_eq!(
            error_response.recovery_suggestion,
            Some("请检查输入参数是否正确".to_string())
        );
    }

    #[test]
    fn test_get_recovery_suggestion() {
        // 测试各种错误代码的恢复建议
        let suggestions = [
            (ErrorCode::Unauthorized, Some("请重新登录".to_string())),
            (
                ErrorCode::TokenExpired,
                Some("会话已过期，请重新登录".to_string()),
            ),
            (
                ErrorCode::DbConnectionError,
                Some("数据库连接失败，请稍后重试".to_string()),
            ),
            (
                ErrorCode::RedisConnectionError,
                Some("缓存服务不可用，请稍后重试".to_string()),
            ),
            (
                ErrorCode::NetworkConnectionError,
                Some("网络连接失败，请检查网络设置".to_string()),
            ),
            (
                ErrorCode::ResourceExhausted,
                Some("系统资源不足，请稍后重试".to_string()),
            ),
            (
                ErrorCode::TooManyRequests,
                Some("请求过于频繁，请稍后重试".to_string()),
            ),
            (
                ErrorCode::ServiceUnavailable,
                Some("服务暂时不可用，请稍后重试".to_string()),
            ),
            (
                ErrorCode::ResourceNotFound,
                Some("请求的资源不存在".to_string()),
            ),
            (
                ErrorCode::InvalidParameters,
                Some("请检查输入参数是否正确".to_string()),
            ),
            (ErrorCode::BusinessLogicError, None),
        ];

        for (error_code, expected) in suggestions {
            let app_error =
                AppError::new(ErrorType::Business, error_code, "测试错误", None, None);
            let response = ErrorResponse::from_app_error(&app_error, None);
            assert_eq!(response.recovery_suggestion, expected);
        }
    }

    #[test]
    fn test_api_response_success() {
        let data = vec!["item1", "item2", "item3"];
        let response = ApiResponse::success(data.clone());

        assert_eq!(response.code, 200);
        assert_eq!(response.message, "success");
        // bff::ApiResponse data is always present (not Option)
    }

    #[test]
    fn test_api_response_error() {
        let response = ApiResponse::error(500, "内部错误".to_string(), ());

        assert_eq!(response.code, 500);
        assert_eq!(response.message, "内部错误");
    }

    #[test]
    fn test_status_code_from_error_code() {
        let test_cases = [
            (ErrorCode::Unauthorized, StatusCode::UNAUTHORIZED),
            (ErrorCode::TokenExpired, StatusCode::UNAUTHORIZED),
            (ErrorCode::TokenInvalid, StatusCode::UNAUTHORIZED),
            (ErrorCode::Forbidden, StatusCode::FORBIDDEN),
            (ErrorCode::InvalidParameters, StatusCode::BAD_REQUEST),
            (ErrorCode::MissingParameters, StatusCode::BAD_REQUEST),
            (ErrorCode::InvalidFormat, StatusCode::BAD_REQUEST),
            (ErrorCode::ResourceNotFound, StatusCode::NOT_FOUND),
            (ErrorCode::ResourceConflict, StatusCode::CONFLICT),
            (ErrorCode::TooManyRequests, StatusCode::TOO_MANY_REQUESTS),
            (
                ErrorCode::ServiceUnavailable,
                StatusCode::SERVICE_UNAVAILABLE,
            ),
            (
                ErrorCode::GatewayTimeout,
                StatusCode::SERVICE_UNAVAILABLE,
            ),
            (ErrorCode::InternalError, StatusCode::INTERNAL_SERVER_ERROR),
            (
                ErrorCode::DbConnectionError,
                StatusCode::INTERNAL_SERVER_ERROR,
            ),
        ];

        for (error_code, expected_status) in test_cases {
            let status = status_code_from_error_code(error_code);
            assert_eq!(status, expected_status);
        }
    }

    #[test]
    fn test_error_response_timestamp() {
        let app_error = AppError::new(
            ErrorType::Business,
            ErrorCode::BusinessLogicError,
            "业务错误",
            None,
            None,
        );

        let response = ErrorResponse::from_app_error(&app_error, None);

        // 验证时间戳格式正确
        let timestamp = chrono::DateTime::parse_from_rfc3339(&response.timestamp);
        assert!(timestamp.is_ok());
    }

    #[test]
    fn test_error_response_with_details() {
        let details = serde_json::json!({
            "field": "username",
            "message": "用户名不能为空"
        });

        let mut app_error = AppError::new(
            ErrorType::Validation,
            ErrorCode::InvalidParameters,
            "参数错误",
            None,
            None,
        );
        app_error.details = Some(details.clone());

        let response = ErrorResponse::from_app_error(&app_error, None);

        assert_eq!(response.details, Some(details));
    }
}
