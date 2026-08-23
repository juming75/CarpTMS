//! 审计日志中间件（批量缓冲写入）
//!
//! 记录所有非 GET 请求（POST/PUT/PATCH/DELETE）的审计信息：
//! - 用户信息（从 JWT Claims 提取）
//! - 租户信息（从 TenantInfo 扩展提取）
//! - 请求方法/路径/IP
//! - 响应状态码与耗时
//!
//! ## 缓冲策略
//!
//! 为避免每个请求都写一次数据库，采用内存缓冲：
//! - 满 100 条触发立即刷新
//! - 后台定时器每 30 秒刷新一次
//! - 通过 `init_audit_buffer()` 初始化，`start_flush_timer()` 启动后台刷新

use std::sync::Mutex;
use std::time::Instant;

use actix_web::{
    body::{BoxBody, MessageBody},
    dev::{forward_ready, Service, ServiceRequest, ServiceResponse, Transform},
    Error, HttpMessage,
};
use chrono::{DateTime, Utc};
use futures_util::future::{ready, LocalBoxFuture, Ready};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::rc::Rc;
use tokio::sync::OnceCell;
use tracing::warn;

use crate::middleware::tenant::TenantInfo;
use crate::utils::jwt::Claims;

/// 缓冲区触发刷新的条目阈值
const FLUSH_THRESHOLD: usize = 100;
/// 后台定时刷新间隔（秒）
const FLUSH_INTERVAL_SECS: u64 = 30;

/// 审计日志条目 — 同时映射到 audit_logs 表列
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditLog {
    /// 用户 ID
    pub user_id: Option<i64>,
    /// 用户名（来自 JWT sub）
    pub username: String,
    /// 租户 ID
    pub tenant_id: i64,
    /// 动作（如 "POST /api/vehicles"）
    pub action: String,
    /// 资源路径
    pub resource: String,
    /// HTTP 方法
    pub method: String,
    /// HTTP 响应状态码
    pub status_code: Option<i32>,
    /// 客户端 IP
    #[serde(skip_serializing_if = "String::is_empty")]
    pub ip_address: String,
    /// 请求详情（JSON）— 映射到 request_body 列
    pub details: serde_json::Value,
    /// 响应耗时（毫秒）
    pub response_time_ms: Option<i32>,
    /// 时间戳 — 映射到 created_at 列
    pub timestamp: DateTime<Utc>,
}

impl AuditLog {
    /// 从请求信息构建审计条目
    #[allow(clippy::too_many_arguments)]
    fn new(
        user_id: Option<i64>,
        username: String,
        tenant_id: i64,
        method: String,
        path: String,
        ip: String,
        status_code: Option<i32>,
        response_time_ms: Option<i32>,
    ) -> Self {
        let action = format!("{} {}", method, path);
        Self {
            user_id,
            username,
            tenant_id,
            action,
            resource: path,
            method,
            status_code,
            ip_address: ip,
            details: serde_json::Value::Null,
            response_time_ms,
            timestamp: Utc::now(),
        }
    }
}

// ============================================================
// 全局缓冲区与数据库连接池
// ============================================================

static AUDIT_BUFFER: OnceCell<Mutex<Vec<AuditLog>>> = OnceCell::const_new();
static AUDIT_POOL: OnceCell<PgPool> = OnceCell::const_new();

/// 初始化审计日志缓冲区（在服务启动时调用）
pub fn init_audit_buffer(pool: PgPool) {
    AUDIT_POOL.set(pool).ok();
    AUDIT_BUFFER.set(Mutex::new(Vec::new())).ok();
    tracing::info!(
        "审计日志缓冲区已初始化（阈值={}，间隔={}s）",
        FLUSH_THRESHOLD,
        FLUSH_INTERVAL_SECS
    );
}

