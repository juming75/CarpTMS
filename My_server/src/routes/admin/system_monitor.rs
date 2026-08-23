//! 系统监控管理域路由（/api/admin/*）
//!
//! 为前端"系统监控"大屏提供三组只读端点：
//! - GET /api/admin/metrics         Prometheus 指标（解析为 JSON）
//! - GET /api/admin/stream-monitor   流媒体监控汇总（StreamMediaMonitor）
//! - GET /api/admin/logs?limit=N     最近 N 条服务端日志

use std::sync::Arc;

use actix_web::{web, HttpResponse};
use serde::Deserialize;
use tracing::info;

use crate::errors::success_response_with_message;
use crate::monitoring::log_buffer;
use crate::video::VideoService;

/// Prometheus 指标 JSON 样本
#[derive(Debug, serde::Serialize)]
struct MetricSample {
    /// 标签键值对
    labels: std::collections::HashMap<String, String>,
    /// 计数器/仪表值（histogram/summary 时为 None）
    value: Option<f64>,
    /// 直方图详情（仅 histogram 类型）
    histogram: Option<HistogramInfo>,
    /// 分位数详情（仅 summary 类型）
    summary: Option<SummaryInfo>,
}

#[derive(Debug, serde::Serialize)]
struct HistogramInfo {
    sample_count: f64,
    sample_sum: f64,
    /// 每个桶的上界与累计计数
    buckets: Vec<(String, f64)>,
}

#[derive(Debug, serde::Serialize)]
struct SummaryInfo {
    sample_count: f64,
    sample_sum: f64,
    /// 每个分位数的分位与值
    quantiles: Vec<(f64, f64)>,
}

#[derive(Debug, serde::Serialize)]
struct MetricFamilyJson {
    name: String,
    help: String,
    metric_type: String,
    samples: Vec<MetricSample>,
}

#[derive(Debug, serde::Serialize)]
struct MetricsResponse {
    metrics: Vec<MetricFamilyJson>,
    timestamp: String,
}

/// GET /api/admin/metrics — 返回解析后的 Prometheus 指标（JSON）
pub async fn get_metrics_json() -> HttpResponse {
    let families = prometheus::gather();
    let mut out: Vec<MetricFamilyJson> = Vec::with_capacity(families.len());

    for fam in families {
        let name = fam.get_name().to_string();
        let help = fam.get_help().to_string();
        let metric_type = format!("{:?}", fam.get_field_type()).to_lowercase();
        let mut samples: Vec<MetricSample> = Vec::new();

        for m in fam.get_metric() {
            let mut labels: std::collections::HashMap<String, String> =
                std::collections::HashMap::new();
            for lp in m.get_label() {
                labels.insert(lp.get_name().to_string(), lp.get_value().to_string());
            }

            let (value, histogram, summary) = match fam.get_field_type() {
                prometheus::proto::MetricType::COUNTER => {
                    (Some(m.get_counter().get_value()), None, None)
                }
                prometheus::proto::MetricType::GAUGE => {
                    (Some(m.get_gauge().get_value()), None, None)
                }
                prometheus::proto::MetricType::HISTOGRAM => {
                    let h = m.get_histogram();
                    let buckets: Vec<(String, f64)> = h
                        .get_bucket()
                        .iter()
                        .map(|b| (format!("{:.6}", b.get_upper_bound()), b.get_cumulative_count() as f64))
                        .collect();
                    (
                        None,
                        Some(HistogramInfo {
                            sample_count: h.get_sample_count() as f64,
                            sample_sum: h.get_sample_sum(),
                            buckets,
                        }),
                        None,
                    )
                }
                prometheus::proto::MetricType::SUMMARY => {
                    let s = m.get_summary();
                    let quantiles: Vec<(f64, f64)> = s
                        .get_quantile()
                        .iter()
                        .map(|q| (q.get_quantile(), q.get_value()))
                        .collect();
                    (
                        None,
                        None,
                        Some(SummaryInfo {
                            sample_count: s.get_sample_count() as f64,
                            sample_sum: s.get_sample_sum(),
                            quantiles,
                        }),
                    )
                }
                prometheus::proto::MetricType::UNTYPED => (Some(0.0), None, None),
            };

            samples.push(MetricSample {
                labels,
                value,
                histogram,
                summary,
            });
        }

        out.push(MetricFamilyJson {
            name,
            help,
            metric_type,
            samples,
        });
    }

    info!(
        "[ADMIN-METRICS] 返回 {} 个指标族，{} 条样本",
        out.len(),
        out.iter().map(|f| f.samples.len()).sum::<usize>()
    );

    success_response_with_message(
        "Prometheus metrics retrieved",
        MetricsResponse {
            metrics: out,
            timestamp: chrono::Local::now().to_rfc3339(),
        },
    )
}

/// GET /api/admin/stream-monitor — 流媒体监控汇总
pub async fn get_stream_monitor(
    video_service: web::Data<Arc<VideoService>>,
) -> HttpResponse {
    let metrics = video_service.stream_monitor.get_metrics().await;
    let alerts = video_service.stream_monitor.get_alerts().await;

    success_response_with_message(
        "Stream monitor summary retrieved",
        serde_json::json!({
            "metrics": metrics,
            "alerts": alerts,
        }),
    )
}

/// GET /api/admin/logs?limit=N — 最近 N 条服务端日志
#[derive(Debug, Deserialize)]
pub struct LogsQuery {
    pub limit: Option<usize>,
}

pub async fn get_recent_logs(query: web::Query<LogsQuery>) -> HttpResponse {
    let limit = query.limit.unwrap_or(50).min(500);
    let logs = log_buffer::get_recent_logs(limit);

    success_response_with_message(
        "Recent logs retrieved",
        serde_json::json!({
            "logs": logs,
            "count": logs.len(),
            "limit": limit,
        }),
    )
}

/// 配置管理域系统监控路由（挂载于 /api/admin scope）
pub fn configure_system_monitor_routes(cfg: &mut web::ServiceConfig) {
    cfg.service(
        web::scope("/admin")
            .route("/metrics", web::get().to(get_metrics_json))
            .route("/stream-monitor", web::get().to(get_stream_monitor))
            .route("/logs", web::get().to(get_recent_logs)),
    );
}
