use actix_web::{web, HttpResponse};
use chrono::{Local, NaiveDate, NaiveDateTime, Utc};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tracing::{info, warn};
use utoipa::ToSchema;

use crate::domain::entities::openapi_platform::{
    OpenapiPlatform, OpenapiPlatformCreateRequest, OpenapiPlatformQuery,
    OpenapiPlatformUpdateRequest,
};
use crate::domain::use_cases::openapi_platform::{
    OpenapiPlatformRepository, OpenapiPlatformUseCases,
};
use crate::errors::{
    created_response_with_message, empty_success_response, success_response,
    success_response_with_message, AppError, AppResult,
};
use crate::schemas::PagedResponse;
use crate::services::platform_integration::{PlatformIntegrationService, PullRequest, PushPayload};

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct OpenapiPlatformResponse {
    pub id: i32,
    pub name: String,
    pub url: String,
    pub api_key: String,
    pub app_secret: String,
    pub auth_type: String,
    pub push_endpoint: String,
    pub event_types: String,
    pub status: String,
    pub push_mode: String,
    pub vehicle_ids: String,
    pub push_time: String,
    pub push_interval_minutes: i32,
    pub test_days: i32,
    pub test_end_date: Option<NaiveDate>,
    pub last_push_time: Option<NaiveDateTime>,
    pub push_status: String,
    pub created_at: NaiveDateTime,
    pub updated_at: Option<NaiveDateTime>,
}

