// 从根级扁平模块整合来的监控子模块（v2 架构重组）
pub mod alert;
pub mod log_buffer;
pub mod logging;
pub mod metrics;
pub mod telemetry;
pub mod tracing;

// 原有监控子模块
pub mod alert_thresholds;
pub mod business_metrics;

// Phase4-C: SLI/SLO 定义与错误预算
pub mod error_budget;
pub mod sli;
pub mod slo;

pub use alert_thresholds::{
    create_alert_threshold_manager, create_alert_threshold_manager_with_config, AlertEvent,
    AlertSeverity, AlertThresholdConfig, AlertThresholdManager, ComponentThreshold, EscalationRule,
};

pub use business_metrics::{
    create_business_metrics_monitor, create_business_metrics_monitor_with_config,
    AggregationResult, AggregationType, BusinessMetricConfig, BusinessMetricType,
    BusinessMetricsConfig, BusinessMetricsError, BusinessMetricsMonitor, ExportFormat,
    HealthSummary, MetricEvent, MetricPoint,
};
