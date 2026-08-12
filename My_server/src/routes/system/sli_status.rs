//! # SLI/SLO 状态端点
//!
//! Phase4-C4: 运维诊断端点，返回 SLI 当前值和 SLO 达标状态。
//!
//! - `GET /api/sli/status` — 所有 SLI 当前值 + SLO 评估
//! - `GET /api/sli/error-budget` — 错误预算消耗详情
//!
//! 无需认证（运维诊断用，同 service-bus 路由策略）

use actix_web::{web, HttpResponse};
use serde_json::json;

use crate::monitoring::error_budget::get_tracker_snapshot;
use crate::monitoring::sli::ServiceLevelIndicators;
use crate::monitoring::slo::{SloConfig, SloReport};

/// GET /api/sli/status
///
/// 返回所有 SLI 当前值 + SLO 达标状态
#[utoipa::path(
    get,
    path = "/api/sli/status",
    tag = "SLI",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_sli_status() -> HttpResponse {
    // 优先使用后台追踪器的最新快照
    if let Some(snapshot) = get_tracker_snapshot() {
        return HttpResponse::Ok().json(json!({
            "source": "tracker_cache",
            "sli": snapshot.latest_sli,
            "slo_report": snapshot.latest_report,
        }));
    }

    // 追踪器未启动时实时采集
    let sli = ServiceLevelIndicators::collect();
    let config = SloConfig::default();
    let report = SloReport::evaluate(&sli, &config);

    HttpResponse::Ok().json(json!({
        "source": "live",
        "sli": sli,
        "slo_report": report,
    }))
}

/// GET /api/sli/error-budget
///
/// 返回错误预算消耗详情
#[utoipa::path(
    get,
    path = "/api/sli/error-budget",
    tag = "SLI",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_error_budget() -> HttpResponse {
    if let Some(snapshot) = get_tracker_snapshot() {
        if let Some(ref report) = snapshot.latest_report {
            return HttpResponse::Ok().json(json!({
                "source": "tracker_cache",
                "error_budget": report.error_budget,
                "evaluated_at": report.evaluated_at,
            }));
        }
    }

    // 实时计算
    let sli = ServiceLevelIndicators::collect();
    let config = SloConfig::default();
    let report = SloReport::evaluate(&sli, &config);

    HttpResponse::Ok().json(json!({
        "source": "live",
        "error_budget": report.error_budget,
        "evaluated_at": report.evaluated_at,
    }))
}

/// 注册 SLI/SLO 路由（无需认证）
pub fn configure_sli_routes(cfg: &mut web::ServiceConfig) {
    cfg.route("/api/sli/status", web::get().to(get_sli_status))
        .route("/api/sli/error-budget", web::get().to(get_error_budget));
}
