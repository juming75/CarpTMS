//! 租户中间件
//!
//! 自动从请求中解析租户上下文并注入到 actix-web 扩展中。

use super::context::TenantContext;
use super::resolver::{CompositeTenantResolver, TenantResolver};
use actix_web::{
    dev::{forward_ready, Service, ServiceRequest, ServiceResponse, Transform},
    Error, HttpMessage,
};
use futures_util::future::{ready, LocalBoxFuture, Ready};
use std::rc::Rc;
use std::sync::Arc;

/// 租户中间件 — 自动解析并注入 TenantContext
pub struct TenantMiddleware {
    resolver: Arc<CompositeTenantResolver>,
}

impl TenantMiddleware {
    /// 使用默认解析链创建 (JWT → Header)
    pub fn new() -> Self {
        Self {
            resolver: Arc::new(CompositeTenantResolver::default_chain()),
        }
    }

    /// 使用自定义解析器创建
    pub fn with_resolver(resolver: CompositeTenantResolver) -> Self {
        Self {
            resolver: Arc::new(resolver),
        }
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
            resolver: self.resolver.clone(),
        }))
    }
}

pub struct TenantMiddlewareService<S> {
    service: Rc<S>,
    resolver: Arc<CompositeTenantResolver>,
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
        let resolver = self.resolver.clone();

        // 同步解析租户上下文 (在异步块外执行)
        let tenant_ctx = resolver.as_ref().resolve(req.request());
        let ctx = tenant_ctx.unwrap_or_default();

        Box::pin(async move {
            // 注入到请求扩展中
            req.extensions_mut().insert(ctx);

            // 记录租户信息到 tracing
            if let Some(ctx) = req.extensions().get::<TenantContext>() {
                tracing::Span::current().record("tenant_id", ctx.tenant_id.as_i32());
                if let Some(user_id) = ctx.user_id {
                    tracing::Span::current().record("user_id", user_id);
                }
            }

            service.call(req).await
        })
    }
}

/// 便捷函数: 从请求中提取租户上下文
pub fn extract_tenant(req: &actix_web::HttpRequest) -> TenantContext {
    req.extensions()
        .get::<TenantContext>()
        .cloned()
        .unwrap_or_default()
}
