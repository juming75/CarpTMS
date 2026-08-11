//! GOP cache: I/P/B frame caching + SPS/PPS parameter set cache
//! (split from media_hub.rs - Phase 6)

use super::*;

/// GOP缓存（Group of Pictures）
///
/// 缓存最近的I/P/B帧序列，支持：
/// 1. 新订阅者快速获取关键帧（减少等待时间到<100ms）
/// 2. 网络抖动时的丢包恢复
/// 3. PLI(Picture Loss Indication)请求的即时响应
const MAX_GOP_SIZE: usize = 60; // 约2秒@30fps

#[derive(Debug, Default)]
pub(crate) struct GopCache {
    /// GOP缓存队列
    frames: Vec<AvPacket>,
    /// 最后I帧位置（用于快速定位）
    last_iframe_pos: Option<usize>,
    /// 总大小限制（字节）
    max_bytes: usize,
    /// 当前总字节大小
    current_bytes: usize,
    // ===== P3: SPS/PPS参数集缓存（防黑屏）=====
    sps: Option<AvPacket>,      // H.264 SPS (NALU type 7)
    pps: Option<AvPacket>,      // H.264 PPS (NALU type 8)
    h265_vps: Option<AvPacket>, // H.265 VPS (NALU type 32)
    /// 是否自动拼接参数集到关键帧前
    prepend_parameter_sets: bool,
    /// 参数集起始位置（用于 get_recent_gop 返回包含参数集的完整 GOP）
    param_start_pos: Option<usize>,
    // ===== Phase 3: 无I帧兜底（替代原 FrameBuffer 的 no_iframe_p_count）=====
    /// 自上次I帧以来的P/B帧数量
    no_iframe_p_count: u32,
    /// 无I帧兜底阈值（超过此值强制 drain，输出当前GOP）
    max_no_iframe_p: u32,
}

impl GopCache {
    pub(crate) fn new() -> Self {
        Self {
            frames: Vec::with_capacity(MAX_GOP_SIZE),
            last_iframe_pos: None,
            max_bytes: 2 * 1024 * 1024,
            current_bytes: 0,
            sps: None,
            pps: None,
            h265_vps: None,
            prepend_parameter_sets: true,
            param_start_pos: None,
            no_iframe_p_count: 0,
            max_no_iframe_p: 15, // 15帧无I帧后强制drain（原FrameBuffer阈值）
        }
    }

    /// 检测并缓存 SPS/PPS/VPS 参数集（P3: 防黑屏）
    ///
    /// 使用 `h264_nalu::parse_h264_full()` 进行完整的 Annex B 码流解析，
    /// 支持 FU-A 分片重组和 STAP-A 聚合包展开，确保正确提取参数集。
    /// Phase 3.2: 同时填充 nalu_units 元数据到 frame 中（一次解析，多处复用）
    fn detect_and_cache_params(&mut self, frame: &mut AvPacket) {
        // 使用完整解析器，支持 FU-A 分片和 STAP-A 聚合包
        let mut reassembler = crate::video::h264_nalu::FuAReassembler::new();
        let nalus = crate::video::h264_nalu::parse_h264_full(&frame.data, &mut reassembler);

        // Phase 3.2: 构建 nalu_units 元数据（后端解析一次，前端免重复解析）
        if !nalus.is_empty() {
            let mut offset = 0usize;
            let nalu_infos: Vec<NaluInfo> = nalus
                .iter()
                .map(|nalu| {
                    let info = NaluInfo {
                        nalu_type: nalu.header_byte & 0x1F,
                        size: nalu.data.len(),
                        offset,
                    };
                    offset += nalu.data.len();
                    info
                })
                .collect();
            frame.nalu_units = Some(nalu_infos);
        }

        for nalu in &nalus {
            match nalu.nalu_type {
                crate::video::h264_nalu::NaluType::Sps => {
                    // 缓存单个 NALU 数据（含起始码），而不是整个帧
                    let param_packet = AvPacket::new(
                        frame.stream_id.clone(),
                        Bytes::copy_from_slice(&nalu.data),
                        frame.pts,
                        frame.packet_type.clone(),
                        false,
                        frame.sequence,
                    );
                    self.sps = Some(param_packet);
                    debug!("[GopCache] Cached SPS NALU ({} bytes)", nalu.data.len());
                },
                crate::video::h264_nalu::NaluType::Pps => {
                    // 缓存单个 NALU 数据（含起始码），而不是整个帧
                    let param_packet = AvPacket::new(
                        frame.stream_id.clone(),
                        Bytes::copy_from_slice(&nalu.data),
                        frame.pts,
                        frame.packet_type.clone(),
                        false,
                        frame.sequence,
                    );
                    self.pps = Some(param_packet);
                    debug!("[GopCache] Cached PPS NALU ({} bytes)", nalu.data.len());
                },
                _ => {
                    // 检测 H.265 VPS (NALU type 32-34)
                    let nalu_type_val = nalu.header_byte & 0x1F;
                    if (32..=34).contains(&nalu_type_val) {
                        let param_packet = AvPacket::new(
                            frame.stream_id.clone(),
                            Bytes::copy_from_slice(&nalu.data),
                            frame.pts,
                            frame.packet_type.clone(),
                            false,
                            frame.sequence,
                        );
                        self.h265_vps = Some(param_packet);
                        debug!(
                            "[GopCache] Cached H.265 VPS NALU ({} bytes)",
                            nalu.data.len()
                        );
                    }
                },
            }
        }
    }

