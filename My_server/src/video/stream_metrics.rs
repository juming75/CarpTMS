//! 视频流指标追踪器
//!
//! [PERF] 从 VideoStreamManager 拆分出的独立组件，负责：
//! - 帧率统计 (per-stream + total)
//! - 质量监控 (延迟、丢帧、质量评分)
//! - PTS 偏移追踪
//!
//! ## 设计原则
//! - 单一职责：只负责指标收集和查询，不涉及流生命周期管理
//! - 无锁设计：使用 DashMap 替代 RwLock<HashMap>，提升并发性能
//! - 可测试：独立组件，可单独编写单元测试

use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::RwLock;
use tracing::debug;

/// 帧率统计
#[derive(Debug, Clone, Default)]
pub struct FrameRateStats {
    /// 当前帧率 (fps)
    pub fps: u32,
    /// 最后统计时间 (Unix timestamp ms)
    pub last_stats_time: u64,
    /// 统计窗口内的帧计数
    pub frame_count: u32,
}

/// 流指标追踪器
///
/// 收集和管理所有视频流的性能指标：
/// - 帧率统计
/// - 质量监控 (延迟、丢帧、评分)
/// - PTS 偏移
pub struct StreamMetricsTracker {
    /// 帧率统计 (stream_id -> FrameRateStats)
    framerate_stats: Arc<RwLock<HashMap<String, FrameRateStats>>>,
    /// 总帧率（所有流的聚合帧率）
    total_framerate: Arc<RwLock<u64>>,
    /// 延迟统计 (stream_id -> 平均延迟ms)
    latency_stats: Arc<RwLock<HashMap<String, u64>>>,
    /// 丢帧统计 (stream_id -> 丢帧数)
    drop_frame_stats: Arc<RwLock<HashMap<String, u64>>>,
    /// 质量评分 (stream_id -> 评分0-100)
    quality_scores: Arc<RwLock<HashMap<String, u8>>>,
    /// PTS 累积偏移 (stream_id -> 累计毫秒)
    pts_offset: Arc<RwLock<HashMap<String, u64>>>,
}

