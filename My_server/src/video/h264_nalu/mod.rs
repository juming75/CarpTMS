//! / H.264 NALU 工具模块 — 全链路 H.264 码流感知
//!
//! # 在全链路中的位置
//! ```text
//! 终端 H.264 NALU → JT1078 帧解析 → VideoStreamManager → GOP 缓存 → WebSocket 透传 → 前端播放器
//!       ↑                                    ↑                   ↑
//!       └─ H264NaluUnit::parse()             └─ detect_and_annotate()  └─ SPS/PPS 注入
//! ```
//!
//! # H.264 NALU 类型速查
//! | NALU Type | 名称      | 含义                 | 在全链路的作用             |
//! |-----------|-----------|----------------------|---------------------------|
//! | 1         | Non-IDR   | P/B帧(非关键帧)      | FrameBuffer P/B 分支       |
//! | 5         | IDR       | I帧(关键帧)          | FrameBuffer I 分支+GOP刷新 |
//! | 7         | SPS       | 序列参数集           | 新订阅者首屏：前拼到IDR前  |
//! | 8         | PPS       | 图像参数集           | 解码器初始化必须           |
//! | 6         | SEI       | 补充增强信息         | 透传(时间戳/缩放等)        |
//! | 9         | AU        | 访问单元分隔符       | 帧边界标记                 |
//!
//! # 使用方式
//! ```ignore
//! use crate::video::h264_nalu::{H264NaluUnit, parse_h264_nalu_units};
//!
//! let jt1078_payload: &[u8] = &frame.payload;
//! let nalus = parse_h264_nalu_units(jt1078_payload);
//! for nalu in &nalus {
//!     info!("H.264 NALU: type={} name={} size={}", nalu.nalu_type, nalu.type_name(), nalu.data.len());
//! }
//! ```

use tracing::{debug, trace};

// ===================== Phase 6 submodules =====================
// types: NaluType enum; sps: SpsInfo; classify: frame classification;
// fua: FU-A reassembler; tests / phase5_3_bench: test modules.
mod classify;
mod fua;
mod sps;
mod types;

pub(crate) use classify::classify_frame_type_from_nalus;
pub use classify::{
    classify_h264_frame, classify_h264_frame_with_info, describe_h264_payload,
    detect_h264_in_payload, extract_parameter_sets,
};
pub use fua::FuAReassembler;
pub use sps::SpsInfo;
pub use types::NaluType;

// VideoFrameType re-imported from parent: submodules refer to super::VideoFrameType
pub(crate) use super::VideoFrameType;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod phase5_3_bench;

// ===================== § 常量定义 =====================

/// H.264 NALU 起始码 (4字节 Annex B 格式)
const NALU_START_CODE_4: &[u8] = &[0x00, 0x00, 0x00, 0x01];
/// H.264 NALU 起始码 (3字节 Annex B 格式)
const NALU_START_CODE_3: &[u8] = &[0x00, 0x00, 0x01];

/// NALU 类型掩码 (取低5位)
const NALU_TYPE_MASK: u8 = 0x1F;

// ===================== § H.264 NALU 单元 =====================

/// 单个 H.264 NALU 单元 (含起始码)
#[derive(Debug, Clone)]
pub struct H264NaluUnit {
    /// NALU 起始码长度 (3 或 4 字节)
    pub start_code_len: u8,
    /// NALU 类型
    pub nalu_type: NaluType,
    /// NALU 头字节 (含 forbidden_zero_bit + nal_ref_idc + nal_unit_type)
    pub header_byte: u8,
    /// NALU 完整数据 (起始码 + 头 + RBSP)
    pub data: Vec<u8>,
}

impl H264NaluUnit {
    /// 创建新的 NALU 单元
    pub fn new(start_code_len: u8, header_byte: u8, data: Vec<u8>) -> Self {
        let nalu_type = NaluType::from_u8(header_byte);
        Self {
            start_code_len,
            nalu_type,
            header_byte,
            data,
        }
    }