/// 启动后台定时刷新任务（每 30 秒刷新一次）
pub fn start_flush_timer() {
    tokio::spawn(async move {
        let mut interval =
            tokio::time::interval(tokio::time::Duration::from_secs(FLUSH_INTERVAL_SECS));
        interval.tick().await; // 跳过首次立即触发
        loop {
            interval.tick().await;
            flush_to_db().await;
        }
    });
}

/// 推送审计条目到缓冲区，满阈值时触发刷新
pub fn try_push(log: AuditLog) {
    let Some(buf) = AUDIT_BUFFER.get() else {
        tracing::debug!("审计缓冲区未初始化，丢弃审计条目");
        return;
    };
    let should_flush = {
        let Ok(mut guard) = buf.lock() else {
            warn!("审计缓冲区锁获取失败，丢弃审计条目");
            return;
        };
        guard.push(log);
        guard.len() >= FLUSH_THRESHOLD
    };
    if should_flush {
        tokio::spawn(flush_to_db());
    }
}

/// 将缓冲区中的审计条目批量写入数据库
///
/// 内部先 drain 缓冲区（持锁时间极短），再异步执行批量 INSERT。
/// 失败条目记录告警日志但不阻塞主流程。
pub async fn flush_to_db() {
    // 1. drain 缓冲区（最小化持锁时间）
    let entries = {
        let Some(buf) = AUDIT_BUFFER.get() else {
            return;
        };
        let Ok(mut guard) = buf.lock() else {
            warn!("审计缓冲区锁获取失败（flush），跳过本次刷新");
            return;
        };
        if guard.is_empty() {
            return;
        }
        std::mem::take(&mut *guard)
    };

    let count = entries.len();
    let Some(pool) = AUDIT_POOL.get() else {
        warn!("审计数据库连接池未初始化，丢弃 {} 条审计日志", count);
        return;
    };

    // 2. 逐条插入（事务保证原子性）
    let mut tx = match pool.begin().await {
        Ok(tx) => tx,
        Err(e) => {
            warn!("审计日志开启事务失败: {}，丢弃 {} 条", e, count);
            return;
        }
    };

    let mut ok_count = 0usize;
    for entry in &entries {
        let result = sqlx::query(
            "INSERT INTO audit_logs
                (user_id, username, tenant_id, action, resource, method, status_code,
                 ip_address, request_body, response_time_ms, created_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
        )
        .bind(entry.user_id)
        .bind(&entry.username)
        .bind(entry.tenant_id)
        .bind(&entry.action)
        .bind(&entry.resource)
        .bind(&entry.method)
        .bind(entry.status_code)
        .bind(&entry.ip_address)
        .bind(&entry.details)
        .bind(entry.response_time_ms)
        .bind(entry.timestamp)
        .execute(&mut *tx)
        .await;

        if result.is_err() {
            warn!("审计日志单条插入失败，继续处理剩余条目");
        } else {
            ok_count += 1;
        }
    }

    if let Err(e) = tx.commit().await {
        warn!("审计日志事务提交失败: {}，已写入 {} 条", e, ok_count);
    } else {
        tracing::debug!("审计日志刷新完成: {}/{} 条写入成功", ok_count, count);
    }
}

// ============================================================
// Actix Web 中间件（Transform / Service 模式）
// ============================================================

/// 审计日志中间件 — 记录所有非 GET 请求
pub struct AuditMiddleware;

impl AuditMiddleware {
    pub fn new() -> Self {
        Self
    }
}

impl Default for AuditMiddleware {
    fn default() -> Self {
        Self::new()
    }
}

impl<S, B> Transform<S, ServiceRequest> for AuditMiddleware
where
    S: Service<ServiceRequest, Response = ServiceResponse<B>, Error = Error> + 'static,
    S::Future: 'static,
    B: MessageBody + 'static,
{
    type Response = ServiceResponse<B>;
    type Error = Error;
    type InitError = ();
    type Transform = AuditMiddlewareService<S>;
    type Future = Ready<Result<Self::Transform, Self::InitError>>;

    fn new_transform(&self, service: S) -> Self::Future {
        ready(Ok(AuditMiddlewareService {
            service: Rc::new(service),
        }))
    }
}

pub struct AuditMiddlewareService<S> {
    service: Rc<S>,
}

impl<S, B> Service<ServiceRequest> for AuditMiddlewareService<S>
where
    S: Service<ServiceRequest, Response = ServiceResponse<B>, Error = Error> + 'static,
    S::Future: 'static,
    B: MessageBody + 'static,
{
    type Response = ServiceResponse<B>;
    type Error = Error;
    type Future = LocalBoxFuture<'static, Result<Self::Response, Self::Error>>;

    forward_ready!(service);

    fn call(&self, req: ServiceRequest) -> Self::Future {
        let service = self.service.clone();
        let method = req.method().to_string();
        let path = req.path().to_string();
        let ip = req
            .peer_addr()
            .map(|a| a.ip().to_string())
            .unwrap_or_default();

        // 仅记录状态修改请求（非 GET/HEAD/OPTIONS）
        let should_audit = !matches!(method.as_str(), "GET" | "HEAD" | "OPTIONS");

        // 从 JWT Claims 提取用户信息（认证中间件已注入扩展）
        let (user_id, username) = req
            .extensions()
            .get::<Claims>()
            .map(|c| {
                let uid = c.sub.parse::<i64>().ok();
                (uid, c.sub.clone())
            })
            .unwrap_or((None, String::new()));

        // 从 TenantInfo 扩展提取租户 ID（由 TenantMiddleware 注入）
        let tenant_id = req
            .extensions()
            .get::<TenantInfo>()
            .map(|t| t.tenant_id)
            .unwrap_or(1);

        let start = Instant::now();

        Box::pin(async move {
            let response = service.call(req).await;
            let duration_ms = start.elapsed().as_millis() as i32;

            if should_audit {
                let status_code = match &response {
                    Ok(resp) => Some(resp.status().as_u16() as i32),
                    Err(_) => Some(500),
                };

                let log = AuditLog::new(
                    user_id,
                    username,
                    tenant_id,
                    method,
                    path,
                    ip,
                    status_code,
                    Some(duration_ms),
                );

                // 推入缓冲区（非阻塞，满阈值自动刷新）
                try_push(log);
            }

            response
        })
    }
}

/// 独立 wrap 函数 — 可与 `actix_web::middleware::from_fn` 配合使用
///
/// 用法：
/// ```ignore
/// use actix_web::middleware::from_fn;
/// App::new().wrap(from_fn(crate::middleware::audit::wrap))
/// ```
pub async fn wrap(
    req: ServiceRequest,
    next: actix_web::middleware::Next<BoxBody>,
) -> Result<ServiceResponse<BoxBody>, Error> {
    let method = req.method().to_string();
    let path = req.path().to_string();
    let ip = req
        .peer_addr()
        .map(|a| a.ip().to_string())
        .unwrap_or_default();
    let should_audit = !matches!(method.as_str(), "GET" | "HEAD" | "OPTIONS");

    let (user_id, username) = req
        .request()
        .extensions()
        .get::<Claims>()
        .map(|c| (c.sub.parse::<i64>().ok(), c.sub.clone()))
        .unwrap_or((None, String::new()));

    let tenant_id = req
        .request()
        .extensions()
        .get::<TenantInfo>()
        .map(|t| t.tenant_id)
        .unwrap_or(1);

    let start = Instant::now();
    let response = next.call(req).await;
    let duration_ms = start.elapsed().as_millis() as i32;

    if should_audit {
        let status_code = response.as_ref().ok().map(|r| r.status().as_u16() as i32);
        try_push(AuditLog::new(
            user_id,
            username,
            tenant_id,
            method,
            path,
            ip,
            status_code,
            Some(duration_ms),
        ));
    }

    response
}
