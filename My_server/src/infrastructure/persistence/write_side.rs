//! CQRS 写侧 — 批量异步 DB 写入
//!
//! 替代当前 `persist_jt808_location()` 中每帧 4-6 次同步 DB 查询。
//! 所有写入命令通过 channel 发送到后台任务，批量执行。
//!
//! [Phase3-B] 自适应批次控制：根据 DB 延迟 EMA 动态调整批次大小和收集间隔，
//! 同时监控 channel 填充率实现队列深度感知。

use std::collections::{HashMap, HashSet};
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::time::{Duration, Instant};
use futures::FutureExt;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use tracing::{debug, error, info, warn};

use super::phone_vehicle_cache::PhoneVehicleCache;
use crate::domain::iot::events::{IotDomainEvent, IotEventBus};
use crate::domain::iot::models::{GpsLocation, OnlineStatus};
use crate::domain::iot::traits::LocationStore;
use crate::domain::iot::traits::{DomainError, DomainResult};

// ============================================================
// 写入命令
// ============================================================

/// 写侧命令 — 所有 DB 写入操作通过此枚举传递
#[derive(Debug, Clone)]
pub enum WriteCommand {
    /// 持久化位置数据 (vehicle_locations + realtime + history + vehicles)
    PersistLocation {
        phone: String,
        location: GpsLocation,
    },
    /// 批量位置写入
    PersistBatchLocation {
        phone: String,
        locations: Vec<GpsLocation>,
    },
    /// 更新在线状态
    UpdateOnlineStatus { phone: String, status: OnlineStatus },
    /// 注册设备 (vehicles 表 online_status + last_gps_time)
    RegisterDevice { phone: String },
    /// 路径偏离检测 (vehicle_id 已解析)
    CheckRouteDeviation {
        vehicle_id: i32,
        phone: String,
        lat: f64,
        lng: f64,
    },
    /// 报警标志持久化
    PersistAlarmFlag {
        phone: String,
        alarm_flag: u32,
        location: GpsLocation,
    },
    /// 未匹配设备追踪
    TrackUnmatchedDevice { phone: String, lat: f64, lng: f64 },
}

// ============================================================
// [Phase3-B] 自适应批次控制
// ============================================================

/// 自适应批次配置
#[derive(Debug, Clone)]
pub struct AdaptiveBatchConfig {
    /// 最小批次大小
    pub min_batch_size: usize,
    /// 最大批次大小
    pub max_batch_size: usize,
    /// 初始批次大小
    pub initial_batch_size: usize,
    /// 目标批次执行延迟 (ms)
    pub target_latency_ms: u64,
    /// EMA 指数移动平均系数 (0.0-1.0)
    pub ema_alpha: f64,
}

impl Default for AdaptiveBatchConfig {
    fn default() -> Self {
        Self {
            min_batch_size: 10,
            max_batch_size: 1000,
            initial_batch_size: 100,
            target_latency_ms: 50,
            ema_alpha: 0.3,
        }
    }
}

/// 自适应批次控制器
///
/// 使用 EMA 跟踪批次执行延迟，动态调整批次大小和收集间隔。
/// 策略：
/// - 延迟 < target * 0.5 → 增大 20%（利用空闲容量）
/// - 延迟在 target * [0.5, 1.5] → 保持不变
/// - 延迟 > target * 1.5 → 减小 30%（避免 DB 过载）
#[derive(Debug)]
pub struct AdaptiveBatchController {
    config: AdaptiveBatchConfig,
    /// 当前批次大小
    current_batch_size: usize,
    /// EMA 延迟跟踪 (ms)
    ema_latency_ms: f64,
    /// 当前收集间隔 (ms)
    current_interval_ms: u64,
}

impl AdaptiveBatchController {
    /// 创建新的控制器
    pub fn new(config: AdaptiveBatchConfig) -> Self {
        let initial = config.initial_batch_size;
        Self {
            config,
            current_batch_size: initial,
            ema_latency_ms: 50.0,
            current_interval_ms: 50,
        }
    }

    /// 获取当前批次大小
    pub fn batch_size(&self) -> usize {
        self.current_batch_size
    }

    /// 获取当前收集间隔
    pub fn interval(&self) -> Duration {
        Duration::from_millis(self.current_interval_ms)
    }

    /// 获取 EMA 延迟 (ms)
    pub fn ema_latency_ms(&self) -> f64 {
        self.ema_latency_ms
    }

    /// 批次执行后更新控制器状态
    ///
    /// 根据实际执行延迟调整批次大小和收集间隔
    pub fn update(&mut self, actual_latency: Duration) {
        let latency_ms = actual_latency.as_secs_f64() * 1000.0;
        let target = self.config.target_latency_ms as f64;

        // EMA 更新: new_ema = alpha * sample + (1 - alpha) * old_ema
        self.ema_latency_ms = self.config.ema_alpha * latency_ms
            + (1.0 - self.config.ema_alpha) * self.ema_latency_ms;

        // 根据 EMA 延迟调整批次大小
        if self.ema_latency_ms < target * 0.5 {
            // DB 很空闲，增大批次 20%
            self.current_batch_size = (self.current_batch_size as f64 * 1.2) as usize;
        } else if self.ema_latency_ms > target * 1.5 {
            // DB 过载，缩小批次 30%
            self.current_batch_size = (self.current_batch_size as f64 * 0.7) as usize;
        }
        // else: 保持在目标范围内，不变

        // 约束到 [min, max]
        self.current_batch_size = self
            .current_batch_size
            .clamp(self.config.min_batch_size, self.config.max_batch_size);

        // 动态调整收集间隔
        if self.current_batch_size >= self.config.max_batch_size / 2 {
            // 高负载：缩短收集间隔，快速刷盘
            self.current_interval_ms = 10;
        } else if self.current_batch_size <= self.config.min_batch_size * 2 {
            // 低负载：放宽收集间隔，减少 DB 压力
            self.current_interval_ms = 100;
        } else {
            // 中等负载：默认间隔
            self.current_interval_ms = 50;
        }
    }

