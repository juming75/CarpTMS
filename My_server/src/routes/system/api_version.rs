//! [Phase4-A3] API 版本发现端点
//!
//! `GET /api/versions` — 返回所有支持的 API 版本、当前版本、废弃信息。
//! 无需认证（运维/客户端诊断用）。

use actix_web::HttpResponse;
use serde::Serialize;

/// 版本信息
#[derive(Debug, Serialize)]
struct VersionInfo {
    version: String,
    status: String,
    deprecated: bool,
    description: String,
}

/// 版本发现响应
#[derive(Debug, Serialize)]
struct VersionDiscoveryResponse {
    versions: Vec<VersionInfo>,
    default: String,
    /// 版本协商方式: "path" (URL路径) + "header" (Accept Header)
    negotiation: Vec<String>,
    /// 自定义 MIME 类型格式
    accept_header_format: String,
}

/// `GET /api/versions` — 返回支持的 API 版本列表
pub async fn get_api_versions() -> HttpResponse {
    let response = VersionDiscoveryResponse {
        versions: vec![VersionInfo {
            version: "v1".into(),
            status: "current".into(),
            deprecated: false,
            description: "当前稳定版本 — 所有业务 API".into(),
        }],
        default: "v1".into(),
        negotiation: vec!["path".into(), "header".into()],
        accept_header_format: "application/vnd.carptms.v{N}+json".into(),
    };

    HttpResponse::Ok()
        .insert_header(("Cache-Control", "public, max-age=3600"))
        .json(response)
}

/// 配置版本发现路由（注册在顶层，无需认证）
pub fn configure_api_version_routes(cfg: &mut actix_web::web::ServiceConfig) {
    cfg.route("/api/versions", actix_web::web::get().to(get_api_versions));
}
