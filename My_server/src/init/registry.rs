//! 统一服务注册表 (Service Registry)
//!
//! ## 设计目标
//! 替代 `finalize.rs` 和协议处理器中散布的 `OnceLock` 全局静态变量，
//! 提供统一的服务生命周期管理入口。
//!
//! ## v1.5 变更 (2026-07-03)
//! - `broadcast_to_ws` / `WS_MANAGER` → `crate::gateway::websocket_manager`
//! - `MQTT_SESSIONS` → 保留在 `mqtt.rs`（局部作用域）
//! - `POOL_INIT3` (MQTT 独立DB池) → 移除，改用主连接池
//! - 新增 `CancellationToken` 全局关闭信号
//!
//! ## 使用方式
//! ```ignore
//! // 启动时
//! let token = init_registry::init_cancel_token();
//! crate::gateway::websocket_manager::set_global_ws_manager(ws_manager);
//!
//! // 协议处理器中
//! let token = init_registry::cancel_token();
//! tokio::select! { _ = token.cancelled() => { /* 优雅关闭 */ } }
//! ```

use std::sync::OnceLock;
use tokio_util::sync::CancellationToken;

/// 全局取消令牌 — 用于优雅关闭所有 spawn 的后台任务
static GLOBAL_CANCEL_TOKEN: OnceLock<CancellationToken> = OnceLock::new();

/// 初始化全局取消令牌（在 `finalize_infrastructure` 中调用）
pub fn init_cancel_token() -> CancellationToken {
    let token = CancellationToken::new();
    let _ = GLOBAL_CANCEL_TOKEN.set(token.clone());
    token
}

/// Phase 4.2: 从外部注入已创建的 CancellationToken（用于 DI 容器）
pub fn set_cancel_token(token: CancellationToken) {
    let _ = GLOBAL_CANCEL_TOKEN.set(token);
}

/// 获取全局取消令牌的引用（克隆后使用，CancellationToken 是 Clone + Send + Sync）
pub fn cancel_token() -> CancellationToken {
    GLOBAL_CANCEL_TOKEN
        .get()
        .cloned()
        .unwrap_or_else(CancellationToken::new)
}

/// 触发全局关闭信号（SIGINT / SIGTERM 处理）
pub fn trigger_shutdown() {
    if let Some(token) = GLOBAL_CANCEL_TOKEN.get() {
        token.cancel();
    }
}
