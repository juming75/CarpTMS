//! JT1078视频流处理器 — Pure Protocol Parser (Phase 3)
//!
//! ## Phase 3 重构 (2026-08-04)
//! - **消除双GOP系统**: 移除 FrameBuffer GOP 缓存层，改为每帧即时输出（pass-through）。
//!   GOP 缓存由 `media_hub::GopCache` 统一管理，作为唯一真实来源。
//! - **SPS/PPS缓存移至GopCache**: `media_hub::GopCache::prepend_params_to_idr()` 已实现，
//!   不再需要 jt1078_stream 层的独立缓存。
//! - **Redis持久化移至GopCache**: GopCache 统一管理关键帧持久化。
//! - **保留**: 协议解析、分包重组(FragmentedFrameBuffer)、RTP转换。
//!
//! ## Phase 4 修复 (2026-07-25)
//! - **RTP 分片超时**：FragmentedFrameBuffer 添加 `created_at` + 10s TTL，
//!   每次 `add_fragment` 自动清理超时 buffer，防止永久内存泄漏

use crate::protocols::jt1078::{Jt1078Frame, Jt1078ParsedFrame, Jt1078Protocol, VideoDataType};
use crate::video::h264_nalu;
use crate::video::h265_nalu;
use crate::video::rtp::RtpPacket;
use bytes::Bytes;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::RwLock;
use tracing::{debug, error, info, trace, warn};

// ============================================================
// ★ RTP FU-A/STAP-A Depacketizer (ported from xiaoyu server/src/h264.rs)
// 修复 carptms 核心花屏根因：此前 ensure_annexb() 对 RTP payload 盲目加起始码，
//   导致 FU-A 分片无法重组 → 前端解码器收到半帧数据 → 花屏。
// 正确做法：JT1078 分包重组完成后，先对 RTP payload 做 FU-A/STAP-A 解包，
//   输出裸 NAL（不含 SC），再统一加 Annex-B 起始码。
// ============================================================

/// Fragmentation unit assembler (H.264 FU-A type 28, H.265 FU type 49)
/// Ported from xiaoyu server/src/h264.rs — the exact proven logic
#[derive(Default)]
struct FuAssembler {
    buf: Vec<u8>,
    active: bool,
    hevc: bool,
}

impl FuAssembler {
    fn new() -> Self {
        Self::default()
    }

    /// Push an RTP payload and output any complete NALs (without start code)
    fn push(&mut self, payload: &[u8]) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        if payload.is_empty() {
            return out;
        }

        // H.265: NAL type in bits 1..6 of first byte
        let hevc_type = (payload[0] >> 1) & 0x3F;
        if hevc_type == 49 {
            return self.push_hevc_fu(payload);
        }

        let nal_type = payload[0] & 0x1F;
        match nal_type {
            28 => self.push_avc_fu(payload, &mut out),
            24 => {
                // STAP-A: [NALU header(1B)][length(2B)+data]...
                let mut i = 1usize;
                while i + 2 <= payload.len() {
                    let len = u16::from_be_bytes([payload[i], payload[i + 1]]) as usize;
                    i += 2;
                    if i + len > payload.len() {
                        break;
                    }
                    out.push(payload[i..i + len].to_vec());
                    i += len;
                }
            }
            _ => {
                // Complete NAL or NAL with start code — strip leading SC if present
                let mut p = payload;
                if p.len() >= 4 && p[0] == 0 && p[1] == 0 && p[2] == 0 && p[3] == 1 {
                    p = &p[4..];
                } else if p.len() >= 3 && p[0] == 0 && p[1] == 0 && p[2] == 1 {
                    p = &p[3..];
                }
                if !p.is_empty() {
                    out.push(p.to_vec());
                }
            }
        }
        out
    }

    fn push_avc_fu(&mut self, payload: &[u8], out: &mut Vec<Vec<u8>>) {
        if payload.len() < 2 {
            return;
        }
        let nal_header = payload[0];
        let fu_header = payload[1];
        let start = fu_header & 0x80 != 0;
        let end = fu_header & 0x40 != 0;
        let real_type = fu_header & 0x1F;

        if start {
            self.buf.clear();
            self.buf.push((nal_header & 0xE0) | real_type);
            self.active = true;
            self.hevc = false;
        }
        if self.active && !self.hevc && payload.len() > 2 {
            self.buf.extend_from_slice(&payload[2..]);
        }
        if end && self.active && !self.hevc {
            out.push(std::mem::take(&mut self.buf));
            self.active = false;
        }
    }

    fn push_hevc_fu(&mut self, payload: &[u8]) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        if payload.len() < 3 {
            return out;
        }
        let fu_header = payload[2];
        let start = fu_header & 0x80 != 0;
        let end = fu_header & 0x40 != 0;
        let fu_type = fu_header & 0x3F;

        if start {
            self.buf.clear();
            let b0 = (payload[0] & 0x81) | (fu_type << 1);
            let b1 = payload[1];
            self.buf.push(b0);
            self.buf.push(b1);
            self.active = true;
            self.hevc = true;
        }
        if self.active && self.hevc && payload.len() > 3 {
            self.buf.extend_from_slice(&payload[3..]);
        }
        if end && self.active && self.hevc {
            out.push(std::mem::take(&mut self.buf));
            self.active = false;
        }
        out
    }
}

/// RTP depacketize a payload: FU-A/STAP-A reassembly → Annex-B NALs
/// Directly ported from xiaoyu StreamState::feed_and_forward pipeline
///
/// [RTP-透传改造] 接受 `rtp_timestamp_90k` 参数（90kHz 时钟，u64 避免溢出），
///   并在日志中记录。该值来自 JT1078 帧头 timestamp (ms) × 90，
///   用于后续 AvPacket.pts 透传到前端 MSE fMP4 的 tfdt/sampleDuration。
fn depacketize_rtp_to_annexb(
    payload: &[u8],
    fu: &mut FuAssembler,
    rtp_timestamp_90k: u64,
) -> Vec<u8> {
    let mut nals: Vec<Vec<u8>> = Vec::new();
    for piece in fu.push(payload) {
        // split_annex_b: if piece already has start codes, split into individual NALs
        let split = split_annex_b(&piece);
        nals.extend(split);
    }

    let mut out = Vec::new();
    for nal in &nals {
        // Skip empty NALs (from double start codes)
        if nal.is_empty() {
            continue;
        }
        out.extend_from_slice(&[0x00, 0x00, 0x00, 0x01]);
        out.extend_from_slice(nal);
    }
    trace!(
        "[JT1078-RTP-DECAP] depacketized {}B → {} NALs ({}B), rtp_timestamp_90k={}",
        payload.len(),
        nals.len(),
        out.len(),
        rtp_timestamp_90k
    );
    out
}

/// Split a buffer that may contain one or more Annex-B NALs (start codes).
/// Handles both leading-start-code and "first NAL bare, later NALs Annex-B" packs.
/// Ported from xiaoyu server/src/h264.rs split_annex_b()
fn split_annex_b(data: &[u8]) -> Vec<Vec<u8>> {
    if data.is_empty() {
        return Vec::new();
    }

    let mut sc: Vec<(usize, usize)> = Vec::new();
    let mut i = 0usize;
    while i + 3 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 {
            if i + 3 < data.len() && data[i + 2] == 0 && data[i + 3] == 1 {
                sc.push((i, i + 4));
                i += 4;
                continue;
            }
            if data[i + 2] == 1 {
                sc.push((i, i + 3));
                i += 3;
                continue;
            }
        }
        i += 1;
    }

    if sc.is_empty() {
        return vec![data.to_vec()];
    }

    let mut out = Vec::new();
    if sc[0].0 > 0 {
        out.push(data[..sc[0].0].to_vec());
    }
    for (idx, &(_sc_at, nal_at)) in sc.iter().enumerate() {
        let end = sc
            .get(idx + 1)
            .map(|(next_sc, _)| *next_sc)
            .unwrap_or(data.len());
        if end > nal_at {
            out.push(data[nal_at..end].to_vec());
        }
    }
    out
}

