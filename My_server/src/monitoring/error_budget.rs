//! # 错误预算后台追踪器
//!
//! Phase4-C3: 每 60 秒从 Prometheus 指标计算错误预算消耗状态。
//!
//! ## 告警规则
//! - 燃烧速率 > 2x → `tracing::warn!`
//! - 燃烧速率 > 5x → `tracing::error!`
//!
//! ## 使用方式
//! ```ignore
//! let tracker = ErrorBudgetTracker::new(SloConfig::default());
//! tracker.start(); // 启动后台 tokio 任务
//! ```

use std::sync::{Arc, RwLock};
use tokio::time::Duration;
use tracing::{error, info, warn};

use super::sli::ServiceLevelIndicators;
use super::slo::{SloConfig, SloReport};

// ============================================================
// 追踪器状态
// ============================================================

/// 错误预算追踪器 — 后台定期更新 SLI/SLO 状态
pub struct ErrorBudgetTracker {
    config: SloConfig,
    state: Arc<RwLock<TrackerState>>,
}

struct TrackerState {
    latest_sli: Option<ServiceLevelIndicators>,
    latest_report: Option<SloReport>,
    /// 上一次采样时的总请求数 (用于计算 RPS)
    last_total_requests: f64,
    /// 上一次采样时间戳
    last_sample_time: Option<chrono::DateTime<chrono::Utc>>,
}

/// 追踪器状态快照（线程安全克隆）
#[derive(Clone)]
pub struct TrackerSnapshot {
    pub latest_sli: Option<ServiceLevelIndicators>,
    pub latest_report: Option<SloReport>,
}

impl ErrorBudgetTracker {
    /// 创建新的追踪器
    pub fn new(config: SloConfig) -> Self {
        Self {
            config,
            state: Arc::new(RwLock::new(TrackerState {
                latest_sli: None,
                latest_report: None,
                last_total_requests: 0.0,
                last_sample_time: None,
            })),
        }
    }

    /// 获取当前追踪器状态快照
    pub fn snapshot(&self) -> TrackerSnapshot {
        let state = self
            .state
            .read()
            .expect("ErrorBudget tracker lock poisoned");
        TrackerSnapshot {
            latest_sli: state.latest_sli.clone(),
            latest_report: state.latest_report.clone(),
        }
    }

    /// 启动后台追踪任务
    ///
    /// 每 60 秒采样一次 SLI 并计算 SLO 达标状态。
    /// 返回 `JoinHandle` 用于优雅关闭。
    pub fn start(&self) -> tokio::task::JoinHandle<()> {
        let state = self.state.clone();
        let config = self.config.clone();

        tokio::spawn(async move {
            info!("[ErrorBudget] Tracker started (interval=60s)");
            let mut interval = tokio::time::interval(Duration::from_secs(60));
            // 跳过首次立即触发的 tick
            interval.tick().await;

            loop {
                interval.tick().await;

                // 1. 采集 SLI
                let sli = ServiceLevelIndicators::collect();

                // 2. 计算 RPS (差值 / 时间间隔)
                let _rps = {
                    let mut st = state.write().expect("ErrorBudget tracker lock poisoned");
                    let current_total = sli.throughput.requests_per_second;
                    let delta = current_total - st.last_total_requests;
                    let elapsed_secs = match st.last_sample_time {
                        Some(last) => (chrono::Utc::now() - last).num_seconds().max(1) as f64,
                        None => 60.0,
                    };
                    st.last_total_requests = current_total;
                    st.last_sample_time = Some(chrono::Utc::now());
                    delta / elapsed_secs
                };

                // 3. 生成 SLO 报告
                let report = SloReport::evaluate(&sli, &config);

                // 4. 告警检查
                let burn_rate = report.error_budget.burn_rate;
                if burn_rate > 5.0 {
                    error!(
                        "[ErrorBudget] CRITICAL burn_rate={:.1}x! remaining={:.1}%. SLO BREACHED!",
                        burn_rate,
                        report.error_budget.remaining * 100.0
                    );
                } else if burn_rate > 2.0 {
                    warn!(
                        "[ErrorBudget] WARNING burn_rate={:.1}x, remaining={:.1}%",
                        burn_rate,
                        report.error_budget.remaining * 100.0
                    );
                }

                // 5. 更新 Prometheus SLI 指标
                super::metrics::SLI_AVAILABILITY_RATIO.set(sli.availability.current_ratio);
                super::metrics::SLI_LATENCY_P95.set(sli.latency.p95_seconds);
                super::metrics::SLI_LATENCY_P99.set(sli.latency.p99_seconds);
                super::metrics::SLI_ERROR_BUDGET_REMAINING.set(report.error_budget.remaining);
                super::metrics::SLI_ERROR_BUDGET_BURN_RATE.set(burn_rate);
                super::metrics::SLI_IOT_WRITE_SUCCESS.set(sli.iot_write.success_ratio);

                // 6. 保存状态
                {
                    let mut st = state.write().expect("ErrorBudget tracker lock poisoned");
                    st.latest_sli = Some(sli);
                    st.latest_report = Some(report);
                }
            }
        })
    }
}

/// 全局追踪器实例
static GLOBAL_TRACKER: std::sync::OnceLock<Arc<ErrorBudgetTracker>> = std::sync::OnceLock::new();

/// 初始化并启动全局错误预算追踪器
pub fn init_error_budget_tracker() -> Arc<ErrorBudgetTracker> {
    GLOBAL_TRACKER
        .get_or_init(|| {
            let tracker = Arc::new(ErrorBudgetTracker::new(SloConfig::default()));
            let handle = tracker.start();
            // handle 可存入全局管理用于优雅关闭
            drop(handle);
            tracker
        })
        .clone()
}

/// 获取全局追踪器快照（未初始化时返回 None）
pub fn get_tracker_snapshot() -> Option<TrackerSnapshot> {
    GLOBAL_TRACKER.get().map(|t| t.snapshot())
}
