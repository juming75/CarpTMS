//! / MediaHub - 媒体核心路由层
//!
//! 基于《全栈Rust车载视频网关架构设计指南》第3章设计
//! 核心职责：
//! 1. 统一管理所有视频流的生命周期
//! 2. 维护GOP缓存，支持快速首屏渲染
//! 3. 基于tokio::sync::broadcast实现零拷贝多订阅者分发
//! 4. 音视频时间戳同步（Audio Master模式）
//! 5. 流超时自动淘汰（防止内存泄漏）

use bytes::Bytes;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, RwLock};
use tracing::{debug, info, trace, warn};

use crate::video::h264_nalu::{FuAReassembler, H264NaluUnit};
use super::stream_id::StreamId;
use super::{detect_codec_from_bitstream, CodecDetectConfidence, VideoCodec};

/// 视频数据类型（与JT1078协议对齐）
/// 统一类型：以 protocols::jt1078::VideoDataType 为唯一真源
pub use crate::protocols::jt1078::VideoDataType;

// ============================================================================
// ★ [xiaoyu移植 v1.0] 后端视频流真实码流感知核心组件（直接对应 xiaoyu/h264.rs + stream.rs）
// 目标：面对不靠谱的终端标志位，从真实NAL数据做编码嗅探、参数集缓存、垃圾帧过滤、关键帧前缀拼接
// ============================================================================

/// [xiaoyu 1:1 对齐] 滤除垃圾帧：IDR/关键帧最小字节数
/// 严格对齐 xiaoyu/server/src/stream.rs L217 + xiaoyu/index.html L530：MIN_IDR_BYTES = 800。
/// 真实 640×360 IDR 至少 2~20KB，800B 压住小残片/假 IDR，不会误杀。
/// ★ 之前根据 carptms/My_client/public/xiaoyu.html 过时副本改成 80 是错的，
///   真实 xiaoyu 源码（D:\studying\Carpvideo\xiaoyu）就是 800。
const MIN_IDR_BYTES: usize = 800;
/// [xiaoyu移植 v2] 滤除垃圾帧：普通 P slice 最小字节数（对齐 xiaoyu stream.rs 48B 门限）
const MIN_P_BYTES: usize = 48;
/// [xiaoyu移植] 可信 HEVC 参数集长度上限（宽松）：真正的 VPS/SPS/PPS ≤ 256B
/// 用于 is_param_only_nal 判断"是否为参数集 NAL"
const PLAUSIBLE_HEVC_PARAM_MAX: usize = 256;
/// [xiaoyu 1:1 对齐] HEVC 参数集强证据上限：≤ 96B 才被视为可靠的 VPS/SPS/PPS
/// 用于 codec 嗅探锁定和 NAL 排序（对齐 xiaoyu: nal.len() <= 96）
const HEVC_PARAM_STRONG_MAX: usize = 96;
/// [xiaoyu移植] 可信 H264 参数集长度区间（SPS 通常 8-128B，PPS 2-64B）
const PLAUSIBLE_AVC_PARAM_MIN: usize = 4;
const PLAUSIBLE_AVC_PARAM_MAX: usize = 512;

/// [xiaoyu移植] H.264 AVC NAL type（byte[0] & 0x1F）
#[inline]
fn avc_nal_type(nal: &[u8]) -> u8 {
    if nal.is_empty() { 0xFF } else { nal[0] & 0x1F }
}

/// [xiaoyu移植 v1.1] 服务端 FU-A 分片跨帧重组
///
/// 输入裸 NAL 列表（不含起始码），将 type=28 (FU-A) 分片喂入重组器跨帧拼装：
/// - 重组完成：输出完整 NAL（去掉 Annex-B 起始码，恢复裸 NAL 形态，供后续 to_annex_b 统一加头）
/// - 重组未完成：分片被吞掉（绝不外泄给前端/GOP/参数集缓存）
/// - 非分片 NAL：原样通过
///
/// 对应 xiaoyu server/src/stream.rs 的 FuAssembler::push（服务端重组哲学）。
fn reassemble_fu_a_fragments(
    raw_nals: Vec<Vec<u8>>,
    fu: &mut FuAReassembler,
) -> Vec<Vec<u8>> {
    let mut out: Vec<Vec<u8>> = Vec::with_capacity(raw_nals.len() + 1);
    for nal in raw_nals {
        // 只重组 FU-A（type=28）。FU-B(29) 带 2 字节 DON，process_fu_a 不识别，保持透传原状
        if avc_nal_type(&nal) != 28 {
            out.push(nal);
            continue;
        }
        if nal.len() < 2 {
            trace!("[FU-A] fragment too short ({}B), dropped", nal.len());
            continue;
        }
        // 裸 NAL 布局: [FU indicator(1B)][FU header(1B)][payload...]
        // rbsp() = data[start_code_len+1 ..] = data[1..] = [FU header][payload]
        let unit = H264NaluUnit::new(0, nal[0], nal);
        if let Some(complete_annexb) = fu.process_fu_a(&unit) {
            // process_fu_a 返回 [00 00 00 01][完整NAL] → 去掉起始码恢复裸 NAL
            if complete_annexb.len() > 4 {
                let nal_type = complete_annexb[4] & 0x1F;
                debug!(
                    "[FU-A] reassembled NAL type={} len={}B",
                    nal_type,
                    complete_annexb.len() - 4
                );
                out.push(complete_annexb[4..].to_vec());
            }
        }
        // 未完成分片被吞掉：不进入嗅探/排序/过滤/GOP，避免半帧污染后续管线
    }
    out
}

/// [xiaoyu移植] H.265/HEVC NAL type（(byte[0] >> 1) & 0x3F）
#[inline]
fn hevc_nal_type(nal: &[u8]) -> u8 {
    if nal.is_empty() { 0xFF } else { (nal[0] >> 1) & 0x3F }
}

/// [xiaoyu移植] Split a buffer that may contain one or more Annex-B NALs (start codes 00 00 00 01 / 00 00 01).
/// Returns bare NAL units (without start codes). Handles both leading-start-code and "first NAL bare" packs.
fn split_annex_b(data: &[u8]) -> Vec<Vec<u8>> {
    if data.is_empty() { return Vec::new(); }
    // (start-code-first-byte index, first-nal-byte-after-start-code index)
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
        // No start codes at all → assume whole buffer is one bare NAL (common after FU strip)
        return vec![data.to_vec()];
    }
    let mut out = Vec::new();
    // Any payload before the first start code is itself a NAL
    if sc[0].0 > 0 {
        out.push(data[..sc[0].0].to_vec());
    }
    for (idx, &(_sc_at, nal_at)) in sc.iter().enumerate() {
        let end = sc.get(idx + 1).map(|(next_sc, _)| *next_sc).unwrap_or(data.len());
        if end > nal_at {
            out.push(data[nal_at..end].to_vec());
        }
    }
    out
}

