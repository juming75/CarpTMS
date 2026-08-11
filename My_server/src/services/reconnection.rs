//! 设备重连调度器
//!
//! 当终端断开连接时，平台按指数退避策略主动尝试重连。
//!
//! ## 差异化策略
//! - **Normal**: 60s/10min/2h（通用运输车辆）
//! - **Priority**: 10s/30s/60s（危险品/冷链/应急车辆）
//!
//! 优先级通过 `vehicle_type` 字段自动判定：
//! - 含"危"/"爆"/"冷链"/"冷藏"/"急救"/"消防" → Priority
//! - 其余 → Normal
//!
//! ```
//! 阶段1: 60s(普通) / 10s(优先) × 6次
//! 阶段2: 10min(普通) / 30s(优先) × 6次
//! 阶段3: 2h(普通) / 60s(优先) × 6次
//! 阶段4: 停止尝试
//! ```

use std::collections::HashMap;
use std::hash::Hash;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::OnceLock;
use tokio::net::TcpStream;
use tokio::sync::Mutex;
use tokio::time::{interval, Duration, Instant};
use tracing::{info, warn};

// ============================================================
// 差异化重连策略
// ============================================================

/// 重连优先级
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ReconnectPriority {
    /// 普通车辆 — 标准退避（60s → 10min → 2h）
    #[default]
    Normal,
    /// 优先车辆 — 快速重连（10s → 30s → 60s）
    Priority,
}

/// 每个阶段的重连配置
#[derive(Debug, Clone)]
struct ReconnectPhase {
    /// 重连间隔
    pub interval: Duration,
    /// 该阶段最大尝试次数
    pub max_attempts: u32,
}

/// Normal 策略的退避阶段
const NORMAL_PHASES: &[ReconnectPhase] = &[
    ReconnectPhase {
        interval: Duration::from_secs(60),
        max_attempts: 6,
    },
    ReconnectPhase {
        interval: Duration::from_secs(600),
        max_attempts: 6,
    },
    ReconnectPhase {
        interval: Duration::from_secs(7200),
        max_attempts: 6,
    },
];

/// Priority 策略的退避阶段（危险品/冷链等关键车辆）
const PRIORITY_PHASES: &[ReconnectPhase] = &[
    ReconnectPhase {
        interval: Duration::from_secs(10),
        max_attempts: 6,
    }, // 10s × 6 = 60s
    ReconnectPhase {
        interval: Duration::from_secs(30),
        max_attempts: 6,
    }, // 30s × 6 = 180s
    ReconnectPhase {
        interval: Duration::from_secs(60),
        max_attempts: 6,
    }, // 60s × 6 = 360s
];

/// 根据 vehicle_type 字符串判定优先级
/// 含"危"/"爆"/"冷链"/"冷藏"/"急救"/"消防"/"危险品" → Priority
pub fn classify_priority_from_type(vehicle_type: &str) -> ReconnectPriority {
    let lower = vehicle_type.to_lowercase();
    let priority_keywords = [
        "危",
        "爆",
        "冷链",
        "冷藏",
        "急救",
        "消防",
        "危险品",
        "hazmat",
        "cold_chain",
        "coldchain",
        "emergency",
        "emerg",
        "fire",
        "rescue",
    ];
    for kw in &priority_keywords {
        if lower.contains(kw) {
            return ReconnectPriority::Priority;
        }
    }
    ReconnectPriority::Normal
}

/// 从 vehicle_type 获取对应的退避阶段数组
fn phases_for(priority: ReconnectPriority) -> &'static [ReconnectPhase] {
    match priority {
        ReconnectPriority::Normal => NORMAL_PHASES,
        ReconnectPriority::Priority => PRIORITY_PHASES,
    }
}

// ============================================================
// 重连状态
// ============================================================

/// 单个设备的重连状态
#[derive(Debug, Clone)]
struct ReconnectState {
    /// 最后已知的终端地址
    last_known_addr: SocketAddr,
    /// 当前阶段索引
    phase_index: usize,
    /// 当前阶段已尝试次数
    attempts_in_phase: u32,
    /// 总尝试次数
    total_attempts: u32,
    /// 下次尝试时间
    next_attempt: Instant,
    /// 是否已停止（超过所有阶段）
    stopped: bool,
    /// 重连优先级 — 决定退避速度
    priority: ReconnectPriority,
}

// ============================================================
// 全局重连调度器
// ============================================================

/// 全局重连调度器
pub struct ReconnectionScheduler {
    states: Mutex<HashMap<String, ReconnectState>>,
}

impl Default for ReconnectionScheduler {
    fn default() -> Self {
        Self::new()
    }
}

