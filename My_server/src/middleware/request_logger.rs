use actix_web::{
    dev::{forward_ready, Service, ServiceRequest, ServiceResponse, Transform},
    Error, HttpMessage,
};
use futures::future::LocalBoxFuture;
use std::future::{ready, Ready};
use std::sync::Arc;
use tracing::info_span;
use tracing::{info, warn};
use uuid::Uuid;

// 日志中间件结构体
pub struct RequestLogger;

// 中间件工厂实现
impl RequestLogger {
    pub fn new() -> Self {
        Self
    }
}

// 添加Default实现
impl Default for RequestLogger {
    fn default() -> Self {
        Self::new()
    }
}

// 中间件转换实现
impl<S, B> Transform<S, ServiceRequest> for RequestLogger
where
    S: Service<ServiceRequest, Response = ServiceResponse<B>, Error = Error> + 'static,
    S::Future: 'static,
    B: 'static,
{
    type Response = ServiceResponse<B>;
    type Error = Error;
    type InitError = ();
    type Transform = RequestLoggerService<S>;
    type Future = Ready<Result<Self::Transform, Self::InitError>>;

    fn new_transform(&self, service: S) -> Self::Future {
        ready(Ok(RequestLoggerService {
            service: Arc::new(service),
        }))
    }
}

// 中间件服务结构体
pub struct RequestLoggerService<S> {
    service: Arc<S>,
}

// 中间件服务实现
impl<S, B> Service<ServiceRequest> for RequestLoggerService<S>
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
        let service = Arc::clone(&self.service);

        // 获取请求信息
        let method = req.method().clone();
        let path = req.path().to_string();
        let remote_addr = req
            .connection_info()
            .realip_remote_addr()
            .unwrap_or("unknown")
            .to_string();

        // Phase 4.3: 全链路 trace_id
        // - 生成本地 trace_id 和 span_id
        // - 从上游 X-Trace-ID / X-Request-ID 头继承 trace_id
        let trace_id = {
            let headers = req.headers();
            let upstream_trace = headers
                .get("x-trace-id")
                .and_then(|v| v.to_str().ok())
                .filter(|s| !s.is_empty());
            let upstream_request = headers
                .get("x-request-id")
                .and_then(|v| v.to_str().ok())
                .filter(|s| !s.is_empty());
            upstream_trace
                .or(upstream_request)
                .map(|s| s.to_string())
                .unwrap_or_else(|| crate::monitoring::tracing::generate_trace_id())
        };
        let span_id = crate::monitoring::tracing::generate_span_id();
        let request_id = Uuid::new_v4().to_string();

        // 缓存 trace 上下文供 get_trace_id() 使用
        crate::monitoring::tracing::cache_trace_context(trace_id.clone(), span_id.clone());

        // 创建日志 span，包含全链路追踪字段
        let span = info_span!("request",
            trace_id = %trace_id,
            span_id = %span_id,
            request_id = %request_id,
            method = %method,
            path = %path,
            remote_addr = %remote_addr
        );

        let _enter = span.enter();

        // 记录请求开始
        info!("Request started");

        Box::pin(async move {
            // 将 trace_id、request_id 添加到请求扩展
            req.extensions_mut().insert(request_id.clone());
            req.extensions_mut().insert(trace_id.clone());

            // 继续处理请求
            let mut res = service.call(req).await;

            // 记录响应
            match &mut res {
                Ok(res) => {
                    let status = res.status();
                    info!("Request completed with status: {}", status);

                    // 将 trace 信息添加到响应头（便于前端和上游追踪）
                    let headers = res.headers_mut();
                    if let Ok(val) = actix_web::http::header::HeaderValue::from_str(&request_id) {
                        headers.insert(
                            actix_web::http::header::HeaderName::from_static("x-request-id"),
                            val,
                        );
                    }
                    if let Ok(val) = actix_web::http::header::HeaderValue::from_str(&trace_id) {
                        headers.insert(
                            actix_web::http::header::HeaderName::from_static("x-trace-id"),
                            val,
                        );
                    }
                },
                Err(e) => {
                    warn!("Request failed with error: {:?}", e);
                },
            }

            res
        })
    }
}
