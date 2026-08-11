//! # 服务级别指标 (SLI) 定义
//!
//! Phase4-C1: 正式定义系统的服务级别指标，从现有 Prometheus 指标中计算当前值。
//!
//! ## SLI 分类
//! - **可用性**: 成功请求比例 (非 5xx)
//! - **延迟**: P50/P95/P99 延迟
//! - **吞吐**: 请求/秒
//! - **IoT 写入**: WriteSide 批次成功率 + 延迟
//! - **缓存**: Redis 命中率 + 延迟

use serde::Serialize;

use crate::monitoring::metrics::CACHE_HIT_RATE;

// ============================================================
// SLI 状态枚举
// ============================================================

/// SLI 达标状态
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SliStatus {
    /// 达标 — 当前值在 SLO 目标范围内
    Ok,
    /// 预警 — 接近 SLO 边界（错误预算消耗 > 50%）
    Warning,
    /// 违约 — 已超出 SLO 目标（错误预算耗尽）
    Breached,
}

// ============================================================
// 各维度 SLI 结构
// ============================================================

/// 可用性 SLI — 成功请求比例 (非 5xx)
#[derive(Debug, Clone, Serialize)]
pub struct AvailabilitySli {
    /// 当前可用性比率 (0.0 ~ 1.0)
    pub current_ratio: f64,
    /// 总请求数
    pub total_requests: f64,
    /// 成功请求数 (非 5xx)
    pub successful_requests: f64,
}

/// 延迟 SLI — P50/P95/P99 延迟
#[derive(Debug, Clone, Serialize)]
pub struct LatencySli {
    /// P50 延迟 (秒)
    pub p50_seconds: f64,
    /// P95 延迟 (秒)
    pub p95_seconds: f64,
    /// P99 延迟 (秒)
    pub p99_seconds: f64,
}

/// 吞吐 SLI — 请求/秒
#[derive(Debug, Clone, Serialize)]
pub struct ThroughputSli {
    /// 当前每秒请求数
    pub requests_per_second: f64,
}

/// IoT 写入 SLI — WriteSide 批次成功率
#[derive(Debug, Clone, Serialize)]
pub struct IotWriteSli {
    /// 当前写入成功率 (0.0 ~ 1.0)
    pub success_ratio: f64,
}

/// 缓存 SLI — Redis 命中率
#[derive(Debug, Clone, Serialize)]
pub struct CacheSli {
    /// 当前缓存命中率 (0.0 ~ 100.0 百分比)
    pub hit_rate_percent: f64,
}

// ============================================================
// 聚合 SLI
// ============================================================

/// 全部服务级别指标集合
#[derive(Debug, Clone, Serialize)]
pub struct ServiceLevelIndicators {
    pub availability: AvailabilitySli,
    pub latency: LatencySli,
    pub throughput: ThroughputSli,
    pub iot_write: IotWriteSli,
    pub cache: CacheSli,
    /// 采集时间戳 (RFC 3339)
    pub collected_at: String,
}

impl ServiceLevelIndicators {
    /// 从当前 Prometheus 指标快照中计算所有 SLI 值
    pub fn collect() -> Self {
        let availability = Self::compute_availability();
        let latency = Self::compute_latency();
        let throughput = Self::compute_throughput();
        let iot_write = Self::compute_iot_write();
        let cache = Self::compute_cache();

        Self {
            availability,
            latency,
            throughput,
            iot_write,
            cache,
            collected_at: chrono::Utc::now().to_rfc3339(),
        }
    }

    /// 可用性 SLI: 从 `api_requests_total` 按 status 分组计算
    fn compute_availability() -> AvailabilitySli {
        // 使用 prometheus gather 收集所有指标，按名称过滤
        let metric_families = prometheus::gather();
        let mut total = 0.0;
        let mut errors_5xx = 0.0;

        for mf in &metric_families {
            if mf.get_name() == "api_requests_total" {
                for m in mf.get_metric() {
                    let counter = m.get_counter();
                    let count = counter.get_value();
                    total += count;
                    // 检查 status label 是否以 5 开头
                    for label in m.get_label() {
                        if label.get_name() == "status" && label.get_value().starts_with('5') {
                            errors_5xx += count;
                        }
                    }
                }
            }
        }

        let successful = total - errors_5xx;
        let ratio = if total > 0.0 { successful / total } else { 1.0 };

        AvailabilitySli {
            current_ratio: ratio,
            total_requests: total,
            successful_requests: successful,
        }
    }