impl ReconnectionScheduler {
    /// 获取全局单例
    pub fn global() -> &'static Self {
        static INSTANCE: OnceLock<ReconnectionScheduler> = OnceLock::new();
        INSTANCE.get_or_init(|| ReconnectionScheduler {
            states: Mutex::new(HashMap::new()),
        })
    }

    pub fn new() -> Self {
        Self {
            states: Mutex::new(HashMap::new()),
        }
    }

    /// 设置设备的优先级（外部可在连接建立后调用）
    pub async fn set_device_priority(&self, terminal_no: &str, priority: ReconnectPriority) {
        let mut states = self.states.lock().await;
        if let Some(state) = states.get_mut(terminal_no) {
            let old = state.priority;
            if old != priority {
                state.priority = priority;
                // 尊重已执行的阶段，但后续阶段使用新策略
                info!(
                    "[RECONNECT] Device {} priority changed: {:?} → {:?}",
                    terminal_no, old, priority
                );
            }
        }
    }

    /// 获取设备的优先级
    pub async fn get_device_priority(&self, terminal_no: &str) -> ReconnectPriority {
        let states = self.states.lock().await;
        states
            .get(terminal_no)
            .map(|s| s.priority)
            .unwrap_or_default()
    }

    /// 设备断开连接时通知调度器
    /// 默认使用 Normal 策略，连接建立时外部可调用 `set_device_priority()` 覆盖
    pub async fn notify_disconnect(&self, terminal_no: &str, addr: SocketAddr) {
        self.notify_disconnect_with_priority(terminal_no, addr, ReconnectPriority::Normal)
            .await
    }

    /// 设备断开连接时通知调度器（指定优先级）
    pub async fn notify_disconnect_with_priority(
        &self,
        terminal_no: &str,
        addr: SocketAddr,
        priority: ReconnectPriority,
    ) {
        let mut states = self.states.lock().await;
        let now = Instant::now();
        let phases = phases_for(priority);
        let interval = phases[0].interval;

        let phase_name = match priority {
            ReconnectPriority::Normal => "Normal: 60s",
            ReconnectPriority::Priority => "Priority: 10s",
        };

        match states.get(terminal_no) {
            Some(existing) if existing.stopped => {
                info!(
                    "[RECONNECT] Device {} reconnected and disconnected again, restarting schedule",
                    terminal_no
                );
            },
            Some(_) => {
                info!(
                    "[RECONNECT] Device {} disconnected again, updating reconnect schedule",
                    terminal_no
                );
            },
            None => {
                info!("[RECONNECT] Device {} disconnected, starting reconnect schedule (strategy: {}, {:?})",
                    terminal_no, phase_name, priority);
            },
        }

        states.insert(
            terminal_no.to_string(),
            ReconnectState {
                last_known_addr: addr,
                phase_index: 0,
                attempts_in_phase: 0,
                total_attempts: 0,
                next_attempt: now + interval,
                stopped: false,
                priority,
            },
        );
    }

    /// 设备连接成功时通知调度器（清除重连状态）
    pub async fn notify_connect(&self, terminal_no: &str) {
        let mut states = self.states.lock().await;
        if states.remove(terminal_no).is_some() {
            info!(
                "[RECONNECT] Device {} connected, clearing reconnect schedule",
                terminal_no
            );
        }
    }

    /// 获取当前所有待重连设备的信息
    pub async fn get_pending_devices(&self) -> Vec<(String, SocketAddr, usize, u32)> {
        let states = self.states.lock().await;
        states
            .iter()
            .filter(|(_, s)| !s.stopped)
            .map(|(id, s)| {
                (
                    id.clone(),
                    s.last_known_addr,
                    s.phase_index,
                    s.total_attempts,
                )
            })
            .collect()
    }

    /// 获取所有待重连设备的详细信息（含优先级）
    pub async fn get_pending_devices_detailed(&self) -> Vec<PendingDeviceInfo> {
        let states = self.states.lock().await;
        states
            .iter()
            .filter(|(_, s)| !s.stopped)
            .map(|(id, s)| PendingDeviceInfo {
                terminal_no: id.clone(),
                addr: s.last_known_addr,
                phase_index: s.phase_index,
                total_attempts: s.total_attempts,
                priority: s.priority,
            })
            .collect()
    }

    /// 启动重连调度主循环
    pub async fn run(self: Arc<Self>) {
        let mut ticker = interval(Duration::from_secs(10));
        info!("[RECONNECT] Reconnection scheduler started (Normal: 60s/10min/2h, Priority: 10s/30s/60s)");

        loop {
            ticker.tick().await;
            self.check_and_reconnect().await;
        }
    }

    /// 检查并执行重连（支持差异化退避）
    async fn check_and_reconnect(&self) {
        let now = Instant::now();
        let mut states = self.states.lock().await;

        let mut to_attempt: Vec<(String, SocketAddr)> = Vec::new();

        for (terminal_no, state) in states.iter_mut() {
            if state.stopped {
                continue;
            }

            if now >= state.next_attempt {
                to_attempt.push((terminal_no.clone(), state.last_known_addr));

                // 获取当前策略的阶段配置
                let phases = phases_for(state.priority);
                let current_phase = &phases[state.phase_index];

                // 更新计数
                state.attempts_in_phase += 1;
                state.total_attempts += 1;

                if state.attempts_in_phase >= current_phase.max_attempts {
                    // 当前阶段完成，进入下一阶段
                    state.phase_index += 1;
                    state.attempts_in_phase = 0;

                    if state.phase_index >= phases.len() {
                        // 所有阶段都完成了
                        state.stopped = true;
                        warn!(
                            "[RECONNECT] Device {} exhausted all reconnect attempts ({} total, priority={:?}), stopping",
                            terminal_no, state.total_attempts, state.priority
                        );
                        continue;
                    }

                    let next_phase = &phases[state.phase_index];
                    let phase_desc = format!(
                        "{:?}s (priority={:?})",
                        next_phase.interval.as_secs(),
                        state.priority
                    );
                    info!(
                        "[RECONNECT] Device {} advancing to next phase: {} ({} total attempts)",
                        terminal_no, phase_desc, state.total_attempts
                    );
                    state.next_attempt = now + next_phase.interval;
                } else {
                    // 同一阶段内继续
                    state.next_attempt = now + current_phase.interval;
                }
            }
        }

        // 释放锁后再执行连接尝试（避免阻塞）
        drop(states);

        for (terminal_no, addr) in to_attempt {
            self.try_connect(&terminal_no, addr).await;
        }
    }

    /// 尝试 TCP 连接到终端
    async fn try_connect(&self, terminal_no: &str, addr: SocketAddr) {
        let prio = self.get_device_priority(terminal_no).await;
        let tag = match prio {
            ReconnectPriority::Priority => "[PRIORITY]",
            ReconnectPriority::Normal => "",
        };
        info!(
            "{}[RECONNECT] Attempting to connect to device {} at {}",
            tag, terminal_no, addr
        );

        match tokio::time::timeout(Duration::from_secs(5), TcpStream::connect(addr)).await {
            Ok(Ok(stream)) => {
                info!(
                    "{}[RECONNECT] Successfully connected to device {} at {}",
                    tag, terminal_no, addr
                );
                drop(stream);
                self.notify_connect(terminal_no).await;
            },
            Ok(Err(e)) => {
                warn!(
                    "{}[RECONNECT] Failed to connect to device {} at {}: {}",
                    tag, terminal_no, addr, e
                );
            },
            Err(_) => {
                warn!(
                    "[RECONNECT] Connection timeout for device {} at {}",
                    terminal_no, addr
                );
            },
        }
    }
}