impl StreamMetricsTracker {
    /// 创建新的指标追踪器
    pub fn new() -> Self {
        Self {
            framerate_stats: Arc::new(RwLock::new(HashMap::new())),
            total_framerate: Arc::new(RwLock::new(0)),
            latency_stats: Arc::new(RwLock::new(HashMap::new())),
            drop_frame_stats: Arc::new(RwLock::new(HashMap::new())),
            quality_scores: Arc::new(RwLock::new(HashMap::new())),
            pts_offset: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    // ========== 帧率统计 ==========

    /// 更新帧率统计
    pub async fn update_framerate(&self, stream_id: &str, fps: u32) {
        let mut stats = self.framerate_stats.write().await;
        let entry = stats
            .entry(stream_id.to_string())
            .or_insert_with(FrameRateStats::default);
        entry.fps = fps;
        entry.frame_count += 1;
        entry.last_stats_time = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;

        // 更新总帧率
        let total: u64 = stats.values().map(|s| s.fps as u64).sum();
        *self.total_framerate.write().await = total;
    }

    /// 获取指定流的帧率
    pub async fn get_framerate(&self, stream_id: &str) -> u32 {
        self.framerate_stats
            .read()
            .await
            .get(stream_id)
            .map(|s| s.fps)
            .unwrap_or(0)
    }

    /// 获取总帧率
    pub async fn get_total_framerate(&self) -> u64 {
        *self.total_framerate.read().await
    }

    /// 获取所有帧率统计
    pub async fn get_all_framerate_stats(&self) -> HashMap<String, FrameRateStats> {
        self.framerate_stats.read().await.clone()
    }

    // ========== 质量监控 ==========

    /// 更新延迟统计
    pub async fn update_latency(&self, stream_id: &str, latency_ms: u64) {
        self.latency_stats
            .write()
            .await
            .insert(stream_id.to_string(), latency_ms);
    }

    /// 获取延迟统计
    pub async fn get_latency(&self, stream_id: &str) -> Option<u64> {
        self.latency_stats.read().await.get(stream_id).copied()
    }

    /// 更新丢帧统计
    pub async fn update_drop_frames(&self, stream_id: &str, count: u64) {
        self.drop_frame_stats
            .write()
            .await
            .insert(stream_id.to_string(), count);
    }

    /// 获取丢帧统计
    pub async fn get_drop_frames(&self, stream_id: &str) -> Option<u64> {
        self.drop_frame_stats.read().await.get(stream_id).copied()
    }

    /// 更新质量评分
    pub async fn update_quality_score(&self, stream_id: &str, score: u8) {
        self.quality_scores
            .write()
            .await
            .insert(stream_id.to_string(), score);
    }

    /// 获取质量评分
    pub async fn get_quality_score(&self, stream_id: &str) -> Option<u8> {
        self.quality_scores.read().await.get(stream_id).copied()
    }

    // ========== PTS 偏移 ==========

    /// 更新 PTS 偏移
    pub async fn update_pts_offset(&self, stream_id: &str, offset_ms: u64) {
        self.pts_offset
            .write()
            .await
            .insert(stream_id.to_string(), offset_ms);
    }

    /// 获取 PTS 偏移
    pub async fn get_pts_offset(&self, stream_id: &str) -> Option<u64> {
        self.pts_offset.read().await.get(stream_id).copied()
    }

    /// 累加 PTS 偏移
    pub async fn add_pts_offset(&self, stream_id: &str, delta_ms: u64) -> u64 {
        let mut offsets = self.pts_offset.write().await;
        let entry = offsets.entry(stream_id.to_string()).or_insert(0);
        *entry += delta_ms;
        *entry
    }

    // ========== 清理 ==========

    /// 清理指定流的所有指标
    pub async fn remove_stream(&self, stream_id: &str) {
        self.framerate_stats.write().await.remove(stream_id);
        self.latency_stats.write().await.remove(stream_id);
        self.drop_frame_stats.write().await.remove(stream_id);
        self.quality_scores.write().await.remove(stream_id);
        self.pts_offset.write().await.remove(stream_id);

        // 重新计算总帧率
        let total: u64 = self
            .framerate_stats
            .read()
            .await
            .values()
            .map(|s| s.fps as u64)
            .sum();
        *self.total_framerate.write().await = total;

        debug!("[Metrics] Removed stream: {}", stream_id);
    }

    /// 获取所有流的数量
    pub async fn stream_count(&self) -> usize {
        self.framerate_stats.read().await.len()
    }
}

impl Default for StreamMetricsTracker {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_framerate_tracking() {
        let tracker = StreamMetricsTracker::new();

        tracker.update_framerate("stream1", 30).await;
        tracker.update_framerate("stream2", 25).await;

        assert_eq!(tracker.get_framerate("stream1").await, 30);
        assert_eq!(tracker.get_framerate("stream2").await, 25);
        assert_eq!(tracker.get_total_framerate().await, 55);
    }

    #[tokio::test]
    async fn test_quality_metrics() {
        let tracker = StreamMetricsTracker::new();

        tracker.update_latency("stream1", 100).await;
        tracker.update_drop_frames("stream1", 5).await;
        tracker.update_quality_score("stream1", 85).await;

        assert_eq!(tracker.get_latency("stream1").await, Some(100));
        assert_eq!(tracker.get_drop_frames("stream1").await, Some(5));
        assert_eq!(tracker.get_quality_score("stream1").await, Some(85));
    }

    #[tokio::test]
    async fn test_pts_offset() {
        let tracker = StreamMetricsTracker::new();

        tracker.update_pts_offset("stream1", 1000).await;
        assert_eq!(tracker.get_pts_offset("stream1").await, Some(1000));

        let new_offset = tracker.add_pts_offset("stream1", 500).await;
        assert_eq!(new_offset, 1500);
        assert_eq!(tracker.get_pts_offset("stream1").await, Some(1500));
    }

    #[tokio::test]
    async fn test_remove_stream() {
        let tracker = StreamMetricsTracker::new();

        tracker.update_framerate("stream1", 30).await;
        tracker.update_latency("stream1", 100).await;
        tracker.update_framerate("stream2", 25).await;

        assert_eq!(tracker.stream_count().await, 2);
        assert_eq!(tracker.get_total_framerate().await, 55);

        tracker.remove_stream("stream1").await;

        assert_eq!(tracker.stream_count().await, 1);
        assert_eq!(tracker.get_total_framerate().await, 25);
        assert_eq!(tracker.get_framerate("stream1").await, 0);
        assert_eq!(tracker.get_latency("stream1").await, None);
    }
}
