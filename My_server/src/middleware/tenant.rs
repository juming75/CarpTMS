//! 多租户中间件（Phase 8.9 — 中间件层入口）
//!
//! 提供轻量级 `TenantInfo` 与 `TenantMiddleware`，从 JWT Claims 或
//! `X-Tenant-Id` 请求头中提取租户信息并注入请求扩展。
//!
//! 注意：完整的租户上下文（含数据范围/部门/超级管理员）由
//! `crate::tenant::middleware::TenantMiddleware` 提供，本模块仅做
//! 中间件命名空间下的便捷入口与 `TenantInfo`（含 plan/max_devices）定义。

use actix_web::{
    dev::{forward_ready, Service, ServiceRequest, ServiceResponse, Transform},
    Error, HttpMessage,
};
use futures_util::future::{ready, LocalBoxFuture, Ready};
use std::rc::Rc;

use crate::utils::jwt::Claims;

/// 租户套餐
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TenantPlan {
    /// 免费版
    Free,
    /// 专业版
    Pro,
    /// 企业版
    Enterprise,
}

impl Default for TenantPlan {
    fn default() -> Self {
        Self::Free
    }
}

impl TenantPlan {
    /// 从字符串解析套餐
    pub fn from_str(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "pro" => Self::Pro,
            "enterprise" => Self::Enterprise,
            _ => Self::Free,
        }
    }
}

/// 租户信息 — 中间件层使用的轻量结构（含套餐与设备上限）
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TenantInfo {
    /// 租户 ID
    pub tenant_id: i64,
    /// 租户名称
    pub tenant_name: String,
    /// 套餐
    #[serde(default)]
    pub plan: TenantPlan,
    /// 最大设备数
    #[serde(default = "default_max_devices")]
    pub max_devices: i32,
}

fn default_max_devices() -> i32 {
    100
}

impl Default for TenantInfo {
    fn default() -> Self {
        Self {
            tenant_id: 1,
            tenant_name: "Default Tenant".to_string(),
            plan: TenantPlan::default(),
            max_devices: 100,
        }
    }
}

/// 多租户中间件 — 从 JWT 或请求头提取租户信息并注入扩展
pub struct TenantMiddleware;

impl TenantMiddleware {
    pub fn new() -> Self {
        Self
    }
}

impl Default for TenantMiddleware {
    fn default() -> Self {
        Self::new()
    }
}

impl<S, B> Transform<S, ServiceRequest> for TenantMiddleware
where
    S: Service<ServiceRequest, Response = ServiceResponse<B>, Error = Error> + 'static,
    S::Future: 'static,
    B: 'static,
{
    type Response = ServiceResponse<B>;
    type Error = Error;
    type InitError = ();
    type Transform = TenantMiddlewareService<S>;
    type Future = Ready<Result<Self::Transform, Self::InitError>>;

    fn new_transform(&self, service: S) -> Self::Future {
        ready(Ok(TenantMiddlewareService {
            service: Rc::new(service),
        }))
    }
}

pub struct TenantMiddlewareService<S> {
    service: Rc<S>,
}

impl<S, B> Service<ServiceRequest> for TenantMiddlewareService<S>
where
    S: Service<ServiceRequest, Response = ServiceResponse<B>, Error = Error> + 'static,
    S::Future: 'static,
    B: 'static,
{
    type Response = ServiceResponse<B>;
    type Error = Error;
    type Future = LocalBoxFuture<'static, Result<Self::Response, Self::Error>>;

    forward_ready!(service);

    fn call(&self, req: ServiceRequest) -> Self::Future {
        let service = self.service.clone();
        let info = extract_tenant(&req).unwrap_or_default();
        // 注入到请求扩展中，下游处理器可通过 req.extensions().get::<TenantInfo>() 获取
        req.extensions_mut().insert(info);

        Box::pin(async move { service.call(req).await })
    }
}

/// 从 JWT Claims 或 X-Tenant-Id 请求头提取租户信息
///
/// 优先级：JWT Claims（已由认证中间件注入扩展）> X-Tenant-Id 请求头 > 默认租户
pub fn extract_tenant(req: &ServiceRequest) -> Result<TenantInfo, Error> {
    // 1. 优先从 JWT Claims 提取（认证中间件已将 Claims 注入请求扩展）
    if let Some(claims) = req.extensions().get::<Claims>() {
        let tenant_id = claims.tenant_id.unwrap_or(claims.group_id) as i64;
        let tenant_name = claims.organization.clone().unwrap_or_else(|| "unknown".to_string());
        return Ok(TenantInfo {
            tenant_id,
            tenant_name,
            plan: TenantPlan::default(),
            max_devices: 100,
        });
    }

    // 2. 从 X-Tenant-Id 请求头提取（服务间内部调用场景）
    if let Some(header_val) = req.headers().get("X-Tenant-Id") {
        if let Ok(s) = header_val.to_str() {
            if let Ok(tid) = s.parse::<i64>() {
                return Ok(TenantInfo {
                    tenant_id: tid,
                    tenant_name: "header-resolved".to_string(),
                    plan: TenantPlan::default(),
                    max_devices: 100,
                });
            }
        }
    }

    // 3. 默认租户（未认证或未携带租户标识）
    Ok(TenantInfo::default())
}

/// 生成 Redis 键命名空间前缀，用于租户级数据隔离
///
/// 用法：`format!("{}vehicle:{}", tenant_pool_key(tid), vid)`
pub fn tenant_pool_key(tenant_id: i64) -> String {
    format!("tenant:{}:", tenant_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tenant_pool_key() {
        assert_eq!(tenant_pool_key(1), "tenant:1:");
        assert_eq!(tenant_pool_key(42), "tenant:42:");
    }

    #[test]
    fn test_tenant_plan_from_str() {
        assert_eq!(TenantPlan::from_str("free"), TenantPlan::Free);
        assert_eq!(TenantPlan::from_str("PRO"), TenantPlan::Pro);
        assert_eq!(TenantPlan::from_str("Enterprise"), TenantPlan::Enterprise);
        assert_eq!(TenantPlan::from_str("unknown"), TenantPlan::Free);
    }

    #[test]
    fn test_tenant_info_default() {
        let info = TenantInfo::default();
        assert_eq!(info.tenant_id, 1);
        assert_eq!(info.tenant_name, "Default Tenant");
        assert_eq!(info.plan, TenantPlan::Free);
        assert_eq!(info.max_devices, 100);
    }
}