/// JT1078视频流处理器（纯协议解析器，不做GOP缓存）
///
/// Phase 3: FrameBuffer 已移除，每帧即时输出。GOP 缓存由 media_hub::GopCache 统一管理。
///
/// [P0 B.1 修复] Jt1078StreamHandler 为全局单例（跨设备共享），所有 per-stream 状态
///   必须以 **复合 stream_key** = `{sim_card_no}:{logic_channel}` 作为 key，
///   而不是仅用 `u8 logic_channel`。否则：设备 A ch1 + 设备 B ch1 同时上传分包帧时，
///   两个终端的分片会被 append 到同一个 FragmentedFrameBuffer → 跨设备串流 →
///   RTP FU-A 边界被破坏 / 参数集被污染 → 前端解码参考帧错误 → 严重花屏。
///
/// [P0 B.5 修复] 添加 FU-A/STAP-A 解包器 per-stream 状态，确保 RTP payload
///   正确转换为 Annex-B NAL 单元后再输出。
pub struct Jt1078StreamHandler {
    protocol: Jt1078Protocol,
    /// RTP包序列号 (stream_key = {sim}:{ch} -> 序列)
    rtp_sequence: Arc<RwLock<HashMap<String, u16>>>,
    /// 时间戳 (stream_key = {sim}:{ch} -> timestamp)
    timestamp: Arc<RwLock<HashMap<String, u32>>>,
    /// 分包重组缓冲区 (stream_key = {sim}:{ch} -> FragmentedFrameBuffer)
    fragmented_buffers: Arc<RwLock<HashMap<String, FragmentedFrameBuffer>>>,
    /// 标准分包重组缓冲区 (stream_key = {sim}:{ch} -> StandardFragmentedFrameBuffer)
    /// 用于 JT/T 1078-2016 §5.4 带序号化重组
    standard_fragmented_buffers: Arc<RwLock<HashMap<String, StandardFragmentedFrameBuffer>>>,
    /// [P0 B.5] FU-A/STAP-A 解包器 (stream_key = {sim}:{ch} -> FuAssembler)
    /// 每个流独立维护 RTP 分片重组状态
    fu_assemblers: Arc<RwLock<HashMap<String, FuAssembler>>>,
}

// ============================================================
// FragmentedFrameBuffer — JT1078 应用层分包重组
// ============================================================

/// 分包帧缓冲区（用于JT1078应用层分包重组）
///
/// 注意：部分厂商终端实际抓包验证表明，其分包帧的 payload 直接为 H.264 裸数据，
/// 不包含 JT/T 1078 文档中提到的"分包总数/分包序号/时间戳"4字节头。
/// 因此这里只负责按到达顺序缓存 payload 片段，供后续隐式重组。
///
/// ## Phase 4 RTP 超时保护
/// 如果某分片在 TTL (10s) 内未到达，该 channel 的缓冲区被自动清除。
/// 防止丢失分片导致的永久内存泄漏。
#[derive(Debug)]
struct FragmentedFrameBuffer {
    /// 分包数据（按到达顺序缓存）
    fragments: Vec<Vec<u8>>,
    /// 最大缓存大小（字节）
    max_size: usize,
    /// 当前已缓存字节数
    current_size: usize,
    /// Phase 4: 首次接收分片的时间戳
    created_at: Instant,
    /// Phase 4: 超时秒数（默认10秒）
    ttl_secs: u64,
}

impl FragmentedFrameBuffer {
    fn new() -> Self {
        Self {
            fragments: Vec::new(),
            max_size: 8 * 1024 * 1024, // 8MB限制
            current_size: 0,
            created_at: Instant::now(),
            // ★ [P1-2 xiaoyu对齐] TTL 10s → 2s：丢失分片后2s强制清缓冲，
            //   匹配 xiaoyu take_rtp_payload FIRST 立即清 buffer 的策略，
            //   避免 hold 旧帧 10s 导致下一批 FIRST 到之前前端无画面（卡顿）。
            ttl_secs: 2,
        }
    }

    /// Phase 4: 检查缓冲区是否超时
    fn is_expired(&self) -> bool {
        self.created_at.elapsed().as_secs() >= self.ttl_secs
    }

    /// Phase 4: 重置计时器（收到有效分片时）
    fn reset_timer(&mut self) {
        self.created_at = Instant::now();
    }

    /// 添加分包 payload，成功返回 true；超过大小限制返回 false
    fn add_fragment(&mut self, data: Vec<u8>) -> bool {
        if self.current_size + data.len() > self.max_size {
            warn!("Fragment buffer size limit reached, dropping fragment");
            return false;
        }
        self.current_size += data.len();
        self.fragments.push(data);
        self.reset_timer(); // Phase 4: 重置TTL计时器
        true
    }

    /// 取出所有缓存的 payload（不复制，直接 move）
    fn take_fragments(&mut self) -> Vec<Vec<u8>> {
        self.current_size = 0;
        std::mem::take(&mut self.fragments)
    }

    fn is_empty(&self) -> bool {
        self.fragments.is_empty()
    }
}

// ============================================================
// StandardFragmentedFrameBuffer — JT/T 1078-2016 §5.4 带序号化重组
// ============================================================

/// 标准分包帧缓冲区（JT/T 1078-2016 §5.4 带序号化重组）
///
/// 与隐式重组的 `FragmentedFrameBuffer` 不同，本缓冲区解析标准 4 字节分包头：
/// - byte 0: 分包总数 (1-255)
/// - byte 1: 当前分包序号 (0-based)
/// - byte 2-3: 时间戳（大端）
///
/// 本缓冲区按序号有序缓存分片，支持乱序到达后按序号重组。
#[derive(Debug)]
struct StandardFragmentedFrameBuffer {
    /// 总包数（来自首包的分包头 byte 0）
    total_packets: u8,
    /// 已到达的分包 (序号 → 数据)
    received: std::collections::HashMap<u8, Vec<u8>>,
    /// 时间戳（来自分包头 byte 2-3）
    _timestamp: u16,
    /// 首次到达时间
    created_at: Instant,
    /// TTL 秒数
    ttl_secs: u64,
}

impl StandardFragmentedFrameBuffer {
    fn new(total_packets: u8, timestamp: u16) -> Self {
        Self {
            total_packets,
            received: std::collections::HashMap::with_capacity(total_packets as usize),
            _timestamp: timestamp,
            created_at: Instant::now(),
            // ★ [P1-2 xiaoyu对齐] 国标分片重组 TTL 10s → 2s
            ttl_secs: 2,
        }
    }

    fn is_expired(&self) -> bool {
        self.created_at.elapsed().as_secs() >= self.ttl_secs
    }

    /// 添加一个分包，返回是否已收集齐全
    fn add_packet(&mut self, seq: u8, data: Vec<u8>) -> bool {
        self.received.insert(seq, data);
        self.received.len() >= self.total_packets as usize
    }

    #[allow(dead_code)]
    fn is_complete(&self) -> bool {
        self.received.len() >= self.total_packets as usize
    }

    /// 按序号顺序重组所有分包
    fn assemble(&self) -> Vec<u8> {
        let mut result = Vec::new();
        for seq in 0..self.total_packets {
            if let Some(data) = self.received.get(&seq) {
                result.extend_from_slice(data);
            } else {
                warn!(
                    "[JT1078-FRAG-STD] 分包重组缺失序号 {} (共{}包，已收到{}包)",
                    seq,
                    self.total_packets,
                    self.received.len()
                );
            }
        }
        result
    }
}

/// 尝试从分包帧 payload 中解析标准 4 字节分包头
/// 返回 (总包数, 序号, 时间戳, 数据体起始偏移) 或 None（非标准格式）
///
/// [xiaoyu 移植 v1.3] 修复：添加 looks_like_video_nal 防护。
/// parse_standard_fragment_header 的启发式判断（total>0 && seq<total）过于脆弱，
/// 大量合法 H.264 NAL 头（如 0x02 0x00 0x00 0x01）会被误判为分包头，
/// 导致前 4 字节被剥离 → IDR 帧损坏 → 后端丢弃 → 前端只收 P 帧 → 花屏。
/// 添加防护：若 payload 看起来是 H.264/H.265，跳过标准包头解析。

/// [xiaoyu 移植 v1.3] 判断 payload 是否看起来是 H.264/H.265 NAL 单元
/// 对齐 xiaoyu h264.rs looks_like_h264()。如果 payload 首字节的 NAL 类型
/// 在合理范围内（1-23, 24, 28 或 HEVC 49），则认为是合法视频 NAL，不是分包头。
fn looks_like_video_nal(payload: &[u8]) -> bool {
    if payload.is_empty() {
        return false;
    }
    let avc_type = payload[0] & 0x1F;
    if matches!(avc_type, 1..=23 | 24 | 28) {
        return true;
    }
    // HEVC FU type 49
    let hevc_type = (payload[0] >> 1) & 0x3F;
    hevc_type == 49
}

