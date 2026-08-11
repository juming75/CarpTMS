//! Settings routes - delegates to SettingsApplicationService

use actix_web::{web, HttpMessage, HttpRequest, HttpResponse};
use std::sync::Arc;
use tracing::info;

use crate::application::services::audit_log_service::AuditLogService;
use crate::application::services::settings_service::SettingsApplicationService;
use crate::errors::{success_response_with_message, AppResult};
use crate::middleware::auth::Claims;

// Re-export types from service for utoipa compatibility
pub use crate::application::services::settings_service::{
    AuditContext, CommunicationSettings, SystemSettings,
};

// 获取系统设置
#[utoipa::path(
    path = "/api/settings",
    get,
    responses(
        (status = 200, description = "System settings fetched successfully"),
        (status = 401, description = "Unauthorized")
    )
)]
pub async fn get_settings(
    service: web::Data<Arc<SettingsApplicationService>>,
) -> AppResult<HttpResponse> {
    info!("Fetching system settings");
    let settings = service.get_settings().await?;
    Ok(success_response_with_message(
        "System settings fetched successfully",
        Some(settings),
    ))
}

// 更新系统设置
#[utoipa::path(
    path = "/api/settings",
    put,
    request_body = SystemSettings,
    responses(
        (status = 200, description = "System settings updated successfully"),
        (status = 401, description = "Unauthorized"),
        (status = 403, description = "Forbidden")
    )
)]
pub async fn update_settings(
    req: HttpRequest,
    service: web::Data<Arc<SettingsApplicationService>>,
    _audit_log_service: web::Data<AuditLogService>,
    settings: web::Json<SystemSettings>,
) -> AppResult<HttpResponse> {
    info!("Updating system settings: {:?}", settings);

    let old_settings = service.get_settings().await?;
    let old_value = serde_json::to_value(old_settings)?;

    let settings_data = settings.into_inner();
    let new_value = serde_json::to_value(&settings_data)?;

    let ip_address = req
        .connection_info()
        .realip_remote_addr()
        .map(|s| s.to_string());
    let user_agent = req
        .headers()
        .get("user-agent")
        .and_then(|h| h.to_str().ok())
        .map(|s| s.to_string());

    let user_id = req
        .extensions()
        .get::<Claims>()
        .and_then(|claims| claims.sub.parse::<i32>().ok());

    let audit_ctx = crate::application::services::settings_service::AuditContext {
        user_id,
        setting_type: "system".to_string(),
        old_value: Some(old_value),
        new_value: Some(new_value),
        ip_address,
        user_agent,
    };

    let updated = service
        .update_settings_with_audit(settings_data, &audit_ctx)
        .await?;

    Ok(success_response_with_message(
        "System settings updated successfully",
        Some(updated),
    ))
}

// 获取通信设置
#[utoipa::path(
    path = "/api/settings/communication",
    get,
    responses(
        (status = 200, description = "Communication settings fetched successfully"),
        (status = 401, description = "Unauthorized")
    )
)]
pub async fn get_communication_settings(
    service: web::Data<Arc<SettingsApplicationService>>,
) -> AppResult<HttpResponse> {
    info!("Fetching communication settings");
    let settings = service.get_communication_settings().await?;
    Ok(success_response_with_message(
        "Communication settings fetched successfully",
        Some(settings),
    ))
}

// 更新通信设置
#[utoipa::path(
    path = "/api/settings/communication",
    put,
    request_body = CommunicationSettings,
    responses(
        (status = 200, description = "Communication settings updated successfully"),
        (status = 401, description = "Unauthorized"),
        (status = 403, description = "Forbidden")
    )
)]
pub async fn update_communication_settings(
    req: HttpRequest,
    service: web::Data<Arc<SettingsApplicationService>>,
    _audit_log_service: web::Data<AuditLogService>,
    settings: web::Json<CommunicationSettings>,
) -> AppResult<HttpResponse> {
    info!("Updating communication settings: {:?}", settings);

    let old_settings = service.get_communication_settings().await?;
    let old_value = serde_json::to_value(old_settings)?;

    let settings_data = settings.into_inner();
    let new_value = serde_json::to_value(&settings_data)?;

    let ip_address = req
        .connection_info()
        .realip_remote_addr()
        .map(|s| s.to_string());
    let user_agent = req
        .headers()
        .get("user-agent")
        .and_then(|h| h.to_str().ok())
        .map(|s| s.to_string());

    let user_id = req
        .extensions()
        .get::<Claims>()
        .and_then(|claims| claims.sub.parse::<i32>().ok());

    let audit_ctx = crate::application::services::settings_service::AuditContext {
        user_id,
        setting_type: "communication".to_string(),
        old_value: Some(old_value),
        new_value: Some(new_value),
        ip_address,
        user_agent,
    };

    let updated = service
        .update_communication_settings_with_audit(settings_data, &audit_ctx)
        .await?;

    Ok(success_response_with_message(
        "Communication settings updated successfully",
        Some(updated),
    ))
}

