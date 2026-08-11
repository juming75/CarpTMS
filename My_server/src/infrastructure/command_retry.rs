//! / 指令超时重试引擎 — 接入 JT808 消息分发循环
//!
//! # 全链路位置
//! ```text
//! BFF/Admin API → MessageRouter → TcpSessionManager → TCP Write → 终端
//!                                                              ↓
//!              0x0001通用应答 ← handle_jt808_frame_v2 ← TCP Read ← 终端
//!                 ↓
//!       CommandRetryEngine.ack_command()  // 取消超时定时器
//!                 ↓
//!       CommandRetryEngine.cancel_timeout()
//! ```
//!
//! # 超时重试策略
//! | 超时次数 | 动作                                    |
//! |----------|-----------------------------------------|
//! | 1次      | 重发指令                                 |
//! | 2次      | 重发指令 + 警告日志                       |
//! | 3次      | 标记Timeout + 推送WS通知                  |
//! | >3次     | 放弃 + 错误上报                           |

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use tokio::sync::RwLock;
use tokio::time::{Duration, Instant};
use tracing::{debug, error, info, warn};

// ===================== § 超时跟踪条目 =====================

/// 单个待确认指令的超时跟踪信息
#[derive(Debug, Clone)]
struct PendingAck {
    /// 设备ID
    terminal_no: String,
    /// 发送的消息ID（如 0x8300）
    sent_msg_id: u16,
    /// 流水号（server flow_no，用于匹配 0x0001 响应）
    flow_no: u16,
    /// 发送时间
    sent_at: Instant,
    /// 指令数据（用于重发）
    command_data: Vec<u8>,
    /// 重试计数器
    retry_count: u32,
    /// 最大重试次数
    max_retries: u32,
    /// 超时时间(秒)
    timeout_secs: u64,
}

impl PendingAck {
    fn is_expired(&self) -> bool {
        self.sent_at.elapsed().as_secs() >= self.timeout_secs
    }

    fn can_retry(&self) -> bool {
        self.retry_count < self.max_retries
    }
}

// ===================== § 重试/重发回调 =====================

/// 重发指令回调（由消息分发循环提供）
pub type ResendCallback = Arc<dyn Fn(&str, &[u8]) + Send + Sync>;

// ===================== § 指令超时重试引擎 =====================

/// 指令超时重试引擎 — 全局单例
///
/// # 生命周期
/// ```
/// send_command()  →  register_pending()  →  [后台轮询]  →  is_expired?  →  retry/resend
///                                                                           ↓
/// ack_command()   ←  0x0001通用应答                                     timeout + notify
/// ```
pub struct CommandRetryEngine {
    /// 按设备分组的待确认指令: terminal_no → Vec<PendingAck>
    pending: Arc<RwLock<HashMap<String, Vec<PendingAck>>>>,
    /// 重发回调（由消息分发循环注入）
    resend_cb: Arc<RwLock<Option<ResendCallback>>>,
    /// 超时配置
    config: RetryConfig,
}

#[derive(Debug, Clone)]
pub struct RetryConfig {
    /// 单次超时时间(秒)
    pub timeout_secs: u64,
    /// 最大重试次数
    pub max_retries: u32,
    /// 检查间隔(秒)
    pub check_interval_secs: u64,
}

impl Default for RetryConfig {
    fn default() -> Self {
        Self {
            timeout_secs: 30,
            max_retries: 3,
            check_interval_secs: 5,
        }
    }
}

impl CommandRetryEngine {
    /// 获取全局单例
    pub fn global() -> Arc<Self> {
        static ENGINE: OnceLock<Arc<CommandRetryEngine>> = OnceLock::new();
        ENGINE
            .get_or_init(|| Arc::new(CommandRetryEngine::new(RetryConfig::default())))
            .clone()
    }

    /// 创建新实例
    pub fn new(config: RetryConfig) -> Self {
        Self {
            pending: Arc::new(RwLock::new(HashMap::new())),
            resend_cb: Arc::new(RwLock::new(None)),
            config,
        }
    }

    /// 注入重发回调（由消息分发循环在初始化时调用）
    pub async fn set_resend_callback(&self, cb: ResendCallback) {
        let mut guard = self.resend_cb.write().await;
        *guard = Some(cb);
        info!("[CMD-RETRY] Resend callback registered");
    }

    /// 注册待确认指令（在发送指令后调用）
    pub async fn register_pending(
        &self,
        terminal_no: &str,
        msg_id: u16,
        flow_no: u16,
        command_data: Vec<u8>,
    ) {
        let entry = PendingAck {
            terminal_no: terminal_no.to_string(),
            sent_msg_id: msg_id,
            flow_no,
            sent_at: Instant::now(),
            command_data,
            retry_count: 0,
            max_retries: self.config.max_retries,
            timeout_secs: self.config.timeout_secs,
        };

        let mut guard = self.pending.write().await;
        guard
            .entry(terminal_no.to_string())
            .or_insert_with(Vec::new)
            .push(entry);

        debug!(
            "[CMD-RETRY] Registered pending ACK: device={} msg_id=0x{:04X} flow_no={}",
            terminal_no, msg_id, flow_no
        );
    }