    /// [Phase3-B4] 队列深度感知：根据 channel 填充率强制调整
    pub fn apply_queue_pressure(&mut self, fill_ratio: f64) {
        if fill_ratio > 0.8 {
            // 队列快满了，强制最大批次 + 最短间隔
            self.current_batch_size = self.config.max_batch_size;
            self.current_interval_ms = 10;
            debug!(
                "[AdaptiveBatch] HIGH pressure: fill={:.0}%, batch={}, interval={}ms",
                fill_ratio * 100.0,
                self.current_batch_size,
                self.current_interval_ms
            );
        } else if fill_ratio < 0.2 {
            // 队列很空，可以用小批次 + 长间隔
            self.current_batch_size = self.config.min_batch_size;
            self.current_interval_ms = 100;
        }
    }

    /// 获取快照（用于日志/指标）
    pub fn snapshot(&self) -> BatchControllerSnapshot {
        BatchControllerSnapshot {
            batch_size: self.current_batch_size,
            ema_latency_ms: self.ema_latency_ms,
            interval_ms: self.current_interval_ms,
        }
    }
}

/// 控制器快照（用于日志输出）
#[derive(Debug, Clone)]
pub struct BatchControllerSnapshot {
    pub batch_size: usize,
    pub ema_latency_ms: f64,
    pub interval_ms: u64,
}

impl std::fmt::Display for BatchControllerSnapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "batch={}, ema_lat={:.1}ms, interval={}ms",
            self.batch_size, self.ema_latency_ms, self.interval_ms
        )
    }
}

// ============================================================
// 写侧实现
// ============================================================

/// CQRS 写侧 — 批量异步 DB 写入器
///
/// ## 性能设计
/// `sender` 直接持有 `mpsc::Sender`（无 Mutex 包装），
/// `send()` 为无锁操作，适合 GPS 高频上报场景。
/// 关闭通过 `CancellationToken` 信号通知 worker。
pub struct WriteSide {
    sender: mpsc::Sender<WriteCommand>,
    cancel: CancellationToken,
}

impl WriteSide {
    /// 创建写侧实例（默认批次配置），返回 (WriteSide, 后台任务 handle)
    pub fn new(
        pool: sqlx::PgPool,
        cache: Arc<PhoneVehicleCache>,
        event_bus: Option<Arc<IotEventBus>>,
    ) -> (Self, tokio::task::JoinHandle<()>) {
        Self::new_with_config(pool, cache, event_bus, AdaptiveBatchConfig::default())
    }

    /// [Phase3-B] 创建写侧实例（自定义批次配置）
    pub fn new_with_config(
        pool: sqlx::PgPool,
        cache: Arc<PhoneVehicleCache>,
        event_bus: Option<Arc<IotEventBus>>,
        batch_config: AdaptiveBatchConfig,
    ) -> (Self, tokio::task::JoinHandle<()>) {
        let (tx, rx) = mpsc::channel::<WriteCommand>(10_000);
        let cancel = CancellationToken::new();
        let controller = AdaptiveBatchController::new(batch_config);
        let writer = WriteSideWorker {
            pool,
            cache,
            cmd_rx: rx,
            cancel: cancel.clone(),
            event_bus: event_bus.clone(),
            controller,
            sender: tx.clone(),
        };
        let handle = tokio::spawn(async move {
            // [可靠性] 把整个 Worker run() 包进 AssertUnwindSafe + catch_unwind，
            // 同步与异步 panic 都会在此捕获，绝不冒泡到 Tokio runtime 导致进程崩溃。
            let fut = async move { writer.run().await };
            match std::panic::AssertUnwindSafe(fut).catch_unwind().await {
                Ok(()) => info!("[WriteSide] Worker exited cleanly"),
                Err(payload) => {
                    let msg = payload
                        .downcast_ref::<&'static str>()
                        .copied()
                        .or_else(|| payload.downcast_ref::<String>().map(|s| s.as_str()))
                        .unwrap_or("<non-string panic payload>");
                    error!(
                        "[WriteSide] ⚠️ Worker panicked (caught, process OK): {}",
                        msg
                    );
                },
            }
        });
        (Self { sender: tx, cancel }, handle)
    }

    /// 发送写入命令 (无锁，直接通过 mpsc::Sender)
    pub async fn send(&self, cmd: WriteCommand) -> DomainResult<()> {
        self.sender
            .send(cmd)
            .await
            .map_err(|_| DomainError::Internal("Write channel closed".into()))
    }

    /// 信号关闭 — worker 排空剩余队列后自行退出
    pub fn shutdown(&self) {
        self.cancel.cancel();
        info!("[WriteSide] Shutdown signal sent, worker will drain and exit");
    }

    /// 获取关闭信号令牌克隆 (供外部监听)
    pub fn cancel_token(&self) -> CancellationToken {
        self.cancel.clone()
    }
}

#[async_trait::async_trait]
impl LocationStore for WriteSide {
    async fn enqueue_location(&self, phone: &str, location: GpsLocation) -> DomainResult<()> {
        self.send(WriteCommand::PersistLocation {
            phone: phone.to_string(),
            location,
        })
        .await
    }

