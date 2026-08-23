//! 优雅关闭管理器 — SLA #8 可靠性提升
//!
//! 提供进程级别的优雅关闭能力，支持热升级与零数据丢失重启：
//! - 捕获 SIGTERM / SIGINT (Unix) 或 Ctrl-C (Windows) 信号
//! - 停止接收新连接（触发全局 CancellationToken）
//! - 等待活跃 TCP/WS 连接排空（最长 30s），超时后强制退出
//! - 保存连接与流状态快照到 Redis，关闭数据库连接池
//! - 输出关闭汇总日志
//!
//! ## 集成点
//! - `main.rs` 步骤1后调用 `global().install_signal_handlers()` 注册信号处理
//! - `init_all()` 返回后调用 `set_redis_client()` / `set_db_pool()` 注入资源
//! - 协议处理器在连接建立/断开时调用 `connection_opened()` / `connection_closed()`

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use ::redis::Client as RedisClient;
use tokio_util::sync::CancellationToken;
use tracing::{error, info, warn};

/// 优雅关闭最长排空等待时间（秒）
const DRAIN_TIMEOUT_SECS: u64 = 30;
/// 排空轮询间隔
const DRAIN_POLL_INTERVAL_MS: u64 = 500;

/// 全局活跃连接计数器 — 供 `connection_opened` / `connection_closed` 使用
static ACTIVE_CONNECTIONS: OnceLock<Arc<AtomicU64>> = OnceLock::new();

/// 全局优雅关闭管理器单例
static GLOBAL_MANAGER: OnceLock<GracefulShutdownManager> = OnceLock::new();

/// 优雅关闭管理器
///
/// 跟踪活跃连接数，协调信号处理与状态持久化。
/// 通过 [`GracefulShutdownManager::global`] 获取全局单例。
pub struct GracefulShutdownManager {
    /// 关闭信号令牌 — 取消后通知所有监听方停止接收新连接
    pub shutdown_signal: CancellationToken,
    /// 当前活跃 TCP/WS 连接数
    active_connections: Arc<AtomicU64>,
    /// Redis 客户端（init_all 返回后注入），用于关闭时保存流状态快照
    redis_client: OnceLock<Arc<RedisClient>>,
    /// 数据库主连接池（init_all 返回后注入），用于关闭时释放连接
    db_pool: OnceLock<sqlx::PgPool>,
}