// ============================================================================
// ★ [阶段二-980B 帧丢弃根因] NAL 嗅探兜底（h264_nalu::is_h264_bitstream +
//   h265_nalu::is_h265_bitstream 两个"强识别"都未命中时的最后一道防线）。
//
// 命中任一条件即视为视频 payload：
//   1. 存在 Annex-B 起始码 00 00 00 01 后跟看起来像视频 NAL 的首字节；
//   2. 或 payload 开头 4 字节以内就像"裸 NAL + AVCC length-prefixed"常见组合。
//
// 返回 true → 覆盖 Transparent/Unknown data_type，放行到 MediaHub。
// ============================================================================
fn contains_video_nal_heuristic(payload: &[u8]) -> bool {
    if payload.len() < 4 {
        return false;
    }
    // 扫描 Annex-B 4B 起始码
    for w in payload.windows(4) {
        if w[0] == 0 && w[1] == 0 && w[2] == 0 && w[3] == 1 {
            let idx = (w.as_ptr() as usize).wrapping_sub(payload.as_ptr() as usize);
            let start = idx.checked_add(4).filter(|&v| v <= payload.len()).unwrap_or(payload.len());
            if start < payload.len() && looks_like_video_nal(&payload[start..]) {
                return true;
            }
        }
    }
    // 兼容 3B 起始码 00 00 01
    for w in payload.windows(3) {
        if w[0] == 0 && w[1] == 0 && w[2] == 1 {
            let idx = (w.as_ptr() as usize).wrapping_sub(payload.as_ptr() as usize);
            let start = idx.checked_add(3).filter(|&v| v <= payload.len()).unwrap_or(payload.len());
            if start < payload.len() && looks_like_video_nal(&payload[start..]) {
                return true;
            }
        }
    }
    // 兜底：payload 首字节本身就像裸 NAL（length-prefixed 场景可能没起始码）
    looks_like_video_nal(payload)
}

fn parse_standard_fragment_header(payload: &[u8]) -> Option<(u8, u8, u16, usize)> {
    // [xiaoyu 移植 v1.3] 防护：合法 H.264/H.265 NAL 头不可能是分包头
    if looks_like_video_nal(payload) {
        return None;
    }
    if payload.len() < 5 {
        return None; // 至少 4 字节头 + 1 字节数据
    }
    let total = payload[0];
    let seq = payload[1];
    let timestamp = u16::from_be_bytes([payload[2], payload[3]]);

    // 启发式校验：总包数 > 0 且序号 < 总包数
    if total == 0 || seq >= total {
        return None;
    }
    // 排除 H.264 起始码误判 (0x00 0x00 0x00 0x01)
    if payload[0] == 0x00 && payload[1] == 0x00 && payload[2] == 0x00 && payload[3] == 0x01 {
        return None;
    }
    Some((total, seq, timestamp, 4))
}

// ============================================================
// Jt1078StreamHandler — Phase 3: 纯协议解析器（无GOP缓存）
// ============================================================