    async fn enqueue_batch(&self, phone: &str, locations: Vec<GpsLocation>) -> DomainResult<()> {
        self.send(WriteCommand::PersistBatchLocation {
            phone: phone.to_string(),
            locations,
        })
        .await
    }
}

// ============================================================
// 后台写入工作器
// ============================================================

struct WriteSideWorker {
    pool: sqlx::PgPool,
    cache: Arc<PhoneVehicleCache>,
    cmd_rx: mpsc::Receiver<WriteCommand>,
    cancel: CancellationToken,
    /// 事件总线 — 事务提交后发布 RouteDeviated/AlarmTriggered/UnmatchedDevice
    event_bus: Option<Arc<IotEventBus>>,
    /// [Phase3-B] 自适应批次控制器
    controller: AdaptiveBatchController,
    /// [Phase3-B4] sender 克隆，用于估算队列填充率
    sender: mpsc::Sender<WriteCommand>,
}

impl WriteSideWorker {
    /// 最大重试次数
    const MAX_RETRIES: u8 = 3;

    /// 批量写入循环 — 自适应批次大小 + 队列深度感知
    ///
    /// [Phase3-B] 使用 AdaptiveBatchController 动态调整批次大小和收集间隔。
    /// [Phase3-B4] 通过 sender 填充率实现队列深度感知。
    ///
    /// 关闭流程：
    /// 1. `CancellationToken` 被取消
    /// 2. worker 停止接收新命令，排空通道中剩余命令
    /// 3. 执行最后一批写入后退出
    async fn run(mut self) {
        info!(
            "[WriteSide] Worker started with adaptive batch controller: {}",
            self.controller.snapshot()
        );
        // 批次: (命令, 已重试次数) — 新命令 retries=0
        let mut batch: Vec<(WriteCommand, u8)> = Vec::with_capacity(256);
        let mut log_counter: u64 = 0;

        loop {
            // [Phase3-B4] 队列深度感知：估算填充率并调整控制器
            let fill_ratio = self.estimate_fill_ratio();
            self.controller.apply_queue_pressure(fill_ratio);

            let batch_size = self.controller.batch_size();
            let batch_interval = self.controller.interval();

            // 等待第一条命令，同时监听关闭信号
            tokio::select! {
                cmd = self.cmd_rx.recv() => {
                    match cmd {
                        Some(c) => batch.push((c, 0)),
                        None => {
                            info!("[WriteSide] Channel closed, worker exiting");
                            break;
                        }
                    }
                }
                _ = self.cancel.cancelled() => {
                    info!("[WriteSide] Shutdown signal received, draining remaining commands...");
                    // 排空通道中剩余命令
                    while let Ok(cmd) = self.cmd_rx.try_recv() {
                        batch.push((cmd, 0));
                    }
                    if !batch.is_empty() {
                        let count = batch.len();
                        let cmds: Vec<WriteCommand> = batch.drain(..).map(|(c, _)| c).collect();
                        if let Err(e) = self.execute_batch(&cmds).await {
                            error!("[WriteSide] Final drain batch failed ({} commands): {:?}", count, e);
                        } else {
                            info!("[WriteSide] Drained {} commands before exit", count);
                        }
                    }
                    break;
                }
            }

            // 收集更多命令 (非阻塞，最多 batch_size 条)
            let deadline = tokio::time::Instant::now() + batch_interval;
            while batch.len() < batch_size {
                match tokio::time::timeout_at(deadline, self.cmd_rx.recv()).await {
                    Ok(Some(cmd)) => batch.push((cmd, 0)),
                    Ok(None) => {
                        warn!("[WriteSide] Channel closed during batch collection");
                        break;
                    },
                    Err(_) => break, // 超时
                }
            }

            if !batch.is_empty() {
                let count = batch.len();
                let cmds: Vec<WriteCommand> = batch.iter().map(|(c, _)| c).cloned().collect();
                let exec_start = Instant::now();
                match self.execute_batch(&cmds).await {
                    Ok(()) => {
                        let exec_latency = exec_start.elapsed();
                        batch.clear();
                        // [Phase3-B] 更新控制器：根据执行延迟调整下一轮批次大小
                        self.controller.update(exec_latency);
                        log_counter += 1;
                        if log_counter % 100 == 0 {
                            info!(
                                "[WriteSide] Batch #{}: {} cmds, latency={:?}, controller={}",
                                log_counter,
                                count,
                                exec_latency,
                                self.controller.snapshot()
                            );
                        } else {
                            debug!(
                                "[WriteSide] Batch executed: {} commands, latency={:?}",
                                count, exec_latency
                            );
                        }
                    },
                    Err(e) => {
                        error!(
                            "[WriteSide] Batch execution failed ({} commands): {:?}",
                            count, e
                        );
                        // [可靠性] 失败批次重试：未超限的保留，超限的丢弃
                        batch.retain_mut(|(cmd, retries)| {
                            *retries += 1;
                            if *retries > Self::MAX_RETRIES {
                                error!("[WriteSide] Dead letter: command dropped after {} retries: {:?}", Self::MAX_RETRIES, cmd);
                                false
                            } else {
                                warn!("[WriteSide] Retry {}/{}: {:?}", *retries, Self::MAX_RETRIES, cmd);
                                true
                            }
                        });
                    },
                }
            }
        }
    }