    /// 获取 NALU RBSP 数据 (去掉起始码和头字节)
    pub fn rbsp(&self) -> &[u8] {
        let offset = self.start_code_len as usize + 1; // +1 for header byte
        if offset < self.data.len() {
            &self.data[offset..]
        } else {
            &[]
        }
    }

    /// NALU 类型名称
    pub fn type_name(&self) -> &'static str {
        self.nalu_type.name()
    }

    /// 是否为关键帧 IDR
    pub fn is_idr(&self) -> bool {
        self.nalu_type.is_idr()
    }

    /// 是否为参数集
    pub fn is_parameter_set(&self) -> bool {
        self.nalu_type.is_parameter_set()
    }

    /// 是否为视频切片
    pub fn is_video_slice(&self) -> bool {
        self.nalu_type.is_video_slice()
    }

    /// 对 NALU 的 RBSP 部分执行 deescape（去掉 emulation prevention bytes）
    ///
    /// H.264 编码器为防止 NALU 内部出现伪起始码，会在 RBSP 中插入
    /// emulation prevention bytes (0x00 0x00 0x03)。此方法保留起始码和 NAL 头字节，
    /// 只对 RBSP 部分执行 deescape，确保下游 SPS 解析、FLV 封装等得到干净的 RBSP。
    ///
    /// **关键**：必须在 NALU 边界检测（按起始码切分）**之后**执行。
    /// 错误顺序：先 deescape 整个 payload → 00 00 03 01 变成 00 00 01（假起始码）→ NALU 切分错误
    /// 正确顺序：先按起始码切分 NALU → 再对每个 NALU 的 RBSP deescape
    pub fn deescape_rbsp(&mut self) {
        let sc_len = self.start_code_len as usize;
        let header_offset = sc_len + 1; // 起始码 + 头字节
        if header_offset >= self.data.len() {
            return; // 没有 RBSP 数据
        }
        let raw_rbsp = &self.data[header_offset..];
        let deescaped_rbsp = deescape_h264_payload(raw_rbsp);
        // 若无变化，避免重建（大多数 NALU 不含 emulation prevention bytes）
        if deescaped_rbsp.len() == raw_rbsp.len() && deescaped_rbsp.as_slice() == raw_rbsp {
            return;
        }
        // 重建 data: 起始码 + 头字节 + deescaped RBSP
        let mut new_data = Vec::with_capacity(header_offset + deescaped_rbsp.len());
        new_data.extend_from_slice(&self.data[..header_offset]);
        new_data.extend_from_slice(&deescaped_rbsp);
        self.data = new_data;
    }
}

// ===================== § H.264 码流工具函数 =====================

/// 去除H.264 emulation prevention bytes
///
/// H.264编码器为防止数据中出现伪起始码(0x000000/0x000001/0x000002)，
/// 会在连续两个0x00后插入0x03字节。此函数将这些0x03移除，还原原始数据。
///
/// 规则：0x00 0x00 0x03 → 0x00 0x00（移除0x03）
pub fn deescape_h264_payload(data: &[u8]) -> Vec<u8> {
    let mut result = Vec::with_capacity(data.len());
    let mut i = 0;
    while i < data.len() {
        if i + 2 < data.len() && data[i] == 0x00 && data[i + 1] == 0x00 && data[i + 2] == 0x03 {
            // emulation prevention byte: 0x00 0x00 0x03 → 0x00 0x00
            result.push(0x00);
            result.push(0x00);
            i += 3;
        } else {
            result.push(data[i]);
            i += 1;
        }
    }
    result
}

/// 从字节切片中查找下一个 NALU 起始码的位置
///
/// 返回 Some((start_idx, start_code_len)) 或 None
fn find_nalu_start(data: &[u8], offset: usize) -> Option<(usize, u8)> {
    let remaining = data.len() - offset;
    if remaining < 4 {
        return None;
    }

    for i in offset..data.len() - 3 {
        if &data[i..i + 4] == NALU_START_CODE_4 {
            return Some((i, 4));
        }
        if i < data.len() - 2 && &data[i..i + 3] == NALU_START_CODE_3 {
            return Some((i, 3));
        }
    }
    None
}

