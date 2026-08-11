//! 视频链路健康监控
//!
//! 每 30 秒检查所有活跃视频流，检测以下异常：
//! 1. **零帧设备**：流存在但 1 分钟内无新帧（终端可能掉线或摄像头离线）
//! 2. **低帧率告警**：I帧间隔超过 5 秒（画面不刷新/关键帧丢失）
//! 3. **高丢包率**：序列号跳变（P3 预留）
//!
//! 检测到异常后通过 `broadcast_to_ws()` 推送告警给前端，比"用户投诉"
//! 早发现视频中断。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::Mutex;
use tracing::{info, warn};

/// 上一轮统计快照（用于计算增量）
#[derive(Debug, Clone)]
struct PreviousStats {
    /// stream_id → 上一轮总帧数
    frame_counts: HashMap<String, u64>,
    /// stream_id → 上一轮关键帧(I帧)累计数量
    keyframe_counts: HashMap<String, u64>,
    /// 记录时间
    recorded_at: Instant,
}

/// 全局健康监控器
pub struct VideoHealthMonitor {
    /// 上一轮快照
    prev: Mutex<PreviousStats>,
    /// 零帧告警抑制：stream_id → 已告警次数（避免重复报）
    zero_frame_alerts: Mutex<HashMap<String, u32>>,
}

impl VideoHealthMonitor {
    /// 创建新的健康监控器
    pub fn new() -> Self {
        Self {
            prev: Mutex::new(PreviousStats {
                frame_counts: HashMap::new(),
                keyframe_counts: HashMap::new(),
                recorded_at: Instant::now(),
            }),
            zero_frame_alerts: Mutex::new(HashMap::new()),
        }
    }

    /// 获取全局单例
    pub fn global() -> &'static Self {
        static INSTANCE: std::sync::OnceLock<VideoHealthMonitor> = std::sync::OnceLock::new();
        INSTANCE.get_or_init(VideoHealthMonitor::new)
    }
}

/// 单流健康状态
#[derive(Debug, Clone, serde::Serialize)]
pub struct StreamHealth {
    pub stream_id: String,
    /// 距上次查询的新帧数
    pub frames_since_last: u64,
    /// 是否有新帧
    pub has_new_frames: bool,
    /// I帧间隔（秒），无I帧则为 None
    pub keyframe_interval_secs: Option<f64>,
    /// 订阅者数量
    pub subscriber_count: usize,
    /// 健康状况：ok / warning / critical
    pub status: &'static str,
}

/// 全局健康状况汇总
#[derive(Debug, Clone, serde::Serialize)]
pub struct VideoHealthReport {
    pub active_streams: usize,
    pub total_frames: u64,
    pub total_subscribers: usize,
    /// 零帧设备列表（可能是掉线）
    pub zero_frame_streams: Vec<String>,
    /// 各流详细健康状态
    pub streams: Vec<StreamHealth>,
    /// JT1078 HeaderLayoutCache 命中率（判断缓存是否正常工作）
    pub jt1078_header_cache: crate::protocols::jt1078::HeaderCacheStats,
    /// 检查时间
    pub checked_at: String,
}

