//! Audio/Video synchronization (Audio Master mode)
//! (split from media_hub.rs - Phase 6)

use super::*;

/// 音视频同步状态（Audio Master模式）
///
/// 原理：以音频时间戳为主时钟，调整视频PTS使其与音频同步
/// 参考：《全栈Rust车载视频网关架构设计指南》6.2节
/// 音视频同步状态（v2.0 §6.2：**Audio Master 模式 + 动态追赶**）
///
/// # 设计原理
/// - **Audio Master**：以音频时间戳为主时钟，因为人耳对音频抖动的敏感度远超视频
/// - **动态追赶**：视频落后音频 → 跳过 P/B 帧或跳到下一个 I 帧（Seek）
/// - **冻结帧**：视频超前音频 → 重复渲染上一帧（Freeze Frame）
/// - **单调时钟**：使用 `std::time::Instant` 而非 NTP 墙上时间，避免回跳
pub(crate) struct AvSyncState {
    audio_base_pts: u64,
    video_base_pts: u64,
    av_offset: i64,
    _last_sync_time: Instant,
    /// 最后一次收到音频包的时间（音频活跃度检测）
    last_audio_time: Instant,
    sync_threshold_ms: i64,
    catching_up: bool,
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
            last_audio_time: Instant::now(),
            sync_threshold_ms: 100, // 100ms 阈值
            catching_up: false,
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

    /// 指定同步阈值创建（Phase 1.4：唇音同步场景用 ±40ms）
    pub(crate) fn with_sync_threshold(threshold_ms: i64) -> Self {
        Self {
            sync_threshold_ms: threshold_ms.max(1),
            ..Default::default()
        }
    }

    /// 当前 A/V 偏移（毫秒，正值=视频超前，负值=视频落后；未同步时为 0）
    pub(crate) fn current_offset_ms(&self) -> i64 {
        self.av_offset
    }

    /// 唇音同步判定：偏移绝对值是否在阈值内
    pub(crate) fn within_threshold(&self, threshold_ms: i64) -> bool {
        self.av_offset.abs() <= threshold_ms
    }

    /// 更新音频PTS（**Audio Master**：音频是主时钟）
    pub(crate) fn update_audio(&mut self, pts: u64) {
        if self.audio_base_pts == 0 {
            self.audio_base_pts = pts;
            info!("[A/V Sync] Audio Master initialized: base_pts={}", pts);
        }
        // 更新异步基准（防止音频停止后视频一直漂移）
        if pts > self.audio_base_pts {
            self.audio_base_pts = pts;
        }
        // 记录音频活跃时间（用于音频超时检测）
        self.last_audio_time = Instant::now();
    }