/// 解析 H.264 Annex B 格式的原始码流，提取所有 NALU 单元
///
/// # 参数
/// - `data`: 原始 H.264 字节流 (Annex B 格式)
///
/// # 返回
/// - `Vec<H264NaluUnit>`: 按顺序排列的 NALU 单元列表
///
/// # 示例
/// ```ignore
/// let nalus = parse_h264_nalu_units(&jt1078_frame.payload);
/// for n in &nalus {
///     println!("NALU type={} name={}", n.nalu_type as u8, n.type_name());
/// }
/// ```
pub fn parse_h264_nalu_units(data: &[u8]) -> Vec<H264NaluUnit> {
    let mut nalus: Vec<H264NaluUnit> = Vec::new();
    let mut offset = 0usize;

    // 先尝试标准起始码解析（Annex B格式）
    while let Some((start_idx, sc_len)) = find_nalu_start(data, offset) {
        // 查找下一个起始码位置 = 当前 NALU 的结束位置
        let next_offset =
            if let Some((next_start, _)) = find_nalu_start(data, start_idx + sc_len as usize) {
                next_start
            } else {
                data.len() // 最后一个 NALU 延伸到数据末尾
            };

        let nalu_data = data[start_idx..next_offset].to_vec();
        // 头字节位于起始码之后
        let header_idx = start_idx + sc_len as usize;
        let header_byte = if header_idx < data.len() {
            data[header_idx]
        } else {
            0
        };

        nalus.push(H264NaluUnit::new(sc_len, header_byte, nalu_data));
        offset = next_offset;
    }

    // ★ [xiaoyu 1:1 对齐] 无起始码或单起始码时，保持最小假设：
    //
    //   * 如果标准 Annex-B 切分没有命中任何起始码 → 整段 data 就是一个裸 NALU
    //     （完全对齐 xiaoyu h264.rs split_annex_b L230-232 `return vec![data.to_vec()]`）。
    //
    //   * 如果只命中 1 个起始码 → 把最后一段（起始码之后到数据末尾）作为唯一 NALU
    //     （上面循环已处理，无需再次扫描内部字节）。
    //
    // 「v11/v12 边界扫描」永久删除：之前按 SPS/PPS 头字节(0x67/0x68)当锚点扫普通 slice
    // 内部字节，大量误切出 1B/2B 垃圾 NALU（type=5 len=1B 等），过滤后无关键帧 =
    // 前端 waitingKey 永久死锁 = 全程花屏。xiaoyu 从未有此逻辑，直接删除。
    if nalus.is_empty() && !data.is_empty() {
        let header_byte = data[0];
        let nal_type = header_byte & 0x1F;
        let forbidden_zero = (header_byte >> 7) & 0x01;
        if forbidden_zero == 0 && matches!(nal_type, 1..=15 | 24..=31) {
            trace!(
                "[H264-NALU-xiaoyu] bare raw NAL (no start codes): type={} len={}",
                nal_type,
                data.len()
            );
            nalus.push(H264NaluUnit::new(0, header_byte, data.to_vec()));
        }
    }

    // [关键修复 v15] 对每个 NALU 的 RBSP 执行 deescape（去掉 emulation prevention bytes）
    //
    // 根因：此前调用方(jt1078_stream.rs)在调用 parse_h264_nalu_units 之前，先对整个
    // payload 执行了 deescape_h264_payload。这会把 NALU 内部的 emulation prevention
    // 序列 00 00 03 01 还原成 00 00 01，从而"制造"出假的起始码，导致 NALU 边界检测
    // 把一个 NALU 错误地切成多个，0x9F 等内部字节被误当成 NAL 头(forbidden_zero=1,
    // type=31→Unknown=255)，最终 SPS/PPS/IDR 全部丢失，FLV 无 AVC SequenceHeader，
    // 前端黑屏 30+ 天。
    //
    // 正确顺序：先按原始 Annex-B 起始码切分 NALU（此时 emulation prevention bytes
    // 仍存在，不会产生假起始码），再对每个 NALU 的 RBSP 单独 deescape。
    //
    // 注意：仅对标准 NALU 执行 deescape。FU-A/STAP-A 等 RTP 容器的 payload 结构不同
    // （emulation prevention 在分片/聚合前已处理），对其 deescape 会破坏 FU payload
    // 和 STAP 长度字段。RTP 容器由 parse_h264_full 重组后再 deescape。
    for nalu in &mut nalus {
        if !nalu.nalu_type.is_rtp_container() {
            nalu.deescape_rbsp();
        }
    }

    // [P1 #10] NALU 诊断摘要 — 仅 debug/trace 级别，避免热路径性能影响
    if !nalus.is_empty() {
        let type_counts = nalus
            .iter()
            .fold(std::collections::HashMap::new(), |mut acc, nalu| {
                *acc.entry(nalu.nalu_type as u8).or_insert(0u32) += 1;
                acc
            });
        let has_sps = type_counts.contains_key(&7);
        let has_pps = type_counts.contains_key(&8);
        let has_idr = type_counts.contains_key(&5);
        let has_non_idr = type_counts.contains_key(&1);
        let total_bytes: usize = nalus.iter().map(|n| n.data.len()).sum();

        trace!(
            "[H264-NALU] parse summary: nalus={} total_bytes={} SPS={} PPS={} IDR={} NonIDR={} types={:?}",
            nalus.len(), total_bytes, has_sps, has_pps, has_idr, has_non_idr,
            type_counts.keys().copied().collect::<Vec<_>>()
        );

        // IDR 帧关键诊断
        if has_idr {
            debug!(
                "[H264-NALU] IDR frame detected: SPS={} PPS={} NALUs={} bytes={} — GOP refresh triggered",
                has_sps, has_pps, nalus.len(), total_bytes
            );
        }

        // SPS/PPS 缺失诊断（IDR 无 SPS/PPS 会导致解码失败）
        if has_idr && (!has_sps || !has_pps) {
            debug!(
                "[H264-NALU] ⚠ IDR frame missing SPS/PPS: SPS={} PPS={} — decoder may fail",
                has_sps, has_pps
            );
        }
    }

    nalus
}