    /// [Phase3-B4] 估算 channel 填充率 (0.0 - 1.0)
    fn estimate_fill_ratio(&self) -> f64 {
        // mpsc::Sender 没有直接的 len() 方法，
        // 但 max_capacity() 返回通道容量，我们可以用 try_send + 立即回收来探测，
        // 不过更高效的方式是用 sender 的 capacity 信息。
        // 这里使用近似估算：通过 max_capacity 和已知的 channel 大小 10000。
        let max_cap = self.sender.max_capacity();
        // 无法直接获取当前 len，但可以通过 capacity() 获取剩余容量
        let remaining = self.sender.capacity();
        let used = max_cap.saturating_sub(remaining);
        if max_cap > 0 {
            used as f64 / max_cap as f64
        } else {
            0.0
        }
    }

    /// 批量执行 — 单次事务写入所有表
    /// [P3优化] 单条多值 bulk INSERT/UPDATE 替代逐条循环
    ///
    /// 接受引用，失败时调用者仍持有原始命令，可重试。
    async fn execute_batch(&self, commands: &[WriteCommand]) -> DomainResult<()> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| DomainError::Database(e.to_string()))?;

        // 分组: 位置数据 (解析 vehicle_id 后收集)
        struct ResolvedLoc {
            phone: String,
            vehicle_id: i32,
            location: GpsLocation,
        }
        let mut resolved_locs: Vec<ResolvedLoc> = Vec::new();
        // 分组: 状态更新 (同一 phone 只保留最后一次)
        let mut status_updates: HashMap<String, OnlineStatus> = HashMap::new();
        // 分组: 设备注册
        let mut registrations: Vec<String> = Vec::new();
        // 分组: 未匹配设备
        let mut unmatched_devices: Vec<(String, f64, f64)> = Vec::new();
        // 分组: 报警标志
        struct AlarmFlagData {
            phone: String,
            alarm_flag: u32,
            location: GpsLocation,
        }
        let mut alarm_flags: Vec<AlarmFlagData> = Vec::new();
        // 分组: 路径偏离检测
        struct DeviationCheck {
            vehicle_id: i32,
            phone: String,
            lat: f64,
            lng: f64,
        }
        let mut deviation_checks: Vec<DeviationCheck> = Vec::new();

        // ── Phase 1: 解析 phone → vehicle_id (缓存优先) ──
        for cmd in commands {
            match cmd {
                WriteCommand::PersistLocation { phone, location } => {
                    let stripped = phone.trim_start_matches('0');
                    if let Some(vid) = self.resolve_cached(stripped).await {
                        resolved_locs.push(ResolvedLoc {
                            phone: phone.clone(),
                            vehicle_id: vid,
                            location: location.clone(),
                        });
                        if location.alarm_flag != 0 {
                            alarm_flags.push(AlarmFlagData {
                                phone: phone.clone(),
                                alarm_flag: location.alarm_flag,
                                location: location.clone(),
                            });
                        }
                        deviation_checks.push(DeviationCheck {
                            vehicle_id: vid,
                            phone: phone.clone(),
                            lat: location.latitude,
                            lng: location.longitude,
                        });
                    } else {
                        // [可观测性] 提升到 warn：生产 RUST_LOG 看不到 debug，
                        // 导致"终端有数据但车辆离线且查不出原因"（phone 未匹配到车辆）
                        warn!("[WriteSide] Unmatched phone: {} (无匹配车辆，位置已丢弃，请检查 vehicle_terminals/vehicles 映射)", phone);
                        unmatched_devices.push((
                            phone.clone(),
                            location.latitude,
                            location.longitude,
                        ));
                    }
                },
                WriteCommand::PersistBatchLocation {
                    phone,
                    locations: batch_locs,
                } => {
                    let stripped = phone.trim_start_matches('0');
                    if let Some(vid) = self.resolve_cached(stripped).await {
                        for loc in batch_locs {
                            resolved_locs.push(ResolvedLoc {
                                phone: phone.clone(),
                                vehicle_id: vid,
                                location: loc.clone(),
                            });
                            if loc.alarm_flag != 0 {
                                alarm_flags.push(AlarmFlagData {
                                    phone: phone.clone(),
                                    alarm_flag: loc.alarm_flag,
                                    location: loc.clone(),
                                });
                            }
                            deviation_checks.push(DeviationCheck {
                                vehicle_id: vid,
                                phone: phone.clone(),
                                lat: loc.latitude,
                                lng: loc.longitude,
                            });
                        }
                    } else {
                        warn!("[WriteSide] Unmatched phone: {} (无匹配车辆，批量位置已丢弃，请检查 vehicle_terminals/vehicles 映射)", phone);
                        if let Some(first) = batch_locs.first() {
                            unmatched_devices.push((
                                phone.clone(),
                                first.latitude,
                                first.longitude,
                            ));
                        }
                    }
                },
                WriteCommand::UpdateOnlineStatus { phone, status } => {
                    status_updates.insert(phone.clone(), *status);
                },
                WriteCommand::RegisterDevice { phone } => {
                    registrations.push(phone.clone());
                },
                WriteCommand::CheckRouteDeviation {
                    vehicle_id,
                    phone,
                    lat,
                    lng,
                } => {
                    deviation_checks.push(DeviationCheck {
                        vehicle_id: *vehicle_id,
                        phone: phone.clone(),
                        lat: *lat,
                        lng: *lng,
                    });
                },
                WriteCommand::PersistAlarmFlag {
                    phone,
                    alarm_flag,
                    location,
                } => {
                    alarm_flags.push(AlarmFlagData {
                        phone: phone.clone(),
                        alarm_flag: *alarm_flag,
                        location: location.clone(),
                    });
                },
                WriteCommand::TrackUnmatchedDevice { phone, lat, lng } => {
                    unmatched_devices.push((phone.clone(), *lat, *lng));
                },
            }
        }

        // ── Phase 2: 批量 vehicle_locations 历史写入（纯 INSERT，按时间追加一车多条） ──
        // 注意：vehicle_locations 是历史表，不应有 UNIQUE(vehicle_id)，主键为 bigint id。
        // 2026-08-13: 移除原 UPSERT 覆写逻辑，否则一辆车只剩一条 GPS。
        let valid_locs: Vec<&ResolvedLoc> = resolved_locs
            .iter()
            .filter(|r| r.location.is_valid())
            .collect();

        if !valid_locs.is_empty() {
            let cols = "(vehicle_id, latitude, longitude, speed, direction, altitude, alarm_flag, status, \"timestamp\", update_time)";
            let row_template = "($1, $2, $3, $4, $5, $6, $7, $8, $9, NOW())";
            let mut sql = format!(
                "INSERT INTO vehicle_locations {} VALUES {}",
                cols, row_template
            );
            for i in 1..valid_locs.len() {
                // [P0修复] 每行 9 个参数，base 应为 i*9+1，原 i*10+1 会跳过 $10 导致参数错位
                // （status 位置绑成 timestamp → "column status is of type integer but expression is of type timestamp"）
                let base = i * 9 + 1;
                sql.push_str(&format!(
                    ", (${base}, ${}, ${}, ${}, ${}, ${}, ${}, ${}, ${}, NOW())",
                    base + 1,
                    base + 2,
                    base + 3,
                    base + 4,
                    base + 5,
                    base + 6,
                    base + 7,
                    base + 8
                ));
            }

            let mut q = sqlx::query(&sql);
            for loc in &valid_locs {
                q = q
                    .bind(loc.vehicle_id)
                    .bind(loc.location.latitude)
                    .bind(loc.location.longitude)
                    .bind(loc.location.speed)
                    .bind(loc.location.direction as i32)
                    .bind(loc.location.altitude)
                    .bind(loc.location.alarm_flag as i64)
                    .bind(loc.location.status as i32)
                    .bind(loc.location.timestamp);
            }
            q.execute(&mut *tx)
                .await
                .map_err(|e| DomainError::Database(e.to_string()))?;
        }

        // ── Phase 3: 批量 vehicles 表更新 (UNNEST 数组方式) ──
        if !valid_locs.is_empty() {
            let vehicle_ids: Vec<i32> = valid_locs.iter().map(|r| r.vehicle_id).collect();
            let lats: Vec<f64> = valid_locs.iter().map(|r| r.location.latitude).collect();
            let lngs: Vec<f64> = valid_locs.iter().map(|r| r.location.longitude).collect();
            let speeds: Vec<f64> = valid_locs.iter().map(|r| r.location.speed).collect();
            let dirs: Vec<i32> = valid_locs
                .iter()
                .map(|r| r.location.direction as i32)
                .collect();

            sqlx::query(
                r#"UPDATE vehicles AS v SET
                    last_gps_time = CURRENT_TIMESTAMP,
                    latitude = d.latitude, longitude = d.longitude,
                    speed = d.speed, direction = d.direction,
                    online_status = 'online', update_time = CURRENT_TIMESTAMP
                FROM (
                    SELECT UNNEST($1::int[]) AS vehicle_id,
                           UNNEST($2::float8[]) AS latitude,
                           UNNEST($3::float8[]) AS longitude,
                           UNNEST($4::float8[]) AS speed,
                           UNNEST($5::int[]) AS direction
                ) AS d
                WHERE v.vehicle_id = d.vehicle_id"#,
            )
            .bind(&vehicle_ids)
            .bind(&lats)
            .bind(&lngs)
            .bind(&speeds)
            .bind(&dirs)
            .execute(&mut *tx)
            .await
            .map_err(|e| DomainError::Database(e.to_string()))?;
        }

        // ── Phase 4: 批量状态更新 (UNNEST) ──
        if !status_updates.is_empty() {
            let phones: Vec<String> = status_updates.keys().cloned().collect();
            let statuses: Vec<String> = status_updates.values().map(|s| s.to_string()).collect();
            // [P0修复] 同时用 stripped(去前导零) 和 raw phone 匹配，兼容 V2011/2013(12位补零) 和 V2019(20位补零)
            // 终端上报的 phone 经 normalize_terminal_no 可能带前导零，而 DB 的 terminal_no_stripped/sim_card_no_stripped 已去零
            let stripped_phones: Vec<String> = phones
                .iter()
                .map(|p| p.trim_start_matches('0').to_string())
                .collect();

            // Online 时同步更新 last_gps_time + update_time；Offline 时仅更新 update_time
            sqlx::query(
                r#"UPDATE vehicles SET online_status = d.status,
                    last_gps_time = CASE WHEN d.status = 'online' THEN CURRENT_TIMESTAMP ELSE vehicles.last_gps_time END,
                    update_time = CURRENT_TIMESTAMP
                FROM (
                    SELECT UNNEST($1::text[]) AS phone_raw,
                           UNNEST($2::text[]) AS phone_stripped,
                           UNNEST($3::text[]) AS status
                ) AS d
                WHERE vehicles.terminal_no_stripped = d.phone_stripped
                   OR vehicles.sim_card_no_stripped = d.phone_stripped
                   OR vehicles.terminal_no = d.phone_raw
                   OR vehicles.sim_card_no = d.phone_raw"#
            )
            .bind(&phones)
            .bind(&stripped_phones)
            .bind(&statuses)
            .execute(&mut *tx)
            .await
            .map_err(|e| DomainError::Database(e.to_string()))?;
        }

        // ── Phase 5: 批量设备注册 (UNNEST) ──
        if !registrations.is_empty() {
            let stripped: Vec<String> = registrations
                .iter()
                .map(|p| p.trim_start_matches('0').to_string())
                .collect();

            sqlx::query(
                r#"UPDATE vehicles SET online_status = 'online',
                    last_gps_time = CURRENT_TIMESTAMP, update_time = CURRENT_TIMESTAMP
                FROM (SELECT UNNEST($1::text[]) AS phone) AS d
                WHERE vehicles.terminal_no_stripped = d.phone
                   OR vehicles.sim_card_no_stripped = d.phone"#,
            )
            .bind(&stripped)
            .execute(&mut *tx)
            .await
            .map_err(|e| DomainError::Database(e.to_string()))?;
        }

        // ── Phase 6: 未匹配设备追踪 ──
        if !unmatched_devices.is_empty() {
            let unique_phones: HashSet<&str> = unmatched_devices
                .iter()
                .map(|(p, _, _)| p.as_str())
                .collect();
            for phone in unique_phones {
                if let Err(e) = sqlx::query(
                    r#"INSERT INTO jt808_unmatched_devices (phone, first_seen, last_seen, gps_count, resolve_status)
                       VALUES ($1, NOW(), NOW(), 1, 'pending')
                       ON CONFLICT (phone) DO UPDATE SET
                         last_seen = NOW(),
                         gps_count = jt808_unmatched_devices.gps_count + 1"#
                ).bind(phone).execute(&mut *tx).await {
                    warn!("[WriteSide] Failed to track unmatched device {}: {}", phone, e);
                }
            }
        }

        // ── Phase 7: 批量 vehicle_realtime_locations UPSERT (UNNEST) ──
        if !valid_locs.is_empty() {
            let v_ids: Vec<i32> = valid_locs.iter().map(|r| r.vehicle_id).collect();
            let ph: Vec<String> = valid_locs.iter().map(|r| r.phone.clone()).collect();
            let la: Vec<f64> = valid_locs.iter().map(|r| r.location.latitude).collect();
            let lo: Vec<f64> = valid_locs.iter().map(|r| r.location.longitude).collect();
            let sp: Vec<f64> = valid_locs.iter().map(|r| r.location.speed).collect();
            let di: Vec<i32> = valid_locs
                .iter()
                .map(|r| r.location.direction as i32)
                .collect();
            let al: Vec<f64> = valid_locs.iter().map(|r| r.location.altitude).collect();
            let st: Vec<i32> = valid_locs
                .iter()
                .map(|r| r.location.status as i32)
                .collect();
            let ts: Vec<chrono::DateTime<chrono::Utc>> =
                valid_locs.iter().map(|r| r.location.timestamp).collect();

            sqlx::query(
                r#"INSERT INTO vehicle_realtime_locations
                    (vehicle_id, phone, latitude, longitude, speed, direction, altitude, status, gps_time, update_time)
                 SELECT d.vehicle_id, d.phone, d.latitude, d.longitude, d.speed, d.direction, d.altitude, d.status, d.gps_time, NOW()
                 FROM (
                     SELECT UNNEST($1::int[]) AS vehicle_id, UNNEST($2::text[]) AS phone,
                            UNNEST($3::float8[]) AS latitude, UNNEST($4::float8[]) AS longitude,
                            UNNEST($5::float8[]) AS speed, UNNEST($6::int[]) AS direction,
                            UNNEST($7::float8[]) AS altitude, UNNEST($8::int[]) AS status,
                            UNNEST($9::timestamptz[]) AS gps_time
                 ) AS d
                 ON CONFLICT (vehicle_id) DO UPDATE SET
                    phone = EXCLUDED.phone, latitude = EXCLUDED.latitude, longitude = EXCLUDED.longitude,
                    speed = EXCLUDED.speed, direction = EXCLUDED.direction, altitude = EXCLUDED.altitude,
                    status = EXCLUDED.status, gps_time = EXCLUDED.gps_time, update_time = NOW()"#
            )
            .bind(&v_ids).bind(&ph).bind(&la).bind(&lo).bind(&sp).bind(&di).bind(&al).bind(&st).bind(&ts)
            .execute(&mut *tx).await
            .map_err(|e| DomainError::Database(e.to_string()))?;
        }

        // 提交事务
        tx.commit()
            .await
            .map_err(|e| DomainError::Database(e.to_string()))?;

        // ════════════════════════════════════════════════════════════════
        // [可靠性] 事务之后的 best-effort 阶段（GPS 历史 / 路径偏离 / 报警 /
        //         领域事件发布 / 缓存失效）整体包进 catch_unwind：
        //   → 任何 panic 或 DB driver 异常，仅记录 WARN / ERROR，
        //     绝不影响主事务的 Ok(()) 结果，绝不 crash 进程。
        // ════════════════════════════════════════════════════════════════
        let pool = self.pool.clone();
        let event_bus = self.event_bus.clone();
        let resolved_locs = resolved_locs;
        let deviation_checks = deviation_checks;
        let alarm_flags = alarm_flags;
        let unmatched_devices = unmatched_devices;
        let status_updates = status_updates;

        let best_effort = async move {
            // ── Phase 8: GPS 历史写入 (事务外, best-effort, 使用单车单日表) ──
            for r in &resolved_locs {
                crate::gps_history::write_gps_record(
                    &pool,
                    &crate::gps_history::GpsRecord {
                        vehicle_id: r.vehicle_id,
                        phone: r.phone.clone(),
                        latitude: r.location.latitude,
                        longitude: r.location.longitude,
                        speed: r.location.speed,
                        direction: r.location.direction,
                        altitude: r.location.altitude,
                        alarm_flag: r.location.alarm_flag,
                        status: r.location.status,
                        timestamp: r.location.timestamp,
                    },
                )
                .await;
            }

            // ── Phase 9: 路径偏离检测 ──
            let mut deviation_events: Vec<IotDomainEvent> = Vec::new();
            for dc in &deviation_checks {
                if let crate::services::route_deviation::DeviationResult::Deviated {
                    distance_meters,
                    threshold,
                    ..
                } = crate::services::route_deviation::check_route_deviation(
                    &pool,
                    dc.vehicle_id,
                    dc.lat,
                    dc.lng,
                )
                .await
                {
                    if let Err(e) = crate::services::route_deviation::persist_deviation_alarm(
                        &pool,
                        dc.vehicle_id,
                        distance_meters,
                        threshold,
                        dc.lat,
                        dc.lng,
                    )
                    .await
                    {
                        warn!(
                            "[WriteSide] Failed to persist deviation alarm for vehicle {}: {}",
                            dc.vehicle_id, e
                        );
                    }
                    deviation_events.push(IotDomainEvent::RouteDeviated {
                        phone: dc.phone.clone(),
                        vehicle_id: dc.vehicle_id,
                        distance_meters,
                        threshold_meters: threshold,
                    });
                }
            }

            // ── Phase 10: 报警标志持久化 ──
            let mut alarm_events: Vec<IotDomainEvent> = Vec::new();
            for af in &alarm_flags {
                if let Err(e) = sqlx::query(
                    "INSERT INTO alarm_logs (phone, event_type, alarm_flag, latitude, longitude) VALUES ($1, $2, $3, $4, $5)"
                )
                    .bind(&af.phone)
                    .bind("alarm_triggered")
                    .bind(af.alarm_flag as i64)
                    .bind(af.location.latitude)
                    .bind(af.location.longitude)
                    .execute(&pool).await {
                    warn!("[WriteSide] Failed to persist alarm flag: {}", e);
                }
                alarm_events.push(IotDomainEvent::AlarmTriggered {
                    phone: af.phone.clone(),
                    alarm_flag: af.alarm_flag,
                    location: af.location.clone(),
                });
            }

            // ── 发布领域事件 (事务提交后) ──
            if let Some(ref bus) = event_bus {
                for (phone, _lat, _lng) in &unmatched_devices {
                    if let Ok(addr) = "0.0.0.0:0".parse() {
                        bus.publish(IotDomainEvent::UnmatchedDevice {
                            phone: phone.clone(),
                            addr,
                        });
                    }
                }
                for event in deviation_events {
                    bus.publish(event);
                }
                for event in alarm_events {
                    bus.publish(event);
                }
            }

            // [Phase3-A5] 异步缓存失效 (不阻塞) — 扩展覆盖所有读缓存
            if !resolved_locs.is_empty() || !status_updates.is_empty() {
                // 车辆列表缓存
                let _ = crate::redis::del_cache_pattern("vehicles:list:*").await;
                // Dashboard 统计缓存 (TTL=10s，主动失效保证一致性)
                let _ = crate::redis::del_cache_pattern("dashboard:stats").await;
                // 统计查询缓存 (TTL=60s)
                let _ = crate::redis::del_cache_pattern("stats:*").await;

                // GPS 数据缓存 — 仅失效受影响的车辆
                for loc in &resolved_locs {
                    let key = format!("vehicle:gps_data:{}", loc.vehicle_id);
                    let _ = crate::redis::del_cache(&key).await;
                }
            }
        };

        if let Err(payload) = AssertUnwindSafe(best_effort).catch_unwind().await {
            let msg = payload
                .downcast_ref::<&'static str>()
                .copied()
                .or_else(|| payload.downcast_ref::<String>().map(|s| s.as_str()))
                .unwrap_or("<non-string panic payload>");
            error!(
                "[WriteSide] ⚠️ Post-commit best-effort panicked (transaction OK, skipped): {}",
                msg
            );
        }

        Ok(())
    }

    /// 缓存解析 phone → vehicle_id (缓存 miss 时查 DB 并回填)
    async fn resolve_cached(&self, phone: &str) -> Option<i32> {
        match self.cache.resolve(phone).await {
            Some(vid) => Some(vid),
            None => {
                let vid = self.resolve_phone_to_vehicle_id(phone).await?;
                self.cache.insert(phone, vid);
                Some(vid)
            },
        }
    }

    /// 解析 phone → vehicle_id (缓存 miss 时的后备查询)
    async fn resolve_phone_to_vehicle_id(&self, phone: &str) -> Option<i32> {
        // [P0修复] 同时用 stripped(去前导零) 和 raw phone 匹配，兼容 V2011/2013/2019
        // 1. 精确匹配 stripped 列（主路径）
        let result: Option<(Option<i32>,)> = sqlx::query_as(
            r#"SELECT vehicle_id FROM vehicles
               WHERE terminal_no_stripped = $1
                  OR sim_card_no_stripped = $1
               LIMIT 1"#,
        )
        .bind(phone)
        .fetch_optional(&self.pool)
        .await
        .ok()?;

        if let Some((vid,)) = result {
            return vid;
        }

        // 2. 回退：匹配原始 terminal_no / sim_card_no（兼容未 strip 的旧数据）
        let result: Option<(Option<i32>,)> = sqlx::query_as(
            r#"SELECT vehicle_id FROM vehicles
               WHERE terminal_no = $1
                  OR sim_card_no = $1
               LIMIT 1"#,
        )
        .bind(phone)
        .fetch_optional(&self.pool)
        .await
        .ok()?;

        if let Some((vid,)) = result {
            return vid;
        }

        // 3. 回退：vehicle_terminals 表
        let result: Option<(Option<i32>,)> = sqlx::query_as(
            r#"SELECT vehicle_id FROM vehicle_terminals
               WHERE terminal_no_stripped = $1
                  OR sim_card_no_stripped = $1
               LIMIT 1"#,
        )
        .bind(phone)
        .fetch_optional(&self.pool)
        .await
        .ok()?;

        if let Some((vid,)) = result {
            return vid;
        }

        // 4. 最终回退：vehicle_terminals 原始列
        let result: Option<(Option<i32>,)> = sqlx::query_as(
            r#"SELECT vehicle_id FROM vehicle_terminals
               WHERE terminal_no = $1
                  OR sim_card_no = $1
               LIMIT 1"#,
        )
        .bind(phone)
        .fetch_optional(&self.pool)
        .await
        .ok()?;

        result.and_then(|r| r.0)
    }
}

