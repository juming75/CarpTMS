//! 安全域路由
//!
//! 认证（登录/登出/Token 管理）和安全 SIEM 监控。

pub mod auth;
pub mod security_siem;

use actix_web::web;

/// 配置安全域认证路由（在 /api scope 外调用，无需认证）
pub fn configure_auth_scope(cfg: &mut web::ServiceConfig) {
    cfg.configure(auth::configure_auth_routes);
}

/// 配置安全域 SIEM 路由（在认证 scope 内调用）
pub fn configure_security_routes(cfg: &mut web::ServiceConfig) {
    cfg.configure(security_siem::configure_security_siem_routes);
}
