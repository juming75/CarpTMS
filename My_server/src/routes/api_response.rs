use actix_web::HttpResponse;
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct ApiResponse<T: Serialize> {
    pub code: i32,
    pub message: String,
    pub data: T,
}

pub fn ok<T: Serialize>(data: T) -> HttpResponse {
    HttpResponse::Ok().json(ApiResponse {
        code: 200,
        message: "success".to_string(),
        data,
    })
}

pub fn created<T: Serialize>(data: T) -> HttpResponse {
    HttpResponse::Created().json(ApiResponse {
        code: 201,
        message: "created".to_string(),
        data,
    })
}

pub fn bad_request(message: impl Into<String>) -> HttpResponse {
    HttpResponse::BadRequest().json(ApiResponse {
        code: 400,
        message: message.into(),
        data: serde_json::Value::Null,
    })
}

pub fn unauthorized(message: impl Into<String>) -> HttpResponse {
    HttpResponse::Unauthorized().json(ApiResponse {
        code: 401,
        message: message.into(),
        data: serde_json::Value::Null,
    })
}

pub fn forbidden(message: impl Into<String>) -> HttpResponse {
    HttpResponse::Forbidden().json(ApiResponse {
        code: 403,
        message: message.into(),
        data: serde_json::Value::Null,
    })
}

pub fn not_found(message: impl Into<String>) -> HttpResponse {
    HttpResponse::NotFound().json(ApiResponse {
        code: 404,
        message: message.into(),
        data: serde_json::Value::Null,
    })
}

pub fn conflict(message: impl Into<String>) -> HttpResponse {
    HttpResponse::Conflict().json(ApiResponse {
        code: 409,
        message: message.into(),
        data: serde_json::Value::Null,
    })
}

pub fn validation_error(message: impl Into<String>) -> HttpResponse {
    HttpResponse::UnprocessableEntity().json(ApiResponse {
        code: 422,
        message: message.into(),
        data: serde_json::Value::Null,
    })
}

pub fn internal_error(message: impl Into<String>) -> HttpResponse {
    HttpResponse::InternalServerError().json(ApiResponse {
        code: 500,
        message: message.into(),
        data: serde_json::Value::Null,
    })
}

pub fn service_unavailable(message: impl Into<String>) -> HttpResponse {
    HttpResponse::ServiceUnavailable().json(ApiResponse {
        code: 503,
        message: message.into(),
        data: serde_json::Value::Null,
    })
}