#[utoipa::path(
    path = "/api/openapi/platforms",
    get,
    params(OpenapiPlatformQuery),
    responses(
        (status = 200, description = "OpenAPI platforms fetched successfully", body = ApiResponse<PagedResponse<OpenapiPlatformResponse>>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn get_openapi_platforms(
    openapi_platform_use_cases: web::Data<Arc<OpenapiPlatformUseCases>>,
    query: web::Query<OpenapiPlatformQuery>,
) -> AppResult<HttpResponse> {
    let page = query.page.unwrap_or(1);
    let page_size = query.page_size.unwrap_or(20);

    let platform_query = OpenapiPlatformQuery {
        page: Some(page),
        page_size: Some(page_size),
        name: query.name.clone(),
        status: query.status.clone(),
    };

    let (platforms, total) = openapi_platform_use_cases.get_all(&platform_query).await?;

    let platform_responses: Vec<OpenapiPlatformResponse> =
        platforms.into_iter().map(build_platform_response).collect();

    let pages = if total % page_size as i64 == 0 {
        total / page_size as i64
    } else {
        total / page_size as i64 + 1
    };

    let paged_response = PagedResponse {
        list: platform_responses,
        total,
        page,
        page_size,
        pages: pages as i32,
    };

    Ok(success_response_with_message(
        "OpenAPI platforms fetched successfully",
        Some(paged_response),
    ))
}

#[utoipa::path(
    path = "/api/openapi/platforms",
    post,
    request_body = OpenapiPlatformCreateRequest,
    responses(
        (status = 201, description = "OpenAPI platform created successfully", body = ApiResponse<OpenapiPlatformResponse>),
        (status = 400, description = "Invalid request parameters", body = ApiResponse<()>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn create_openapi_platform(
    pool: web::Data<sqlx::PgPool>,
    _openapi_platform_use_cases: web::Data<Arc<OpenapiPlatformUseCases>>,
    platform: web::Json<OpenapiPlatformCreateRequest>,
) -> AppResult<HttpResponse> {
    let platform_data = platform.into_inner();

    let create_request = OpenapiPlatformCreateRequest {
        name: platform_data.name,
        url: platform_data.url,
        api_key: platform_data.api_key,
        app_secret: platform_data.app_secret,
        auth_type: platform_data.auth_type,
        push_endpoint: platform_data.push_endpoint,
        event_types: platform_data.event_types,
        status: platform_data.status,
        push_mode: platform_data.push_mode,
        vehicle_ids: platform_data.vehicle_ids,
        push_time: platform_data.push_time,
        push_interval_minutes: platform_data.push_interval_minutes,
        test_days: platform_data.test_days,
    };

    info!("Creating OpenAPI platform: {}", create_request.name);

    let mut platform_entity = OpenapiPlatform::new(
        create_request.name.clone(),
        create_request.url.clone(),
        create_request.api_key.clone(),
        create_request.status.unwrap_or("active".to_string()),
    );

    if let Some(app_secret) = create_request.app_secret {
        platform_entity.app_secret = app_secret;
    }
    if let Some(auth_type) = create_request.auth_type {
        platform_entity.auth_type = auth_type;
    }
    if let Some(push_endpoint) = create_request.push_endpoint {
        platform_entity.push_endpoint = push_endpoint;
    }
    if let Some(event_types) = create_request.event_types {
        platform_entity.event_types = event_types;
    }
    if let Some(push_mode) = create_request.push_mode {
        platform_entity.push_mode = push_mode;
    }
    if let Some(vehicle_ids) = create_request.vehicle_ids {
        platform_entity.vehicle_ids = vehicle_ids;
    }
    if let Some(push_time) = create_request.push_time {
        platform_entity.push_time = push_time;
    }
    if let Some(push_interval_minutes) = create_request.push_interval_minutes {
        platform_entity.push_interval_minutes = push_interval_minutes;
    }
    if let Some(test_days) = create_request.test_days {
        platform_entity.test_days = test_days;
    }

    if platform_entity.is_test_mode() && platform_entity.test_end_date.is_none() {
        platform_entity.set_test_end_date();
    }

    use crate::infrastructure::repositories::openapi_platform_repository::OpenapiPlatformRepositoryImpl;
    let repo = OpenapiPlatformRepositoryImpl::new(pool.into_inner());
    let created_platform = repo.create(&platform_entity).await?;

    let response = build_platform_response(created_platform);

    info!("OpenAPI platform created successfully: {}", response.name);
    Ok(created_response_with_message(
        "OpenAPI platform created successfully",
        Some(response),
    ))
}

#[utoipa::path(
    path = "/api/openapi/platforms/{id}",
    get,
    responses(
        (status = 200, description = "OpenAPI platform fetched successfully", body = ApiResponse<OpenapiPlatformResponse>),
        (status = 404, description = "OpenAPI platform not found", body = ApiResponse<()>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn get_openapi_platform(
    openapi_platform_use_cases: web::Data<Arc<OpenapiPlatformUseCases>>,
    id: web::Path<i32>,
) -> AppResult<HttpResponse> {
    let id = id.into_inner();

    let platform = openapi_platform_use_cases.get_by_id(id).await?;

    match platform {
        Some(platform) => {
            let response = build_platform_response(platform);

            Ok(success_response_with_message(
                "OpenAPI platform fetched successfully",
                Some(response),
            ))
        },
        None => {
            warn!("OpenAPI platform not found: {}", id);
            Err(AppError::not_found_error(
                "OpenAPI platform not found".to_string(),
            ))
        },
    }
}

#[utoipa::path(
    path = "/api/openapi/platforms/{id}",
    put,
    request_body = OpenapiPlatformUpdateRequest,
    responses(
        (status = 200, description = "OpenAPI platform updated successfully", body = ApiResponse<OpenapiPlatformResponse>),
        (status = 400, description = "Invalid request parameters", body = ApiResponse<()>),
        (status = 404, description = "OpenAPI platform not found", body = ApiResponse<()>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn update_openapi_platform(
    pool: web::Data<sqlx::PgPool>,
    _openapi_platform_use_cases: web::Data<Arc<OpenapiPlatformUseCases>>,
    id: web::Path<i32>,
    platform: web::Json<OpenapiPlatformUpdateRequest>,
) -> AppResult<HttpResponse> {
    let id = id.into_inner();

    let update_request = OpenapiPlatformUpdateRequest {
        name: platform.name.clone(),
        url: platform.url.clone(),
        api_key: platform.api_key.clone(),
        app_secret: platform.app_secret.clone(),
        auth_type: platform.auth_type.clone(),
        push_endpoint: platform.push_endpoint.clone(),
        event_types: platform.event_types.clone(),
        status: platform.status.clone(),
        push_mode: platform.push_mode.clone(),
        vehicle_ids: platform.vehicle_ids.clone(),
        push_time: platform.push_time.clone(),
        push_interval_minutes: platform.push_interval_minutes,
        test_days: platform.test_days,
    };

    use crate::infrastructure::repositories::openapi_platform_repository::OpenapiPlatformRepositoryImpl;
    let repo = OpenapiPlatformRepositoryImpl::new(pool.into_inner());

    match repo.update(id, &update_request).await {
        Ok(updated_platform) => {
            let mut updated = updated_platform;
            if updated.is_test_mode() && updated.test_end_date.is_none() {
                updated.set_test_end_date();
                let test_end_date = updated.test_end_date.ok_or_else(|| {
                    AppError::internal_error(
                        "test_end_date should be set after set_test_end_date()",
                        None,
                    )
                })?;
                let _ = repo.update_test_end_date(id, test_end_date).await;
            }

            let response = build_platform_response(updated);

            info!("OpenAPI platform updated successfully: {}", response.name);
            Ok(success_response_with_message(
                "OpenAPI platform updated successfully",
                Some(response),
            ))
        },
        Err(e) => {
            warn!("OpenAPI platform not found for update: {} - {:?}", id, e);
            Err(AppError::not_found_error(
                "OpenAPI platform not found".to_string(),
            ))
        },
    }
}

#[utoipa::path(
    path = "/api/openapi/platforms/{id}/status",
    put,
    responses(
        (status = 200, description = "OpenAPI platform status updated successfully", body = ApiResponse<OpenapiPlatformResponse>),
        (status = 404, description = "OpenAPI platform not found", body = ApiResponse<()>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn update_openapi_platform_status(
    openapi_platform_use_cases: web::Data<Arc<OpenapiPlatformUseCases>>,
    id: web::Path<i32>,
    status: web::Json<serde_json::Value>,
) -> AppResult<HttpResponse> {
    let id = id.into_inner();
    let new_status = status
        .get("status")
        .and_then(|s| s.as_str())
        .unwrap_or("active");

    match openapi_platform_use_cases
        .update_status(id, new_status)
        .await
    {
        Ok(updated_platform) => {
            let response = build_platform_response(updated_platform);

            info!(
                "OpenAPI platform status updated successfully: {}",
                response.name
            );
            Ok(success_response_with_message(
                "OpenAPI platform status updated successfully",
                Some(response),
            ))
        },
        Err(e) => {
            warn!(
                "OpenAPI platform not found for status update: {} - {:?}",
                id, e
            );
            Err(AppError::not_found_error(
                "OpenAPI platform not found".to_string(),
            ))
        },
    }
}

#[utoipa::path(
    path = "/api/openapi/platforms/{id}",
    delete,
    responses(
        (status = 200, description = "OpenAPI platform deleted successfully", body = ApiResponse<()>),
        (status = 404, description = "OpenAPI platform not found", body = ApiResponse<()>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn delete_openapi_platform(
    openapi_platform_use_cases: web::Data<Arc<OpenapiPlatformUseCases>>,
    id: web::Path<i32>,
) -> AppResult<HttpResponse> {
    let id = id.into_inner();

    match openapi_platform_use_cases.delete(id).await {
        Ok(true) => {
            info!("OpenAPI platform deleted successfully: {}", id);
            Ok(empty_success_response())
        },
        Ok(false) | Err(_) => {
            warn!("OpenAPI platform not found for deletion: {}", id);
            Err(AppError::not_found_error(
                "OpenAPI platform not found".to_string(),
            ))
        },
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct PushRequest {
    pub event_type: String,
    pub data: serde_json::Value,
}

#[utoipa::path(
    path = "/api/openapi/platforms/{id}/push",
    post,
    request_body = PushRequest,
    responses(
        (status = 200, description = "Data pushed successfully"),
        (status = 404, description = "Platform not found"),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn push_data_to_platform(
    pool: web::Data<sqlx::PgPool>,
    openapi_platform_use_cases: web::Data<Arc<OpenapiPlatformUseCases>>,
    id: web::Path<i32>,
    body: web::Json<PushRequest>,
) -> AppResult<HttpResponse> {
    let id = id.into_inner();
    let platform = openapi_platform_use_cases
        .get_by_id(id)
        .await?
        .ok_or_else(|| AppError::not_found_error("Platform not found".to_string()))?;

    if !platform.is_active() {
        return Err(AppError::business_error("Platform is not active", None));
    }

    let service = PlatformIntegrationService::new(pool.into_inner());
    let payload = PushPayload {
        event_type: body.event_type.clone(),
        data: body.data.clone(),
        timestamp: Utc::now().format("%Y%m%d%H%M%S").to_string(),
        source: "carptms".to_string(),
    };

    let result = service.push_to_platform(&platform, &payload).await;

    Ok(success_response(Some(serde_json::json!({
        "platform_id": result.platform_id,
        "platform_name": result.platform_name,
        "success": result.success,
        "status_code": result.status_code,
        "error": result.error,
    }))))
}

#[utoipa::path(
    path = "/api/openapi/platforms/push-all",
    post,
    request_body = PushRequest,
    responses(
        (status = 200, description = "Data pushed to all platforms"),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn push_data_to_all_platforms(
    pool: web::Data<sqlx::PgPool>,
    body: web::Json<PushRequest>,
) -> AppResult<HttpResponse> {
    let service = PlatformIntegrationService::new(pool.into_inner());
    let payload = PushPayload {
        event_type: body.event_type.clone(),
        data: body.data.clone(),
        timestamp: Utc::now().format("%Y%m%d%H%M%S").to_string(),
        source: "carptms".to_string(),
    };

    let results = service.push_to_all_platforms(&payload).await;
    let success_count = results.iter().filter(|r| r.success).count();

    Ok(success_response(Some(serde_json::json!({
        "total": results.len(),
        "success": success_count,
        "failed": results.len() - success_count,
        "results": results,
    }))))
}

#[utoipa::path(
    path = "/api/openapi/platforms/pull",
    post,
    request_body = PullRequest,
    responses(
        (status = 200, description = "Data pulled successfully"),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn pull_data_from_endpoint(
    pool: web::Data<sqlx::PgPool>,
    body: web::Json<PullRequest>,
) -> AppResult<HttpResponse> {
    let service = PlatformIntegrationService::new(pool.into_inner());
    let result = service.pull_from_endpoint(&body).await;

    Ok(success_response(Some(serde_json::json!({
        "success": result.success,
        "status_code": result.status_code,
        "data": result.data,
        "error": result.error,
    }))))
}

#[utoipa::path(
    path = "/api/openapi/platforms/{id}/test",
    post,
    responses(
        (status = 200, description = "Connection test result"),
        (status = 404, description = "Platform not found"),
        (status = 500, description = "Internal server error")
    )
)]
pub async fn test_platform_connection(
    pool: web::Data<sqlx::PgPool>,
    openapi_platform_use_cases: web::Data<Arc<OpenapiPlatformUseCases>>,
    id: web::Path<i32>,
) -> AppResult<HttpResponse> {
    let id = id.into_inner();
    let platform = openapi_platform_use_cases
        .get_by_id(id)
        .await?
        .ok_or_else(|| AppError::not_found_error("Platform not found".to_string()))?;

    let service = PlatformIntegrationService::new(pool.into_inner());
    let payload = PushPayload {
        event_type: "ping".to_string(),
        data: serde_json::json!({}),
        timestamp: Local::now().format("%Y%m%d%H%M%S").to_string(),
        source: "carptms".to_string(),
    };

    let result = service.push_to_platform(&platform, &payload).await;

    Ok(success_response(Some(serde_json::json!({
        "platform_id": result.platform_id,
        "platform_name": result.platform_name,
        "connected": result.success,
        "status_code": result.status_code,
        "error": result.error,
    }))))
}

fn build_platform_response(platform: OpenapiPlatform) -> OpenapiPlatformResponse {
    OpenapiPlatformResponse {
        id: platform.id,
        name: platform.name,
        url: platform.url,
        api_key: platform.api_key,
        app_secret: platform.app_secret,
        auth_type: platform.auth_type,
        push_endpoint: platform.push_endpoint,
        event_types: platform.event_types,
        status: platform.status,
        push_mode: platform.push_mode,
        vehicle_ids: platform.vehicle_ids,
        push_time: platform.push_time,
        push_interval_minutes: platform.push_interval_minutes,
        test_days: platform.test_days,
        test_end_date: platform.test_end_date,
        last_push_time: platform.last_push_time,
        push_status: platform.push_status,
        created_at: platform.created_at,
        updated_at: platform.updated_at,
    }
}

pub fn configure_openapi_platforms_routes(cfg: &mut web::ServiceConfig) {
    cfg.route("/openapi/platforms", web::get().to(get_openapi_platforms))
        .route(
            "/openapi/platforms",
            web::post().to(create_openapi_platform),
        )
        .route(
            "/openapi/platforms/push-all",
            web::post().to(push_data_to_all_platforms),
        )
        .route(
            "/openapi/platforms/pull",
            web::post().to(pull_data_from_endpoint),
        )
        .route(
            "/openapi/platforms/{id}",
            web::get().to(get_openapi_platform),
        )
        .route(
            "/openapi/platforms/{id}",
            web::put().to(update_openapi_platform),
        )
        .route(
            "/openapi/platforms/{id}",
            web::delete().to(delete_openapi_platform),
        )
        .route(
            "/openapi/platforms/{id}/status",
            web::put().to(update_openapi_platform_status),
        )
        .route(
            "/openapi/platforms/{id}/push",
            web::post().to(push_data_to_platform),
        );
}