// 重置系统设置为默认值
#[utoipa::path(
    path = "/api/settings/reset",
    post,
    responses(
        (status = 200, description = "Settings reset to defaults successfully"),
        (status = 401, description = "Unauthorized"),
        (status = 403, description = "Forbidden")
    )
)]
pub async fn reset_settings(
    req: HttpRequest,
    service: web::Data<Arc<SettingsApplicationService>>,
    _audit_log_service: web::Data<AuditLogService>,
) -> AppResult<HttpResponse> {
    info!("Resetting system settings to defaults");

    let old_settings = service.get_settings().await?;
    let old_value = serde_json::to_value(old_settings)?;

    let default_settings = SettingsApplicationService::default_system_settings();
    let new_value = serde_json::to_value(&default_settings)?;

    let ip_address = req
        .connection_info()
        .realip_remote_addr()
        .map(|s| s.to_string());
    let user_agent = req
        .headers()
        .get("user-agent")
        .and_then(|h| h.to_str().ok())
        .map(|s| s.to_string());

    let user_id = req
        .extensions()
        .get::<Claims>()
        .and_then(|claims| claims.sub.parse::<i32>().ok());

    let audit_ctx = crate::application::services::settings_service::AuditContext {
        user_id,
        setting_type: "system".to_string(),
        old_value: Some(old_value),
        new_value: Some(new_value),
        ip_address,
        user_agent,
    };

    let reset = service
        .update_settings_with_audit(default_settings.clone(), &audit_ctx)
        .await?;

    Ok(success_response_with_message(
        "Settings reset to defaults successfully",
        Some(reset),
    ))
}

// 获取组织品牌配置（OrganizationSettings.vue 使用）
#[utoipa::path(
    path = "/api/settings/org-config",
    get,
    responses(
        (status = 200, description = "Org config fetched successfully"),
        (status = 401, description = "Unauthorized")
    )
)]
pub async fn get_org_config(
    service: web::Data<Arc<SettingsApplicationService>>,
) -> AppResult<HttpResponse> {
    info!("Fetching org config");
    let value = service.get_setting_by_key("org_config").await?;
    Ok(success_response_with_message(
        "Org config fetched successfully",
        Some(value),
    ))
}

// 更新组织品牌配置
#[utoipa::path(
    path = "/api/settings/org-config",
    put,
    request_body = serde_json::Value,
    responses(
        (status = 200, description = "Org config updated successfully"),
        (status = 401, description = "Unauthorized")
    )
)]
pub async fn update_org_config(
    req: HttpRequest,
    service: web::Data<Arc<SettingsApplicationService>>,
    _audit_log_service: web::Data<AuditLogService>,
    body: web::Json<serde_json::Value>,
) -> AppResult<HttpResponse> {
    info!("Updating org config");

    let old_value = service.get_setting_by_key("org_config").await?;
    let new_value = body.into_inner();

    let ip_address = req
        .connection_info()
        .realip_remote_addr()
        .map(|s| s.to_string());
    let user_agent = req
        .headers()
        .get("user-agent")
        .and_then(|h| h.to_str().ok())
        .map(|s| s.to_string());

    let user_id = req
        .extensions()
        .get::<Claims>()
        .and_then(|claims| claims.sub.parse::<i32>().ok());

    let audit_ctx = AuditContext {
        user_id,
        setting_type: "org_config".to_string(),
        old_value: Some(old_value),
        new_value: Some(new_value.clone()),
        ip_address,
        user_agent,
    };

    let updated = service
        .update_setting_by_key_with_audit("org_config", new_value, &audit_ctx)
        .await?;

    Ok(success_response_with_message(
        "Org config updated successfully",
        Some(updated),
    ))
}

// 配置设置路由
pub fn configure_settings_routes(cfg: &mut web::ServiceConfig) {
    cfg.route("/settings", web::get().to(get_settings))
        .route("/settings", web::put().to(update_settings))
        .route("/settings/reset", web::post().to(reset_settings))
        .route("/settings/org-config", web::get().to(get_org_config))
        .route("/settings/org-config", web::put().to(update_org_config))
        .route(
            "/settings/communication",
            web::get().to(get_communication_settings),
        )
        .route(
            "/settings/communication",
            web::put().to(update_communication_settings),
        );
}
