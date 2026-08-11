//! Cookie 工具函数
//!
//! 提供认证相关的 Cookie 构建函数

use actix_web::cookie::{time::Duration, Cookie, SameSite};
use actix_web::HttpRequest;

/// 根据环境决定 cookie 是否启用 Secure 标志
/// 默认返回 false（非安全模式），仅在显式设置 COOKIE_SECURE=true 时启用
/// 注意：Secure 标志要求 HTTPS，HTTP 环境下设置会导致浏览器拒绝 Cookie
pub fn secure_cookie() -> bool {
    use std::env;

    // 仅在显式配置时启用 Secure（需要 HTTPS）
    env::var("COOKIE_SECURE")
        .map(|v| v == "true" || v == "1")
        .unwrap_or(false)
}

/// 构建 access_token Cookie（HttpOnly，24小时）
pub fn build_access_cookie(token: &str) -> Cookie<'static> {
    Cookie::build("access_token", token.to_owned())
        .path("/")
        .http_only(true)
        .secure(secure_cookie())
        .same_site(SameSite::Strict)
        .max_age(Duration::hours(24))
        .finish()
}

/// 构建 refresh_token Cookie（HttpOnly，7天）
pub fn build_refresh_cookie(token: &str) -> Cookie<'static> {
    Cookie::build("refresh_token", token.to_owned())
        .path("/")
        .http_only(true)
        .secure(secure_cookie())
        .same_site(SameSite::Strict)
        .max_age(Duration::days(7))
        .finish()
}

/// 构建 auth_check Cookie（非 HttpOnly，1小时）
/// 使用 SameSite=Lax 确保跨域场景下也能正常工作
pub fn build_auth_check_cookie() -> Cookie<'static> {
    Cookie::build("auth_check", "1")
        .path("/")
        .http_only(false)
        .secure(secure_cookie())
        .same_site(SameSite::Lax)
        .max_age(Duration::hours(1))
        .finish()
}

/// 从请求中提取指定 Cookie 值
pub fn extract_cookie(req: &HttpRequest, name: &str) -> Option<String> {
    req.cookie(name)
        .map(|c| c.value().trim().to_string())
        .filter(|s| !s.is_empty())
}