/// [xiaoyu移植] 将裸 NAL 包装为 Annex-B 格式（前缀 00 00 00 01）
fn to_annex_b(nal: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(nal.len() + 4);
    v.extend_from_slice(&[0, 0, 0, 1]);
    v.extend_from_slice(nal);
    v
}

/// [xiaoyu移植] 参数集缓存：H.264 SPS+PPS 或 H.265 VPS+SPS+PPS。
/// 关键帧发送前拼接 prefix，保证中途订阅客户端拿到完整参数集即可解码。
#[derive(Default, Clone)]
pub(crate) struct SpsPpsCache {
    vps: Option<Vec<u8>>,  // H.265 only
    sps: Option<Vec<u8>>,
    pps: Option<Vec<u8>>,
    hevc: bool,
}

impl SpsPpsCache {
    fn new() -> Self { Self::default() }

    /// 喂入一个 NAL（裸NAL，不含起始码），按当前 hevc 标识缓存对应参数集
    fn feed(&mut self, nal: &[u8], hevc: bool) {
        self.hevc = hevc;
        if hevc {
            match hevc_nal_type(nal) {
                32 => self.vps = Some(nal.to_vec()),
                33 => self.sps = Some(nal.to_vec()),
                34 => self.pps = Some(nal.to_vec()),
                _ => {}
            }
        } else {
            match avc_nal_type(nal) {
                7 => self.sps = Some(nal.to_vec()),
                8 => self.pps = Some(nal.to_vec()),
                _ => {}
            }
        }
    }

    /// 拼接所有已缓存参数集的 Annex-B prefix（00 00 00 01 + NAL + ...）
    fn prefix(&self) -> Vec<u8> {
        let mut v = Vec::new();
        if let Some(vps) = &self.vps {
            v.extend_from_slice(&to_annex_b(vps));
        }
        if let Some(sps) = &self.sps {
            v.extend_from_slice(&to_annex_b(sps));
        }
        if let Some(pps) = &self.pps {
            v.extend_from_slice(&to_annex_b(pps));
        }
        v
    }

    /// 参数集是否完整（已可配置解码器）
    fn has_sps_pps(&self) -> bool {
        if self.hevc {
            self.vps.is_some() && self.sps.is_some() && self.pps.is_some()
        } else {
            self.sps.is_some() && self.pps.is_some()
        }
    }
}

/// [xiaoyu移植] 判断是否仅为参数集 NAL（SPS/PPS/VPS 等不参与解码的元数据）
fn is_param_only_nal(nal: &[u8], hevc: bool) -> bool {
    if hevc {
        // HEVC VPS(32)/SPS(33)/PPS(34)，且真实尺寸不大才是参数
        matches!(hevc_nal_type(nal), 32 | 33 | 34) && nal.len() <= PLAUSIBLE_HEVC_PARAM_MAX
    } else {
        // H.264 SPS(7)/PPS(8)/SEI(6)/AUD(9)
        matches!(avc_nal_type(nal), 6 | 7 | 8 | 9)
    }
}

/// [xiaoyu 1:1 对齐] 判断是否为关键帧 NAL（真正可独立解码的 I 帧）
///
/// 对应 xiaoyu stream.rs is_key_nal() + h264::is_keyframe():
///   1. 先检查 H.264 IDR(type=5) — 无论 hevc 标志是否正确都能命中
///   2. 再 fallback 到 hevc_nal_type(19|20) — 仅当 hevc=true 时有效
///
/// 这种双重检查确保即使 codec 尚未锁定，H.264 IDR 帧也不会被误判为非关键帧。
fn is_key_nal(nal: &[u8], hevc: bool) -> bool {
    // H.264 IDR(type=5) — 最优先检查，不受 hevc 标志影响
    if avc_nal_type(nal) == 5 {
        return true;
    }
    // H.265 IDR_W_RADL(19) / IDR_N_LP(20) — 仅 hevc=true 时有效
    if hevc {
        matches!(hevc_nal_type(nal), 19 | 20)
    } else {
        false
    }
}

/// [xiaoyu移植] 单个NAL嗅探并更新 codec 状态（H264永不降级锁定）。
/// 命中强证据时返回 true（意味着 codec_locked 发生变化或被确认）。
fn sniff_nal_and_lock_codec(
    nal: &[u8],
    cur_codec: &mut VideoCodec,
    locked: &mut bool,
) -> bool {
    if nal.is_empty() { return false; }
    let avc_t = avc_nal_type(nal);
    let hevc_t = hevc_nal_type(nal);
    let mut changed = false;

    // ========== 强 H.264 证据（发现即锁定，且永远覆盖之前错误的 H265 假设）==========
    // H.264 SPS(type=7, 可信尺寸) 或 PPS(type=8, 可信尺寸)
    let avc_param_size_ok = nal.len() >= PLAUSIBLE_AVC_PARAM_MIN && nal.len() <= PLAUSIBLE_AVC_PARAM_MAX;
    if matches!(avc_t, 7 | 8) && avc_param_size_ok {
        let reason = format!("AVC SPS/PPS type={avc_t} len={}", nal.len());
        set_codec_locked(cur_codec, locked, VideoCodec::H264, &mut changed, &reason);
        return changed;
    }
    // H.264 大切片：IDR(type=5) 或 NonIDR(type=1)，长度 >256B 基本排除误判
    if matches!(avc_t, 1 | 5) && nal.len() > 256 {
        let reason = format!("AVC slice type={avc_t} len={}", nal.len());
        set_codec_locked(cur_codec, locked, VideoCodec::H264, &mut changed, &reason);
        return changed;
    }

    // 已经锁定 H264 → 绝不接受降级，直接返回
    if *locked && *cur_codec == VideoCodec::H264 {
        return false;
    }
    if *locked && *cur_codec == VideoCodec::H265 {
        // H265 已锁定，除非后续遇到 H264 强证据（上面已拦截），否则不改动
        return false;
    }

    // ========== H.265 证据：仅 unknown 时接受（绝不覆盖已有的 H.264 证据）==========
    // [xiaoyu 1:1 对齐] HEVC 参数集强证据上限用 96B（而非 256B）
    let hevc_param_size_ok = nal.len() >= 3 && nal.len() <= HEVC_PARAM_STRONG_MAX;
    let forbidden_ok = (nal[0] & 0x80) == 0;
    let no_avc_conflict = !matches!(avc_t, 1 | 5 | 6 | 7 | 8 | 9);
    if matches!(hevc_t, 32 | 33 | 34) && hevc_param_size_ok && forbidden_ok && no_avc_conflict {
        let reason = format!("HEVC param type={hevc_t} len={}", nal.len());
        set_codec_locked(cur_codec, locked, VideoCodec::H265, &mut changed, &reason);
    }
    changed
}