impl Jt1078StreamHandler {
    /// 创建新的JT1078流处理器
    ///
    /// Phase 3: GOP 缓存由 media_hub::GopCache 统一管理，本处理器为纯协议解析器，
    /// 无需任何容量配置参数。
    pub fn new() -> Self {
        Self {
            protocol: Jt1078Protocol::new(),
            rtp_sequence: Arc::new(RwLock::new(HashMap::new())),
            timestamp: Arc::new(RwLock::new(HashMap::new())),
            fragmented_buffers: Arc::new(RwLock::new(HashMap::new())),
            standard_fragmented_buffers: Arc::new(RwLock::new(HashMap::new())),
            fu_assemblers: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// 处理JT1078视频帧（Phase 3: pass-through，每帧即时输出）
    ///
    /// 返回解码后的单帧 payload。每个完整帧到达后立即返回，不再缓等 I 帧。
    /// GOP 组装由 media_hub::GopCache 统一处理。
    ///
    /// [P0 B.1] 所有 per-stream 缓冲区 key 为 `{sim_card_no}:{logic_channel}`，防止多设备
    ///   共享同 channel_id（如 ch=1 为默认）时跨终端分片串流。
    ///
    /// [RTP-透传改造] 旧接口，向后兼容：转发到 `process_frame_with_rtp_ts`，
    ///   rtp_timestamp_90k=0 表示时间戳未知（前端 fallback 到 wall clock）。
    pub async fn process_frame(&self, data: &[u8]) -> Option<Vec<u8>> {
        self.process_frame_with_rtp_ts(data, 0)
            .await
            .map(|(annexb, _pts)| annexb)
    }

    /// [RTP-透传改造] 处理JT1078视频帧 + 90kHz RTP 时间戳
    ///
    /// 与 `process_frame` 区别：返回 (AnnexB 数据, rtp_timestamp_90k) 二元组，
    ///   让 video_manager.rs 把真实 PTS 写入 AvPacket.pts，透传到前端 MSE fMP4。
    ///
    /// # 参数
    /// - `data`: 完整 JT1078 帧（30B/26B/18B 国标头 + body）
    /// - `rtp_timestamp_90k`: 90kHz 时钟 PTS（来自 JT1078 帧头 timestamp ms × 90），
    ///   0 表示未知（前端 fallback wall clock）
    pub async fn process_frame_with_rtp_ts(
        &self,
        data: &[u8],
        rtp_timestamp_90k: u64,
    ) -> Option<(Vec<u8>, u64)> {
        debug!(
            "[JT1078-PARSE] process_frame_with_rtp_ts() called, data_len={}, rtp_ts_90k={}",
            data.len(),
            rtp_timestamp_90k
        );
        if data.len() >= 4 {
            debug!(
                "[JT1078-PARSE] header bytes: 0x{:02X}{:02X}{:02X}{:02X}",
                data[0], data[1], data[2], data[3]
            );
        }

        let frame = match self.protocol.parse_frame(data) {
            Some(f) => f,
            None => {
                warn!("[JT1078-PARSE] parse_frame FAILED (data_len={}, start_flag mismatch or too short)", data.len());
                return None;
            },
        };
        // [P0 B.1] 从帧头提取 sim_card_no，后续所有 HashMap 入口复用这个 key 前缀
        let sim = frame.sim_card_no().to_string();

        // 国标帧优先路径（JT/T 1078-2016 严格解析）；厂商变体帧走原启发式路径
        match &frame {
            Jt1078ParsedFrame::Standard(h, payload) => {
                debug!(
                    "[JT1078-PARSE] STD frame: sim={} ch={}, data_type={:?}, mark={}, seq={}, payload={}B, rtp_ts_90k={}",
                    sim,
                    h.logic_channel,
                    h.video_data_type(),
                    h.subpackage_mark,
                    h.sequence,
                    payload.len(),
                    rtp_timestamp_90k
                );
                let channel_id = h.logic_channel;
                let data_type = h.video_data_type();
                let frame_no = h.timestamp.unwrap_or(0) as u16;
                let stream_key = format!("{}:{}", sim, channel_id);
                if h.is_atomic() {
                    return self
                        .process_complete_frame_with_header(
                            &sim,
                            channel_id,
                            data_type,
                            frame_no,
                            payload.clone(),
                            &stream_key,
                            rtp_timestamp_90k,
                        )
                        .await;
                }
                // 国标分包（TCP 直连路径；UDP 路径已在重组层完成）
                // [xiaoyu 移植 v1.3] 传完整 subpackage_mark (0/1/2/3)，
                //   对齐 xiaoyu take_rtp_payload(mark, body) 状态机：
                //   mark=FIRST 时 clear buffer，避免跨帧串流（原仅传 is_last 导致丢帧）
                return self
                    .process_fragmented_payload(
                        &sim,
                        channel_id,
                        data_type,
                        frame_no,
                        payload.clone(),
                        h.subpackage_mark,
                        rtp_timestamp_90k,
                    )
                    .await;
            },
            Jt1078ParsedFrame::Vendor(f) => {
                debug!("[JT1078-PARSE] parse_frame OK: sim={} channel={}, data_type={:?}, payload_size={}, is_fragmented={}, rtp_ts_90k={}",
                    sim, f.header.logic_channel, f.header.get_video_data_type(), f.payload.len(), f.header.is_fragmented(), rtp_timestamp_90k);

                // ★ [阶段一] 厂商帧 hex dump：info → trace（每帧 20B hex+ASCII 输出是性能杀手）
                // 仅在 RUST_LOG=trace 诊断问题时开启；默认 info 级别绝不输出。
                if data.len() >= 20 {
                    tracing::trace!(
                        "\n{}",
                        crate::protocols::jt1078::hex_dump_jt1078_header(
                            &data[..20],
                            Some(&f.header.sim_card_no),
                            None::<&str>,
                        )
                    );
                }

                let channel_id = f.header.logic_channel;

                if f.header.is_fragmented() {
                    return self.process_fragmented_frame(&sim, channel_id, f, rtp_timestamp_90k).await;
                }

                return self.process_complete_frame(&sim, channel_id, f, rtp_timestamp_90k).await;
            },
        }
    }

    /// 处理完整帧（非分包帧）— 厂商变体入口
    async fn process_complete_frame(
        &self,
        sim: &str,
        channel_id: u8,
        frame: &Jt1078Frame,
        rtp_timestamp_90k: u64,
    ) -> Option<(Vec<u8>, u64)> {
        let data_type = frame.header.get_video_data_type();
        let frame_no = frame.header.last_frame_interval;
        let stream_key = format!("{}:{}", sim, channel_id);
        self.process_complete_frame_with_header(
            sim,
            channel_id,
            data_type,
            frame_no,
            frame.payload.clone(),
            &stream_key,
            rtp_timestamp_90k,
        )
        .await
    }

    /// Phase 3 核心修改: 处理完整帧 — pass-through 模式
    ///
    /// 每个完整帧到达后立即分析和输出，不做 GOP 累积。
    /// 保留 NALU 解析用于 data_type 修正（部分厂商终端标记不可靠），
    /// 但不再缓存 SPS/PPS（由 GopCache::prepend_params_to_idr() 处理）。
    ///
    /// [P0 B.5] 添加 `stream_key: &str` 参数，用于获取当前流的 FuAssembler 实例，
    ///   在输出前执行 RTP FU-A/STAP-A 解包，确保前端收到完整 NAL 单元。
    ///
    /// [RTP-透传改造] 接受 `rtp_timestamp_90k: u64` 参数（90kHz 时钟 PTS），
    ///   在 depacketize_rtp_to_annexb 阶段记录并透传。
    ///   返回 (Annex-B 数据, rtp_timestamp_90k) 二元组。
    async fn process_complete_frame_with_header(
        &self,
        _sim: &str,
        channel_id: u8,
        data_type: VideoDataType,
        _frame_no: u16,
        payload: Vec<u8>,
        stream_key: &str,
        rtp_timestamp_90k: u64,
    ) -> Option<(Vec<u8>, u64)> {
        // =====================================================================
        // ★ [阶段二 画质根因修复-980B帧丢弃] 帧头 data_type 仅作 HINT，NAL 嗅探是权威！
        //
        //   980B帧被丢弃根因：StdJt1078Header 解析 data_type=data[15]>>4（可能是BCD尾字节），
        //   导致真实视频帧被标为 VideoDataType::Unknown → 此处旧代码直接 return None 丢弃。
        //
        //   修复（对齐 xiaoyu feed_and_forward 的哲学）：
        //   1. Unknown 类型 → 先做 H.264/H.265 NAL 嗅探。
        //   2. 只要 payload 含任何可识别视频特征（Annex-B SPS/PPS/IDR/P、裸NAL特征），
        //      就当作视频帧放行，让 MediaHub sniff_nal_and_lock_codec 权威判定。
        //   3. Audio/Transparent 仍然优先丢弃（这些类型下的视频极少见），
        //      但也加一次兜底嗅探以防极端厂商复用通道。
        // =====================================================================
        let sniff_is_video = h264_nalu::is_h264_bitstream(&payload)
            || h265_nalu::is_h265_bitstream(&payload)
            || contains_video_nal_heuristic(&payload);

        let resolved_video_type = match data_type {
            VideoDataType::Unknown => {
                if sniff_is_video {
                    // ★ NAL嗅探证明是视频 → 当作视频放行（默认PFrame，后续会被NAL嗅探纠正）
                    trace!(
                        "[JT1078-TYPE-OVERRIDE] ch={} header=Unknown but NAL sniff=VIDEO ({}B), PASSING (prev DROPPED)",
                        channel_id, payload.len()
                    );
                    Some(VideoDataType::PFrame)
                } else {
                    None
                }
            }
            VideoDataType::AudioFrame | VideoDataType::Transparent => {
                if sniff_is_video {
                    trace!(
                        "[JT1078-TYPE-OVERRIDE] ch={} header={:?} but NAL sniff=VIDEO ({}B), passing",
                        channel_id, data_type, payload.len()
                    );
                    Some(VideoDataType::PFrame)
                } else {
                    None
                }
            }
            t @ (VideoDataType::IFrame | VideoDataType::PFrame | VideoDataType::BFrame) => Some(t),
        };

        let (data_type, is_overridden) = match resolved_video_type {
            Some(t) => (t, !matches!(data_type, VideoDataType::IFrame | VideoDataType::PFrame | VideoDataType::BFrame)),
            None => {
                trace!(
                    "[JT1078-PASS] ch={} {:?} non-video & no video NAL evidence ({}B) dropped",
                    channel_id, data_type, payload.len()
                );
                return None;
            }
        };

        // NALU 解析（用于 data_type 修正和 SPS/PPS 检测）
        // ★ [阶段一] 全量 info → trace（每帧打印 SPS/PPS info 是日志洪水；MediaHub 锁定时会打info）
        let mut parsed_nalus: Vec<crate::video::h264_nalu::H264NaluUnit> = Vec::new();
        if !payload.is_empty() {
            let nalus = crate::video::h264_nalu::parse_h264_nalu_units(&payload);
            if !nalus.is_empty() {
                let nalu_types: Vec<_> = nalus.iter().map(|n| n.nalu_type as u8).collect();
                trace!(
                    "[JT1078-SPS/PPS] ch={} parsed {} NALUs from payload ({}B), types={:?}",
                    channel_id,
                    nalus.len(),
                    payload.len(),
                    nalu_types
                );
                for nalu in &nalus {
                    match nalu.nalu_type {
                        crate::video::h264_nalu::NaluType::Sps => {
                            trace!(
                                "[JT1078-SPS/PPS] ch={} detected SPS ({} bytes)",
                                channel_id,
                                nalu.data.len()
                            );
                        },
                        crate::video::h264_nalu::NaluType::Pps => {
                            trace!(
                                "[JT1078-SPS/PPS] ch={} detected PPS ({} bytes)",
                                channel_id,
                                nalu.data.len()
                            );
                        },
                        _ => {},
                    }
                }
                parsed_nalus = nalus;
            } else {
                let reconstructed = match data_type {
                    VideoDataType::IFrame => {
                        let mut rebuilt = vec![0x65];
                        rebuilt.extend_from_slice(&payload);
                        rebuilt
                    },
                    VideoDataType::PFrame => {
                        let mut rebuilt = vec![0x41];
                        rebuilt.extend_from_slice(&payload);
                        rebuilt
                    },
                    _ => payload.clone(),
                };
                let nalus_rebuilt = crate::video::h264_nalu::parse_h264_nalu_units(&reconstructed);
                if !nalus_rebuilt.is_empty() {
                    let nalu_types: Vec<_> =
                        nalus_rebuilt.iter().map(|n| n.nalu_type as u8).collect();
                    trace!(
                        "[JT1078-SPS/PPS] ch={} reconstructed NALU header for {:?}, parsed {} NALUs ({}B), types={:?}",
                        channel_id, data_type, nalus_rebuilt.len(), reconstructed.len(), nalu_types
                    );
                    for nalu in &nalus_rebuilt {
                        match nalu.nalu_type {
                            crate::video::h264_nalu::NaluType::Sps => {
                                trace!("[JT1078-SPS/PPS] ch={} detected SPS after reconstruction ({} bytes)",
                                    channel_id, nalu.data.len());
                            },
                            crate::video::h264_nalu::NaluType::Pps => {
                                trace!("[JT1078-SPS/PPS] ch={} detected PPS after reconstruction ({} bytes)",
                                    channel_id, nalu.data.len());
                            },
                            _ => {},
                        }
                    }
                    parsed_nalus = nalus_rebuilt;
                } else {
                    trace!(
                        "[JT1078-SPS/PPS] ch={} parse_h264_nalu_units empty after reconstruction ({}B), override={}",
                        channel_id, payload.len(), is_overridden
                    );
                }
            }
        }

        // [关键修复] 部分厂商终端实测：JT1078帧头DataType字段不可靠
        // 通过H.264 NALU实际类型覆盖帧头标记：含IDR slice即视为I帧。
        let corrected_data_type = if matches!(
            data_type,
            VideoDataType::IFrame | VideoDataType::PFrame | VideoDataType::BFrame
        ) {
            let original_data_type = data_type;
            let frame_type = if !parsed_nalus.is_empty() {
                crate::video::h264_nalu::classify_frame_type_from_nalus(&parsed_nalus)
            } else {
                crate::video::h264_nalu::classify_h264_frame(&payload)
            };
            match frame_type {
                Some(crate::video::VideoFrameType::IFrame) => {
                    if data_type != VideoDataType::IFrame {
                        info!(
                            "[JT1078-NALU] ch={} NALU=IDR but header={:?}, correcting to IFrame",
                            channel_id, data_type
                        );
                    }
                    VideoDataType::IFrame
                },
                Some(crate::video::VideoFrameType::PFrame) => {
                    debug!("[JT1078-NALU] ch={} NALU=PFrame confirmed", channel_id);
                    VideoDataType::PFrame
                },
                None => {
                    if !payload.is_empty() {
                        let head_len = std::cmp::min(payload.len(), 8);
                        let head_hex: String = payload[..head_len]
                            .iter()
                            .map(|b| format!("{:02X}", b))
                            .collect::<Vec<_>>()
                            .join(" ");
                        debug!(
                            "[JT1078-NALU] ch={} classify=None header={:?} payload_head={}B [{}]",
                            channel_id, original_data_type, head_len, head_hex
                        );
                    }
                    data_type
                },
                _ => data_type,
            }
        } else {
            data_type
        };

        // [P0 B.5] 使用 RTP 解包器处理 payload，确保 FU-A/STAP-A 分片正确重组
        // 对应 xiaoyu feed_and_forward() 流程：fu.push(rtp) → split_annex_b → to_annex_b
        // [RTP-透传改造] 透传 rtp_timestamp_90k 到 depacketize_rtp_to_annexb
        let frame = {
            let mut fu_assemblers = self.fu_assemblers.write().await;
            let fu = fu_assemblers.entry(stream_key.to_string())
                .or_insert_with(FuAssembler::new);
            depacketize_rtp_to_annexb(&payload, fu, rtp_timestamp_90k)
        };

        if frame.is_empty() {
            debug!(
                "[JT1078-RTP] ch={} RTP depacketization returned empty (may be incomplete FU-A), payload={}B",
                channel_id,
                payload.len()
            );
            // 如果 RTP 解包结果为空（可能是未完成的 FU-A 分片），则不输出（与 xiaoyu 行为一致）
            return None;
        }

        debug!(
            "[JT1078-PASS] ch={} {:?} pass-through with RTP depack (corrected from {:?}), {}B, rtp_ts_90k={}",
            channel_id,
            corrected_data_type,
            data_type,
            frame.len(),
            rtp_timestamp_90k
        );
        // [RTP-透传改造] 返回 (Annex-B 数据, 90kHz PTS) 二元组
        Some((frame, rtp_timestamp_90k))
    }

    /// [P0 B.5] 对完整帧数据执行 RTP 解包
    ///
    /// 获取指定流的 FuAssembler 实例，对数据进行 depacketize_rtp_to_annexb 处理。
    /// 如果结果为空（可能是未完成的 FU-A 分片），返回 None。
    ///
    /// [RTP-透传改造] 接受 rtp_timestamp_90k 参数并透传；返回 (Annex-B, 90kHz PTS) 二元组。
    async fn depacketize_complete_frame(
        &self,
        stream_key: &str,
        data: &[u8],
        rtp_timestamp_90k: u64,
    ) -> Option<(Vec<u8>, u64)> {
        let mut fu_assemblers = self.fu_assemblers.write().await;
        let fu = fu_assemblers.entry(stream_key.to_string())
            .or_insert_with(FuAssembler::new);
        let result = depacketize_rtp_to_annexb(data, fu, rtp_timestamp_90k);

        if result.is_empty() {
            debug!(
                "[JT1078-RTP] stream={} RTP depacketization returned empty (incomplete FU-A?), input={}B, rtp_ts_90k={}",
                stream_key,
                data.len(),
                rtp_timestamp_90k
            );
            return None;
        }
        // [RTP-透传改造] 返回 (Annex-B, 90kHz PTS) 二元组
        Some((result, rtp_timestamp_90k))
    }

    /// 处理分包帧（JT1078应用层分包）
    ///
    /// 部分厂商终端实际抓包验证表明，其分包帧的 payload 直接为 H.264 裸数据，
    /// 不包含标准文档中的"分包总数/分包序号/时间戳"4字节头。
    ///
    /// 重组策略（隐式边界检测）：
    /// 1. 每个分包缓存 payload；
    /// 2. 若当前分包以 H.264 起始码开头且缓冲区已有数据，说明上一个 NAL/帧结束，
    ///    立即将缓存内容组装为一个完整帧并推入输出；
    /// 3. 若分包标记为尾包（last_packet），也立即组装并推送；
    /// 4. 否则继续缓存等待。
    async fn process_fragmented_frame(
        &self,
        sim: &str,
        channel_id: u8,
        frame: &Jt1078Frame,
        rtp_timestamp_90k: u64,
    ) -> Option<(Vec<u8>, u64)> {
        use crate::protocols::jt1078::subpackage::{ATOMIC, FIRST, LAST, MIDDLE};

        let data_type = frame.header.get_video_data_type();
        let flags = frame.header.parse_frame_flags();
        let frame_no = frame.header.last_frame_interval;

        // [xiaoyu 移植 v1.3] vendor FrameFlags (first/last bool) → subpackage_mark (0/1/2/3)
        //   对齐 xiaoyu take_rtp_payload(mark, body) 状态机语义：
        //   (first=true, last=true)=ATOMIC  (first=true, last=false)=FIRST
        //   (first=false, last=true)=LAST   (first=false, last=false)=MIDDLE
        let subpackage_mark: u8 = match (flags.first_packet, flags.last_packet) {
            (true, true) => ATOMIC,
            (true, false) => FIRST,
            (false, true) => LAST,
            (false, false) => MIDDLE,
        };

        self.process_fragmented_payload(
            sim,
            channel_id,
            data_type,
            frame_no,
            frame.payload.clone(),
            subpackage_mark,
            rtp_timestamp_90k,
        )
        .await
    }

    /// [P0 B.1] 分包重组核心逻辑（与帧头变体无关，国标/厂商分包均走此路径）
    ///   所有 HashMap 入口使用 `{sim}:{ch}` 复合 key，避免多设备同逻辑通道号串流。
    ///
    /// [P0 B.5] 集成 RTP 解包：重组后的完整数据先通过 depacketize_rtp_to_annexb 处理，
    ///   确保 FU-A/STAP-A 分片正确拼接后再输出。
    ///
    /// [xiaoyu 移植 v1.3] 基于 subpackage_mark (0/1/2/3) 的状态机重组，
    ///   对齐 xiaoyu server/src/stream.rs StreamState::take_rtp_payload(mark, body)：
    ///   - ATOMIC(0)  : 完整帧，直接 depacketize
    ///   - FIRST(1)   : clear buffer + extend + 返回 None（关键：原 carptms 缺此 clear 导致跨帧串流）
    ///   - MIDDLE(3)  : extend + 返回 None；若 buffer 空（首包丢失）则丢弃避免半帧污染
    ///   - LAST(2)    : extend + take + depacketize + 返回完整数据
    ///
    /// [xiaoyu 移植 v1.3 修复] 移除 parse_standard_fragment_header 启发式拦截。
    ///   原代码在进入状态机前先调用 parse_standard_fragment_header 做启发式判断，
    ///   其条件（total>0 && seq<total）过于脆弱，合法 H.264 NAL 头（如 0x02 0x00 0x00 0x01）
    ///   被误判为分包头 → 前 4 字节剥离 → IDR 帧损坏 → 后端丢弃 → 前端只收 P 帧 → 花屏。
    /// 修复：looks_like_video_nal 防护，仅当 payload 明显不是视频 NAL 时才走标准包头路径。
    ///
    /// [RTP-透传改造] 接受 `rtp_timestamp_90k: u64` 参数，透传到 depacketize_complete_frame。
    ///   返回 (Annex-B, 90kHz PTS) 二元组。
    async fn process_fragmented_payload(
        &self,
        sim: &str,
        channel_id: u8,
        data_type: VideoDataType,
        _frame_no: u16,
        payload: Vec<u8>,
        subpackage_mark: u8,
        rtp_timestamp_90k: u64,
    ) -> Option<(Vec<u8>, u64)> {
        use crate::protocols::jt1078::subpackage::{ATOMIC, FIRST, LAST, MIDDLE};

        // [P0 B.1] 复合 stream_key（全局唯一），格式与 xiaoyu stream_key 对齐：`sim:ch`
        let stream_key = format!("{}:{}", sim, channel_id);
        debug!(
            "[JT1078-FRAG] stream={} fragment: data_type={:?}, payload_size={}, mark={}, rtp_ts_90k={}",
            stream_key,
            data_type,
            payload.len(),
            subpackage_mark,
            rtp_timestamp_90k
        );

        // =====================================================================
        // ★ [QA根因一修复] 删除 parse_standard_fragment_header 单包拦截。
        //
        //   旧逻辑（双路径分流，CH2花屏直接原因）：
        //     先按字节启发式检测"是否像 JT1078 §5.4 标准 4/8/16B 分包头"，
        //     命中则走 process_standard_fragmented_frame(total,seq,ts,offset)，
        //     否则走 subpackage_mark ATOMIC/FIRST/MIDDLE/LAST 状态机。
        //     → 同一张大帧（123片×~950B ≈ 117KB IDR）分片被随机分到两条路径，
        //       mark 状态机看不到 FIRST 导致 1314 次缺首包 + 1340 次缓冲超时，
        //       最终大 IDR 被撕裂丢弃，解码器只靠残缺参考帧硬解 P 帧 → 花屏。
        //
        //   新策略（1:1 对齐 xiaoyu take_rtp_payload）：
        //     分包只按 JT1078 帧头 subpackage_mark 状态机，绝不把 payload 字节
        //     当作分包头猜测。如果将来终端真的带 4B/8B 私有头，先连续 3 片
        //     "total/seq 严格自洽"验证后再启用，禁止单包字节猜测。
        // =====================================================================

        let mut fragmented_buffers = self.fragmented_buffers.write().await;

        // Phase 4: 清理超时缓冲区（10秒TTL）
        fragmented_buffers.retain(|sk, buf| {
            if buf.is_expired() {
                warn!(
                    "[JT1078-FRAG] stream={} fragment buffer expired after {}s ({} bytes), cleaning up",
                    sk,
                    buf.created_at.elapsed().as_secs(),
                    buf.current_size
                );
                false
            } else {
                true
            }
        });

        let frag_buf = fragmented_buffers
            .entry(stream_key.clone())
            .or_insert_with(FragmentedFrameBuffer::new);

        // [xiaoyu 移植 v1.3] mark 状态机
        match subpackage_mark {
            ATOMIC => {
                // 原子包：完整 RTP payload，直接 depacketize
                drop(fragmented_buffers);
                self.depacketize_complete_frame(&stream_key, &payload, rtp_timestamp_90k).await
            }
            FIRST => {
                // 首包：clear + extend + 等待 middle/last（关键修复：原 carptms 缺 clear 导致跨帧串流）
                let _ = frag_buf.take_fragments(); // clear buffer
                let _ = frag_buf.add_fragment(payload);
                debug!(
                    "[JT1078-FRAG] stream={} FIRST mark: cleared & buffered, awaiting middle/last",
                    stream_key
                );
                None
            }
            MIDDLE => {
                // 中包：extend + 等待 last；若首包丢失(buffer 空)则丢弃避免半帧污染
                if frag_buf.is_empty() {
                    warn!(
                        "[JT1078-FRAG] stream={} MIDDLE arrived but buffer empty (first lost?), dropping {}B to prevent half-frame pollution",
                        stream_key,
                        payload.len()
                    );
                    return None;
                }
                let _ = frag_buf.add_fragment(payload);
                debug!(
                    "[JT1078-FRAG] stream={} MIDDLE mark: buffered, {} fragments so far",
                    stream_key,
                    frag_buf.fragments.len()
                );
                None
            }
            LAST => {
                // 尾包：extend + take + depacketize + 输出
                // 若首包/中包都丢失(buffer 空)，尝试单独 depacketize（防止纯尾包场景丢帧）
                if frag_buf.is_empty() {
                    drop(fragmented_buffers);
                    warn!(
                        "[JT1078-FRAG] stream={} LAST arrived but buffer empty (first/middle lost?), trying standalone {}B",
                        stream_key,
                        payload.len()
                    );
                    return self.depacketize_complete_frame(&stream_key, &payload, rtp_timestamp_90k).await;
                }
                let _ = frag_buf.add_fragment(payload);
                let fragments = frag_buf.take_fragments();
                let frag_count = fragments.len();
                drop(fragmented_buffers);

                let complete_data: Vec<u8> = fragments.into_iter().flatten().collect();
                let frame_data = self.depacketize_complete_frame(&stream_key, &complete_data, rtp_timestamp_90k).await;
                if frame_data.is_some() {
                    debug!(
                        "[JT1078-FRAG] stream={} LAST mark: mark-driven output, {} fragments → {}B, rtp_ts_90k={}",
                        stream_key,
                        frag_count,
                        complete_data.len(),
                        rtp_timestamp_90k
                    );
                }
                frame_data
            }
            other => {
                warn!(
                    "[JT1078-FRAG] stream={} unknown subpackage_mark={}, dropping {}B",
                    stream_key,
                    other,
                    payload.len()
                );
                None
            }
        }
    }

    /// [P0 B.1] 处理标准分包帧（JT/T 1078-2016 §5.4 带序号化重组）
    ///
    /// 与隐式重组不同，标准模式根据分包头中的总包数和序号进行有序重组，
    /// 支持乱序到达的分片按序号排列后拼接。
    ///
    /// [P0 B.1] 所有 HashMap 入口改为 `{sim}:{ch}` 复合 stream_key，
    ///   防止多终端同样 logic_channel（如 ch=1 为默认）时标准分包跨设备串流。
    ///
    /// [RTP-透传改造] 接受 `rtp_timestamp_90k: u64` 参数，透传到 process_complete_frame_with_header。
    #[allow(clippy::too_many_arguments)]
    async fn process_standard_fragmented_frame(
        &self,
        stream_key: &str,
        sim: &str,
        channel_id: u8,
        payload: &[u8],
        data_type: VideoDataType,
        frame_no: u16,
        total_packets: u8,
        seq: u8,
        timestamp: u16,
        data_offset: usize,
        rtp_timestamp_90k: u64,
    ) -> Option<(Vec<u8>, u64)> {
        let fragment_data = payload[data_offset..].to_vec();

        debug!(
            "[JT1078-FRAG-STD] stream={} seq={}/{} ts={} data_len={}",
            stream_key,
            seq,
            total_packets,
            timestamp,
            fragment_data.len()
        );

        let mut std_buffers = self.standard_fragmented_buffers.write().await;

        // 清理超时缓冲区
        std_buffers.retain(|sk, buf| {
            if buf.is_expired() {
                warn!(
                    "[JT1078-FRAG-STD] stream={} standard fragment buffer expired after {}s, cleaning up",
                    sk, buf.ttl_secs
                );
                false
            } else {
                true
            }
        });

        // 首包（seq=0）时创建新缓冲区
        if seq == 0 {
            std_buffers.insert(
                stream_key.to_string(),
                StandardFragmentedFrameBuffer::new(total_packets, timestamp),
            );
        }

        let buffer = match std_buffers.get_mut(stream_key) {
            Some(buf) => buf,
            None => {
                // seq!=0 但缓冲区不存在（可能首包丢失），创建降级缓冲区
                warn!(
                    "[JT1078-FRAG-STD] stream={} seq={} arrived without first packet, creating degraded buffer (total={})",
                    stream_key, seq, total_packets
                );
                std_buffers.insert(
                    stream_key.to_string(),
                    StandardFragmentedFrameBuffer::new(total_packets, timestamp),
                );
                match std_buffers.get_mut(stream_key) {
                    Some(buf) => buf,
                    None => {
                        error!("[JT1078-FRAG-STD] stream={} failed to create degraded buffer, dropping fragment", stream_key);
                        return None;
                    },
                }
            },
        };

        // 添加当前分片
        let is_complete = buffer.add_packet(seq, fragment_data);

        if is_complete {
            let complete_payload = buffer.assemble();
            std_buffers.remove(stream_key);
            debug!(
                "[JT1078-FRAG-STD] stream={} all {} packets received, assembled {} bytes, rtp_ts_90k={}",
                stream_key,
                total_packets,
                complete_payload.len(),
                rtp_timestamp_90k
            );
            self.process_complete_frame_with_header(
                sim,
                channel_id,
                data_type,
                frame_no,
                complete_payload,
                stream_key,
                rtp_timestamp_90k,
            )
            .await
        } else {
            None
        }
    }

    // ============================================================
    // RTP 转换（保留，用于 WebRTC/SIP 网关）
    // ============================================================

    fn generate_ssrc(channel_id: u8) -> u32 {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};
        let mut hasher = DefaultHasher::new();
        channel_id.hash(&mut hasher);
        hasher.finish() as u32
    }

    /// 将单个视频帧转换为 RTP 包序列
    ///
    /// 对外 `pub` API 为保持向后兼容，仍按 `channel_id` 作为逻辑区分，
    /// 内部 `rtp_sequence` / `timestamp` 已改为 HashMap<String, _>，
    /// 因此这里用 channel_id.to_string() 作为退化 key（外部没传 sim，
    /// WebRTC/SIP 网关调用方通常按单设备单连接使用此函数，退化无功能影响）。
    pub async fn frame_to_rtp(
        &self,
        channel_id: u8,
        frame_data: Vec<u8>,
        marker: bool,
    ) -> Vec<RtpPacket> {
        let mut packets = Vec::new();
        let max_payload = 1400; // 标准以太网 MTU - RTP/UDP/IP 开销
        let legacy_key = channel_id.to_string();

        let mut seq = {
            let mut seq_map = self.rtp_sequence.write().await;
            let seq = seq_map.entry(legacy_key.clone()).or_insert(0);
            *seq = seq.wrapping_add(1);
            *seq
        };

        let timestamp = {
            let mut ts_map = self.timestamp.write().await;
            let ts = ts_map.entry(legacy_key).or_insert(0);
            *ts = ts.wrapping_add(90000 / 25); // 假设 25fps, 90kHz 时钟
            *ts
        };

        let ssrc = Self::generate_ssrc(channel_id);

        for chunk in frame_data.chunks(max_payload) {
            let is_last = chunk.as_ptr() as usize + chunk.len()
                >= frame_data.as_ptr() as usize + frame_data.len();

            packets.push(RtpPacket {
                version: 2,
                padding: false,
                extension: false,
                csrc_count: 0,
                marker: marker && is_last,
                payload_type: 96, // dynamic payload type for H.264
                sequence: seq,
                timestamp,
                ssrc,
                payload: Bytes::copy_from_slice(chunk),
                csrc: Vec::new(),
                extension_header: None,
            });

            seq = seq.wrapping_add(1);
        }

        packets
    }

    /// 将 JT1078 帧转换为 RTP 包（完整流程）
    pub async fn process_frame_to_rtp(&self, data: &[u8]) -> Vec<RtpPacket> {
        let mut rtp_packets = Vec::new();

        if let Some(frame) = self.process_frame(data).await {
            if data.len() >= 16 {
                // [改动3] 通道号统一用 Jt1078ParsedFrame 解析（国标 data[14]，厂商 data[5]&0x1F）
                let channel_id = Jt1078ParsedFrame::parse(data)
                    .map(|f| f.logic_channel())
                    .unwrap_or_else(|| data[5] & 0x1F);
                let packets = self.frame_to_rtp(channel_id, frame, true).await;
                rtp_packets.extend(packets);
            }
        }

        rtp_packets
    }
}

impl Default for Jt1078StreamHandler {
    fn default() -> Self {
        Self::new()
    }
}

// ============================================================
// 测试
// ============================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_process_frame() {
        let handler = Jt1078StreamHandler::new();

