//! GOP cache: I/P/B frame caching for new-subscriber fast start
//! (split from media_hub.rs - Phase 6)
//!
//! 说明：参数集（SPS/PPS/VPS）缓存与处理逻辑已统一移动到 StreamSession.params_locked
//! (media_hub/mod.rs)，GopCache 仅保留帧队列用于新订阅者首屏快照。

use super::*;

/// GOP缓存（Group of Pictures）
///
/// 缓存最近的I/P/B帧序列，供新订阅者快速获取关键帧（减少等待时间）。
/// 当前为"无快照模式"：params_locked 负责所有参数集处理，此处仅存帧数据。
const MAX_GOP_SIZE: usize = 60; // 约2秒@30fps

#[derive(Debug, Default)]
pub(crate) struct GopCache {
    /// GOP 缓存队列
    frames: Vec<AvPacket>,
    /// 最后 I 帧位置（用于 get_recent_gop 快速定位）
    last_iframe_pos: Option<usize>,
    /// 当前总字节大小（用于 stats 报告）
    current_bytes: usize,
    /// 参数集起始位置（用于 get_recent_gop 返回包含参数集的完整 GOP）
    param_start_pos: Option<usize>,
    /// 自上次 I 帧以来的 P/B 帧数量（仅用于 stats 与 no_iframe 兜底阈值提示）
    no_iframe_p_count: u32,
}

impl GopCache {
    pub(crate) fn new() -> Self {
        Self {
            frames: Vec::with_capacity(MAX_GOP_SIZE),
            last_iframe_pos: None,
            current_bytes: 0,
            param_start_pos: None,
            no_iframe_p_count: 0,
        }
    }

    /// 入队一个 AvPacket（调用者必须用实际发送给订阅者的 AvPacket，即：
    ///   关键帧 = prefix(Annex-B SPS+PPS) + Annex-B(IDR) 三合并包，
    ///   P 帧  = Annex-B(非IDR) 单NAL。
    /// 这样 get_recent_gop 返回的第 1 条一定能被前端直接 decode，无需再等下一个 IDR。
    pub(crate) fn push(&mut self, pkt: &AvPacket) {
        // 只缓存视频帧（音频随点随播，不走 GOP）
        if !matches!(pkt.packet_type, crate::video::media_hub::PacketType::Video(_)) {
            return;
        }

        // 关键帧：重置参数集起点 + I帧位置（param_start_pos 指向这个三合并包，
        // 保证 get_recent_gop 返回序列从 "含 SPS/PPS/IDR 的单包" 开始）
        if pkt.is_keyframe {
            let idx = self.frames.len();
            // 如果当前队列已超 1/3 MAX，直接滚掉旧的，保持常驻内存稳定
            if idx >= MAX_GOP_SIZE / 3 {
                let drain_bytes: usize = self.frames.iter().map(|f| f.data.len()).sum();
                self.frames.clear();
                self.current_bytes = self.current_bytes.saturating_sub(drain_bytes);
                return self.push(pkt);
            }
            self.param_start_pos = Some(idx);
            self.last_iframe_pos = Some(idx);
            self.no_iframe_p_count = 0;
            self.frames.push(pkt.clone());
            self.current_bytes = self.current_bytes.saturating_add(pkt.data.len());
            // 硬上限保护（防御性）
            if self.frames.len() > MAX_GOP_SIZE {
                self.trim_front();
            }
            return;
        }

        // P/B 帧：只有在已经存过至少 1 个关键帧后才入队（否则缓存到的尾巴是半截 GOP）
        if self.last_iframe_pos.is_some() {
            self.no_iframe_p_count = self.no_iframe_p_count.saturating_add(1);
            self.frames.push(pkt.clone());
            self.current_bytes = self.current_bytes.saturating_add(pkt.data.len());
            if self.frames.len() > MAX_GOP_SIZE {
                self.trim_front();
            }
        } else {
            self.no_iframe_p_count = self.no_iframe_p_count.saturating_add(1);
        }
    }

    /// 队列超限时从旧 I 帧之前砍掉，相对位置保留
    fn trim_front(&mut self) {
        let base = match (self.param_start_pos, self.last_iframe_pos) {
            (Some(p), _) => p,
            (_, Some(p)) => p,
            _ => return,
        };
        if base == 0 {
            // 新 I 帧就在头部，只能砍尾（保留最新的 2/3）
            let keep = MAX_GOP_SIZE * 2 / 3;
            if self.frames.len() <= keep {
                return;
            }
            let drain: Vec<AvPacket> = self.frames.drain(0..self.frames.len() - keep).collect();
            let cut: usize = drain.iter().map(|f| f.data.len()).sum();
            self.current_bytes = self.current_bytes.saturating_sub(cut);
            self.param_start_pos = Some(0);
            self.last_iframe_pos = Some(0);
            return;
        }
        let drain: Vec<AvPacket> = self.frames.drain(0..base).collect();
        let cut: usize = drain.iter().map(|f| f.data.len()).sum();
        self.current_bytes = self.current_bytes.saturating_sub(cut);
        self.param_start_pos = Some(0);
        self.last_iframe_pos = Some(0);
    }

    /// 获取从最近 I 帧开始的完整 GOP（供新订阅者 fast start 使用）
    pub(crate) fn get_recent_gop(&self) -> Vec<AvPacket> {
        if let Some(pos) = self.param_start_pos {
            self.frames[pos..].to_vec()
        } else if let Some(pos) = self.last_iframe_pos {
            self.frames[pos..].to_vec()
        } else if !self.frames.is_empty() {
            self.frames.clone()
        } else {
            Vec::new()
        }
    }

    /// 获取缓存统计
    pub(crate) fn stats(&self) -> GopCacheStats {
        GopCacheStats {
            frame_count: self.frames.len(),
            bytes_used: self.current_bytes,
            has_iframe: self.last_iframe_pos.is_some(),
            no_iframe_p_count: self.no_iframe_p_count as usize,
        }
    }
}

#[derive(Debug, Clone)]
pub struct GopCacheStats {
    pub frame_count: usize,
    pub bytes_used: usize,
    pub has_iframe: bool,
    /// Phase 3: 无 I 帧时的 P/B 帧计数
    pub no_iframe_p_count: usize,
}