/// 检测有效载荷中是否包含 H.264 NALU (检查起始码)
///
/// 关键：H.264 和 H.265 使用相同的 Annex-B 起始码 (00 00 00 01 / 00 00 01)，
/// 必须在起始码后检查 NALU 头来区分编码格式：
/// - H.264: 1字节头，nal_type = byte & 0x1F，范围 0-31
/// - H.265: 2字节头，nal_type = (header>>9) & 0x3F，范围 0-40
/// H.265 特有 NALU type: VPS=32, SPS=33, PPS=34, IDR=19/20 — 这些在 H.264 中不存在
pub fn is_h264_bitstream(data: &[u8]) -> bool {
    if data.len() < 4 {
        return false;
    }
    // 检查标准起始码（Annex B格式）
    let has_sc4 = data.len() >= 5 && &data[0..4] == NALU_START_CODE_4;
    let has_sc3 = data.len() >= 4 && &data[0..3] == NALU_START_CODE_3;

    if has_sc4 || has_sc3 {
        // 起始码后检查 NALU 头，排除 H.265 数据
        let hdr_offset = if has_sc4 { 4 } else { 3 };
        if hdr_offset + 2 <= data.len() {
            let b0 = data[hdr_offset];
            let b1 = data[hdr_offset + 1];
            // H.265 NALU 头: forbidden_zero_bit(bit7)=0, nal_type=(header>>9)&0x3F
            // 先检查 forbidden_zero_bit
            if (b0 & 0x80) == 0 {
                let header = ((b0 as u16) << 8) | (b1 as u16);
                let h265_nut = ((header >> 9) & 0x3F) as u8;
                // H.265 特有类型：VPS=32, SPS=33, PPS=34, IDR_W_RADL=19, IDR_N_LP=20
                if h265_nut == 32 || h265_nut == 33 || h265_nut == 34
                    || h265_nut == 19 || h265_nut == 20
                {
                    // 这是 H.265 流，不是 H.264
                    return false;
                }
            }
        }
        // 不是 H.265 特有类型 → 按起始码存在判定为 H.264
        return true;
    }
    // [非标终端兼容] 无起始码的裸NALU数据检测
    // 部分厂商终端发送的H.264分包帧payload直接为NALU裸数据（如0x67 SPS、0x65 IDR），
    // 不包含起始码，需要通过NALU头有效性判断。
    let nal_header = data[0];
    let nal_type = nal_header & 0x1F;
    let forbidden_zero = (nal_header >> 7) & 0x01;
    // 有效的H.264 NALU: forbidden_zero=0, nal_type在1-15或24-31之间（排除16-23保留类型）
    forbidden_zero == 0 && matches!(nal_type, 1..=15 | 24..=31)
}

