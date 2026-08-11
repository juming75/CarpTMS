//! 租户解析器
//!
//! 从请求中提取租户信息，支持多种解析策略。

use super::context::{TenantContext, TenantId};
use actix_web::HttpMessage;

/// 租户解析策略
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TenantResolveStrategy {
    /// 从 JWT claim 中提取 (org_id / tenant_id)
    JwtClaim,
    /// 从子域名中提取 (tenant1.example.com)
    Subdomain,
    /// 从请求头中提取 (X-Tenant-ID)
    Header,
    /// 从 URL 路径中提取 (/api/tenant/{tenant_id}/...)
    PathSegment,
}

/// 租户解析器 trait
pub trait TenantResolver: Send + Sync {
    /// 解析租户上下文 (同步版本，从请求扩展中提取)
    fn resolve(&self, request: &actix_web::HttpRequest) -> Option<TenantContext>;
}

/// 基于 JWT claim 的租户解析器
pub struct JwtTenantResolver;

impl JwtTenantResolver {
    pub fn new() -> Self {
        Self
    }
}

impl Default for JwtTenantResolver {
    fn default() -> Self {
        Self::new()
    }
}

impl TenantResolver for JwtTenantResolver {
    fn resolve(&self, req: &actix_web::HttpRequest) -> Option<TenantContext> {
        // 从请求扩展中获取已认证的 JWT payload
        let extensions = req.extensions();
        let claims = extensions.get::<crate::utils::jwt::Claims>()?;

        let tenant_id = claims.tenant_id.unwrap_or(claims.group_id);
        let tenant_name = claims.organization.clone().unwrap_or_default();

        let user_id: i32 = claims.sub.parse().ok()?;
        let mut ctx = TenantContext::new(TenantId::new(tenant_id), tenant_name)
            .with_user(user_id, claims.department_id);

        // 解析数据范围
        if let Some(scope) = &claims.data_scope {
            let data_scope = match scope.as_str() {
                "all" => super::context::DataScope::All,
                "department" => super::context::DataScope::Department,
                "department_and_below" => super::context::DataScope::DepartmentAndBelow,
                _ => super::context::DataScope::SelfOnly,
            };
            ctx = ctx.with_data_scope(data_scope);
        }

        // 超级管理员检查
        if claims.is_admin.unwrap_or(false) {
            ctx = ctx.as_super_admin();
        }

        Some(ctx)
    }
}

/// 基于请求头的租户解析器 (用于服务间内部调用)
pub struct HeaderTenantResolver {
    header_name: String,
}

impl HeaderTenantResolver {
    pub fn new() -> Self {
        Self {
            header_name: "X-Tenant-ID".to_string(),
        }
    }

    pub fn with_header(header_name: impl Into<String>) -> Self {
        Self {
            header_name: header_name.into(),
        }
    }
}

impl Default for HeaderTenantResolver {
    fn default() -> Self {
        Self::new()
    }
}

impl TenantResolver for HeaderTenantResolver {
    fn resolve(&self, req: &actix_web::HttpRequest) -> Option<TenantContext> {
        let header_value = req.headers().get(&self.header_name)?.to_str().ok()?;
        let tenant_id: i32 = header_value.parse().ok()?;
        Some(TenantContext::new(TenantId::new(tenant_id), "unknown"))
    }
}

/// 组合解析器 — 按优先级尝试多种策略
pub struct CompositeTenantResolver {
    resolvers: Vec<Box<dyn TenantResolver>>,
}

impl CompositeTenantResolver {
    pub fn new() -> Self {
        Self {
            resolvers: Vec::new(),
        }
    }

    /// 添加解析器
    pub fn add<R: TenantResolver + 'static>(mut self, resolver: R) -> Self {
        self.resolvers.push(Box::new(resolver));
        self
    }

    /// 创建默认组合解析器 (JWT → Header)
    pub fn default_chain() -> Self {
        Self::new()
            .add(JwtTenantResolver::new())
            .add(HeaderTenantResolver::new())
    }
}

impl Default for CompositeTenantResolver {
    fn default() -> Self {
        Self::default_chain()
    }
}

impl TenantResolver for CompositeTenantResolver {
    fn resolve(&self, req: &actix_web::HttpRequest) -> Option<TenantContext> {
        for resolver in &self.resolvers {
            if let Some(ctx) = resolver.resolve(req) {
                return Some(ctx);
            }
        }
        None
    }
}