/// [xiaoyu移植] 单向锁定 codec：H264→H265 永远不允许。命中变化时打 info 日志。
fn set_codec_locked(
    cur_codec: &mut VideoCodec,
    locked: &mut bool,
    next: VideoCodec,
    changed: &mut bool,
    reason: &str,
) {
    // ★ 永不降级：H264 → H265 直接 return
    if *cur_codec == VideoCodec::H264 && *locked && next == VideoCodec::H265 {
        return;
    }
    let state_changed = *cur_codec != next || !*locked;
    *cur_codec = next;
    *locked = true;
    if state_changed {
        info!(
            "[VSM-xiaoyu-CODEC] sniff lock → {:?} (reason: {})",
            next, reason
        );
        *changed = true;
    }
}

// ============================================================================
// ★ [xiaoyu移植] 核心辅助组件结束
// ============================================================================


// ===================== Phase 6 submodules =====================
// gop_cache: GOP cache + stats; av_sync: A/V sync state machine;
// tests / phase5_e2e_tests: test modules.
mod av_sync;
mod gop_cache;

use av_sync::AvSyncState;
pub use av_sync::{AvSyncStatus, VideoSyncAction};
use gop_cache::GopCache;
pub use gop_cache::GopCacheStats;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod phase5_e2e_tests;

/// 编解码器类型
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodecType {
    H264,
    H265,
    Av1,
    AAC,
    G711A,
    G711U,
}

/// 包类型
#[derive(Debug, Clone, PartialEq)]
pub enum PacketType {
    Video(CodecType),
    Audio(CodecType),
}

/// NALU 元数据（Phase 3.2: 后端解析一次，前端免重复解析）
#[derive(Debug, Clone, serde::Serialize)]
pub struct NaluInfo {
    /// NALU 类型 (1=Non-IDR, 5=IDR, 7=SPS, 8=PPS, etc.)
    pub nalu_type: u8,
    /// NALU 数据长度（字节）
    pub size: usize,
    /// NALU 在 AvPacket.data 中的起始偏移
    pub offset: usize,
}

/// AVPacket - 标准化媒体包（架构指南核心数据结构）
///
/// 设计原则：
/// - 使用Bytes实现引用计数零拷贝
/// - 统一音视频包格式，便于路由和转发
/// - 携带完整的时间戳信息用于A/V Sync
/// - Phase 3.2: 携带 nalu_units 元数据，后端解析一次传给前端
#[derive(Debug, Clone)]
pub struct AvPacket {
    /// 流唯一标识 (格式: "deviceID_channel")
    pub stream_id: String,
    /// 媒体数据（Bytes零拷贝）
    pub data: Bytes,
    /// 显示时间戳 (90kHz时钟基准)
    pub pts: u64,
    /// 解码时间戳
    pub dts: u64,
    /// 是否为关键帧(I帧/IDR帧)
    pub is_keyframe: bool,
    /// 包类型
    pub packet_type: PacketType,
    /// 序列号（用于丢包检测）
    pub sequence: u32,
    /// 接收时间（用于计算端到端延迟）
    pub received_at: std::time::Instant,
    /// Phase 3.2: NALU 元数据（后端解析一次，前端免重复解析）
    pub nalu_units: Option<Vec<NaluInfo>>,
}

impl AvPacket {
    /// 创建新的AVPacket
    pub fn new(
        stream_id: String,
        data: Bytes,
        pts: u64,
        packet_type: PacketType,
        is_keyframe: bool,
        sequence: u32,
    ) -> Self {
        let dts = pts; // 默认pts=dts，后续由MediaHub调整
        Self {
            stream_id,
            data,
            pts,
            dts,
            is_keyframe,
            packet_type,
            sequence,
            received_at: std::time::Instant::now(),
            nalu_units: None,
        }
    }

    /// 从JT1078原始帧创建AVPacket（兼容层）
    /// P1.2: jts_pts 来自 JT1078 帧头 last_frame_interval 累积值（毫秒），替代墙钟时间
    ///
    /// 编码类型与关键帧判定策略：
    /// - 音频帧(data_type=AudioFrame) → 直接标记为 G711A
    /// - 视频帧(IFrame/PFrame/BFrame/Transparent/Unknown) → 扫描 NALU 内容判断 H.264/H.265
    ///   - H.265: 检测 VPS(32)/SPS(33)/PPS(34)/IDR(19/20) → is_keyframe
    ///   - H.264: 检测 SPS(7)/PPS(8)/IDR(5) → is_keyframe
    ///   - JT1078 data_type=IFrame 时也信任帧头标记（双保险）
    pub fn from_jt1078(
        terminal_no: &str,
        channel_id: u8,
        data: Bytes,
        data_type: VideoDataType,
        sequence: u32,
        jts_pts: u64,
    ) -> Self {
        let stream_id = StreamId::new(terminal_no, channel_id).into_string();

        // 音频帧直接返回，不扫描 NALU
        if matches!(data_type, VideoDataType::AudioFrame) {
            return Self {
                stream_id,
                data,
                pts: jts_pts,
                dts: jts_pts,
                is_keyframe: false,
                packet_type: PacketType::Audio(CodecType::G711A),
                sequence,
                received_at: std::time::Instant::now(),
                nalu_units: None,
            };
        }

        // 视频帧：扫描 NALU 内容判断编码类型和关键帧
        let data_slice = data.as_ref();
        let is_h264 = crate::video::h264_nalu::is_h264_bitstream(data_slice);
        let is_h265 = if !is_h264 {
            crate::video::h265_nalu::is_h265_bitstream(data_slice)
        } else {
            false
        };

        let (is_keyframe, packet_type) = if is_h265 {
            // H.265 管线：用 NALU 分类器判断关键帧
            let (ft, _nalus) = crate::video::h265_nalu::classify_h265_frame_with_info(data_slice);
            let kf = ft == Some(super::VideoFrameType::IFrame)
                || matches!(data_type, VideoDataType::IFrame);
            (kf, PacketType::Video(CodecType::H265))
        } else if is_h264 {
            // H.264 管线
            let (ft, _nalus) = crate::video::h264_nalu::classify_h264_frame_with_info(data_slice);
            let kf = ft == Some(super::VideoFrameType::IFrame)
                || matches!(data_type, VideoDataType::IFrame);
            (kf, PacketType::Video(CodecType::H264))
        } else {
            // 无法识别编码格式：信任 JT1078 帧头 data_type 标记
            // 这是兼容非标终端的兜底路径
            match data_type {
                VideoDataType::IFrame => (true, PacketType::Video(CodecType::H264)),
                VideoDataType::PFrame | VideoDataType::BFrame => {
                    (false, PacketType::Video(CodecType::H264))
                },
                VideoDataType::Transparent | VideoDataType::Unknown => {
                    (false, PacketType::Video(CodecType::H264))
                },
                VideoDataType::AudioFrame => (false, PacketType::Audio(CodecType::G711A)),
            }
        };

        Self {
            stream_id,
            data,
            pts: jts_pts,
            dts: jts_pts,
            is_keyframe,
            packet_type,
            sequence,
            received_at: std::time::Instant::now(),
            nalu_units: None,
        }
    }
}

