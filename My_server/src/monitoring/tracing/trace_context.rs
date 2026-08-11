//! Phase 4.3: 全链路 trace_id 上下文管理
//!
//! 提供跨请求、跨异步任务的 trace_id/span_id 存储与提取。
//! 使用 tracing span 字段作为主要传播机制，task-local 作为 fallback 缓存。
//!
//! 使用方式：
//! - 中间件/入口：cache_trace_context(trace_id, span_id) 设置上下文
//! - Profiling/日志：get_trace_id() / get_span_id() 提取上下文
//! - 请求结束：clear_trace_context() 清理

use std::cell::RefCell;
use std::fmt;
use tracing_subscriber::{layer::Context, registry::LookupSpan, Layer};
use uuid::Uuid;

thread_local! {
    /// 当前任务线程上的 trace 上下文缓存
    /// Phase 4.3: 作为 get_trace_id()/get_span_id() 的快速路径
    static TRACE_ID_CACHE: RefCell<Option<(String, String)>> = RefCell::new(None);
}

// ============================================================================
// 公共 API
// ============================================================================

/// 生成新的 trace_id (UUID v4)
pub fn generate_trace_id() -> String {
    Uuid::new_v4().to_string()
}

/// 生成新的 span_id (短 UUID，取前16位)
pub fn generate_span_id() -> String {
    Uuid::new_v4()
        .as_simple()
        .to_string()
        .chars()
        .take(16)
        .collect()
}

/// 设置当前线程上的 trace 上下文缓存
pub fn cache_trace_context(trace_id: String, span_id: String) {
    TRACE_ID_CACHE.with(|tc| {
        *tc.borrow_mut() = Some((trace_id, span_id));
    });
}

/// 清除当前线程上的 trace 上下文缓存
pub fn clear_trace_context() {
    TRACE_ID_CACHE.with(|tc| {
        *tc.borrow_mut() = None;
    });
}

/// 获取当前 trace_id
/// 优先级：task-local cache（由 request_logger 中间件设置）
pub fn get_trace_id() -> Option<String> {
    TRACE_ID_CACHE.with(|tc| tc.borrow().as_ref().map(|(t, _)| t.clone()))
}

/// 获取当前 span_id
pub fn get_span_id() -> Option<String> {
    TRACE_ID_CACHE.with(|tc| tc.borrow().as_ref().map(|(_, s)| s.clone()))
}

// ============================================================================
// tracing_subscriber Layer: TraceContextLayer
// 自动从 span 字段提取 trace_id 存入 span extensions，
// 供 on_event 时回填到 thread-local cache。
// ============================================================================

/// span 扩展中存储的 trace_id（供 Layer 内传递）
#[derive(Clone, Debug)]
pub struct TraceIdExt(pub String);

/// tracing_subscriber Layer:
/// - on_new_span: 从 span 字段提取 trace_id → 写入 span extensions
/// - on_event:   从父 span extensions 读取 trace_id → 回写到 thread-local cache
pub struct TraceContextLayer;

impl<S> Layer<S> for TraceContextLayer
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_new_span(
        &self,
        attrs: &tracing::span::Attributes<'_>,
        id: &tracing::Id,
        ctx: Context<'_, S>,
    ) {
        let span = match ctx.span(id) {
            Some(s) => s,
            None => return,
        };

        struct FieldVisitor {
            trace_id: Option<String>,
        }

        impl tracing::field::Visit for FieldVisitor {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn fmt::Debug) {
                if field.name() == "trace_id" {
                    self.trace_id = Some(format!("{:?}", value).trim_matches('"').to_string());
                }
            }

            fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
                if field.name() == "trace_id" {
                    self.trace_id = Some(value.to_string());
                }
            }
        }

        let mut visitor = FieldVisitor { trace_id: None };
        attrs.record(&mut visitor);

        if let Some(tid) = visitor.trace_id {
            span.extensions_mut().insert(TraceIdExt(tid));
        }
    }

    fn on_event(&self, event: &tracing::Event<'_>, ctx: Context<'_, S>) {
        // 从父 span 的 extensions 读取 trace_id 并回写到 thread-local cache
        if let Some(scope) = ctx.event_scope(event) {
            for span_ref in scope.from_root() {
                if let Some(ext) = span_ref.extensions().get::<TraceIdExt>() {
                    if TRACE_ID_CACHE.with(|tc| tc.borrow().is_none()) {
                        cache_trace_context(ext.0.clone(), String::new());
                    }
                    break;
                }
            }
        }
    }
}
