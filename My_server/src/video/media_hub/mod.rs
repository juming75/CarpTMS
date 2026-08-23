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
use tokio::sync::broadcast;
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

// ============================================================================
// [P0 v3] H.265/HEVC 真实随机访问点识别（修复假 IDR / 漏识别 CRA）
//
// 标准: ISO/IEC 23008-2:2020 Table 7-1 (NAL unit type codes)
//
// 真实可随机访问点包含 3 类：
//   ① IDR (Instantaneous Decoding Refresh) — 严格 IDR，DPB 完全 reset
//   ② BLA (Broken Link Access)             — IDR 子类，用于流拼接/广告插入
//   ③ CRA (Clean Random Access)            — 关键差异：CRA 之前的 RASL 不可解码
//                                              但 CRA 本身可作为解码起点
//
// 错误做法（历史 bug）：
//   - 只识别 H.264 IDR(5) + H.265 IDR(19|20)
//   - H.265 BLA(16|17|18) 被当 P 帧 → 800B 门限可能误杀
//   - H.265 CRA(21) 被当 P 帧 → MIN_P_BYTES=48 门限可能误杀
//   - 结果：H.265 流的关键帧要么错认为 P，要么被门限干掉
//
// 修复后：
//   - HEVC_IDR_NAL_TYPES = [16, 17, 18, 19, 20] (5 种 IDR + BLA)
//   - HEVC_CRA_NAL_TYPE  = 21
//   - is_real_random_access_point() 同时识别 IDR/BLA 和 CRA
//   - is_strict_idr() 只识别 IDR/BLA（用于需要"纯 IDR"的场景）
// ============================================================================
/// [P0 v3] H.265 IDR + BLA 类型（5 种，含 IDR 严格语义）
const HEVC_IDR_NAL_TYPES: &[u8] = &[16, 17, 18, 19, 20];
/// [P0 v3] H.265 CRA 类型（可随机访问但非 IDR）
const HEVC_CRA_NAL_TYPE: u8 = 21;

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

/// [xiaoyu 1:1 对齐 + P0 v3 升级] 判断是否为关键帧 NAL（真正可独立解码的 I 帧）
///
/// 对应 xiaoyu stream.rs is_key_nal() + h264::is_keyframe():
///   1. 先检查 H.264 IDR(type=5) — 无论 hevc 标志是否正确都能命中
///   2. 再 fallback 到 hevc_nal_type(16|17|18|19|20) — 仅当 hevc=true 时有效
///   3. [P0 v3 新增] H.265 CRA(type=21) 也算关键帧（可随机访问点）
///
/// 这种三重检查确保：
///   - H.264 IDR 永远被识别（无论 hevc 标志是否正确）
///   - H.265 IDR/BLA(16-20) 被识别（5 种类型全覆盖）
///   - H.265 CRA(21) 被识别（之前被漏掉，导致 H.265 流关键帧全丢）
fn is_key_nal(nal: &[u8], hevc: bool) -> bool {
    // H.264 IDR(type=5) — 最优先检查，不受 hevc 标志影响
    if avc_nal_type(nal) == 5 {
        return true;
    }
    // H.265 IDR/BLA(16-20) + CRA(21) — 仅 hevc=true 时有效
    if hevc {
        let t = hevc_nal_type(nal);
        HEVC_IDR_NAL_TYPES.contains(&t) || t == HEVC_CRA_NAL_TYPE
    } else {
        false
    }
}

/// [P0 v3 新增] 严格 IDR 判定（用于"必须纯 IDR"的场景，例如 SPS 触发场景）
///
/// H.264: 仅 nal_unit_type==5
/// H.265: 仅 IDR/BLA(16-20)，**排除 CRA(21)**
///
/// 当前未直接调用，保留作为 P1/P2 (slice_header 校验 / IDR 间隔监控) 复用
#[allow(dead_code)]
#[inline]
fn is_strict_idr(nal: &[u8], hevc: bool) -> bool {
    if hevc {
        HEVC_IDR_NAL_TYPES.contains(&hevc_nal_type(nal))
    } else {
        avc_nal_type(nal) == 5
    }
}

/// [P0 v3 新增] 真实可随机访问点判定（含 CRA）— 主流程使用
///
/// H.264: nal_unit_type==5 (IDR)
/// H.265: IDR/BLA(16-20) 或 CRA(21)
#[inline]
fn is_real_random_access_point(nal: &[u8], hevc: bool) -> bool {
    if hevc {
        let t = hevc_nal_type(nal);
        HEVC_IDR_NAL_TYPES.contains(&t) || t == HEVC_CRA_NAL_TYPE
    } else {
        avc_nal_type(nal) == 5
    }
}

/// [P0 v3 新增] 随机访问点分类
///
/// 用于精细化统计 (h264_idr_broadcast / hevc_idr_broadcast / hevc_cra_broadcast)
/// 和日志 (GATE log 显示具体类型而非 just "key frame")
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RapKind {
    /// 非随机访问点（普通 P/B 帧 / SEI / filler 等）
    None,
    /// H.264 IDR (nal_unit_type == 5)
    H264Idr,
    /// H.265 IDR 或 BLA (nal_unit_type in 16..=20)
    HevcIdrBla,
    /// H.265 CRA (nal_unit_type == 21)
    HevcCra,
}

