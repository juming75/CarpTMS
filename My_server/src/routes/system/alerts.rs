//! Alerts routes - delegates to AlertApplicationService

use actix_web::{web, HttpResponse};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

use crate::application::services::alert_service::{AlertApplicationService, AlertQuery};
use crate::errors::{success_response, AppResult};

pub use crate::application::services::alert_service::AlertStats;

#[derive(Debug, Deserialize)]
pub struct ProcessAlertRequest {
    pub processing_result: Option<String>,
    pub processing_notes: Option<String>,
    pub processing_operator: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct BatchProcessRequest {
    pub alert_ids: Vec<i32>,
    pub processing_result: Option<String>,
    pub processing_notes: Option<String>,
    pub processing_operator: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct QuickProcessByTypeRequest {
    pub processing_result: Option<String>,
    pub processing_notes: Option<String>,
    pub processing_operator: Option<String>,
}

#[utoipa::path(
    get,
    path = "/api/v1/alerts/stats",
    tag = "Alerts",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_alert_stats(
    service: web::Data<Arc<AlertApplicationService>>,
) -> AppResult<HttpResponse> {
    let stats = service.get_alert_stats().await?;
    Ok(success_response(json!({
        "total": stats.total,
        "unprocessed": stats.unprocessed,
        "processed": stats.processed,
        "critical": stats.critical
    })))
}

#[utoipa::path(
    get,
    path = "/api/v1/alerts",
    tag = "Alerts",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_alerts(
    service: web::Data<Arc<AlertApplicationService>>,
    query: web::Query<AlertQuery>,
) -> AppResult<HttpResponse> {
    let response = service.get_alerts(query.into_inner()).await?;
    Ok(success_response(response))
}

#[utoipa::path(
    get,
    path = "/api/v1/alerts/quick-process",
    tag = "Alerts",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_quick_process(
    service: web::Data<Arc<AlertApplicationService>>,
) -> AppResult<HttpResponse> {
    let items = service.get_quick_process().await?;
    Ok(success_response(items))
}

#[utoipa::path(
    get,
    path = "/api/v1/alerts/trend",
    tag = "Alerts",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_alert_trend(
    service: web::Data<Arc<AlertApplicationService>>,
) -> AppResult<HttpResponse> {
    let trend = service.get_alert_trend().await?;
    Ok(success_response(trend))
}

#[utoipa::path(
    get,
    path = "/api/v1/alerts/types",
    tag = "Alerts",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_alert_types(
    service: web::Data<Arc<AlertApplicationService>>,
) -> AppResult<HttpResponse> {
    let types = service.get_alert_types().await?;
    Ok(success_response(types))
}

#[utoipa::path(
    put,
    path = "/api/v1/alerts/{id}/process",
    tag = "Alerts",
    params(("id" = i32, Path, description = "ID")),
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn process_alert(
    service: web::Data<Arc<AlertApplicationService>>,
    id: web::Path<i32>,
    data: web::Json<ProcessAlertRequest>,
) -> AppResult<HttpResponse> {
    let rows_affected = service
        .process_alert(
            *id,
            data.processing_result.clone(),
            data.processing_notes.clone(),
            data.processing_operator.clone(),
        )
        .await?;
    Ok(success_response(json!({
        "success": true,
        "rows_affected": rows_affected
    })))
}

#[utoipa::path(
    put,
    path = "/api/v1/alerts/batch-process",
    tag = "Alerts",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn batch_process(
    service: web::Data<Arc<AlertApplicationService>>,
    data: web::Json<BatchProcessRequest>,
) -> AppResult<HttpResponse> {
    let rows_affected = service
        .batch_process(
            &data.alert_ids,
            data.processing_result.clone(),
            data.processing_notes.clone(),
            data.processing_operator.clone(),
        )
        .await?;
    Ok(success_response(json!({
        "success": true,
        "rows_affected": rows_affected
    })))
}

#[utoipa::path(
    put,
    path = "/api/v1/alerts/quick-process/{alert_type}",
    tag = "Alerts",
    params(("alert_type" = String, Path, description = "报警类型")),
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn quick_process_by_type(
    service: web::Data<Arc<AlertApplicationService>>,
    alert_type: web::Path<String>,
    data: web::Json<QuickProcessByTypeRequest>,
) -> AppResult<HttpResponse> {
    let rows_affected = service
        .quick_process_by_type(
            &alert_type,
            data.processing_result.clone(),
            data.processing_notes.clone(),
            data.processing_operator.clone(),
        )
        .await?;
    Ok(success_response(json!({
        "success": true,
        "rows_affected": rows_affected
    })))
}

pub fn configure_alert_routes(cfg: &mut web::ServiceConfig) {
    cfg.route("/alerts/stats", web::get().to(get_alert_stats))
        .route("/alerts", web::get().to(get_alerts))
        .route("/alerts/quick-process", web::get().to(get_quick_process))
        .route("/alerts/trend", web::get().to(get_alert_trend))
        .route("/alerts/types", web::get().to(get_alert_types))
        .route("/alerts/{id}/process", web::put().to(process_alert))
        .route("/alerts/batch-process", web::put().to(batch_process))
        .route(
            "/alerts/quick-process/{alert_type}",
            web::put().to(quick_process_by_type),
        );
}