/// 待重连设备的详细信息（用于 Admin API）
#[derive(Debug, Clone)]
pub struct PendingDeviceInfo {
    pub terminal_no: String,
    pub addr: SocketAddr,
    pub phase_index: usize,
    pub total_attempts: u32,
    pub priority: ReconnectPriority,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_classify_priority_hazmat() {
        assert_eq!(
            classify_priority_from_type("危险品运输车"),
            ReconnectPriority::Priority
        );
        assert_eq!(
            classify_priority_from_type("Hazmat Tanker"),
            ReconnectPriority::Priority
        );
    }

    #[test]
    fn test_classify_priority_cold_chain() {
        assert_eq!(
            classify_priority_from_type("冷链车"),
            ReconnectPriority::Priority
        );
        assert_eq!(
            classify_priority_from_type("冷藏运输车"),
            ReconnectPriority::Priority
        );
    }

    #[test]
    fn test_classify_priority_normal() {
        assert_eq!(
            classify_priority_from_type("货车"),
            ReconnectPriority::Normal
        );
        assert_eq!(classify_priority_from_type(""), ReconnectPriority::Normal);
    }

    #[test]
    fn test_phases_differentiation() {
        let normal = phases_for(ReconnectPriority::Normal);
        let priority = phases_for(ReconnectPriority::Priority);

        assert_eq!(normal[0].interval, Duration::from_secs(60));
        assert_eq!(priority[0].interval, Duration::from_secs(10));
        assert!(priority[0].interval < normal[0].interval);
    }
}