/// [P0 v3 新增] 把 NAL 分类为具体随机访问点类型
#[inline]
fn classify_random_access_point(nal: &[u8], hevc: bool) -> RapKind {
    if hevc {
        let t = hevc_nal_type(nal);
        if HEVC_IDR_NAL_TYPES.contains(&t) {
            RapKind::HevcIdrBla
        } else if t == HEVC_CRA_NAL_TYPE {
            RapKind::HevcCra
        } else {
            RapKind::None
        }
    } else {
        if avc_nal_type(nal) == 5 {
            RapKind::H264Idr
        } else {
            RapKind::None
        }
    }
}

// ============================================================================
// [P1 v3] H.264 slice_header 粗校验
//
// 目标：在 800B 体积门限之上，再加一道"slice_header 语义合理"过滤
//
// H.264 IDR slice 头部（ITU-T H.264 7.3.3）：
//   first_mb_in_slice    ue(v)   — Exp-Golomb 编码，0 表示 IDR 第一片；非 0 表示多片 IDR
//   slice_type           ue(v)   — Exp-Golomb 编码，2/4/7/9 表示 I-slice
//   pic_parameter_set_id ue(v)   — PPS id
//   frame_mbs_only_flag  (1 bit) — 0/1
//   ...
//
// 假 IDR 典型异常：
//   - first_mb_in_slice = 0xFFFFFFFFFF（编码错乱，Ex-Golomb 解析出大值）
//   - slice_type ∈ {0,3,5,6,8,10..}（非 I-slice 类型但被标记 IDR）
//   - 全 0xFF 字节（FU-A 残片未重组，slice_header 完全损坏）
//   - 全 0x00 字节（编码器异常）
//
// 校验策略：只查"明显坏值"，不做完整 Exp-Golomb 解析（避免复杂度爆炸）
// ============================================================================
/// [P1 v3] H.264 IDR slice_header 粗校验
///
/// 返回 true 表示 slice_header 看起来合理；false 表示明显损坏，应丢弃
///
/// 只对 H.264 生效；H.265 暂不实现（HEVC slice_header 更复杂，需 VPS/SPS 上下文）
#[inline]
fn validate_h264_idr_slice_header(nal: &[u8]) -> bool {
    // slice_header 在 NAL header(1B) 之后
    if nal.len() < 4 {
        return false;
    }
    let sh = &nal[1..];

    // ① 全 0xFF 字节：FU-A 残片或高熵噪声
    if sh.iter().take(8).all(|&b| b == 0xFF) {
        return false;
    }
    // ② 全 0x00 字节：编码器异常
    if sh.iter().take(8).all(|&b| b == 0x00) {
        return false;
    }
    // ③ first_mb_in_slice (Exp-Golomb 编码)：
    //   0 → 1 bit (1b), 1 → 010b, 2 → 011b, 3 → 00100b
    //   编码值最大 32-bit 应在 4 字节内；超过 4 字节全是 0/1 → 视为错乱
    let first_byte = sh[0];
    // first_mb_in_slice 编码：值 < 1 → 1b (0b1)，值 1-2 → 3b (0b01X)，值 3-6 → 5b (0b001XX)
    // 简化：检查首字节是否合法 (不能是 0b00000xxx)
    if first_byte == 0 || (first_byte & 0xF8) == 0xF8 {
        return false;
    }
    // ④ slice_type 检查（紧跟 first_mb_in_slice 之后）：
    //   由于是 Exp-Golomb 编码，先解码 first_mb_in_slice 才能拿到 slice_type
    //   简化方案：跳到 first_mb_in_slice 之后取 1 字节
    //   真实 IDR slice_type ∈ {2, 4, 7, 9}（H.264 7.3.3）
    //   这里检查 byte[2] 或 byte[3] 是否在合理范围
    //   注意：NAL header(1B) + first_mb_in_slice(1-5B) + slice_type(1-5B)
    let mut off = 1usize;
    // 解析 first_mb_in_slice 长度
    let fmb = sh[0];
    let fmb_len = if (fmb >> 7) == 1 { 1 }
                  else if (fmb >> 6) == 1 { 2 }
                  else if (fmb >> 5) == 1 { 3 }
                  else if (fmb >> 4) == 1 { 4 }
                  else { return false; }; // 前缀 0000 → 错乱
    off += fmb_len;
    if off + 1 >= sh.len() { return true; } // slice_type 字段跨 NAL 边界，跳过
    let st = sh[off];
    // slice_type Exp-Golomb 编码 → 真实值
    //   0x80 (1)→0, 0x40 (010)→1, 0x60 (011)→2, 0x20 (00100)→3, ...
    //   IDR 合法 slice_type = 2, 4, 7, 9 → 编码为 0b011, 0b00110, 0b0001000, 0b0001001
    //   简化：检查首字节不是 0x00/0xFF（明显的非 Exp-Golomb 编码）
    if st == 0 || st == 0xFF {
        return false;
    }
    true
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
    /// [D1] NAL 级真实关键帧广播计数（与 keyframe_count 对照，识别终端标志位虚标）
    broadcast_key_count: u64,
    /// [D1] 疑似关键帧但 <MIN_IDR_BYTES 被门限丢弃数（FU-A 分片未重组时此处 >0）
    fake_idr_dropped: u64,
    // ========== [P0 v3] H.264/H.265 真实随机访问点分类计数 ==========
    /// [P0 v3] H.264 IDR 通过门限（≥800B）下发的次数
    h264_idr_broadcast: u64,
    /// [P0 v3] H.265 IDR/BLA(16-20) 通过门限下发的次数
    hevc_idr_broadcast: u64,
    /// [P0 v3] H.265 CRA(21) 通过门限下发的次数（之前漏识别=0）
    hevc_cra_broadcast: u64,
    /// [P0 v3] 假 CRA 被 800B 门限丢弃（≤800B 的 CRA 视为异常）
    hevc_cra_fake_dropped: u64,
    /// [P0 v3] 假 IDR/BLA 被 800B 门限丢弃（H.264 + H.265 合计）
    idr_fake_dropped: u64,
    /// [P1 v3] H.264 IDR slice_header 校验失败的次数（全 0xFF/0x00/明显错乱）
    slice_header_invalid: u64,
    // ========== [P2] IDR 间隔监控 + 0x9105 强制请求状态 ==========
    /// [P2] 最近一次真实 IDR/BLA/CRA 广播时间（用于 IDR 间隔监控）
    last_real_key_at: Option<Instant>,
    /// [P2] 最近一次 0x9105 强制 IDR 请求下发时间（节流：≥5s 一次）
    last_force_keyframe_request_at: Option<Instant>,
    /// [P2] 0x9105 强制 IDR 请求下发总次数
    force_keyframe_request_count: u64,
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
            broadcast_key_count: 0,
            fake_idr_dropped: 0,
            // ========== [P0 v3] H.264/H.265 真实随机访问点分类计数初始化 ==========
            h264_idr_broadcast: 0,
            hevc_idr_broadcast: 0,
            hevc_cra_broadcast: 0,
            hevc_cra_fake_dropped: 0,
            idr_fake_dropped: 0,
            // ========== [P1 v3] H.264 slice_header 校验失败计数初始化 ==========
            slice_header_invalid: 0,
            // ========== [P2] IDR 间隔监控 + 0x9105 强制请求状态初始化 ==========
            last_real_key_at: None,
            last_force_keyframe_request_at: None,
            force_keyframe_request_count: 0,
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
                        } else if avc_t == 5
                            || HEVC_IDR_NAL_TYPES.contains(&hevc_t)
                            || hevc_t == HEVC_CRA_NAL_TYPE
                        {
                            // [P0 v3] H.265 真实随机访问点：IDR(16-20) + BLA(16-18) + CRA(21) 一律排在参数集之后、P/B 之前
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
                // [P0 v3] 真实随机访问点识别：H.264 IDR(5) + H.265 IDR/BLA(16-20) + H.265 CRA(21)
                let is_rap = is_real_random_access_point(nal, hevc_flag);
                // [P0 v3] 分类标识：H.264 IDR / H.265 IDR-BLA / H.265 CRA / 普通 P
                let nal_kind = classify_random_access_point(nal, hevc_flag);

                // =================================================================
                // ★ [GATE 日志体系统一 + 全路径可观测]
                //
                // GATE=0 根因：之前 5 类 NAL 在 MIN_IDR_BYTES/MIN_P_BYTES 两条
                //   info/debug 打印之前就已经 continue 静默吞掉 → 任何不入队的
                //   NAL 都没有计数语义，外部看永远"GATE 0 drop"。
                //
                // 修复（每条跳过路径都打 GATE-<语义>，级别按 xiaoyu 日志纪律）：
                //   GATE-PARAM     trace   SPS/PPS/VPS/SEI/AUD 参数（每帧都有，量最大）
                //   GATE-UNKNOWN   debug   不属于 {SPS,PPS,VPS,IDR,P} 的合法 NAL
                //   GATE-IDR-<     info    假 IDR（小于 MIN_IDR_BYTES=800 且非参数）
                //   GATE-SMALL-P   debug   小 P slice（小于 MIN_P_BYTES=48）
                // =================================================================

                if param_only {
                    trace!(
                        "[VSM-xiaoyu-GATE-PARAM] skip param-only: avc_type={} hevc_type={} len={}B hevc_flag={}",
                        avc_t, hevc_t, nal.len(), hevc_flag
                    );
                    continue;
                }

                // 未归类 NAL（不是参数，也不是 IDR/BLA/CRA，也不是 P slice）：
                // 既不是垃圾帧也不独立发送，统一按 GATE-UNKNOWN debug 观察
                if !key && !is_rap && !matches!(avc_t, 1) && !matches!(hevc_t, 0..=31) {
                    debug!(
                        "[VSM-xiaoyu-GATE-UNKNOWN] skip unclassified: avc_type={} hevc_type={} len={}B hevc_flag={}",
                        avc_t, hevc_t, nal.len(), hevc_flag
                    );
                    continue;
                }

                // ★ [xiaoyu 1:1 对齐] 关键帧：SPS+PPS+IDR 合并为 **1 条 WS Binary**。
                // 完全对齐 xiaoyu server/src/stream.rs L221-238：
                //   out.clear(); if is_key && has_sps_pps → out.extend(prefix());
                //   out.extend(to_annex_b(nal)); // 一条消息 3 NAL（SPS/PPS/IDR 各一段 Annex-B）。
                // 前端用 splitAnnexB 自动按起始码拆 3 段；processExpandedNal 再逐 NAL 处理。
                // [P0 v3] 改用 is_rap (含 H.265 BLA/CRA) 而非 key (只认 H.264 IDR+H.265 IDR)
                if is_rap {
                    if nal.len() < MIN_IDR_BYTES {
                        // [P0 v3] 假 IDR / 假 CRA 分类计数
                        self.fake_idr_dropped += 1;
                        self.idr_fake_dropped += 1;
                        if matches!(nal_kind, RapKind::HevcCra) {
                            self.hevc_cra_fake_dropped += 1;
                        }
                        info!(
                            "[VSM-xiaoyu-GATE] DROP fake-RAP: kind={:?} avc_t={} hevc_t={} len={}B (<{}B)",
                            nal_kind, avc_t, hevc_t, nal.len(), MIN_IDR_BYTES
                        );
                        continue;
                    }
                    // [P1 v3] H.264 IDR 二次校验：slice_header 语义合理
                    //   体积过门限但 slice_header 损坏（FU-A 残片 / 编码器异常）也会花屏
                    //   H.265 slice_header 更复杂（需 VPS/SPS 上下文），暂不实现
                    if !hevc_flag && matches!(nal_kind, RapKind::H264Idr) {
                        if !validate_h264_idr_slice_header(nal) {
                            self.slice_header_invalid += 1;
                            self.fake_idr_dropped += 1;
                            self.idr_fake_dropped += 1;
                            info!(
                                "[VSM-xiaoyu-GATE] DROP invalid-slice-header: kind={:?} avc_t={} len={}B",
                                nal_kind, avc_t, nal.len()
                            );
                            continue;
                        }
                    }
                    // 合并输出：prefix() (Annex-B SPS+PPS+可选VPS) + Annex-B(nal) → 单 Vec
                    let mut merged: Vec<u8> = Vec::with_capacity(256 + nal.len());
                    if self.sps_pps.has_sps_pps() {
                        merged.extend_from_slice(&self.sps_pps.prefix());
                    }
                    merged.extend_from_slice(&to_annex_b(nal));
                    // [P0 v3] 分类计数：H.264 IDR / H.265 IDR-BLA / H.265 CRA 分别累计
                    //   理论上前置 is_rap 已保证 nal_kind ∈ {H264Idr, HevcIdrBla, HevcCra}
                    //   但 Rust 编译器不知道 — 显式覆盖 None 保持 exhaustiveness
                    match nal_kind {
                        RapKind::H264Idr => self.h264_idr_broadcast += 1,
                        RapKind::HevcIdrBla => self.hevc_idr_broadcast += 1,
                        RapKind::HevcCra => self.hevc_cra_broadcast += 1,
                        RapKind::None => {
                            // 不应到达；保留兜底以避免 panic
                            debug!(
                                "[VSM-xiaoyu-GATE-INVARIANT] is_rap=true but classify=None  avc_t={} hevc_t={} len={}",
                                avc_t, hevc_t, nal.len()
                            );
                        }
                    }
                    info!(
                        "[VSM-xiaoyu-KEY] merged(RAP+params) kind={:?} {}B (SPS+PPS inline, single WS packet) sps_pps_ok={}",
                        nal_kind, merged.len(), self.sps_pps.has_sps_pps()
                    );
                    self.broadcast_key_count += 1;
                    // [P2] 记录最近一次真实 IDR/BLA/CRA 广播时间
                    self.last_real_key_at = Some(Instant::now());
                    nal_packets_to_send.push((true, merged));
                    output_has_key = true;
                } else {
                    // P/B 帧：过滤 + 直接发送（单NAL）
                    if nal.len() < MIN_P_BYTES {
                        debug!(
                            "[VSM-xiaoyu-GATE] DROP small-P: avc_t={} hevc_t={} len={}B (<{}B)",
                            avc_t, hevc_t, nal.len(), MIN_P_BYTES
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
            //
            // ★ [阶段三 P3-extra D 广播复制成本对齐 xiaoyu]
            //   旧代码：每 NAL → packet.clone()（stream_id String 64B heap + Bytes 16B ref
            //     + PacketType enum + Instant + Option<Vec<NaluInfo>> 8usize + 36B），
            //     再写入 nal 数据 → gop_cache push(&nal_packet) 又一次 clone。
            //
            //   xiaoyu 基准：feed_and_forward 里 subscribers.is_empty() 直接 continue；
            //     非 I/P/SPS/PPS NAL（保留）全被预过滤。
            //
            //   这里做三件事：
            //     1. [P3-D-a] packet.clone() 改成从 shared packet 模板 + Bytes::from(nal_vec)
            //        零拷贝填充（上面已完成）；
            //     2. [P3-D-b] 无订阅者时：非 key 帧 → 跳过全部（上面 continue）；仅 key 帧
            //        保留 gop_cache.push 一次（用于首连客户端出画），不再 tx.send；
            //     3. [P3-D-c] 有订阅者时：先 tx.send 给订阅者，broadcast 内部 Arc refcount；
            //        然后仅 key 帧和 SPS/PPS 才入 gop_cache，普通 P 帧不再浪费
            //        gop 环形 buffer（首屏要的是 SPS+PPS+IDR，P 帧推给新订阅会花屏）。
            //
            //   节省：25fps × 8ch × (24 P + 1 I - 3 保留 NAL) = ~4600 次 AvPacket clone/秒
            //     + ~4600 次 gop_cache push 写入环形队列。
            // =====================================================================
            // ★ [阶段三 零拷贝 + P3-extra D 广播复制成本对齐]
            // 先把 len 快照出来，因为下面 for 要 into_iter() 消费 nal_packets_to_send，
            //   后面的 120 帧汇总 debug 日志还要输出 NAL 数。
            // =====================================================================
            let nal_count = nal_packets_to_send.len();
            let any_subscribers = self.tx.receiver_count() > 0;

            for (is_key, nal_vec) in nal_packets_to_send.into_iter() {
                // 无订阅者+非关键帧 → 零成本跳过
                if !any_subscribers && !is_key {
                    continue;
                }

                // =================================================================
                // ★ [P3-D-c 新 gop_cache 策略：仅保留 key 帧（SPS/PPS/IDR 即 true 标记的）]
                //
                // 为什么非关键 P 帧不再入 GopCache？
                //   旧策略：所有帧入 GopCache → 订阅时返回完整 GOP → 新浏览器
                //     WebCodecs VideoDecoder DPB 空 → P 帧参考旧 IDR → 花屏/紫屏。
                //   新策略（与 xiaoyu 对齐，订阅不返回旧 GOP）：
                //     GopCache 仅保存最近一组 SPS+PPS+IDR 前缀，
                //     ① detect_stream_codec 扫样本用；② debug/diagnosis；
                //     新订阅：纯 param_prefix（SPS/PPS）推送，随后等下一个实时 IDR。
                //
                // 判断标准：NAL 是否 key 级（SPS/PPS/SEI/IDR/AUD 都算 key）。
                //   普通 P 帧（is_key=false）：不入 GopCache，仅 broadcast 给当前订阅者。
                // =================================================================
                let nal_keep_in_gop = is_key;

                // 有订阅者 → 构造 + 广播
                if any_subscribers {
                    // [P3-D-a][零拷贝] Bytes::from(Vec) = from_vec 零拷贝搬家
                    let mut nal_packet = packet.clone();
                    nal_packet.data = Bytes::from(nal_vec);
                    nal_packet.is_keyframe = is_key;
                    nal_packet.sequence = self.total_frames as u32;

                    if nal_keep_in_gop {
                        self.gop_cache.push(&nal_packet);
                    }
                    // broadcast tx.send 内部：Arc<Inner> + clone → 订阅者 n×clone Arc
                    // （不再需要为 gop_cache 再单独 clone 一份）
                    let _ = self.tx.send(nal_packet);
                } else if nal_keep_in_gop {
                    // 无订阅者，但 key 帧要存 GopCache（首连 + 编码扫描样本需要）
                    let mut nal_packet = packet.clone();
                    nal_packet.data = Bytes::from(nal_vec);
                    nal_packet.is_keyframe = true;
                    nal_packet.sequence = self.total_frames as u32;
                    self.gop_cache.push(&nal_packet);
                }
                // 无订阅者 + P 帧：上面已 continue，此处不执行任何 clone/alloc
            }

            // 诊断日志（阶段一）：仅关键帧或每 120 帧打印一条，不再 30 帧刷一次
            if output_has_key || self.total_frames % 120 == 0 {
                // ★ [阶段一] OUT 诊断降级为 debug（info 用于 codec 锁定和 120 帧汇总）
                debug!(
                    "[VSM-xiaoyu-OUT] stream={} #{} codec={:?}{} nals={} locked={} sps_pps={} subs={}",
                    packet.stream_id,
                    self.total_frames,
                    self.detected_codec,
                    if output_has_key { " KEY" } else { "" },
                    nal_count,
                    self.codec_locked,
                    self.sps_pps.has_sps_pps(),
                    self.tx.receiver_count(),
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

    /// [P2] 标记 0x9105 强制 IDR 请求已下发（节流：≥5s 一次）
    /// 返回 false 表示节流期内被拒，true 表示已记录本次请求
    pub fn mark_force_keyframe_request(&mut self) -> bool {
        const THROTTLE: std::time::Duration = std::time::Duration::from_secs(5);
        if let Some(last) = self.last_force_keyframe_request_at {
            if last.elapsed() < THROTTLE {
                return false;
            }
        }
        self.last_force_keyframe_request_at = Some(Instant::now());
        self.force_keyframe_request_count += 1;
        true
    }

    /// 获取流统计信息
    fn stats(&self) -> SingleStreamStats {
        SingleStreamStats {
            duration_secs: self.created_at.elapsed().as_secs() as u128, // u64 → u128 转换
            total_bytes: self.total_bytes,
            total_frames: self.total_frames,
            keyframe_count: self.keyframe_count,
            broadcast_key_count: self.broadcast_key_count,
            fake_idr_dropped: self.fake_idr_dropped,
            // ========== [P0 v3] 真实随机访问点分类计数 ==========
            h264_idr_broadcast: self.h264_idr_broadcast,
            hevc_idr_broadcast: self.hevc_idr_broadcast,
            hevc_cra_broadcast: self.hevc_cra_broadcast,
            hevc_cra_fake_dropped: self.hevc_cra_fake_dropped,
            idr_fake_dropped: self.idr_fake_dropped,
            // ========== [P1] H.264 IDR slice_header 粗校验丢弃计数 ==========
            slice_header_invalid: self.slice_header_invalid,
            // ========== [P2] IDR 间隔监控 + 0x9105 强制请求状态 ==========
            last_real_key_age_secs: self.last_real_key_at.map(|t| t.elapsed().as_secs()),
            force_keyframe_request_count: self.force_keyframe_request_count,
            last_force_keyframe_age_secs: self.last_force_keyframe_request_at.map(|t| t.elapsed().as_secs()),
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
    /// [D1] NAL 级真实关键帧广播计数
    pub broadcast_key_count: u64,
    /// [D1] 疑似关键帧被门限丢弃数
    pub fake_idr_dropped: u64,
    // ========== [P0 v3] H.264/H.265 真实随机访问点分类计数 ==========
    /// [P0 v3] H.264 IDR 通过 800B 门限的次数
    pub h264_idr_broadcast: u64,
    /// [P0 v3] H.265 IDR/BLA(16-20) 通过 800B 门限的次数
    pub hevc_idr_broadcast: u64,
    /// [P0 v3] H.265 CRA(21) 通过 800B 门限的次数（修复前为 0）
    pub hevc_cra_broadcast: u64,
    /// [P0 v3] 假 CRA 被 800B 门限丢弃（修复后能看见 CRA 假帧）
    pub hevc_cra_fake_dropped: u64,
    /// [P0 v3] H.264/H.265 假 IDR/BLA 合计
    pub idr_fake_dropped: u64,
    /// [P1] H.264 IDR slice_header 校验失败的次数（FU-A 残片/编码器异常）
    pub slice_header_invalid: u64,
    // ========== [P2] IDR 间隔监控 + 0x9105 强制请求状态 ==========
    /// [P2] 自上次真实 IDR/BLA/CRA 广播以来过去秒数（None 表示从未广播过）
    pub last_real_key_age_secs: Option<u64>,
    /// [P2] 0x9105 强制 IDR 请求下发总次数
    pub force_keyframe_request_count: u64,
    /// [P2] 自上次 0x9105 下发以来过去秒数（None 表示从未下发）
    pub last_force_keyframe_age_secs: Option<u64>,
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
    /// ★ [阶段三 P3-extra B] 改为 per-stream 分片锁：
    ///   旧 Arc<RwLock<HashMap<_, MediaStream>>> 一把全局写锁把 8 条流的
    ///   handle_packet 全部串行化（同 1 个 tokio Mutex 守卫 20KB/帧）。
    ///   xiaoyu 基准：单 HashMap<Id, StreamState>，锁内仅 HashMap get + 字段赋值，
    ///     锁持时 < 1μs。
    ///
    ///   DashMap<Id, Arc<std::sync::Mutex<MediaStream>>>：
    ///     - 流集合层（create/remove）：DashMap 内部分片锁 × 16 shards，
    ///       create_stream / remove_stream 只占 1/16 shard，其余流完全无冲突。
    ///     - 包处理层（handle_packet）：仅锁单个 per-stream Mutex，
    ///       stream A/B/C/D... 并行处理，彻底消除跨流串行。
    ///       std::sync::Mutex 足够：MediaStream.handle_packet 纯同步 CPU，
    ///       没有 .await，无需 tokio::sync::Mutex（额外 futures 语义开销）。
    streams: Arc<dashmap::DashMap<String, Arc<std::sync::Mutex<MediaStream>>>>,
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
            // DashMap 以 concurrency(16) 默认 shard 数启动；cold path 新建/删除不阻塞热路径。
            streams: Arc::new(dashmap::DashMap::new()),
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

        // ★ [P3-extra B] DashMap：iter 只拿当前 shard 的读锁 + per-stream std mutex
        //   （不再拿全局 RwLock<HashMap> 写锁。TWCC 是低频 1Hz 路径，可接受 N 次 lock）
        for ref_multi in self.streams.iter() {
            let stream_arc = ref_multi.value();
            if let Ok(mut s) = stream_arc.lock() {
                s.update_qos_bandwidth(current_bitrate);
            }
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

        // =====================================================================
        // ★ [P3-extra B] DashMap per-stream 锁：
        //
        //   热路径（99% 帧）：
        //     1. self.streams.get(&stream_id) → 只锁定当前 shard 的 DashMap 读锁
        //        （其他 shard 不阻塞）→ 取出 &Arc<std::sync::Mutex<MediaStream>>
        //     2. .lock().unwrap() → 仅锁定本 stream 的小包处理
        //        （CH3/CH4/CH5/CH6 处理完全并行）
        //
        //   冷路径（< 0.01%，流首次出现）：
        //     DashMap.entry().or_insert_with() → 单 shard 写锁创建新 Arc<Mutex<MediaStream>>。
        //
        //   xiaoyu 对齐：从"全流串行"升级到"逐流并行"（真正 SMP 多核利用）。
        // =====================================================================

        // 先拿只读 get；99% 命中，完全绕过写路径
        let stream_arc: Arc<std::sync::Mutex<MediaStream>> = if let Some(v) = self.streams.get(&stream_id) {
            v.value().clone()
        } else {
            // 首次：DashMap entry API，单 shard 写锁 + max_streams 上限检查
            if self.streams.len() >= self.config.max_streams {
                return Err(StreamError::MaxStreamsReached(self.config.max_streams));
            }
            info!("[MediaHub] Auto-creating stream: {}", stream_id);
            let new_arc = Arc::new(std::sync::Mutex::new(MediaStream::new(&self.config.stream_config)));
            self.streams.insert(stream_id.clone(), new_arc.clone());
            new_arc
        };

        // 发送包到流（per-stream std mutex：本流 1 把锁，与其他流并行）
        let mut stream_guard = stream_arc
            .lock()
            .map_err(|_| StreamError::BroadcastError(format!("stream mutex poisoned: {}", stream_id)))?;
        stream_guard
            .handle_packet(&mut packet)
            .map_err(|e| StreamError::BroadcastError(e.to_string()))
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
        let stream_arc = self
            .streams
            .get(stream_id)
            .map(|v| v.value().clone())
            .ok_or_else(|| StreamError::NotFound(stream_id.to_string()))?;
        let s = stream_arc.lock().map_err(|_| {
            StreamError::BroadcastError(format!("subscribe stream mutex poisoned: {}", stream_id))
        })?;

        let rx = s.tx.subscribe();

        // =================================================================
        // ★ [阶段二 xiaoyu 严格对齐 画质根因修复] 不返回旧 GOP snapshot！
        // =================================================================
        let gop_snapshot: Option<Vec<AvPacket>> = None;

        let (detected_codec, codec_locked) = s.codec_info();
        let param_prefix = s.param_prefix();
        let param_prefix_ready = s.has_param_prefix();
        let receiver_count = s.tx.receiver_count();
        drop(s); // 提前释放 per-stream 锁，避免 info! 格式化期间无意义持锁

        info!(
            "[MediaHub-SUB-xiaoyu] New subscriber on {} (subs={}, codec={:?}, locked={}, param_ready={}, NO_GOP=true)",
            stream_id, receiver_count, detected_codec, codec_locked, param_prefix_ready,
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
    }

    /// ★ [xiaoyu移植] 获取指定流的 codec 嗅探状态 + 参数集prefix（用于play_stream API和WS推送）
    pub async fn get_stream_codec_and_prefix(&self, stream_id: &str) -> Option<SubscribeMeta> {
        let stream_arc = self.streams.get(stream_id)?.value().clone();
        let s = stream_arc.lock().ok()?;
        let (detected_codec, codec_locked) = s.codec_info();
        let param_prefix = s.param_prefix();
        let param_prefix_ready = s.has_param_prefix();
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
        // DashMap: contains_key 只拿 1 shard 读锁；不阻塞其他流
        if self.streams.contains_key(&stream_id) {
            return Err(StreamError::AlreadyExists(stream_id));
        }
        if self.streams.len() >= self.config.max_streams {
            return Err(StreamError::MaxStreamsReached(self.config.max_streams));
        }
        self.streams.insert(
            stream_id.clone(),
            Arc::new(std::sync::Mutex::new(MediaStream::new(&self.config.stream_config))),
        );
        info!("[MediaHub] Stream created: {}", stream_id);
        Ok(())
    }

    /// 移除指定流
    pub async fn remove_stream(&self, stream_id: &str) -> Result<(), StreamError> {
        if self.streams.remove(stream_id).is_some() {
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
        let timeout = self.config.stream_config.timeout_secs;

        // DashMap：先扫一遍收集 expired_ids，再逐个 shard.remove（避免 iter 持锁 remove）
        let expired_ids: Vec<String> = self
            .streams
            .iter()
            .filter_map(|ref_multi| {
                let sid = ref_multi.key().clone();
                let expired = ref_multi
                    .value()
                    .lock()
                    .map(|s| s.is_expired(timeout))
                    .unwrap_or(false);
                if expired { Some(sid) } else { None }
            })
            .collect();

        for stream_id in expired_ids {
            if let Some((_, arc)) = self.streams.remove(&stream_id) {
                if let Ok(s) = arc.lock() {
                    let stats = s.stats();
                    result.removed_streams.push((stream_id.clone(), stats.clone()));
                    result.total_bytes_freed += stats.total_bytes;
                }
                info!(
                    "[MediaHub] Cleaned up expired stream: {} (exceeded {}s timeout)",
                    stream_id, timeout
                );
            }
        }

        result.remaining_streams = self.streams.len();
        result
    }

    /// 获取指定流的统计信息
    pub async fn get_stream_stats(&self, stream_id: &str) -> Option<SingleStreamStats> {
        let arc = self.streams.get(stream_id)?.value().clone();
        arc.lock().map(|s| s.stats()).ok()
    }

    /// [P2] 标记指定流已下发 0x9105 强制 IDR 请求（节流 5s）
    /// 返回 true 表示已记录，false 表示流不存在或节流期内被拒
    pub async fn mark_force_keyframe_request(&self, stream_id: &str) -> ForceKeyframeResult {
        let arc = match self.streams.get(stream_id) {
            Some(r) => r.value().clone(),
            None => return ForceKeyframeResult::StreamNotFound,
        };
        let mut s = match arc.lock() {
            Ok(g) => g,
            Err(_) => return ForceKeyframeResult::LockError,
        };
        if s.mark_force_keyframe_request() {
            ForceKeyframeResult::Accepted
        } else {
            ForceKeyframeResult::Throttled
        }
    }

    /// 获取全局统计信息
    pub async fn get_stats(&self) -> MediaHubStats {
        let mut total_bytes = 0u64;
        let mut total_frames = 0u64;
        let mut total_subscribers = 0usize;
        let mut streams_stats = HashMap::new();

        for ref_multi in self.streams.iter() {
            let id = ref_multi.key().clone();
            if let Ok(s) = ref_multi.value().lock() {
                let stats = s.stats();
                total_bytes += stats.total_bytes;
                total_frames += stats.total_frames;
                total_subscribers += stats.subscriber_count;
                streams_stats.insert(id, stats);
            }
        }

        MediaHubStats {
            active_streams: self.streams.len(),
            total_bytes,
            total_frames,
            total_subscribers,
            streams_stats,
            uptime_secs: self.started_at.elapsed().as_secs() as u128,
        }
    }

    /// 检查流是否存在
    pub async fn stream_exists(&self, stream_id: &str) -> bool {
        self.streams.contains_key(stream_id)
    }

    /// 获取所有活跃流ID
    pub async fn list_active_streams(&self) -> Vec<String> {
        self.streams.iter().map(|r| r.key().clone()).collect()
    }

    /// ★ [xiaoyu移植 v2.0] 三级策略检测流实际编码：
    /// L0: 优先从逐NAL嗅探的 locked 状态取（最可靠，已对真实NAL做过单向锁定）
    /// L1: 未锁定时，从 GopCache 真实帧跑 detect_codec_from_bitstream（Strong才接受）
    /// L2: 以上都失败 → 返回 None（前端默认 H264 处理，最安全）
    pub async fn detect_stream_codec(&self, stream_id: &str) -> Option<VideoCodec> {
        let stream_arc = self.streams.get(stream_id)?.value().clone();
        let s = stream_arc.lock().ok()?;

        // ========== L0: 优先用逐NAL嗅探的 locked 状态（xiaoyu核心模式）==========
        let (sniff_codec, sniff_locked) = s.codec_info();
        if sniff_locked {
            info!(
                "[MediaHub-CODEC-L0] stream={} {:?} (逐NAL嗅探已锁定 → 100% reliable, 不再scan样本)",
                stream_id, sniff_codec
            );
            return Some(sniff_codec);
        }

        // ========== L1: 未锁定 → 从 GopCache 真实帧跑 detect_codec_from_bitstream ==========
        let gop = s.gop_cache.get_recent_gop();
        drop(s); // 释放流锁，sample 拼接 + detect 不持锁
        if gop.is_empty() {
            debug!(
                "[MediaHub-CODEC] stream={} sniff未锁定 + GopCache empty, return None (no frames yet)",
                stream_id
            );
            return None;
        }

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
        let mut aggregated = super::gcc::FrameDropStats::default();

        for ref_multi in self.streams.iter() {
            if let Ok(s) = ref_multi.value().lock() {
                if let Some(ref fd) = s.frame_drop {
                    let st = fd.get_stats();
                    aggregated.total_dropped += st.total_dropped;
                    aggregated.dropped_iframes += st.dropped_iframes;
                    aggregated.level_duration_secs =
                        aggregated.level_duration_secs.max(st.level_duration_secs);
                    if st.drop_level as u8 > aggregated.drop_level as u8 {
                        aggregated.drop_level = st.drop_level;
                        aggregated.video_bitrate_bps = st.video_bitrate_bps;
                        aggregated.available_bandwidth_bps = st.available_bandwidth_bps;
                    }
                }
            }
        }
        aggregated
    }

    /// 更新指定流的 QoS 带宽（由外部 GCC 拥塞控制器周期性调用）
    pub async fn update_stream_bandwidth(
        &self,
        stream_id: &str,
        bandwidth_bps: u64,
    ) -> Result<(), StreamError> {
        let arc = self
            .streams
            .get(stream_id)
            .map(|v| v.value().clone())
            .ok_or_else(|| StreamError::NotFound(stream_id.to_string()))?;
        if let Ok(mut s) = arc.lock() {
            s.update_qos_bandwidth(bandwidth_bps);
        }
        debug!(
            "[MediaHub] QoS bandwidth updated: {} → {} bps",
            stream_id, bandwidth_bps
        );
        Ok(())
    }

    // ========================================================================

    /// 停止MediaHub（释放所有资源）
    pub async fn stop(&self) {
        self.running
            .store(false, std::sync::atomic::Ordering::SeqCst);
        let count = self.streams.len();
        self.streams.clear();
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

/// [P2] 0x9105 强制 IDR 请求结果
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForceKeyframeResult {
    /// 已记录本次请求
    Accepted,
    /// 节流期内被拒（5s 内重复请求）
    Throttled,
    /// 流不存在
    StreamNotFound,
    /// 内部锁错误
    LockError,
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
 