        // 创建一个模拟的JT1078 I帧
        let mut frame_data = vec![0x30, 0x31, 0x63, 0x64]; // 起始标识符
        frame_data.push(0x00); // 数据类型: I帧 (JT1078-2016: V=0)
        frame_data.push(0x00); // 逻辑通道号: 0
        frame_data.extend_from_slice(&[0u8; 11]); // 帧属性和其他字段
        frame_data.extend_from_slice(b"test_frame_payload"); // 负载数据

        let result = handler.process_frame(&frame_data).await;
        assert!(result.is_some());
    }

    #[tokio::test]
    async fn test_frame_to_rtp() {
        let handler = Jt1078StreamHandler::new();

        let frame_data = vec![0u8; 1500]; // 大于RTP负载大小
        let rtp_packets = handler.frame_to_rtp(0, frame_data, true).await;

        assert!(!rtp_packets.is_empty());
        assert_eq!(rtp_packets.len(), 2); // 应该分成2个RTP包
        assert!(
            rtp_packets
                .last()
                .expect("rtp_packets should have last element")
                .marker
        );
    }

    #[test]
    fn test_standard_fragment_buffer_ordered_reassembly() {
        let mut buf = StandardFragmentedFrameBuffer::new(3, 1000);

        // 按顺序添加 3 个分片
        assert!(!buf.add_packet(0, vec![0x01, 0x02]));
        assert!(!buf.add_packet(1, vec![0x03, 0x04]));
        assert!(buf.add_packet(2, vec![0x05, 0x06]));

        assert!(buf.is_complete());
        let assembled = buf.assemble();
        assert_eq!(assembled, vec![0x01, 0x02, 0x03, 0x04, 0x05, 0x06]);
    }

    #[test]
    fn test_standard_fragment_buffer_out_of_order() {
        let mut buf = StandardFragmentedFrameBuffer::new(3, 1000);

        // 乱序到达：1, 2, 0
        assert!(!buf.add_packet(1, vec![0x03, 0x04]));
        assert!(!buf.add_packet(2, vec![0x05, 0x06]));
        assert!(buf.add_packet(0, vec![0x01, 0x02]));

        assert!(buf.is_complete());
        // 重组后应按序号排列
        let assembled = buf.assemble();
        assert_eq!(assembled, vec![0x01, 0x02, 0x03, 0x04, 0x05, 0x06]);
    }

    #[test]
    fn test_parse_standard_fragment_header_valid() {
        // 标准分包头: total=3, seq=1, ts=0x1234
        let payload = vec![0x03, 0x01, 0x12, 0x34, 0xAA, 0xBB];
        let result = parse_standard_fragment_header(&payload);
        assert!(result.is_some());
        let (total, seq, ts, offset) = result.unwrap();
        assert_eq!(total, 3);
        assert_eq!(seq, 1);
        assert_eq!(ts, 0x1234);
        assert_eq!(offset, 4);
    }

    #[test]
    fn test_parse_standard_fragment_header_h264_startcode() {
        // H.264 起始码不应被误判为分包头
        let payload = vec![0x00, 0x00, 0x00, 0x01, 0x67, 0x42];
        let result = parse_standard_fragment_header(&payload);
        assert!(result.is_none(), "H.264 起始码不应被识别为标准分包头");
    }

    #[test]
    fn test_parse_standard_fragment_header_too_short() {
        let payload = vec![0x03, 0x01, 0x12];
        let result = parse_standard_fragment_header(&payload);
        assert!(result.is_none(), "过短的 payload 不应被识别");
    }

    #[test]
    fn test_parse_standard_fragment_header_invalid_seq() {
        // seq >= total，无效
        let payload = vec![0x02, 0x05, 0x12, 0x34, 0xAA];
        let result = parse_standard_fragment_header(&payload);
        assert!(result.is_none(), "seq >= total 应返回 None");
    }

    // ============================================================
    // 加密+压缩+标准分包重组 集成测试
    // ============================================================

    #[test]
    #[ignore = "Jt1078FrameCrypto/compress/decompress not yet implemented in protocols::jt1078"]
    fn test_encrypted_fragment_roundtrip() {
        // TODO: 待 Jt1078FrameCrypto / compress_frame_body / decompress_frame_body 实现后启用
        /*
        let plaintext = b"Hello JT1078 AES+gzip+Fragment Test Payload Data! \
                         This simulates an H.264 I-frame payload with \
                         some redundant patterns for gzip to compress.";

        let compressed = compress_frame_body(plaintext).expect("gzip 压缩应成功");
        assert!(!compressed.is_empty(), "压缩后数据不应为空");
        assert_ne!(compressed, plaintext, "压缩后数据应与原文不同");

        let key: [u8; 16] = [0x13, 0x80, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00,
                              0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01];
        let crypto = Jt1078FrameCrypto::new(key);
        let encrypted = crypto.encrypt(&compressed).expect("AES 加密应成功");
        assert!(!encrypted.is_empty(), "加密后数据不应为空");

        let total_packets: u8 = 3;
        let timestamp: u16 = 0x1234;
        let payload_per_packet = (encrypted.len() + total_packets as usize - 1) / total_packets as usize;
        let mut fragments: Vec<Vec<u8>> = Vec::new();

        for seq in 0..total_packets {
            let start = seq as usize * payload_per_packet;
            let end = std::cmp::min(start + payload_per_packet, encrypted.len());
            let chunk = &encrypted[start..end];
            let mut fragment_payload = vec![total_packets, seq];
            fragment_payload.extend_from_slice(&timestamp.to_be_bytes());
            fragment_payload.extend_from_slice(chunk);
            let parsed = parse_standard_fragment_header(&fragment_payload);
            assert!(parsed.is_some(), "分包头应被正确解析 (seq={})", seq);
            let (t, s, ts, offset) = parsed.unwrap();
            assert_eq!(t, total_packets);
            assert_eq!(s, seq);
            assert_eq!(ts, timestamp);
            assert_eq!(offset, 4);
            fragments.push(fragment_payload);
        }

        let mut buf = StandardFragmentedFrameBuffer::new(total_packets, timestamp);
        assert!(!buf.add_packet(2, fragments[2].split_off(4)));
        assert!(!buf.add_packet(0, fragments[0].split_off(4)));
        assert!(buf.add_packet(1, fragments[1].split_off(4)));
        assert!(buf.is_complete());
        let assembled = buf.assemble();
        assert_eq!(assembled.len(), encrypted.len());
        assert_eq!(assembled, encrypted);
        let decrypted = crypto.decrypt(&assembled).expect("AES 解密应成功");
        assert_eq!(decrypted.len(), compressed.len());
        let decompressed = decompress_frame_body(&decrypted).expect("gzip 解压应成功");
        assert_eq!(decompressed, plaintext);
        */
    }

    #[test]
    #[ignore = "Jt1078FrameCrypto not yet implemented in protocols::jt1078"]
    fn test_encrypted_fragment_single_packet() {
        // TODO: 待 Jt1078FrameCrypto 实现后启用
        /*
        let plaintext = b"Single packet test!!!!!!";
        let key: [u8; 16] = [0x42; 16];
        let crypto = Jt1078FrameCrypto::new(key);
        let encrypted = crypto.encrypt(plaintext).unwrap();
        let mut fragment = vec![1u8, 0u8];
        fragment.extend_from_slice(&0xABCDu16.to_be_bytes());
        fragment.extend_from_slice(&encrypted);
        let parsed = parse_standard_fragment_header(&fragment);
        assert!(parsed.is_some());
        let mut buf = StandardFragmentedFrameBuffer::new(1, 0xABCD);
        let complete = buf.add_packet(0, fragment.split_off(4));
        assert!(complete);
        assert!(buf.is_complete());
        let assembled = buf.assemble();
        assert_eq!(assembled, encrypted);
        let decrypted = crypto.decrypt(&assembled).unwrap();
        assert_eq!(decrypted, plaintext);
        */
    }

    #[test]
    fn test_encrypted_fragment_missing_packet_detection() {
        let mut buf = StandardFragmentedFrameBuffer::new(3, 1000);

        // 只发送 2 个包，缓冲区不应标记为完成
        assert!(!buf.add_packet(0, vec![0x01]));
        assert!(!buf.add_packet(1, vec![0x02]));
        assert!(!buf.is_complete(), "缺少第3包时不应标记为完成");

        // 添加最后一包后应完成
        assert!(buf.add_packet(2, vec![0x03]));
        assert!(buf.is_complete());

        let assembled = buf.assemble();
        assert_eq!(assembled, vec![0x01, 0x02, 0x03]);
    }

    // ============================================================
    // proptest 属性测试 (P2 #9)
    // ============================================================

    #[cfg(test)]
    mod proptest_tests {
        use super::*;
        use proptest::prelude::*;
        // Jt1078FrameCrypto/compress/decompress 尚未在 protocols::jt1078 中实现
        // 当前 proptest 仅测试分包头解析和重组，不依赖加密/压缩

        // 属性 1: 标准分包头解析 — 任何合法的 [total, seq, ts_hi, ts_lo, ...] 都能被正确解析
        proptest! {
            #[test]
            fn prop_parse_standard_fragment_header_valid(
                total in 1u8..=10u8,
                seq in 0u8..=9u8,
                ts in 0u16..=65535u16,
                payload_bytes in any::<Vec<u8>>(),
            ) {
                // seq 必须 < total 才是合法的
                if seq >= total {
                    return Ok(());
                }
                let mut payload = vec![total, seq];
                payload.extend_from_slice(&ts.to_be_bytes());
                payload.extend_from_slice(&payload_bytes);

                if payload.len() >= 5 {
                    let result = parse_standard_fragment_header(&payload);
                    prop_assert!(result.is_some(), "合法分包头应被解析");
                    let (t, s, ts_parsed, offset) = result.unwrap();
                    prop_assert_eq!(t, total);
                    prop_assert_eq!(s, seq);
                    prop_assert_eq!(ts_parsed, ts);
                    prop_assert_eq!(offset, 4);
                }
            }
        }

        // 属性 2: 标准分包重组 — 乱序到达后重组结果与原始密文完全一致
        proptest! {
            #[test]
            fn prop_standard_fragment_reassembly_order_independent(
                total in 1u8..=5u8,
                ts in 0u16..=65535u16,
                data in any::<Vec<u8>>(),
                shuffle_seed in any::<u64>(),
            ) {
                // 将数据分成 total 个分片
                let chunk_size = (data.len() + total as usize - 1) / total as usize;
                let mut fragments: Vec<(u8, Vec<u8>)> = Vec::new();
                for seq in 0..total {
                    let start = seq as usize * chunk_size;
                    let end = std::cmp::min(start + chunk_size, data.len());
                    let chunk = if start < data.len() { data[start..end].to_vec() } else { vec![] };
                    fragments.push((seq, chunk));
                }

                // 确定性打乱顺序
                use std::collections::hash_map::DefaultHasher;
                use std::hash::{Hash, Hasher};
                let mut hasher = DefaultHasher::new();
                shuffle_seed.hash(&mut hasher);
                let shuffle_key = hasher.finish();
                let mut shuffled = fragments.clone();
                // Fisher-Yates shuffle (deterministic)
                let mut rng_state = shuffle_key;
                for i in (1..shuffled.len()).rev() {
                    rng_state = rng_state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                    let j = (rng_state >> 33) as usize % (i + 1);
                    shuffled.swap(i, j);
                }

                let mut buf = StandardFragmentedFrameBuffer::new(total, ts);
                for (seq, chunk) in &shuffled {
                    buf.add_packet(*seq, chunk.clone());
                }

                prop_assert!(buf.is_complete(), "所有分片应接收完成");
                let assembled = buf.assemble();
                prop_assert_eq!(assembled, data, "乱序重组结果应与原始数据一致");
            }
        }

        // 属性 3-5: AES/gzip/全管线 — 待 Jt1078FrameCrypto/compress/decompress 实现后启用
        // proptest 3: AES roundtrip (commented out - symbols not available)
        // proptest 4: gzip roundtrip (commented out - symbols not available)
        // proptest 5: full pipeline (commented out - symbols not available)
    }
}