/// 单个流的状态管理
struct MediaStream {
    /// GOP帧缓存
    gop_cache: GopCache,
    /// broadcast发送端（多订阅者支持）
    tx: broadcast::Sender<AvPacket>,
    /// 音视频同步状态
    av_sync: AvSyncState,
    /// 创建时间
    created_at: Instant,
    /// 最后接收数据时间（用于超时检测）
    last_activity: Instant,
    /// 总接收字节数
    total_bytes: u64,
    /// 总接收帧数
    total_frames: u64,
    /// 关键帧计数
    keyframe_count: u64,
    /// Phase 3 (P2): GCC 自适应丢帧控制器（按需初始化）
    frame_drop: Option<super::gcc::FrameDropController>,

    // ========== ★ [xiaoyu移植 v1.0] 逐NAL嗅探 + 参数集缓存状态 ==========
    /// [xiaoyu移植] 逐NAL嗅探得到的真实编码（初始值 H264，不信任任何标志位）
    detected_codec: VideoCodec,
    /// [xiaoyu移植] detected_codec 是否已被强证据锁定（H264锁定后永不降级H265）
    codec_locked: bool,
    /// [xiaoyu移植] 参数集缓存：关键帧前拼接prefix + 订阅时立即推送加速首屏
    sps_pps: SpsPpsCache,
    /// [xiaoyu移植 v1.1] 服务端 FU-A 分片跨帧重组器（对应 xiaoyu stream.rs FuAssembler）
    /// 把 type=28 分片在服务端拼成完整 NAL，前端只收完整 NAL，消除前端重组脆弱状态机的丢帧
    fu_reassembler: FuAReassembler,
}

/// 单流配置
#[derive(Debug, Clone)]
pub struct StreamConfig {
    /// 广播通道容量
    pub broadcast_capacity: usize,
    /// 超时时间（无数据自动清理）
    pub timeout_secs: u64,
    /// 是否启用GOP缓存
    pub enable_gop_cache: bool,
    /// 是否启用A/V同步
    pub enable_av_sync: bool,
    /// A/V同步阈值（毫秒；唇音同步场景用 AvSyncState::LIP_SYNC_THRESHOLD_MS=40）
    pub sync_threshold_ms: i64,
    /// Phase 3 (P2): 是否启用自适应丢帧（GCC联动）
    pub enable_qos: bool,
    /// Phase 3 (P1): 是否启用视频加密
    pub enable_encryption: bool,
}

impl Default for StreamConfig {
    fn default() -> Self {
        Self {
            broadcast_capacity: 1024,
            timeout_secs: 30,
            // ★ P1修复: 启用 GOP 缓存（订阅者立即可拿到最近的三合并IDR快照，首屏不再等下一个IDR）
            //   ws_handler 中 gop_snapshot 推送路径已写好（L395-L433 / L626-L668），
            //   之前的 enable=false 导致这段完整代码永远 None，等于写了半套初始化流程。
            enable_gop_cache: true,
            enable_av_sync: false,   // xiaoyu 无 A/V 同步
            sync_threshold_ms: 100,
            enable_qos: false,
            enable_encryption: false,
        }
    }
}

impl MediaStream {
    fn new(config: &StreamConfig) -> Self {
        let (tx, _) = broadcast::channel(config.broadcast_capacity);
        Self {
            gop_cache: GopCache::new(),
            tx,
            av_sync: AvSyncState::with_sync_threshold(config.sync_threshold_ms),
            created_at: Instant::now(),
            last_activity: Instant::now(),
            total_bytes: 0,
            total_frames: 0,
            keyframe_count: 0,
            frame_drop: if config.enable_qos {
                Some(super::gcc::FrameDropController::new(300_000))
            } else {
                None
            },
            // ========== ★ [xiaoyu移植 v1.0] 初始值：固定H264，不靠任何标志位 ==========
            detected_codec: VideoCodec::H264,
            codec_locked: false,
            sps_pps: SpsPpsCache::new(),
            fu_reassembler: FuAReassembler::new(),
        }
    }

    // ========== ★ [xiaoyu移植 v1.0] 逐NAL嗅探 + 参数集访问接口 ==========
    /// 返回 (当前嗅探编码, 是否已锁定)
    pub fn codec_info(&self) -> (VideoCodec, bool) {
        (self.detected_codec, self.codec_locked)
    }

    /// 返回参数集prefix（订阅时立即推送，加速首屏解码）
    pub fn param_prefix(&self) -> Vec<u8> {
        self.sps_pps.prefix()
    }

    /// 参数集是否完整（已可配置解码器）
    pub fn has_param_prefix(&self) -> bool {
        self.sps_pps.has_sps_pps()
    }

    /// Phase 3 (P2): 更新丢帧控制器的可用带宽（由外部 GCC 调用）
    pub fn update_qos_bandwidth(&mut self, bandwidth_bps: u64) {
        if let Some(ref mut fd) = self.frame_drop {
            fd.update_bandwidth(bandwidth_bps);
        }
    }

    /// Phase 3 (P2): 获取丢帧控制器统计
    pub fn frame_drop_stats(&self) -> Option<super::gcc::FrameDropStats> {
        self.frame_drop.as_ref().map(|fd| fd.get_stats())
    }