    /// 视频PTS调整（返回同步动作建议）
    ///
    /// 按 v2.0 §6.2：
    /// 1. **视频落后 > 500ms**：跳过 P/B 帧追赶（`Skip`）
    /// 2. **视频落后 > 2000ms**：跳到下一个 I 帧（`SeekNextIframe`）
    /// 3. **视频超前 > 200ms**：冻结帧（`Freeze`）
    /// 4. 正常范围：正常渲染（`Render`）
    pub(crate) fn adjust_video_pts(
        &mut self,
        video_pts: u64,
        is_keyframe: bool,
    ) -> VideoSyncAction {
        if self.video_base_pts == 0 {
            self.video_base_pts = video_pts;
            self.catching_up = false;
            return VideoSyncAction::Render;
        }

        // [关键修复] 纯视频流（从未收到音频包）跳过 A/V 同步，直接渲染。
        // 博实结终端视频推流不含音频时 audio_base_pts 恒为 0，
        // 导致 av_offset = video_pts - 0 恒为巨大正值（"视频超前"），
        // 所有视频帧在 handle_packet 中被永久 Freeze，订阅者永远收不到帧。
        if self.audio_base_pts == 0 {
            return VideoSyncAction::Render;
        }

        // [关键修复] 音频活跃度检测：音视频PTS均为平台收包时刻的毫秒墙钟，
        // av_offset 实际等于"距上一个音频包的时长"。音频稀疏/中断时
        // （博实结终端常见）offset 持续增长，视频被周期性冻结。
        // 超过 3 秒无音频包则视为纯视频流，重置音频基准走旁路。
        if self.last_audio_time.elapsed() > Duration::from_secs(3) {
            debug!(
                "[A/V Sync] Audio inactive >3s (offset={}ms), reset audio base to pure-video bypass",
                self.av_offset
            );
            self.audio_base_pts = 0;
            self.freeze_frame_count = 0;
            self.catching_up = false;
            return VideoSyncAction::Render;
        }

        // 计算相对PTS偏移（毫秒单位：音视频PTS均为平台收包时刻的毫秒墙钟）
        let audio_relative =
            (self.audio_base_pts as i64).saturating_sub(self.video_base_pts as i64);
        let video_relative = (video_pts as i64).saturating_sub(self.video_base_pts as i64);
        self.av_offset = video_relative - audio_relative;

        // PTS 已是毫秒单位，无需 /90（此前误按 90kHz 换算，阈值被放大 90 倍）
        let offset_ms = self.av_offset;

        // 阈值检查
        if offset_ms.abs() < self.sync_threshold_ms {
            // ✅ 正常范围
            self.catching_up = false;
            self._last_sync_time = Instant::now();
            return VideoSyncAction::Render;
        }

        if offset_ms > 0 {
            // 🔴 视频超前 → 冻结帧
            if offset_ms > 200 {
                self.freeze_frame_count += 1;
                // [关键修复] 连续冻结逃逸：音视频PTS时钟域不兼容或音频流
                // 中断（博实结终端常见）时，offset 永不收敛，视频会被永久饿死。
                // 连续冻结 30 帧（约1秒@25fps）后重置同步基准并放行。
                if self.freeze_frame_count >= 30 {
                    warn!(
                        "[A/V Sync] {} consecutive freezes (offset={}ms), resetting sync bases to recover video",
                        self.freeze_frame_count, offset_ms
                    );
                    self.video_base_pts = 0; // 下一帧重建视频基准
                    self.audio_base_pts = 0; // 无音频则走纯视频旁路，有音频则重新对齐
                    self.freeze_frame_count = 0;
                    self.catching_up = false;
                    return VideoSyncAction::Render;
                }
                if self.freeze_frame_count % 30 == 1 {
                    warn!("[A/V Sync] Freeze frame: video ahead by {}ms", offset_ms);
                }
                return VideoSyncAction::Freeze;
            }
        } else {
            // 🟡 视频落后 → 追赶
            let behind_ms = -offset_ms;

            if behind_ms > 2000 {
                // 严重落后：跳到下一个I帧
                if is_keyframe {
                    info!(
                        "[A/V Sync] Severe lag ({}ms). Seek to I-frame triggered.",
                        behind_ms
                    );
                    self.catching_up = true;
                    return VideoSyncAction::Render; // I帧正常渲染作为新起点
                }
                if self.catching_up {
                    // 已经在追赶中，不丢I帧
                    return VideoSyncAction::Render;
                }
                self.catching_up = true;
                return VideoSyncAction::SeekNextIframe;
            }

            if behind_ms > 500 && !is_keyframe {
                // 中等落后：跳过P/B帧
                self.skipped_frames += 1;
                // 每30帧打印一次日志（避免日志刷屏）
                if self.skipped_frames % 30 == 1 {
                    warn!(
                        "[A/V Sync] Skipping frame #{}: video behind by {}ms. Total skipped: {}",
                        self.skipped_frames, behind_ms, self.skipped_frames
                    );
                }
                return VideoSyncAction::Skip;
            }
        }

        // 轻微差异：正常渲染
        self.catching_up = false;
        VideoSyncAction::Render
    }

