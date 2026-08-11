//! # SLO 目标配置与错误预算
//!
//! Phase4-C2: 定义服务级别目标 (SLO) 和错误预算计算。
//!
//! ## 错误预算公式
//! ```text
//! total_budget = 1.0 - slo_target
//! consumed = actual_error_rate / total_budget
//! remaining = 1.0 - consumed
//! burn_rate = consumed / elapsed_fraction
//! ```

use serde::Serialize;
use std::time::Duration;

use super::sli::{ServiceLevelIndicators, SliStatus};

// ============================================================
// SLO 目标配置
// ============================================================

/// SLO 目标值集合
///
/// 所有目标值均为生产环境默认值，可通过配置文件覆盖。
#[derive(Debug, Clone, Serialize)]
pub struct SloConfig {
    /// 可用性目标 (如 0.999 = 99.9%)
    pub availability_target: f64,
    /// P95 延迟目标 (毫秒)
    pub latency_p95_target_ms: f64,
    /// P99 延迟目标 (毫秒)
    pub latency_p99_target_ms: f64,
    /// 错误预算滚动窗口
    #[serde(with = "humantime_serde")]
    pub error_budget_window: Duration,
    /// IoT 写入成功率目标 (如 0.9995 = 99.95%)
    pub iot_write_success_target: f64,
    /// 缓存命中率目标 (百分比, 如 80.0)
    pub cache_hit_rate_target: f64,
}

impl Default for SloConfig {
    fn default() -> Self {
        Self {
            availability_target: 0.999,                               // 99.9%
            latency_p95_target_ms: 500.0,                             // 500ms
            latency_p99_target_ms: 2000.0,                            // 2000ms
            error_budget_window: Duration::from_secs(30 * 24 * 3600), // 30 天
            iot_write_success_target: 0.9995,                         // 99.95%
            cache_hit_rate_target: 80.0,                              // 80%
        }
    }
}

// ============================================================
// 错误预算
// ============================================================

/// 错误预算状态
#[derive(Debug, Clone, Serialize)]
pub struct ErrorBudget {
    /// 总错误预算 (1 - SLO target)
    pub total_budget: f64,
    /// 已消耗预算比例 (0.0 ~ 1.0+, 超过 1.0 表示超支)
    pub consumed: f64,
    /// 剩余预算比例 (1.0 - consumed, 可为负)
    pub remaining: f64,
    /// 燃烧速率 (当前消耗速率 / 预算允许速率)
    /// - 1.0 = 恰好用完
    /// - > 1.0 = 超支
    /// - < 1.0 = 有余量
    pub burn_rate: f64,
}

impl ErrorBudget {
    /// 根据 SLO 目标和实际错误率计算错误预算
    pub fn compute(slo_target: f64, actual_error_rate: f64, elapsed_fraction: f64) -> Self {
        let total_budget = 1.0 - slo_target;
        let consumed = if total_budget > 0.0 {
            actual_error_rate / total_budget
        } else {
            0.0
        };
        let remaining = 1.0 - consumed;
        let burn_rate = if elapsed_fraction > 0.0 {
            consumed / elapsed_fraction
        } else {
            0.0
        };

        Self {
            total_budget,
            consumed,
            remaining,
            burn_rate,
        }
    }

    /// 判断当前错误预算状态
    pub fn status(&self) -> SliStatus {
        if self.remaining <= 0.0 {
            SliStatus::Breached
        } else if self.burn_rate > 2.0 {
            SliStatus::Warning
        } else {
            SliStatus::Ok
        }
    }
}

// ============================================================
// SLO 评估结果
// ============================================================

/// 单个 SLO 维度的评估结果
#[derive(Debug, Clone, Serialize)]
pub struct SloAssessment {
    /// SLI 维度名称
    pub name: String,
    /// SLO 目标值
    pub target: f64,
    /// 当前实际值
    pub current: f64,
    /// 是否达标
    pub met: bool,
    /// 状态
    pub status: SliStatus,
}

/// 完整的 SLO 评估报告
#[derive(Debug, Clone, Serialize)]
pub struct SloReport {
    pub availability: SloAssessment,
    pub latency_p95: SloAssessment,
    pub latency_p99: SloAssessment,
    pub iot_write: SloAssessment,
    pub cache: SloAssessment,
    pub error_budget: ErrorBudget,
    /// 评估时间戳
    pub evaluated_at: String,
}