/// 解析 STAP-A 聚合包，提取其中的多个 NALU 单元
///
/// STAP-A 格式（不含 RTP 头）:
/// [FU indicator (1B)] [FU header (1B)] [NALU1 length (2B)] [NALU1 data] [NALU2 length (2B)] [NALU2 data] ...
pub fn parse_stap_a(nalu: &H264NaluUnit) -> Vec<H264NaluUnit> {
    let rbsp = nalu.rbsp();
    let mut result = Vec::new();
    let mut offset = 0;

    while offset + 2 <= rbsp.len() {
        // 读取 NALU 长度（2字节大端）
        let nalu_len = ((rbsp[offset] as u16) << 8) | (rbsp[offset + 1] as u16);
        offset += 2;

        if offset + nalu_len as usize > rbsp.len() {
            tracing::warn!(
                "[STAP-A] Invalid NALU length: offset={}, len={}, total={}",
                offset,
                nalu_len,
                rbsp.len()
            );
            break;
        }

        let nalu_data = &rbsp[offset..offset + nalu_len as usize];
        offset += nalu_len as usize;

        if !nalu_data.is_empty() {
            let header_byte = nalu_data[0];
            let nal_type = header_byte & 0x1F;
            let forbidden_zero = (header_byte >> 7) & 0x01;

            // 有效的 H.264 NALU 头
            if forbidden_zero == 0 && matches!(nal_type, 1..=15 | 24..=31) {
                let mut full_data = Vec::with_capacity(4 + nalu_data.len());
                full_data.extend_from_slice(&[0x00, 0x00, 0x00, 0x01]);
                full_data.extend_from_slice(nalu_data);

                result.push(H264NaluUnit::new(4, header_byte, full_data));
            }
        }
    }

    debug!("[STAP-A] Parsed {} NALUs", result.len());
    result
}

/// 完全解析 H.264 码流，包括处理 FU-A 分片和 STAP-A 聚合
///
/// 此函数会：
/// 1. 解析 Annex-B 格式的 NALU 单元
/// 2. 自动重组 FU-A 分片为完整 NALU
/// 3. 自动展开 STAP-A 聚合包中的 NALU
///
/// # 参数
/// - `data`: 原始 H.264 字节流
/// - `reassembler`: FU-A 重组器（跨帧状态保持）
///
/// # 返回
/// - 完全解析后的 NALU 单元列表
pub fn parse_h264_full(data: &[u8], reassembler: &mut FuAReassembler) -> Vec<H264NaluUnit> {
    let mut result = Vec::new();

    // 1. 先解析基本的 NALU 单元
    let nalus = parse_h264_nalu_units(data);

    for nalu in nalus {
        match nalu.nalu_type {
            NaluType::FuA | NaluType::FuB => {
                // 2. 处理 FU-A/FU-B 分片
                if let Some(reassembled) = reassembler.process_fu_a(&nalu) {
                    // 重组完成，解析重组后的完整 NALU
                    let _header_byte = reassembled[4]; // 跳过起始码
                    let new_nalus = parse_h264_nalu_units(&reassembled);
                    result.extend(new_nalus);
                }
            },
            NaluType::StapA => {
                // 3. 处理 STAP-A 聚合包
                let sub_nalus = parse_stap_a(&nalu);
                result.extend(sub_nalus);
            },
            _ => {
                // 4. 普通 NALU 直接添加
                result.push(nalu);
            },
        }
    }

    result
}