/// 执行一轮健康检查
///
/// 从 MediaHub 获取当前统计，与上一轮对比，发现异常流。
pub async fn run_health_check() -> VideoHealthReport {
    let hub = crate::video::media_hub::MediaHub::global();
    let stats = hub.get_stats().await;
    let monitor = VideoHealthMonitor::global();

    let now = Instant::now();
    let mut prev = monitor.prev.lock().await;
    let elapsed = prev.recorded_at.elapsed().as_secs_f64().max(1.0); // 防止除零

    let mut zero_frame_streams = Vec::new();
    let mut streams_health = Vec::new();

    // 检查各流
    for (stream_id, stream_stats) in &stats.streams_stats {
        let prev_frames = prev.frame_counts.get(stream_id).copied().unwrap_or(0);
        let prev_keyframes = prev.keyframe_counts.get(stream_id).copied().unwrap_or(0);

        let frames_since_last = stream_stats.total_frames.saturating_sub(prev_frames);
        let keyframes_since_last = stream_stats.keyframe_count.saturating_sub(prev_keyframes);

        let has_new_frames = frames_since_last > 0;

        // 计算 I 帧间隔（基于关键帧增量，不是总帧数）
        let keyframe_interval = if keyframes_since_last > 0 {
            Some(elapsed / keyframes_since_last as f64)
        } else {
            None
        };

        // 判断健康状态
        let status = if !has_new_frames {
            "warning" // 无任何新帧 → 可能完全掉线
        } else if keyframes_since_last == 0 {
            // 有P/B帧但无I帧 → 视频流实质冻结（画面不刷新）
            "warning"
        } else if keyframe_interval.unwrap_or(0.0) > 5.0 {
            "warning" // I帧间隔 > 5s → 画面可能卡顿
        } else {
            "ok"
        };

        if !has_new_frames {
            zero_frame_streams.push(stream_id.clone());

            // 零帧告警抑制：最多每 5 分钟报一次
            let mut alerts = monitor.zero_frame_alerts.lock().await;
            let alert_count = alerts.get(stream_id).copied().unwrap_or(0);
            if alert_count % 10 == 0 {
                warn!(
                    "[VIDEO-HEALTH] Zero-frame stream detected: {} (subscribers: {}, alert #{}). Terminal may be offline or camera stopped.",
                    stream_id, stream_stats.subscriber_count, alert_count + 1
                );
                // 通过 WebSocket 广播告警
                crate::gateway::websocket_manager::broadcast_to_ws(
                    "video_health_alert",
                    stream_id,
                    serde_json::json!({
                        "stream_id": stream_id,
                        "status": "zero_frame",
                        "subscriber_count": stream_stats.subscriber_count,
                        "message": format!("Video stream {} has no new frames — terminal may be offline", stream_id)
                    }),
                ).await;
            }
            alerts.insert(stream_id.clone(), alert_count + 1);
            // 清理过期的告警计数（流消失后）
            alerts.retain(|k, _| stats.streams_stats.contains_key(k));
        }

        streams_health.push(StreamHealth {
            stream_id: stream_id.clone(),
            frames_since_last,
            has_new_frames,
            keyframe_interval_secs: keyframe_interval,
            subscriber_count: stream_stats.subscriber_count,
            status,
        });
    }

    // 更新快照
    for (stream_id, stream_stats) in &stats.streams_stats {
        prev.frame_counts
            .insert(stream_id.clone(), stream_stats.total_frames);
        prev.keyframe_counts
            .insert(stream_id.clone(), stream_stats.keyframe_count);
    }
    // 清理已消失的流
    prev.frame_counts
        .retain(|k, _| stats.streams_stats.contains_key(k));
    prev.keyframe_counts
        .retain(|k, _| stats.streams_stats.contains_key(k));
    prev.recorded_at = now;

    // 恢复帧的流，清除告警计数
    {
        let mut alerts = monitor.zero_frame_alerts.lock().await;
        for s in &streams_health {
            if s.has_new_frames {
                if let Some(count) = alerts.remove(&s.stream_id) {
                    if count > 0 {
                        info!(
                            "[VIDEO-HEALTH] Stream {} recovered (was zero-frame for {} checks)",
                            s.stream_id, count
                        );
                    }
                }
            }
        }
    }

    // 命中 HeaderLayoutCache 命中率异常告警（命中率 <90% → warning 日志）
    let cache_stats = crate::protocols::jt1078::get_header_cache_stats();
    if cache_stats.total_calls > 1000 && cache_stats.hit_rate < 0.90 {
        warn!(
            "[VIDEO-HEALTH] JT1078 HeaderLayoutCache 命中率偏低: total_calls={} hits={} misses={} hit_rate={:.2}% — 可能存在 SIM 前缀碰撞或帧格式异常切换，建议检查 /api/admin/protocol/cache/header-stats",
            cache_stats.total_calls,
            cache_stats.hits,
            cache_stats.misses,
            cache_stats.hit_rate * 100.0,
        );
    }

    VideoHealthReport {
        active_streams: stats.active_streams,
        total_frames: stats.total_frames,
        total_subscribers: stats.total_subscribers,
        zero_frame_streams,
        streams: streams_health,
        jt1078_header_cache: cache_stats,
        checked_at: chrono::Utc::now().to_rfc3339(),
    }
}

/// 启动视频健康监控后台任务
///
/// 每 30 秒运行一轮健康检查
///
/// # P0 修复
/// 新增 `shutdown` 参数，允许外部发送优雅关闭信号。
/// 调用 `shutdown.store(true, Ordering::Relaxed)` 后，loop 会在下一次 tick 退出。
pub fn start_health_monitor(shutdown: Arc<AtomicBool>) -> tokio::task::JoinHandle<()> {
    info!("[VIDEO-HEALTH] Starting video health monitor (interval: 30s)");

    tokio::spawn(async move {
        // 首次等待 60s（等待系统预热、设备注册）
        tokio::time::sleep(std::time::Duration::from_secs(60)).await;

        let mut interval = tokio::time::interval(std::time::Duration::from_secs(30));

        loop {
            interval.tick().await;

            // P0 修复: 检查 shutdown 信号
            if shutdown.load(Ordering::Relaxed) {
                info!("[VIDEO-HEALTH] Shutdown signal received, stopping health monitor");
                break;
            }

            let report = run_health_check().await;

            if !report.zero_frame_streams.is_empty() {
                warn!(
                    "[VIDEO-HEALTH] Health check: {}/{} streams have zero-frame, {} total streams, {} subscribers",
                    report.zero_frame_streams.len(),
                    report.active_streams,
                    report.active_streams,
                    report.total_subscribers
                );
            } else if report.active_streams > 0 {
                info!(
                    "[VIDEO-HEALTH] All {} streams healthy, {} total subscribers",
                    report.active_streams, report.total_subscribers
                );
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_stream_health_serialization() {
        let health = StreamHealth {
            stream_id: "test_ch1".into(),
            frames_since_last: 30,
            has_new_frames: true,
            keyframe_interval_secs: Some(2.0),
            subscriber_count: 3,
            status: "ok",
        };
        let json = serde_json::to_string(&health).unwrap();
        assert!(json.contains("test_ch1"));
        assert!(json.contains("\"ok\""));
    }

    #[test]
    fn test_video_health_report_empty() {
        let report = VideoHealthReport {
            active_streams: 0,
            total_frames: 0,
            total_subscribers: 0,
            zero_frame_streams: vec![],
            streams: vec![],
            jt1078_header_cache: crate::protocols::jt1078::get_header_cache_stats(),
            checked_at: "2024-01-01T00:00:00Z".into(),
        };
        assert!(report.zero_frame_streams.is_empty());
    }
}
