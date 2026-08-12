//! 审计日志查询API路由
//!
//! ## DDD 改造 (P3)
//! 从直接依赖 `PgPool` 改为注入 `AuditUseCases`（Domain UseCase 层），
//! 通过 Repository Trait 解耦持久化实现。

use actix_web::{web, HttpResponse};
use serde::Deserialize;
use std::sync::Arc;

use crate::domain::use_cases::audit::service::AuditSearchParams;
use crate::domain::use_cases::audit::AuditUseCases;
use crate::errors::{success_response_with_message, AppError, AppResult};

/// 审计日志查询参数
#[derive(Debug, Deserialize)]
pub struct AuditQueryParams {
    pub page: Option<i32>,
    pub page_size: Option<i32>,
    pub user_id: Option<i32>,
    pub action: Option<String>,
    pub resource: Option<String>,
}

/// GET /api/audit/logs - 查询审计日志（DDD重构版）
#[utoipa::path(
    get,
    path = "/audit/logs",
    tag = "Audit",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_audit_logs(
    audit_uc: web::Data<Arc<AuditUseCases>>,
    query: web::Query<AuditQueryParams>,
) -> AppResult<HttpResponse> {
    let params = AuditSearchParams {
        user_id: query.user_id,
        action: query.action.clone(),
        resource: query.resource.clone(),
        page: query.page.unwrap_or(1),
        page_size: query.page_size.unwrap_or(20).min(100),
    };

    match audit_uc.search_logs(params).await {
        Ok(logs) => Ok(success_response_with_message("Audit logs retrieved", logs)),
        Err(e) => {
            tracing::error!("[AUDIT-API] 查询审计日志失败: {:?}", e);
            Err(AppError::db_error(
                &format!("查询审计日志失败: {}", e),
                None,
            ))
        },
    }
}

/// 配置审计日志路由
pub fn configure_routes(cfg: &mut web::ServiceConfig) {
    cfg.service(web::scope("/audit").route("/logs", web::get().to(get_audit_logs)));
}