// ============================================================
// 测试
// ============================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::iot::models::GpsLocation;
    use chrono::Utc;

    fn test_location() -> GpsLocation {
        GpsLocation {
            latitude: 39.9,
            longitude: 116.4,
            speed: 60.0,
            direction: 90.0,
            altitude: 50.0,
            alarm_flag: 0,
            status: 1,
            timestamp: Utc::now(),
        }
    }

    // ── WriteCommand 构造 ──

    #[test]
    fn test_write_command_variants() {
        // 确保所有 7 种命令变体可构造 + Clone
        let cmds = vec![
            WriteCommand::PersistLocation {
                phone: "a".into(),
                location: test_location(),
            },
            WriteCommand::PersistBatchLocation {
                phone: "a".into(),
                locations: vec![test_location()],
            },
            WriteCommand::UpdateOnlineStatus {
                phone: "a".into(),
                status: OnlineStatus::Online,
            },
            WriteCommand::RegisterDevice { phone: "a".into() },
            WriteCommand::CheckRouteDeviation {
                vehicle_id: 1,
                phone: "a".into(),
                lat: 39.9,
                lng: 116.4,
            },
            WriteCommand::PersistAlarmFlag {
                phone: "a".into(),
                alarm_flag: 0xFF,
                location: test_location(),
            },
            WriteCommand::TrackUnmatchedDevice {
                phone: "a".into(),
                lat: 39.9,
                lng: 116.4,
            },
        ];
        assert_eq!(cmds.len(), 7);
        for cmd in &cmds {
            let _cloned = cmd.clone(); // 确保 Clone 工作
        }
    }

    // ── Channel 关闭行为 ──

    #[tokio::test]
    async fn test_send_after_shutdown() {
        // 创建一个最小的 WriteSide (不需要真实 DB，因为 worker 会立即失败)
        // 我们只测试 channel 行为
        let (tx, mut rx) = mpsc::channel::<WriteCommand>(16);
        let _cancel = CancellationToken::new();

        // 发送一个命令
        let cmd = WriteCommand::RegisterDevice {
            phone: "test".into(),
        };
        tx.send(cmd).await.unwrap();

        // 接收端应能收到
        let received = rx.try_recv().unwrap();
        match received {
            WriteCommand::RegisterDevice { phone } => assert_eq!(phone, "test"),
            _ => panic!("wrong command type"),
        }

        // 关闭发送端后，接收端应返回 None
        drop(tx);
        assert!(rx.recv().await.is_none());
    }

    #[tokio::test]
    async fn test_channel_capacity() {
        let (tx, _rx) = mpsc::channel::<WriteCommand>(4);

        // 填满通道
        for i in 0..4 {
            tx.try_send(WriteCommand::RegisterDevice {
                phone: format!("phone_{}", i),
            })
            .unwrap();
        }

        // 第 5 条应失败
        assert!(tx
            .try_send(WriteCommand::RegisterDevice {
                phone: "overflow".into()
            })
            .is_err());
    }

    // ── CancellationToken 行为 ──

    #[tokio::test]
    async fn test_cancel_token_propagation() {
        let cancel = CancellationToken::new();
        let child = cancel.child_token();

        assert!(!cancel.is_cancelled());
        assert!(!child.is_cancelled());

        cancel.cancel();

        assert!(cancel.is_cancelled());
        // child token 也应被取消
        assert!(child.is_cancelled());
    }

    // ── 集成测试 (需要 PostgreSQL) ──

    #[tokio::test]
    #[ignore] // 需要 DATABASE_URL 环境变量 + 真实 PostgreSQL
    async fn integration_batch_location_persist() {
        // 此测试需要:
        // 1. 设置 DATABASE_URL 环境变量
        // 2. 运行 cargo test -- --ignored
        //
        // 测试流程:
        // 1. 创建 WriteSide (连接真实 DB)
        // 2. 发送多条 PersistLocation 命令
        // 3. 等待 batch_interval (50ms) + 额外时间
        // 4. 查询 vehicle_locations 验证数据已写入
        // 5. 调用 shutdown() 并等待 worker 退出
        panic!("Integration test: requires real PostgreSQL database");
    }

    #[tokio::test]
    #[ignore] // 需要 PostgreSQL
    async fn integration_batch_grouping() {
        // 验证批次分组逻辑:
        // - 同一 phone 的多条位置 → 只保留最后一条
        // - 状态更新分组 → 同一 phone 只保留最后一次
        // - 混合命令类型 → 正确分组到各自集合
        panic!("Integration test: requires real PostgreSQL database");
    }
}