    /// 获取当前同步状态
    pub(crate) fn get_status(&self) -> AvSyncStatus {
        AvSyncStatus {
            av_offset_ms: self.current_offset_ms(), // PTS 为毫秒单位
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
    /// 总丢弃帧数（dead_code 激活）
    pub skipped_frames: u64,
    /// 卡顿帧数（dead_code 激活）
    pub freeze_frame_count: u64,
    /// 唇音同步判定：当前偏移是否在 ITU-R BT.1359 ±40ms 内
    pub lip_sync_ok: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 驱动状态机：先建基准再产生指定偏移（视频超前/落后）
    fn drive_offset(offset_ms: i64, is_keyframe: bool) -> (AvSyncState, VideoSyncAction) {
        let mut state = AvSyncState::default();
        state.update_audio(1000);
        let _ = state.adjust_video_pts(1000, true); // 建立视频基准
        let action = state.adjust_video_pts((1000 + offset_ms) as u64, is_keyframe);
        (state, action)
    }

    #[test]
    fn test_lip_sync_within_40ms_renders() {
        let (state, action) = drive_offset(30, false);
        assert_eq!(action, VideoSyncAction::Render);
        assert!(state.within_threshold(AvSyncState::LIP_SYNC_THRESHOLD_MS));
        assert_eq!(state.current_offset_ms(), 30);

        let (state, action) = drive_offset(-40, false);
        assert_eq!(action, VideoSyncAction::Render);
        assert!(state.within_threshold(AvSyncState::LIP_SYNC_THRESHOLD_MS));
    }

    #[test]
    fn test_offset_beyond_lip_sync_but_within_default() {
        // 60ms 超出唇音阈值但低于默认 100ms 阈值 → 仍渲染，但唇音判定失败
        let (state, action) = drive_offset(60, false);
        assert_eq!(action, VideoSyncAction::Render);
        assert!(!state.within_threshold(AvSyncState::LIP_SYNC_THRESHOLD_MS));
    }

    #[test]
    fn test_custom_threshold_enables_strict_lip_sync() {
        let mut state = AvSyncState::with_sync_threshold(AvSyncState::LIP_SYNC_THRESHOLD_MS);
        state.update_audio(1000);
        let _ = state.adjust_video_pts(1000, true);
        // 150ms 超前 > 40ms 阈值 → 进入超前处理路径（<200 不冻结，渲染）
        let action = state.adjust_video_pts(1150, false);
        assert_eq!(action, VideoSyncAction::Render);
        // 250ms 超前 → 冻结
        let action = state.adjust_video_pts(1250, false);
        assert_eq!(action, VideoSyncAction::Freeze);
    }

    #[test]
    fn test_video_behind_skips_p_frames() {
        let (state, action) = drive_offset(-600, false);
        assert_eq!(action, VideoSyncAction::Skip);
        assert_eq!(state.get_status().skipped_frames, 1);
        // I 帧不跳
        let (_, action) = drive_offset(-600, true);
        assert_eq!(action, VideoSyncAction::Render);
    }

    #[test]
    fn test_severe_lag_seeks_iframe() {
        let (_, action) = drive_offset(-3000, false);
        assert_eq!(action, VideoSyncAction::SeekNextIframe);
        // 严重落后时收到 I 帧 → 作为新起点渲染
        let (_, action) = drive_offset(-3000, true);
        assert_eq!(action, VideoSyncAction::Render);
    }

    #[test]
    fn test_video_ahead_freezes_then_escapes() {
        let mut state = AvSyncState::default();
        state.update_audio(1000);
        let _ = state.adjust_video_pts(1000, true);
        // 连续 300ms 超前：前 29 帧冻结，第 30 帧逃逸重置
        let mut freeze_count = 0;
        let mut escaped = false;
        for _ in 0..30 {
            match state.adjust_video_pts(1500, false) {
                VideoSyncAction::Freeze => freeze_count += 1,
                VideoSyncAction::Render => {
                    escaped = true;
                    break;
                },
                other => panic!("unexpected action: {:?}", other),
            }
        }
        assert_eq!(freeze_count, 29);
        assert!(escaped, "freeze escape must trigger after 30 consecutive freezes");
    }

    #[test]
    fn test_pure_video_bypass() {
        let mut state = AvSyncState::default();
        // 无音频：首帧建基准，后续帧直接渲染（不受同步约束）
        assert_eq!(state.adjust_video_pts(5000, true), VideoSyncAction::Render);
        assert_eq!(state.adjust_video_pts(5100, false), VideoSyncAction::Render);
        assert_eq!(state.adjust_video_pts(9_999_999, false), VideoSyncAction::Render);
        assert_eq!(state.get_status().freeze_frame_count, 0);
    }

    #[test]
    fn test_status_reports_offset() {
        let (state, _) = drive_offset(80, false);
        let status = state.get_status();
        assert_eq!(status.av_offset_ms, 80);
        assert_eq!(status.audio_base_pts, 1000);
        assert_eq!(status.video_base_pts, 1000);
    }
}
