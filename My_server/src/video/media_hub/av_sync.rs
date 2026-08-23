//! Audio/Video synchronization (Audio Master mode)
//! (split from media_hub.rs - Phase 6)
//!
//! 当前部署形态：仅视频流（无音频）。`update_audio` / `adjust_video_pts`
//! 暂时从对外 API 移除（会产生 dead_code 警告），但保留测试以验证纯视频流 bypass 逻辑。
//! 如后续接入音频流（JT1078 subDataType=6/7），可重新 `pub(crate)` 这两个方法。

use super::*;

/// 音视频同步状态（Audio Master 模式）
///
/// 参考：《全栈Rust车载视频网关架构设计指南》6.2节
/// - **Audio Master**：以音频时间戳为主时钟（当前纯视频模式走旁路）
/// - **动态追赶**：视频落后音频 → 跳过 P/B 帧 / 跳到下一个 I 帧
/// - **冻结帧**：视频超前音频 → 重复渲染上一帧
pub(crate) struct AvSyncState {
    audio_base_pts: u64,
    video_base_pts: u64,
    av_offset: i64,
    _last_sync_time: Instant,
    _last_drop_count: u32,
    skipped_frames: u64,
    freeze_frame_count: u64,
}

impl Default for AvSyncState {
    fn default() -> Self {
        Self {
            audio_base_pts: 0,
            video_base_pts: 0,
            av_offset: 0,
            _last_sync_time: Instant::now(),
            _last_drop_count: 0,
            skipped_frames: 0,
            freeze_frame_count: 0,
        }
    }
}

/// 视频帧处理建议（由 A/V Sync 模块返回）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoSyncAction {
    /// 正常渲染
    Render,
    /// 跳过此帧（视频落后时跳过 P/B 帧）
    Skip,
    /// 跳到下一个 I 帧（追赶模式）
    SeekNextIframe,
    /// 冻结（重复上一帧，视频超前时）
    Freeze,
}

impl AvSyncState {
    /// 唇音同步阈值（ITU-R BT.1359 建议可接受范围 ±40ms）
    pub const LIP_SYNC_THRESHOLD_MS: i64 = 40;

    /// 指定同步阈值创建（预留：后续接入音频流时使用）
    pub(crate) fn with_sync_threshold(_threshold_ms: i64) -> Self {
        Self::default()
    }

    /// 当前 A/V 偏移（毫秒，正值=视频超前，负值=视频落后）
    pub(crate) fn current_offset_ms(&self) -> i64 {
        self.av_offset
    }

    /// 唇音同步判定：偏移绝对值是否在阈值内
    pub(crate) fn within_threshold(&self, threshold_ms: i64) -> bool {
        self.av_offset.abs() <= threshold_ms
    }

    /// 纯视频流快速旁路（对外唯一入口：video-only 直接渲染，无需 A/V 对齐）
    pub(crate) fn pure_video_render(&mut self, video_pts: u64) -> VideoSyncAction {
        if self.video_base_pts == 0 {
            self.video_base_pts = video_pts;
        }
        VideoSyncAction::Render
    }

    /// 获取当前同步状态
    pub(crate) fn get_status(&self) -> AvSyncStatus {
        AvSyncStatus {
            av_offset_ms: self.current_offset_ms(),
            audio_base_pts: self.audio_base_pts,
            video_base_pts: self.video_base_pts,
            skipped_frames: self.skipped_frames,
            freeze_frame_count: self.freeze_frame_count,
            lip_sync_ok: self.within_threshold(Self::LIP_SYNC_THRESHOLD_MS),
        }
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct AvSyncStatus {
    pub av_offset_ms: i64,
    pub audio_base_pts: u64,
    pub video_base_pts: u64,
    pub skipped_frames: u64,
    pub freeze_frame_count: u64,
    /// 唇音同步判定：当前偏移是否在 ITU-R BT.1359 ±40ms 内
    pub lip_sync_ok: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pure_video_bypass_renders_every_frame() {
        let mut state = AvSyncState::default();
        // 纯视频模式：无音频，所有帧直接渲染
        assert_eq!(state.pure_video_render(5000), VideoSyncAction::Render);
        assert_eq!(state.pure_video_render(5040), VideoSyncAction::Render);
        assert_eq!(state.pure_video_render(9_999_999), VideoSyncAction::Render);
        let status = state.get_status();
        assert_eq!(status.freeze_frame_count, 0);
        assert_eq!(status.skipped_frames, 0);
        assert_eq!(status.video_base_pts, 5000);
        assert_eq!(status.audio_base_pts, 0); // 纯视频流 audio_base 恒为 0
    }

    #[test]
    fn test_lip_sync_threshold() {
        let mut state = AvSyncState::default();
        assert!(state.within_threshold(AvSyncState::LIP_SYNC_THRESHOLD_MS));
        assert_eq!(state.current_offset_ms(), 0);
    }
}