    /// 前拼参数集到IDR帧（P3: 确保播放器不黑屏）
    fn prepend_params_to_idr(&mut self) {
        if !self.prepend_parameter_sets {
            return;
        }
        // 在帧队列中找到刚插入的IDR帧的位置（最后一个元素）
        let idr_pos = self.frames.len().saturating_sub(1);
        if idr_pos >= self.frames.len() {
            return;
        }

        // 按 H.264/H.265 标准顺序插入: VPS → SPS → PPS → IDR
        let mut params_to_prepend = Vec::new();
        if let Some(vps) = &self.h265_vps {
            params_to_prepend.push(vps.clone());
        }
        if let Some(sps) = &self.sps {
            params_to_prepend.push(sps.clone());
        }
        if let Some(pps) = &self.pps {
            params_to_prepend.push(pps.clone());
        }

        let total_params = params_to_prepend.len();
        if total_params == 0 {
            return;
        }

        // 注意：detect_and_cache_params 缓存的是含起始码的完整 NALU 数据（Annex-B 格式），
        // 当这些 GOP 帧通过 ws_handler 的 sanitize_h264_payload 处理时，会检测到已有起始码
        // 而原样透传（见 sanitize_h264_payload 步骤2），不会重复添加起始码。
        // 使用 H.264 NALU 解析器检查IDR帧是否已包含 SPS
        let already_has_sps = self
            .frames
            .get(idr_pos)
            .map(|f| {
                let nalus = crate::video::h264_nalu::parse_h264_nalu_units(&f.data);
                nalus
                    .iter()
                    .any(|n| n.nalu_type == crate::video::h264_nalu::NaluType::Sps)
            })
            .unwrap_or(false);

        if !already_has_sps {
            // 将参数集插入到IDR帧之前（正确的插入位置）
            let total_bytes: usize = params_to_prepend.iter().map(|p| p.data.len()).sum();
            self.current_bytes += total_bytes;
            // 记录参数集起始位置（用于 get_recent_gop 返回完整 GOP）
            self.param_start_pos = Some(idr_pos);
            // 反转顺序以便从后往前插入，保持正确顺序
            params_to_prepend.reverse();
            for param in params_to_prepend {
                self.frames.insert(idr_pos, param);
            }
            // 更新last_iframe_pos（因为前面插入了参数集）
            self.last_iframe_pos = Some(idr_pos + total_params);
            debug!("[GopCache] Prepended {} parameter sets before IDR frame (anti-blackscreen, {} bytes)", 
                   total_params, total_bytes);
        } else {
            // IDR帧已包含SPS，参数集起始位置等于IDR帧位置
            self.param_start_pos = Some(idr_pos);
        }
    }