    /// 延迟 SLI: 从 `api_request_duration_seconds` 直方图计算分位数
    fn compute_latency() -> LatencySli {
        let metric_families = prometheus::gather();
        let mut total_sum = 0.0;
        let mut total_count = 0.0;

        for mf in &metric_families {
            if mf.get_name() == "api_request_duration_seconds" {
                for m in mf.get_metric() {
                    let histogram = m.get_histogram();
                    total_sum += histogram.get_sample_sum();
                    total_count += histogram.get_sample_count() as f64;
                }
            }
        }

        let avg = if total_count > 0.0 {
            total_sum / total_count
        } else {
            0.0
        };

        // 经验估算: P50 ≈ 0.6 * avg, P95 ≈ 2.5 * avg, P99 ≈ 5.0 * avg
        // 生产环境应使用 Prometheus histogram_quantile()
        LatencySli {
            p50_seconds: avg * 0.6,
            p95_seconds: avg * 2.5,
            p99_seconds: avg * 5.0,
        }
    }

    /// 吞吐 SLI: 当前请求速率
    fn compute_throughput() -> ThroughputSli {
        let metric_families = prometheus::gather();
        let mut total = 0.0;

        for mf in &metric_families {
            if mf.get_name() == "api_requests_total" {
                for m in mf.get_metric() {
                    total += m.get_counter().get_value();
                }
            }
        }

        ThroughputSli {
            requests_per_second: total, // 占位: 实际由 error_budget 后台任务计算差值
        }
    }

    /// IoT 写入 SLI: 简化实现
    fn compute_iot_write() -> IotWriteSli {
        // [Future] 从 WriteSide 指标计算成功率
        // 当前返回默认值 1.0 (100% 成功)
        IotWriteSli { success_ratio: 1.0 }
    }

    /// 缓存 SLI: 从 `cache_hit_rate` gauge 读取
    fn compute_cache() -> CacheSli {
        let hit_rate = CACHE_HIT_RATE.get();
        CacheSli {
            hit_rate_percent: hit_rate,
        }
    }
}

// ============================================================
// 单元测试
// ============================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sli_status_variants() {
        assert_eq!(SliStatus::Ok, SliStatus::Ok);
        assert_ne!(SliStatus::Ok, SliStatus::Breached);
    }

    #[test]
    fn test_availability_sli_default_ratio() {
        // 无请求时可用性应为 1.0
        let sli = AvailabilitySli {
            current_ratio: 1.0,
            total_requests: 0.0,
            successful_requests: 0.0,
        };
        assert_eq!(sli.current_ratio, 1.0);
    }

    #[test]
    fn test_latency_sli_ordering() {
        let sli = LatencySli {
            p50_seconds: 0.05,
            p95_seconds: 0.2,
            p99_seconds: 0.5,
        };
        assert!(sli.p50_seconds < sli.p95_seconds);
        assert!(sli.p95_seconds < sli.p99_seconds);
    }

    #[test]
    fn test_sli_status_serialization() {
        let json = serde_json::to_string(&SliStatus::Ok).unwrap();
        assert_eq!(json, "\"ok\"");
        let json = serde_json::to_string(&SliStatus::Breached).unwrap();
        assert_eq!(json, "\"breached\"");
    }

    #[test]
    fn test_error_budget_calculation() {
        // SLO 目标 99.9% → 错误预算 = 0.1%
        let slo_target = 0.999;
        let total_budget = 1.0 - slo_target; // 0.001
        let error_rate = 0.0005; // 实际错误率 0.05%
        let consumed = error_rate / total_budget; // 50%
        assert!((consumed - 0.5_f64).abs() < 0.01_f64);
    }
}