impl SloReport {
    /// 根据 SLI 快照和 SLO 配置生成评估报告
    pub fn evaluate(sli: &ServiceLevelIndicators, config: &SloConfig) -> Self {
        let availability = SloAssessment {
            name: "availability".into(),
            target: config.availability_target,
            current: sli.availability.current_ratio,
            met: sli.availability.current_ratio >= config.availability_target,
            status: if sli.availability.current_ratio >= config.availability_target {
                SliStatus::Ok
            } else {
                SliStatus::Breached
            },
        };

        let latency_p95 = SloAssessment {
            name: "latency_p95".into(),
            target: config.latency_p95_target_ms,
            current: sli.latency.p95_seconds * 1000.0,
            met: sli.latency.p95_seconds * 1000.0 <= config.latency_p95_target_ms,
            status: if sli.latency.p95_seconds * 1000.0 <= config.latency_p95_target_ms {
                SliStatus::Ok
            } else {
                SliStatus::Breached
            },
        };

        let latency_p99 = SloAssessment {
            name: "latency_p99".into(),
            target: config.latency_p99_target_ms,
            current: sli.latency.p99_seconds * 1000.0,
            met: sli.latency.p99_seconds * 1000.0 <= config.latency_p99_target_ms,
            status: if sli.latency.p99_seconds * 1000.0 <= config.latency_p99_target_ms {
                SliStatus::Ok
            } else {
                SliStatus::Breached
            },
        };

        let iot_write = SloAssessment {
            name: "iot_write_success".into(),
            target: config.iot_write_success_target,
            current: sli.iot_write.success_ratio,
            met: sli.iot_write.success_ratio >= config.iot_write_success_target,
            status: if sli.iot_write.success_ratio >= config.iot_write_success_target {
                SliStatus::Ok
            } else {
                SliStatus::Breached
            },
        };

        let cache = SloAssessment {
            name: "cache_hit_rate".into(),
            target: config.cache_hit_rate_target,
            current: sli.cache.hit_rate_percent,
            met: sli.cache.hit_rate_percent >= config.cache_hit_rate_target,
            status: if sli.cache.hit_rate_percent >= config.cache_hit_rate_target {
                SliStatus::Ok
            } else {
                SliStatus::Warning
            },
        };

        // 错误预算: 基于可用性维度
        let actual_error_rate = 1.0 - sli.availability.current_ratio;
        // elapsed_fraction: 简化为 1.0 (实际应由后台追踪器维护)
        let error_budget = ErrorBudget::compute(config.availability_target, actual_error_rate, 1.0);

        Self {
            availability,
            latency_p95,
            latency_p99,
            iot_write,
            cache,
            error_budget,
            evaluated_at: chrono::Utc::now().to_rfc3339(),
        }
    }
}

// ============================================================
// humantime_serde 兼容 — 简化 Duration 序列化
// ============================================================

mod humantime_serde {
    use serde::Serializer;
    use std::time::Duration;

    pub fn serialize<S: Serializer>(duration: &Duration, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&format!("{}s", duration.as_secs()))
    }
}

// ============================================================
// 单元测试
// ============================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_error_budget_compute() {
        let budget = ErrorBudget::compute(0.999, 0.0005, 0.5);
        assert!((budget.total_budget - 0.001_f64).abs() < 1e-9_f64);
        assert!((budget.consumed - 0.5_f64).abs() < 0.01_f64);
        assert!((budget.remaining - 0.5_f64).abs() < 0.01_f64);
        assert!((budget.burn_rate - 1.0_f64).abs() < 0.01_f64);
    }

    #[test]
    fn test_error_budget_breached() {
        let budget = ErrorBudget::compute(0.999, 0.002, 1.0);
        assert!(budget.remaining < 0.0);
        assert_eq!(budget.status(), SliStatus::Breached);
    }

    #[test]
    fn test_error_budget_warning() {
        // burn_rate > 2.0 → Warning
        let budget = ErrorBudget::compute(0.999, 0.0005, 0.1);
        // consumed = 0.5, elapsed = 0.1, burn_rate = 5.0
        assert!(budget.burn_rate > 2.0);
        assert_eq!(budget.status(), SliStatus::Warning);
    }

    #[test]
    fn test_slo_config_default() {
        let config = SloConfig::default();
        assert_eq!(config.availability_target, 0.999);
        assert_eq!(config.latency_p95_target_ms, 500.0);
        assert_eq!(config.latency_p99_target_ms, 2000.0);
    }
}