    /// 添加帧到GOP缓存（P5: 根治SPS/PPS丢失 + 视频黑屏问题）
    ///
    /// 返回值：如果检测到新GOP开始，返回旧GOP的所有帧
    ///
    /// 修复说明：
    /// 1. 先 drain 旧 GOP（清空帧队列），再扫描新帧的 SPS/PPS
    ///    —— 旧实现先扫描后 drain，导致新 I 帧的 SPS/PPS 不会被检测
    /// 2. sps/pps 缓存在 drain 后保留，不清除
    ///    —— 防止后续 GOP 因终端不重复发送 SPS/PPS 而缺少解码参数
    ///    —— 若新 I 帧包含新的 SPS/PPS，会自动覆盖缓存
    pub(crate) fn add_frame(&mut self, frame: &mut AvPacket) -> Option<Vec<AvPacket>> {
        let mut old_gop = None;
        let is_keyframe = frame.is_keyframe;

        // Phase 3: 无I帧兜底计数器
        if is_keyframe {
            // I帧到达：重置计数器 + drain旧GOP
            self.no_iframe_p_count = 0;
            if !self.frames.is_empty() {
                old_gop = Some(self.drain_gop());
            }
        } else {
            // P/B帧：计数器递增，超过阈值强制drain
            self.no_iframe_p_count += 1;
            if self.no_iframe_p_count >= self.max_no_iframe_p && !self.frames.is_empty() {
                warn!(
                    "[GopCache] No I-frame for {} P/B frames (threshold={}), forcing GOP drain for fallback",
                    self.no_iframe_p_count, self.max_no_iframe_p
                );
                old_gop = Some(self.drain_gop());
                self.no_iframe_p_count = 0; // 重置计数器
            }
        }

        // 🔥 FIX-2: drain 后 sps/pps 可能为 None（首次）或保留（后续GOP）
        // —— 始终扫描新 I 帧以检测是否有新的 SPS/PPS
        // —— 对于 P 帧（非关键帧），仅在参数缺失时扫描（节省性能）
        let need_param_scan = if is_keyframe {
            true
        } else {
            self.sps.is_none() || self.pps.is_none()
        };

        if need_param_scan {
            self.detect_and_cache_params(frame);
        }

        // 更新I帧位置
        if is_keyframe {
            self.last_iframe_pos = Some(self.frames.len());
        }

        // 检查容量限制
        while self.current_bytes + frame.data.len() > self.max_bytes && !self.frames.is_empty() {
            let removed = self.frames.remove(0);
            self.current_bytes -= removed.data.len();
            self.last_iframe_pos = self.last_iframe_pos.map(|p| p.saturating_sub(1));
        }

        self.current_bytes += frame.data.len();
        self.frames.push(frame.clone());

        // 关键帧：在 IDR 前拼接 SPS/PPS 参数集，确保新订阅者能解码
        if is_keyframe {
            self.prepend_params_to_idr();
        }

        old_gop
    }

    /// 获取从最近I帧开始的完整GOP（供新订阅者使用）
    /// 返回的GOP包含参数集（SPS/PPS）和后续帧，确保新订阅者能正确解码首屏
    pub(crate) fn get_recent_gop(&self) -> Vec<AvPacket> {
        // 优先从参数集起始位置开始返回（包含参数集）
        if let Some(pos) = self.param_start_pos {
            self.frames[pos..].to_vec()
        } else if let Some(pos) = self.last_iframe_pos {
            // 降级：从I帧位置开始返回
            self.frames[pos..].to_vec()
        } else if !self.frames.is_empty() {
            // 无I帧时返回全部（降级策略）
            self.frames.clone()
        } else {
            Vec::new()
        }
    }

    /// 清空当前GOP并返回所有帧
    ///
    /// 注意：不再清除 sps/pps/h265_vps 缓存！
    /// 原因：终端通常只在视频流开始时发送 SPS/PPS，后续 I 帧可能不包含。
    /// 如果 drain 时清除了缓存，后续 GOP 就会缺少解码参数 → 新订阅者黑屏。
    /// 改为保留缓存：若新 I 帧包含新的 SPS/PPS，会在 detect_and_cache_params 中覆盖。
    fn drain_gop(&mut self) -> Vec<AvPacket> {
        let gop = std::mem::take(&mut self.frames);
        self.current_bytes = 0;
        self.last_iframe_pos = None;
        self.param_start_pos = None;
        // sps/pps/h265_vps 保留！（不再清除，详见上方说明）
        gop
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
    /// Phase 3: 无I帧时的P/B帧计数
    pub no_iframe_p_count: usize,
}
