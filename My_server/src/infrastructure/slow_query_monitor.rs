//! P1: 慢 SQL 查询监控
//!
//! 包装 sqlx 查询操作，超过阈值时自动记录告警日志和指标。
//!
//! ## 使用
//! ```ignore
//! use crate::infrastructure::slow_query_monitor::trace_query;
//! trace_query("get_vehicle", &pool, 200, sqlx::query("SELECT * FROM vehicles").fetch_one(&pool)).await
//! ```

use std::time::Instant;
use tracing::{info, warn};

/// 慢查询阈值（毫秒），可通过环境变量 SLOW_QUERY_THRESHOLD_MS 覆盖
pub fn default_threshold_ms() -> u64 {
    std::env::var("SLOW_QUERY_THRESHOLD_MS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(200)
}

/// P1: 执行查询并检测慢查询（超过阈值 → warn，超过半阈值 → info）
pub async fn trace_query<F, T>(
    label: &str,
    pool: &sqlx::PgPool,
    threshold_ms: u64,
    f: F,
) -> Result<T, sqlx::Error>
where
    F: std::future::Future<Output = Result<T, sqlx::Error>>,
{
    let start = Instant::now();
    let result = f.await;
    let elapsed_ms = start.elapsed().as_millis() as u64;

    if elapsed_ms > threshold_ms {
        let pool_size = pool.size();
        let pool_idle = pool.num_idle() as u32;
        warn!(
            target: "slow_query",
            %label,
            duration_ms = elapsed_ms,
            threshold_ms,
            pool_size,
            pool_idle,
            pool_active = pool_size.saturating_sub(pool_idle),
            "Slow SQL query detected"
        );
    } else if elapsed_ms > threshold_ms / 2 {
        info!(
            target: "slow_query",
            %label,
            duration_ms = elapsed_ms,
            threshold_ms,
            "Query approaching threshold"
        );
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_threshold() {
        let threshold = default_threshold_ms();
        assert_eq!(threshold, 200);
    }
}