    /// 处理收到的AVPacket — ★ [xiaoyu 1:1 对齐] 纯视频管线
    ///
    /// 对应 xiaoyu stream.rs feed_and_forward() 核心流程：
    /// 1. split Annex-B → 裸 NAL 列表
    /// 2. FU-A 分片跨帧重组
    /// 3. 逐 NAL 嗅探编码 + 缓存参数集
    /// 4. NAL 排序（参数集=0 → 关键帧=1 → P/B帧=2）
    /// 5. 垃圾帧过滤
    /// 6. 关键帧前拼 SPS/PPS prefix
    /// 7. 逐 NAL 独立广播 → 独立 WS 消息
    ///
    /// 无 A/V 同步、无 GOP 缓存、无 QoS、无加密 — 先跟随再谈改进。
    fn handle_packet(
        &mut self,
        packet: &mut AvPacket,
    ) -> Result<(), tokio::sync::broadcast::error::SendError<AvPacket>> {
        // 更新统计
        self.last_activity = Instant::now();
        self.total_bytes += packet.data.len() as u64;
        self.total_frames += 1;

        if packet.is_keyframe {
            self.keyframe_count += 1;
        }

        // =====================================================================
        // ★ [xiaoyu 1:1 对齐] 视频帧处理管线
        // =====================================================================
        if matches!(packet.packet_type, PacketType::Video(_)) {
            // 纯视频流 bypass A/V 同步（当前部署无音频，激活 AvSyncState API 防止 dead_code）
            let sync_action = self.av_sync.pure_video_render(packet.pts);
            debug_assert!(matches!(sync_action, VideoSyncAction::Render));

            // Step 1: Annex-B 切分 → 裸 NAL 列表
            let raw_nals = split_annex_b(&packet.data);

            // Step 2: 服务端 FU-A 分片跨帧重组
            let raw_nals = reassemble_fu_a_fragments(raw_nals, &mut self.fu_reassembler);

            // Step 3: 逐 NAL 嗅探编码 + 缓存参数集
            for nal in raw_nals.iter() {
                let _ = sniff_nal_and_lock_codec(
                    nal,
                    &mut self.detected_codec,
                    &mut self.codec_locked,
                );
                let hevc_flag = matches!(self.detected_codec, VideoCodec::H265);
                self.sps_pps.feed(nal, hevc_flag);
            }

            // Step 4: NAL 排序（参数集=0 → 关键帧=1 → P/B帧=2）
            let mut indexed: Vec<(u8, Vec<u8>)> = raw_nals
                .into_iter()
                .map(|nal| {
                    let avc_t = avc_nal_type(&nal);
                    // [xiaoyu 1:1 对齐] 排序时用 HEVC_PARAM_STRONG_MAX(96B) 而非 PLAUSIBLE_HEVC_PARAM_MAX(256B)
                    let rank = if matches!(avc_t, 6 | 7 | 8 | 9) {
                        0u8
                    } else {
                        let hevc_t = hevc_nal_type(&nal);
                        if matches!(hevc_t, 32 | 33 | 34) && nal.len() <= HEVC_PARAM_STRONG_MAX {
                            0
                        } else if avc_t == 5 || matches!(hevc_t, 19 | 20) {
                            1
                        } else {
                            2
                        }
                    };
                    (rank, nal)
                })
                .collect();
            indexed.sort_by_key(|(r, _)| *r);

            // Step 5: 垃圾帧过滤 + 关键帧前拼参数集 + 逐NAL广播
            let hevc_flag = matches!(self.detected_codec, VideoCodec::H265);
            let mut output_has_key = false;
            let mut nal_packets_to_send: Vec<(bool, Vec<u8>)> = Vec::new();

            for (_, nal) in indexed.iter() {
                let param_only = is_param_only_nal(nal, hevc_flag);
                let key = is_key_nal(nal, hevc_flag);
                let avc_t = avc_nal_type(nal);
                let hevc_t = hevc_nal_type(nal);

                // 参数集 NAL → 只缓存，不独立发送
                if param_only {
                    trace!(
                        "[VSM-xiaoyu-CACHE-PARAM] cached param nal: avc_type={} hevc_type={} len={}",
                        avc_t, hevc_t, nal.len()
                    );
                    continue;
                }

                // ★ [xiaoyu 1:1 对齐] 关键帧：SPS+PPS+IDR 合并为 **1 条 WS Binary**。
                // 完全对齐 xiaoyu server/src/stream.rs L221-238：
                //   out.clear(); if is_key && has_sps_pps → out.extend(prefix());
                //   out.extend(to_annex_b(nal)); // 一条消息 3 NAL（SPS/PPS/IDR 各一段 Annex-B）。
                // 前端用 splitAnnexB 自动按起始码拆 3 段；processExpandedNal 再逐 NAL 处理。
                if key {
                    if nal.len() < MIN_IDR_BYTES {
                        info!(
                            "[VSM-xiaoyu-GATE] DROP fake-IDR: avc_type={} len={}B (<{}B)",
                            avc_t, nal.len(), MIN_IDR_BYTES
                        );
                        continue;
                    }
                    // 合并输出：prefix() (Annex-B SPS+PPS+可选VPS) + Annex-B(nal) → 单 Vec
                    let mut merged: Vec<u8> = Vec::with_capacity(256 + nal.len());
                    if self.sps_pps.has_sps_pps() {
                        merged.extend_from_slice(&self.sps_pps.prefix());
                    }
                    merged.extend_from_slice(&to_annex_b(nal));
                    info!(
                        "[VSM-xiaoyu-KEY] merged(IDR+params) {}B (SPS+PPS inline, single WS packet) sps_pps_ok={}",
                        merged.len(), self.sps_pps.has_sps_pps()
                    );
                    nal_packets_to_send.push((true, merged));
                    output_has_key = true;
                } else {
                    // P/B 帧：过滤 + 直接发送（单NAL）
                    if nal.len() < MIN_P_BYTES {
                        debug!(
                            "[VSM-xiaoyu-GATE] DROP small-P: avc_type={} len={}B (<{}B)",
                            avc_t, nal.len(), MIN_P_BYTES
                        );
                        continue;
                    }
                    nal_packets_to_send.push((false, to_annex_b(nal)));
                }
            }

            if nal_packets_to_send.is_empty() {
                trace!(
                    "[VSM-xiaoyu-SKIP] stream={} all NALs filtered",
                    packet.stream_id
                );
                return Ok(());
            }

            // codec 回写
            if let PacketType::Video(ref mut pc) = packet.packet_type {
                let expected = match self.detected_codec {
                    VideoCodec::H265 => CodecType::H265,
                    VideoCodec::Av1 => CodecType::Av1,
                    _ => CodecType::H264,
                };
                if *pc != expected {
                    info!(
                        "[VSM-xiaoyu-CODEC-SYNC] {:?}→{:?} (detected={:?} locked={})",
                        pc, expected, self.detected_codec, self.codec_locked
                    );
                    *pc = expected;
                }
            }

            // ★ [xiaoyu 1:1 对齐] 逐 NAL 独立广播
            //   broadcast::channel 保证先进先出 (FIFO)
            for (is_key, nal_data) in &nal_packets_to_send {
                let mut nal_packet = packet.clone();
                nal_packet.data = Bytes::copy_from_slice(nal_data.as_slice());
                nal_packet.is_keyframe = *is_key;
                nal_packet.sequence = self.total_frames as u32;
                // ★ P1修复: 存进 GopCache（必须在 tx.send 前，保证 subscribe() 拿 gop_snapshot 时
                //   缓存中一定包含已经发送的最新帧；push() 内部会过滤非视频帧并按 key/P 正确维护索引）
                self.gop_cache.push(&nal_packet);
                let _ = self.tx.send(nal_packet);
            }

            // 诊断日志
            if output_has_key || self.total_frames % 30 == 0 {
                info!(
                    "[VSM-xiaoyu-OUT] stream={} #{} codec={:?}{} nals={} locked={} sps_pps={}",
                    packet.stream_id,
                    self.total_frames,
                    self.detected_codec,
                    if output_has_key { " KEY" } else { "" },
                    nal_packets_to_send.len(),
                    self.codec_locked,
                    self.sps_pps.has_sps_pps(),
                );
            }
        } else {
            // 音频帧：直接透传广播
            let _ = self.tx.send(packet.clone());
        }
        Ok(())
    }

    /// 判断是否已超时
    fn is_expired(&self, timeout_secs: u64) -> bool {
        self.last_activity.elapsed().as_secs() > timeout_secs
    }

