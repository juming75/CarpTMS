//! P1: 请求超时保护中间件
//!
//! 为所有 HTTP 请求设置全局超时限制，防止慢请求耗尽线程池。
//!
//! ## 使用
//! ```rust
//! use crate::middleware::request_timeout::RequestTimeout;
//! App::new().wrap(RequestTimeout::new(Duration::from_secs(30)))
//! ```

use std::future::{ready, Ready};
use std::rc::Rc;
use std::time::Duration;

use actix_web::{
    dev::{forward_ready, Service, ServiceRequest, ServiceResponse, Transform},
    error::InternalError,
    Error, HttpResponse,
};
use futures_util::future::LocalBoxFuture;
use tokio::time::timeout;

/// 请求超时中间件
///
/// 每个 HTTP 请求有 `duration` 完成时间，超时返回 `408 Request Timeout`。
pub struct RequestTimeout {
    duration: Duration,
}

impl RequestTimeout {
    pub fn new(duration: Duration) -> Self {
        Self { duration }
    }
}

impl<S, B> Transform<S, ServiceRequest> for RequestTimeout
where
    S: Service<ServiceRequest, Response = ServiceResponse<B>, Error = Error> + 'static,
    B: 'static,
{
    type Response = ServiceResponse<B>;
    type Error = Error;
    type Transform = RequestTimeoutMiddleware<S>;
    type InitError = ();
    type Future = Ready<Result<Self::Transform, Self::InitError>>;

    fn new_transform(&self, service: S) -> Self::Future {
        ready(Ok(RequestTimeoutMiddleware {
            service: Rc::new(service),
            duration: self.duration,
        }))
    }
}

pub struct RequestTimeoutMiddleware<S> {
    service: Rc<S>,
    duration: Duration,
}

impl<S, B> Service<ServiceRequest> for RequestTimeoutMiddleware<S>
where
    S: Service<ServiceRequest, Response = ServiceResponse<B>, Error = Error> + 'static,
    B: 'static,
{
    type Response = ServiceResponse<B>;
    type Error = Error;
    type Future = LocalBoxFuture<'static, Result<Self::Response, Self::Error>>;

    forward_ready!(service);

    fn call(&self, req: ServiceRequest) -> Self::Future {
        let svc = self.service.clone();
        let dur = self.duration;
        let path = req.path().to_string();

        Box::pin(async move {
            match timeout(dur, svc.call(req)).await {
                Ok(result) => result,
                Err(_elapsed) => {
                    tracing::warn!("Request timeout ({:.0}s) on {}", dur.as_secs(), path);
                    let body = serde_json::json!({
                        "error": "REQUEST_TIMEOUT",
                        "message": format!("Request exceeded {}s time limit", dur.as_secs()),
                        "path": path
                    });
                    Err(InternalError::from_response(
                        "request timeout",
                        HttpResponse::RequestTimeout().json(body),
                    )
                    .into())
                },
            }
        })
    }
}