impl GracefulShutdownManager {
    /// 获取全局单例（首次调用时初始化）
    pub fn global() -> &'static Self {
        GLOBAL_MANAGER.get_or_init(|| {
            let counter = Arc::new(AtomicU64::new(0));
            // 同步注册到全局计数器，供无状态辅助函数使用
            let _ = ACTIVE_CONNECTIONS.set(counter.clone());
            GracefulShutdownManager {
                shutdown_signal: CancellationToken::new(),
                active_connections: counter,
                redis_client: OnceLock::new(),
                db_pool: OnceLock::new(),
            }
        })
    }

    /// 注入 Redis 客户端（在 `init::init_all()` 返回后调用）
    pub fn set_redis_client(&self, client: Arc<RedisClient>) {
        let _ = self.redis_client.set(client);
    }

    /// 注入数据库连接池（在 `init::init_all()` 返回后调用）
    pub fn set_db_pool(&self, pool: sqlx::PgPool) {
        let _ = self.db_pool.set(pool);
    }

    /// 当前活跃连接数
    pub fn active_connection_count(&self) -> u64 {
        self.active_connections.load(Ordering::Relaxed)
    }

    /// 安装操作系统信号处理器
    ///
    /// - Unix: 监听 SIGTERM / SIGINT
    /// - Windows: 监听 Ctrl-C（内部经 SetConsoleCtrlHandler 实现）
    ///
    /// 信号触发后执行完整优雅关闭流程并退出进程。
    pub fn install_signal_handlers(&self) {
        tokio::spawn(async move {
            // 等待终止信号
            #[cfg(unix)]
            {
                use tokio::signal::unix::{signal, SignalKind};
                let mut sigterm =
                    signal(SignalKind::terminate()).expect("failed to install SIGTERM handler");
                let mut sigint =
                    signal(SignalKind::interrupt()).expect("failed to install SIGINT handler");

                tokio::select! {
                    _ = sigterm.recv() => info!("[SHUTDOWN] Received SIGTERM"),
                    _ = sigint.recv() => info!("[SHUTDOWN] Received SIGINT"),
                    _ = tokio::signal::ctrl_c() => info!("[SHUTDOWN] Received Ctrl-C"),
                }
            }
            #[cfg(not(unix))]
            {
                // ★ [Windows 稳定性修复] 避免 ctrl_c() 误触发
                //
                // 背景：tokio::signal::ctrl_c() 在 Windows 上依赖 SetConsoleCtrlHandler，
                // 当进程由 PowerShell Start-Process -WindowStyle Hidden、或 WMI、
                // 或无控制台父进程派生时，会立即返回 Ok(())（MSDN 明确了这种行为）。
                // 表现为：服务启动 1-3 秒后 "静默优雅退出"，stdout 正常但无报错。
                //
                // 修复：
                // 1. 先用循环读取 stdin 确认进程确实拥有控制台，再注册 ctrl_c()
                // 2. 兜底使用永不完成 future，避免 select! 误命中立即退出
                use std::io::IsTerminal;
                let has_console = std::io::stdin().is_terminal();
                if has_console {
                    info!("[SHUTDOWN] Windows: Console detected, installing Ctrl-C handler");
                    match tokio::signal::ctrl_c().await {
                        Ok(()) => info!("[SHUTDOWN] Received Ctrl-C"),
                        Err(e) => error!("[SHUTDOWN] ctrl_c handler error: {}", e),
                    }
                } else {
                    info!("[SHUTDOWN] Windows: No console attached, disabling Ctrl-C handler (service-mode). Process will run until killed.");
                    // 使用永不完成 future 替代 ctrl_c 监听
                    std::future::pending::<()>().await;
                }
            }

            // 执行优雅关闭流程
            GracefulShutdownManager::global().shutdown().await;

            // 正常关闭完成，退出进程
            info!("[SHUTDOWN] Process exiting cleanly");
            std::process::exit(0);
        });

        info!(
            "[SHUTDOWN] Graceful shutdown signal handlers installed (drain timeout: {}s)",
            DRAIN_TIMEOUT_SECS
        );
    }

    /// 执行优雅关闭流程
    ///
    /// 1. 取消关闭令牌 — 停止接收新连接
    /// 2. 等待活跃连接排空（最长 30s），超时强制退出
    /// 3. 保存连接与流状态快照到 Redis
    /// 4. 关闭数据库连接池
    /// 5. 输出汇总日志
    pub async fn shutdown(&self) {
        info!("[SHUTDOWN] Shutting down gracefully...");

        let start = Instant::now();
        let drain_timeout = Duration::from_secs(DRAIN_TIMEOUT_SECS);

        // 1. 停止接收新连接 — 取消本地令牌并触发全局关闭信号
        self.shutdown_signal.cancel();
        // 同步触发 registry 中的全局 CancellationToken，通知所有后台任务
        crate::init::registry::trigger_shutdown();
        info!("[SHUTDOWN] Cancellation token triggered, stop accepting new connections");

        // 2. 等待活跃连接排空
        let drained = loop {
            let remaining = self.active_connections.load(Ordering::Relaxed);
            if remaining == 0 {
                break true;
            }
            if start.elapsed() >= drain_timeout {
                break false;
            }
            tokio::time::sleep(Duration::from_millis(DRAIN_POLL_INTERVAL_MS)).await;
        };

        if !drained {
            let remaining = self.active_connections.load(Ordering::Relaxed);
            warn!(
                "[SHUTDOWN] Drain timeout ({}s) reached, {} connections still active, forcing exit",
                DRAIN_TIMEOUT_SECS, remaining
            );
            // 超时强制退出 — 不再执行后续保存步骤
            std::process::exit(1);
        }

        info!(
            "[SHUTDOWN] All active connections drained in {:?}",
            start.elapsed()
        );

        // 3. 保存状态到 Redis
        // 3a. 设备连接快照（IP/hex/version 映射）
        crate::services::connection_snapshot::save_snapshot().await;

        // 3b. 视频流状态快照
        if let Some(client) = self.redis_client.get() {
            // 当前无活跃流枚举入口，传入空列表以走通持久化路径
            // （流枚举接入视频模块后此处填充）
            let streams: Vec<(String, String, String)> = Vec::new();
            if let Err(e) =
                crate::services::state_persistence::save_snapshot(client, &streams).await
            {
                warn!("[SHUTDOWN] Failed to save stream state snapshot: {}", e);
            }
        } else {
            warn!("[SHUTDOWN] Redis client not injected, skipping stream state snapshot");
        }

        // 4. 关闭数据库连接池
        if let Some(pool) = self.db_pool.get() {
            info!("[SHUTDOWN] Closing database connection pool...");
            pool.close().await;
            info!("[SHUTDOWN] Database connection pool closed");
        } else {
            warn!("[SHUTDOWN] DB pool not injected, skipping pool close");
        }

        // 5. 汇总日志
        info!(
            "[SHUTDOWN] Graceful shutdown complete (elapsed: {:?}, residual connections: {})",
            start.elapsed(),
            self.active_connections.load(Ordering::Relaxed)
        );
    }
}

impl Default for GracefulShutdownManager {
    fn default() -> Self {
        let counter = Arc::new(AtomicU64::new(0));
        GracefulShutdownManager {
            shutdown_signal: CancellationToken::new(),
            active_connections: counter,
            redis_client: OnceLock::new(),
            db_pool: OnceLock::new(),
        }
    }
}

// ============================================================
// 连接计数辅助函数（无状态，操作全局计数器）
// ============================================================

/// 连接建立时调用 — 活跃连接计数 +1
pub fn connection_opened() {
    if let Some(counter) = ACTIVE_CONNECTIONS.get() {
        counter.fetch_add(1, Ordering::Relaxed);
    }
}

/// 连接关闭时调用 — 活跃连接计数 -1（不低于 0）
pub fn connection_closed() {
    if let Some(counter) = ACTIVE_CONNECTIONS.get() {
        // fetch_sub 后若溢出则回填 0，避免负数
        let prev = counter.fetch_sub(1, Ordering::Relaxed);
        if prev == 0 {
            counter.store(0, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_manager_starts_empty() {
        let mgr = GracefulShutdownManager::default();
        assert_eq!(mgr.active_connection_count(), 0);
        assert!(!mgr.shutdown_signal.is_cancelled());
    }

    #[test]
    fn test_connection_tracking_helpers() {
        // 使用独立的计数器验证逻辑
        let counter = Arc::new(AtomicU64::new(0));
        let _ = ACTIVE_CONNECTIONS.set(counter.clone());

        connection_opened();
        connection_opened();
        assert_eq!(counter.load(Ordering::Relaxed), 2);

        connection_closed();
        assert_eq!(counter.load(Ordering::Relaxed), 1);
    }
}