    /// 确认指令应答（收到 0x0001 通用应答时调用）
    ///
    /// # 参数
    /// - `terminal_no`: 设备ID
    /// - `resp_msg_id`: 0x0001 响应中携带的被应答消息ID
    /// - `resp_flow_no`: 0x0001 响应中的流水号
    /// - `result`: 应答结果 (0=成功, 1=失败, 2=消息有误, 3=不支持)
    pub async fn ack_command(
        &self,
        terminal_no: &str,
        resp_msg_id: u16,
        resp_flow_no: u16,
        result: u8,
    ) {
        let mut guard = self.pending.write().await;

        if let Some(pending_list) = guard.get_mut(terminal_no) {
            let len_before = pending_list.len();
            // 匹配：原消息的 sent_msg_id 和 flow_no 都必须匹配 0x0001 中携带的 resp_msg_id 和 resp_flow_no
            // 这样可以避免同一设备连续下发相同类型指令时错误匹配
            // 【JT1078兼容】部分终端（如粤B00000）回复通用应答时携带的 resp_msg_id 与平台发送的 msg_id 不一致
            //（例如发送 0x9101 却回复 0x9706），但 result=0 且 flow_no 匹配，说明终端已收到并确认。
            // 对 JT1078 相关指令（0x9101/0x9102/0x9201-0x9207），增加 flow_no+result=0 的兼容匹配。
            fn is_jt1078_command(msg_id: u16) -> bool {
                matches!(
                    msg_id,
                    0x9101
                        | 0x9102
                        | 0x9201
                        | 0x9202
                        | 0x9205
                        | 0x9206
                        | 0x9207
                        | 0x9301
                        | 0x9302
                        | 0x9303
                        | 0x9304
                        | 0x9305
                        | 0x9306
                )
            }
            pending_list.retain(|p| {
                let strict_match = p.sent_msg_id == resp_msg_id && p.flow_no == resp_flow_no;
                let jt1078_compat_match = is_jt1078_command(p.sent_msg_id)
                    && p.flow_no == resp_flow_no
                    && result == 0;
                let matched = strict_match || jt1078_compat_match;
                if matched {
                    let elapsed_ms = p.sent_at.elapsed().as_millis();
                    let status_str = match result {
                        0 => "成功/确认",
                        1 => "失败",
                        2 => "消息有误",
                        3 => "不支持",
                        _ => "未知",
                    };
                    let compat_note = if strict_match { "" } else { " [JT1078兼容匹配]" };
                    info!(
                        "[CMD-RETRY] ACK received: device={} sent_msg=0x{:04X} flow_no={} resp_msg_id=0x{:04X} result={}({}) rtt={}ms{}",
                        terminal_no, p.sent_msg_id, resp_flow_no, resp_msg_id, result, status_str, elapsed_ms, compat_note
                    );
                }
                !matched
            });

            let removed = len_before - pending_list.len();
            if removed == 0 {
                debug!(
                    "[CMD-RETRY] Unmatched ACK: device={} resp_msg_id=0x{:04X} flow_no={} (no pending match)",
                    terminal_no, resp_msg_id, resp_flow_no
                );
            }

            // 清理空设备条目
            if pending_list.is_empty() {
                guard.remove(terminal_no);
            }
        } else {
            debug!(
                "[CMD-RETRY] ACK for device with no pending commands: {} msg=0x{:04X}",
                terminal_no, resp_msg_id
            );
        }
    }

    /// 后台轮询任务 — 检查过期指令并重试/超时
    pub fn start_polling_task(self: Arc<Self>) -> tokio::task::JoinHandle<()> {
        let check_interval = self.config.check_interval_secs;

        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(check_interval));
            info!(
                "[CMD-RETRY] Background polling started (check_every={}s, timeout={}s, max_retries={})",
                check_interval, self.config.timeout_secs, self.config.max_retries
            );