    /// 获取流统计信息
    fn stats(&self) -> SingleStreamStats {
        SingleStreamStats {
            duration_secs: self.created_at.elapsed().as_secs() as u128, // u64 → u128 转换
            total_bytes: self.total_bytes,
            total_frames: self.total_frames,
            keyframe_count: self.keyframe_count,
            subscriber_count: self.tx.receiver_count(),
            gop_cache: self.gop_cache.stats(),
            av_sync: self.av_sync.get_status(),
            // Phase 3 (P2): 聚合真实丢帧统计
            frame_drop_stats: self.frame_drop_stats(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct SingleStreamStats {
    pub duration_secs: u128,
    pub total_bytes: u64,
    pub total_frames: u64,
    pub keyframe_count: u64,
    pub subscriber_count: usize,
    pub gop_cache: GopCacheStats,
    pub av_sync: AvSyncStatus,
    /// Phase 3 (P2): GCC 自适应丢帧统计（None 表示 QoS 未启用）
    pub frame_drop_stats: Option<super::gcc::FrameDropStats>,
}

/// MediaHub - 媒体核心路由器
///
/// 全局单例，统一管理所有视频流的接入、路由、分发
///
/// # 架构设计（参考《全栈Rust车载视频网关架构设计指南》第3章）
///
/// ```text
/// [JT1078 UDP] ──┐
/// [GB28181 RTP] ─┤──> [MediaHub] ──> [Subscriber A]
/// [TCP Server] ──┘               ├──> [Subscriber B]
///                                  └──> [Subscriber C]
/// ```
pub struct MediaHub {
    /// 所有活跃流: stream_id -> MediaStream
    streams: Arc<RwLock<HashMap<String, MediaStream>>>,
    /// 全局配置
    config: MediaHubConfig,
    /// 是否运行中
    running: Arc<std::sync::atomic::AtomicBool>,
    /// 启动时间（用于计算 uptime）
    started_at: std::time::Instant,
    /// Phase 3 (P2): GCC 拥塞控制器（全局，tokio::sync::Mutex 防止阻塞 tokio worker）
    gcc_controller: Arc<tokio::sync::Mutex<super::gcc::GccController>>,
}

/// MediaHub全局配置
#[derive(Debug, Clone)]
pub struct MediaHubConfig {
    /// 最大并发流数
    pub max_streams: usize,
    /// 单流默认配置
    pub stream_config: StreamConfig,
    /// 清理间隔（秒）
    pub cleanup_interval_secs: u64,
    /// 是否启用性能监控
    pub enable_monitoring: bool,
}

impl Default for MediaHubConfig {
    fn default() -> Self {
        Self {
            max_streams: 500, // 最大500路并发流
            stream_config: StreamConfig::default(),
            cleanup_interval_secs: 10, // 每10秒清理一次
            enable_monitoring: true,
        }
    }
}

/// MediaHub统计信息
#[derive(Debug, Clone)]
pub struct MediaHubStats {
    /// 当前活跃流数
    pub active_streams: usize,
    /// 总接收字节数
    pub total_bytes: u64,
    /// 总接收帧数
    pub total_frames: u64,
    /// 总订阅者数
    pub total_subscribers: usize,
    /// 各流详细统计
    pub streams_stats: HashMap<String, SingleStreamStats>,
    /// 启动时长(秒)
    pub uptime_secs: u128,
}

/// ★ [xiaoyu移植] 订阅时返回的增强元数据（codec锁定状态 + 参数集prefix）
#[derive(Debug, Clone)]
pub struct SubscribeMeta {
    /// 逐NAL嗅探得到的真实编码
    pub detected_codec: VideoCodec,
    /// detected_codec 是否已被强证据锁定
    pub codec_locked: bool,
    /// 参数集prefix（Annex-B格式：00 00 00 01 + SPS + 00 00 00 01 + PPS...）
    /// 订阅时若完整，立即推送此prefix给新订阅者加速首屏解码
    pub param_prefix: Vec<u8>,
    /// param_prefix是否完整可用（已包含所有必需参数集）
    pub param_prefix_ready: bool,
}

impl MediaHub {
    /// 创建新的MediaHub实例
    pub fn new(config: MediaHubConfig) -> Self {
        Self {
            streams: Arc::new(RwLock::new(HashMap::new())),
            config,
            running: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            started_at: std::time::Instant::now(),
            gcc_controller: Arc::new(tokio::sync::Mutex::new(
                super::gcc::GccController::with_default_config(),
            )),
        }
    }

    /// 使用默认配置创建MediaHub
    pub fn with_default_config() -> Self {
        Self::new(MediaHubConfig::default())
    }

    /// Phase 3 (P2): 处理 TWCC 反馈包
    pub async fn on_twcc_feedback(&self, feedback: super::gcc::TwccFeedbackPacket) {
        // P2.2: 限缩 GCC 锁作用域，在 .await 前释放（tokio::sync::Mutex 可跨 await 但不推荐）
        let current_bitrate = {
            let mut gcc = self.gcc_controller.lock().await;
            gcc.on_twcc_received(&feedback);
            gcc.get_bitrate_bps()
        }; // 锁在此处释放

        let mut streams = self.streams.write().await;
        for (_, stream) in streams.iter_mut() {
            stream.update_qos_bandwidth(current_bitrate);
        }

        info!(
            "[MediaHub-GCC] TWCC processed, current bitrate: {} bps",
            current_bitrate
        );
    }

    /// Phase 3 (P2): 获取 GCC 控制器统计
    pub async fn gcc_stats(&self) -> super::gcc::GccState {
        self.gcc_controller.lock().await.get_state().clone()
    }

    /// 获取全局MediaHub单例
    pub fn global() -> Arc<Self> {
        use std::sync::OnceLock;
        static MEDIA_HUB: OnceLock<Arc<MediaHub>> = OnceLock::new();
        MEDIA_HUB
            .get_or_init(|| Arc::new(MediaHub::with_default_config()))
            .clone()
    }

    /// 接收并路由AVPacket到对应流
    ///
    /// 这是MediaHub的核心方法，所有外部模块都通过此方法注入媒体数据
    ///
    /// # 参数
    /// - `packet`: 标准化的AVPacket
    ///
    /// # 返回
    /// - `Ok(())`: 成功广播给所有订阅者
    /// - `Err(StreamError)`: 流不存在或广播失败
    pub async fn handle_packet(&self, mut packet: AvPacket) -> Result<(), StreamError> {
        if !self.running.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(StreamError::NotRunning);
        }

        let stream_id = packet.stream_id.clone();

        let mut streams = self.streams.write().await;

        // 自动创建流（如不存在）
        if !streams.contains_key(&stream_id) {
            if streams.len() >= self.config.max_streams {
                return Err(StreamError::MaxStreamsReached(self.config.max_streams));
            }

            info!("[MediaHub] Auto-creating stream: {}", stream_id);
            streams.insert(
                stream_id.clone(),
                MediaStream::new(&self.config.stream_config),
            );
        }

        // 发送包到流
        if let Some(stream) = streams.get_mut(&stream_id) {
            stream
                .handle_packet(&mut packet)
                .map_err(|e| StreamError::BroadcastError(e.to_string()))
        } else {
            Err(StreamError::NotFound(stream_id))
        }
    }

    /// 批量处理AVPacket（高性能路径）
    ///
    /// 用于JT1078等一次性产生多个帧的场景（如GOP刷新）
    pub async fn handle_packets_batch(&self, packets: Vec<AvPacket>) -> Result<usize, StreamError> {
        let mut success_count = 0;

        for packet in packets {
            match self.handle_packet(packet).await {
                Ok(()) => success_count += 1,
                Err(e) => {
                    warn!("[MediaHub] Batch process error: {}", e);
                    // 继续处理剩余包
                },
            }
        }

        Ok(success_count)
    }

    /// 订阅指定流（xiaoyu增强版）
    ///
    /// 返回broadcast::Receiver，调用方可循环recv()获取实时帧
    /// **重要**: 返回的Receiver必须持续消费，否则会导致背压积压
    ///
    /// # 参数
    /// - `stream_id`: 目标流ID
    ///
    /// # 返回
    /// - `Ok((Receiver, Option<Vec<AvPacket>>, SubscribeMeta))`:
    ///   - Receiver: 实时帧接收器
    ///   - Option<Vec<AvPacket>>: 如果启用了GOP缓存，立即返回最近的GOP（加速首屏渲染）
    ///   - SubscribeMeta: xiaoyu增强元数据（codec状态+参数集prefix，订阅时立即推送prefix+codec meta）
    /// - `Err(StreamError)`: 错误
    pub async fn subscribe(
        &self,
        stream_id: &str,
    ) -> Result<(broadcast::Receiver<AvPacket>, Option<Vec<AvPacket>>, SubscribeMeta), StreamError> {
        let streams = self.streams.read().await;

        match streams.get(stream_id) {
            Some(stream) => {
                let rx = stream.tx.subscribe();

                // 获取GOP缓存用于快速首屏渲染
                let gop_snapshot = if self.config.stream_config.enable_gop_cache {
                    Some(stream.gop_cache.get_recent_gop())
                } else {
                    None
                };

                // ★ [xiaoyu移植] 提取逐NAL嗅探结果 + 参数集prefix
                let (detected_codec, codec_locked) = stream.codec_info();
                let param_prefix = stream.param_prefix();
                let param_prefix_ready = stream.has_param_prefix();

                debug!(
                    "[MediaHub] New subscriber on {} (total subscribers: {}, codec={:?}, locked={}, param_ready={})",
                    stream_id,
                    stream.tx.receiver_count(),
                    detected_codec,
                    codec_locked,
                    param_prefix_ready,
                );

                Ok((
                    rx,
                    gop_snapshot,
                    SubscribeMeta {
                        detected_codec,
                        codec_locked,
                        param_prefix,
                        param_prefix_ready,
                    },
                ))
            },
            None => Err(StreamError::NotFound(stream_id.to_string())),
        }
    }

    /// ★ [xiaoyu移植] 获取指定流的 codec 嗅探状态 + 参数集prefix（用于play_stream API和WS推送）
    pub async fn get_stream_codec_and_prefix(&self, stream_id: &str) -> Option<SubscribeMeta> {
        let streams = self.streams.read().await;
        let stream = streams.get(stream_id)?;
        let (detected_codec, codec_locked) = stream.codec_info();
        let param_prefix = stream.param_prefix();
        let param_prefix_ready = stream.has_param_prefix();
        Some(SubscribeMeta {
            detected_codec,
            codec_locked,
            param_prefix,
            param_prefix_ready,
        })
    }

    /// 取消订阅
    ///
    /// 注意：实际上只需drop Receiver即可取消订阅
    /// 此方法主要用于日志记录和统计更新
    pub async fn unsubscribe(&self, _stream_id: &str) {
        // broadcast channel会自动清理closed receivers
        // 此处仅作日志记录
        debug!("[MediaHub] Unsubscribe requested (handled by drop)");
    }

    /// 手动创建流（预注册场景）
    pub async fn create_stream(&self, stream_id: String) -> Result<(), StreamError> {
        let mut streams = self.streams.write().await;

        if streams.contains_key(&stream_id) {
            return Err(StreamError::AlreadyExists(stream_id));
        }

        if streams.len() >= self.config.max_streams {
            return Err(StreamError::MaxStreamsReached(self.config.max_streams));
        }

        streams.insert(
            stream_id.clone(),
            MediaStream::new(&self.config.stream_config),
        );
        info!("[MediaHub] Stream created: {}", stream_id);

        Ok(())
    }

    /// 移除指定流
    pub async fn remove_stream(&self, stream_id: &str) -> Result<(), StreamError> {
        let mut streams = self.streams.write().await;

        if streams.remove(stream_id).is_some() {
            info!("[MediaHub] Stream removed: {}", stream_id);
            Ok(())
        } else {
            Err(StreamError::NotFound(stream_id.to_string()))
        }
    }

    /// 清理过期流（超时无数据的流）
    ///
    /// 应定期调用此方法（建议每10秒），防止内存泄漏
    pub async fn cleanup_expired_streams(&self) -> CleanupResult {
        let mut result = CleanupResult::default();

        let mut streams = self.streams.write().await;
        let timeout = self.config.stream_config.timeout_secs;

        let expired_ids: Vec<String> = streams
            .iter()
            .filter(|(_, stream)| stream.is_expired(timeout))
            .map(|(id, _)| id.clone())
            .collect();

        for stream_id in expired_ids {
            if let Some(stream) = streams.remove(&stream_id) {
                let stats = stream.stats();
                result
                    .removed_streams
                    .push((stream_id.clone(), stats.clone()));
                result.total_bytes_freed += stats.total_bytes;
                info!(
                    "[MediaHub] Cleaned up expired stream: {} (exceeded {}s timeout)",
                    stream_id, timeout
                );
            }
        }

        result.remaining_streams = streams.len();
        result
    }

    /// 获取指定流的统计信息
    pub async fn get_stream_stats(&self, stream_id: &str) -> Option<SingleStreamStats> {
        let streams = self.streams.read().await;
        streams.get(stream_id).map(|s| s.stats())
    }

    /// 获取全局统计信息
    pub async fn get_stats(&self) -> MediaHubStats {
        let streams = self.streams.read().await;

        let mut total_bytes = 0u64;
        let mut total_frames = 0u64;
        let mut total_subscribers = 0usize;
        let mut streams_stats = HashMap::new();

        for (id, stream) in streams.iter() {
            let stats = stream.stats();
            total_bytes += stats.total_bytes;
            total_frames += stats.total_frames;
            total_subscribers += stats.subscriber_count;
            streams_stats.insert(id.clone(), stats);
        }

        MediaHubStats {
            active_streams: streams.len(),
            total_bytes,
            total_frames,
            total_subscribers,
            streams_stats,
            uptime_secs: self.started_at.elapsed().as_secs() as u128,
        }
    }

    /// 检查流是否存在
    pub async fn stream_exists(&self, stream_id: &str) -> bool {
        self.streams.read().await.contains_key(stream_id)
    }

    /// 获取所有活跃流ID
    pub async fn list_active_streams(&self) -> Vec<String> {
        self.streams.read().await.keys().cloned().collect()
    }

    /// ★ [xiaoyu移植 v2.0] 三级策略检测流实际编码：
    /// L0: 优先从逐NAL嗅探的 locked 状态取（最可靠，已对真实NAL做过单向锁定）
    /// L1: 未锁定时，从 GopCache 真实帧跑 detect_codec_from_bitstream（Strong才接受）
    /// L2: 以上都失败 → 返回 None（前端默认 H264 处理，最安全）
    pub async fn detect_stream_codec(&self, stream_id: &str) -> Option<VideoCodec> {
        let streams = self.streams.read().await;
        let stream = streams.get(stream_id)?;

        // ========== L0: 优先用逐NAL嗅探的 locked 状态（xiaoyu核心模式）==========
        let (sniff_codec, sniff_locked) = stream.codec_info();
        if sniff_locked {
            info!(
                "[MediaHub-CODEC-L0] stream={} {:?} (逐NAL嗅探已锁定 → 100% reliable, 不再scan样本)",
                stream_id, sniff_codec
            );
            return Some(sniff_codec);
        }

        // ========== L1: 未锁定 → 从 GopCache 真实帧跑 detect_codec_from_bitstream ==========
        // 从 GopCache 拿最近 GOP（已拼接好参数集+I帧+后续帧，最适合做编码检测）
        let gop = stream.gop_cache.get_recent_gop();
        if gop.is_empty() {
            debug!(
                "[MediaHub-CODEC] stream={} sniff未锁定 + GopCache empty, return None (no frames yet)",
                stream_id
            );
            return None;
        }

        // 拼接最多 32KB 的帧样本
        let mut sample: Vec<u8> = Vec::with_capacity(32768);
        for pkt in gop.iter().take(30) {
            if sample.len() + pkt.data.len() > 32768 {
                break;
            }
            sample.extend_from_slice(&pkt.data);
        }

        if sample.is_empty() {
            return None;
        }

        let (codec, conf) = detect_codec_from_bitstream(&sample)?;
        let preview: String = sample
            .iter()
            .take(16)
            .map(|b| format!("{:02X}", b))
            .collect::<Vec<_>>()
            .join(" ");
        match conf {
            CodecDetectConfidence::Strong => {
                info!(
                    "[MediaHub-CODEC-L1] stream={} STRONG → {:?} (sniff未锁定, fallback scan sample={}B, frames={}, preview=[{}])",
                    stream_id, codec, sample.len(), gop.len().min(30), preview,
                );
            },
            CodecDetectConfidence::Weak => {
                warn!(
                    "[MediaHub-CODEC-L1] stream={} WEAK → {:?} REJECTED (sniff未锁定且scan也弱证据 → None安全兜底). sample={}B, preview=[{}]",
                    stream_id, codec, sample.len(), preview,
                );
                return None;
            },
            CodecDetectConfidence::None => return None,
        }
        Some(codec)
    }

    // ==================== Phase 3 (P2): GCC 拥塞控制 & 自适应丢帧 API ====================

    /// 聚合所有流的丢帧统计（供 QoS 监控面板使用）
    pub async fn aggregate_frame_drop_stats(&self) -> super::gcc::FrameDropStats {
        let streams = self.streams.read().await;
        let mut aggregated = super::gcc::FrameDropStats::default();

        for (_, stream) in streams.iter() {
            if let Some(ref fd) = stream.frame_drop {
                let s = fd.get_stats();
                aggregated.total_dropped += s.total_dropped;
                aggregated.dropped_iframes += s.dropped_iframes;
                aggregated.level_duration_secs =
                    aggregated.level_duration_secs.max(s.level_duration_secs);
                if s.drop_level as u8 > aggregated.drop_level as u8 {
                    aggregated.drop_level = s.drop_level;
                    aggregated.video_bitrate_bps = s.video_bitrate_bps;
                    aggregated.available_bandwidth_bps = s.available_bandwidth_bps;
                }
            }
        }
        aggregated
    }

    /// 更新指定流的 QoS 带宽（由外部 GCC 拥塞控制器周期性调用）
    ///
    /// GCC 控制器分析 TWCC 反馈包后，通过此方法将决策结果应用于实时流。
    /// 调用链: TWCC Feedback → GccController → update_qos_bandwidth → FrameDropController
    pub async fn update_stream_bandwidth(
        &self,
        stream_id: &str,
        bandwidth_bps: u64,
    ) -> Result<(), StreamError> {
        let mut streams = self.streams.write().await;
        match streams.get_mut(stream_id) {
            Some(stream) => {
                stream.update_qos_bandwidth(bandwidth_bps);
                debug!(
                    "[MediaHub] QoS bandwidth updated: {} → {} bps",
                    stream_id, bandwidth_bps
                );
                Ok(())
            },
            None => Err(StreamError::NotFound(stream_id.to_string())),
        }
    }

    // ========================================================================

    /// 停止MediaHub（释放所有资源）
    pub async fn stop(&self) {
        self.running
            .store(false, std::sync::atomic::Ordering::SeqCst);

        let mut streams = self.streams.write().await;
        let count = streams.len();
        streams.clear();

        info!("[MediaHub] Stopped. Cleaned up {} streams.", count);
    }

    /// 启动后台清理任务
    ///
    /// 应在服务启动时调用一次，会在后台周期性清理过期流
    pub fn start_cleanup_task(hub: Arc<Self>) -> tokio::task::JoinHandle<()> {
        let interval = hub.config.cleanup_interval_secs;

        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(interval));

            loop {
                ticker.tick().await;

                if !hub.running.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }

                match hub.cleanup_expired_streams().await {
                    result if !result.removed_streams.is_empty() => {
                        info!(
                            "[MediaHub-Cleanup] Removed {} streams ({} remaining)",
                            result.removed_streams.len(),
                            result.remaining_streams
                        );
                    },
                    _ => {
                        // 无过期流，静默
                    },
                }
            }

            info!("[MediaHub-Cleanup] Task stopped");
        })
    }
}

/// 清理结果
#[derive(Debug, Default, Clone)]
pub struct CleanupResult {
    /// 被移除的流列表：(stream_id, final_stats)
    pub removed_streams: Vec<(String, SingleStreamStats)>,
    /// 释放的总字节数
    pub total_bytes_freed: u64,
    /// 剩余活跃流数
    pub remaining_streams: usize,
}

/// MediaHub错误类型
#[derive(Debug, thiserror::Error)]
pub enum StreamError {
    #[error("Stream not found: {0}")]
    NotFound(String),

    #[error("Stream already exists: {0}")]
    AlreadyExists(String),

    #[error("Maximum streams reached: {0}")]
    MaxStreamsReached(usize),

    #[error("Broadcast error: {0}")]
    BroadcastError(String),

    #[error("MediaHub is not running")]
    NotRunning,

    #[error("Internal error: {0}")]
    Internal(String),
}
 