            loop {
                ticker.tick().await;
                self.poll_expired().await;
            }
        })
    }

    /// 轮询并处理所有过期指令
    async fn poll_expired(&self) {
        let _now = Instant::now();
        let mut guard = self.pending.write().await;
        let _timeout = self.config.timeout_secs;

        // 收集需要处理的条目
        let mut expired: Vec<PendingAck> = Vec::new();
        let mut device_empty: Vec<String> = Vec::new();

        for (dev_id, pending_list) in guard.iter_mut() {
            let mut keep = Vec::new();
            for entry in pending_list.drain(..) {
                if entry.is_expired() {
                    expired.push(entry);
                } else {
                    keep.push(entry);
                }
            }
            if keep.is_empty() {
                device_empty.push(dev_id.clone());
            } else {
                *pending_list = keep;
            }
        }

        for dev in &device_empty {
            guard.remove(dev);
        }
        drop(guard);

        if expired.is_empty() {
            return;
        }

        // 处理过期条目
        let resend_guard = self.resend_cb.read().await;
        let resend_cb = resend_guard.clone();
        drop(resend_guard);

        for mut entry in expired {
            if entry.can_retry() {
                entry.retry_count += 1;
                entry.sent_at = Instant::now(); // 重置计时

                // 在 entry 被 move 前提取所有需要的字段
                let dev_id = entry.terminal_no.clone();
                let sent_msg_id = entry.sent_msg_id;
                let flow_no = entry.flow_no;
                let retry_count = entry.retry_count;
                let max_retries = entry.max_retries;

                warn!(
                    "[CMD-RETRY] RETRY #{}/{}: device={} msg_id=0x{:04X} flow_no={}",
                    retry_count, max_retries, dev_id, sent_msg_id, flow_no
                );

                // 重发指令
                if let Some(ref cb) = resend_cb {
                    cb(&entry.terminal_no, &entry.command_data);
                } else {
                    error!(
                        "[CMD-RETRY] No resend callback! Cannot retry for device={} msg=0x{:04X}",
                        dev_id, sent_msg_id
                    );
                }

                // 重新注册（带更新后的 retry_count）—— entry 在此处 move
                let mut guard = self.pending.write().await;
                guard
                    .entry(dev_id.clone())
                    .or_insert_with(Vec::new)
                    .push(entry);

                let retry_payload = serde_json::json!({
                    "msg_id": format!("0x{:04X}", sent_msg_id),
                    "flow_no": flow_no,
                    "retry_count": retry_count,
                    "max_retries": max_retries,
                });
                tokio::spawn(async move {
                    crate::gateway::websocket_manager::broadcast_to_ws(
                        "command_retry",
                        &dev_id,
                        retry_payload,
                    )
                    .await;
                });
            } else {
                // 超过最大重试次数：标记超时
                let dev_id = entry.terminal_no.clone();
                let sent_msg_id = entry.sent_msg_id;
                let flow_no = entry.flow_no;
                let retry_count = entry.retry_count;
                let max_retries = entry.max_retries;

                error!(
                    "[CMD-RETRY] TIMEOUT: device={} msg_id=0x{:04X} flow_no={} retries={}/{}",
                    dev_id, sent_msg_id, flow_no, retry_count, max_retries
                );

                // 推送超时通知
                let timeout_payload = serde_json::json!({
                    "msg_id": format!("0x{:04X}", sent_msg_id),
                    "flow_no": flow_no,
                    "retry_count": retry_count,
                    "error": "command_timeout",
                    "message": format!(
                        "指令 0x{:04X} 超时（重试{}次后放弃）",
                        sent_msg_id, retry_count
                    ),
                });
                tokio::spawn(async move {
                    crate::gateway::websocket_manager::broadcast_to_ws(
                        "command_timeout",
                        &dev_id,
                        timeout_payload,
                    )
                    .await;
                });
            }
        }
    }

    /// 获取指定设备的待确认指令数
    pub async fn pending_count(&self, terminal_no: &str) -> usize {
        self.pending
            .read()
            .await
            .get(terminal_no)
            .map(|v| v.len())
            .unwrap_or(0)
    }

    /// 获取全局待确认指令统计
    pub async fn global_stats(&self) -> CommandRetryStats {
        let guard = self.pending.read().await;
        let total_pending: usize = guard.values().map(|v| v.len()).sum();
        let device_count = guard.len();
        CommandRetryStats {
            total_pending,
            device_count,
        }
    }
}

#[derive(Debug, Clone)]
pub struct CommandRetryStats {
    pub total_pending: usize,
    pub device_count: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_register_and_ack() {
        let engine = Arc::new(CommandRetryEngine::new(RetryConfig::default()));

        // 注册待确认指令
        engine
            .register_pending("device001", 0x8300, 1, vec![0x01, 0x02, 0x03])
            .await;

        assert_eq!(engine.pending_count("device001").await, 1);

        // 模拟收到 0x0001 应答
        engine.ack_command("device001", 0x8300, 1, 0).await;

        assert_eq!(engine.pending_count("device001").await, 0);
    }

    #[tokio::test]
    async fn test_unmatched_ack_ignored() {
        let engine = Arc::new(CommandRetryEngine::new(RetryConfig::default()));

        engine
            .register_pending("device001", 0x8300, 1, vec![0x01])
            .await;

        // 应答不匹配的 msg_id
        engine.ack_command("device001", 0x8201, 1, 0).await;

        // 原 pending 应保留
        assert_eq!(engine.pending_count("device001").await, 1);
    }

    #[tokio::test]
    async fn test_global_stats() {
        let engine = Arc::new(CommandRetryEngine::new(RetryConfig::default()));

        engine.register_pending("dev1", 0x8300, 1, vec![0x01]).await;
        engine.register_pending("dev2", 0x8201, 1, vec![0x02]).await;
        engine.register_pending("dev2", 0x8300, 2, vec![0x03]).await;

        let stats = engine.global_stats().await;
        assert_eq!(stats.total_pending, 3);
        assert_eq!(stats.device_count, 2);
    }
}
