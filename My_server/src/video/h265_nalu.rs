//! / H.265/HEVC NALU 工具模块 — 全链路 H.265 码流感知
//!
//! # 在全链路中的位置
//! ```text
//! 终端 H.265 NALU → JT1078 帧解析 → VideoStreamManager → GOP 缓存 → WebSocket 透传 → 前端播放器
//!       ↑                                    ↑                   ↑
//!       └─ H265NaluUnit::parse()             └─ codec auto-detect  └─ VPS/SPS/PPS 注入
//! ```
//!
//! # H.265 NALU 类型速查
//! | NALU Type | 名称          | 含义                 |
//! |-----------|---------------|----------------------|
//! | 0-9       | TRAIL_N/R     | 尾随图像（P/B帧）    |
//! | 19        | IDR_W_RADL    | IDR帧（解码刷新）    |
//! | 20        | IDR_N_LP      | IDR帧（无前置图像）  |
//! | 21        | CRA_NUT       | 清洁随机访问         |
//! | 32        | VPS_NUT       | 视频参数集           |
//! | 33        | SPS_NUT       | 序列参数集           |
//! | 34        | PPS_NUT       | 图像参数集           |
//! | 39        | PREFIX_SEI    | SEI 补充增强信息     |
//!
//! # H.265 NAL 头结构 (2字节)
//! ```text
//! Byte 0: [f(1)] [nut_high(7)]     — forbidden_zero + NAL unit type 高7位
//! Byte 1: [nut_low(2)] [lid(6)] [tid(3)]
//!
//! 实际位布局 (16bit, MSB first):
//! Bit 15:     forbidden_zero_bit (应始终为0)
//! Bit 14-9:   nal_unit_type       (6-bit, 0-63)
//! Bit 8-3:    nuh_layer_id        (6-bit, 层ID)
//! Bit 2-0:    nuh_temporal_id_plus1 (3-bit, 时间层级)
//! ```
//!
//! # 与 H.264 NAL 头的关键区别
//! - H.264: 1字节头, nal_unit_type 在低5位 (0-31)
//! - H.265: 2字节头, nal_unit_type 在 bit14-9 (0-63)
//! - H.265 新增 VPS (Video Parameter Set), SPS/PPS 类型号不同
//! - H.265 IDR 类型为 19/20（非 H.264 的 5）

use crate::video::VideoFrameType;

// ===================== § 常量定义 =====================

/// H.265 NALU 起始码 (4字节 Annex B 格式)
#[allow(dead_code)]
const NALU_START_CODE_4: &[u8] = &[0x00, 0x00, 0x00, 0x01];
/// H.265 NALU 起始码 (3字节 Annex B 格式)
#[allow(dead_code)]
const NALU_START_CODE_3: &[u8] = &[0x00, 0x00, 0x01];

/// NALU 类型掩码 (提取 bit14-9)
#[allow(dead_code)]
const NALU_TYPE_SHIFT: u32 = 9;
const NALU_TYPE_MASK: u16 = 0x3F;

// ===================== § NALU 类型枚举 =====================

/// H.265/HEVC NALU 类型
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum H265NaluType {
    /// 0-9: 尾随图像 (P/B 切片)
    TrailN = 0,
    TrailR = 1,
    TsaN = 2,
    TsaR = 3,
    StsaN = 4,
    StsaR = 5,
    RadlN = 6,
    RadlR = 7,
    RaslN = 8,
    RaslR = 9,
    /// 19: IDR (解码刷新，可带前置图像)
    IdrWRadl = 19,
    /// 20: IDR (解码刷新，无前置图像)
    IdrNLp = 20,
    /// 21: CRA (清洁随机访问)
    CraNut = 21,
    /// 32: VPS (视频参数集) — H.265独有
    VpsNut = 32,
    /// 33: SPS (序列参数集)
    SpsNut = 33,
    /// 34: PPS (图像参数集)
    PpsNut = 34,
    /// 35: AUD (访问单元分隔符)
    AudNut = 35,
    /// 36: EOS (序列结束)
    EosNut = 36,
    /// 37: EOB (码流结束)
    EobNut = 37,
    /// 38: FD (填充数据)
    FdNut = 38,
    /// 39: PREFIX_SEI
    PrefixSei = 39,
    /// 40: SUFFIX_SEI
    SuffixSei = 40,
    /// 未知类型
    Unknown,
}

impl From<u8> for H265NaluType {
    fn from(val: u8) -> Self {
        match val {
            0 => H265NaluType::TrailN,
            1 => H265NaluType::TrailR,
            2 => H265NaluType::TsaN,
            3 => H265NaluType::TsaR,
            4 => H265NaluType::StsaN,
            5 => H265NaluType::StsaR,
            6 => H265NaluType::RadlN,
            7 => H265NaluType::RadlR,
            8 => H265NaluType::RaslN,
            9 => H265NaluType::RaslR,
            19 => H265NaluType::IdrWRadl,
            20 => H265NaluType::IdrNLp,
            21 => H265NaluType::CraNut,
            32 => H265NaluType::VpsNut,
            33 => H265NaluType::SpsNut,
            34 => H265NaluType::PpsNut,
            35 => H265NaluType::AudNut,
            36 => H265NaluType::EosNut,
            37 => H265NaluType::EobNut,
            38 => H265NaluType::FdNut,
            39 => H265NaluType::PrefixSei,
            40 => H265NaluType::SuffixSei,
            _ => H265NaluType::Unknown,
        }
    }
}

impl H265NaluType {
    /// 获取可读名称
    pub fn name(&self) -> &'static str {
        match self {
            H265NaluType::TrailN => "TRAIL_N",
            H265NaluType::TrailR => "TRAIL_R",
            H265NaluType::TsaN => "TSA_N",
            H265NaluType::TsaR => "TSA_R",
            H265NaluType::StsaN => "STSA_N",
            H265NaluType::StsaR => "STSA_R",
            H265NaluType::RadlN => "RADL_N",
            H265NaluType::RadlR => "RADL_R",
            H265NaluType::RaslN => "RASL_N",
            H265NaluType::RaslR => "RASL_R",
            H265NaluType::IdrWRadl => "IDR_W_RADL",
            H265NaluType::IdrNLp => "IDR_N_LP",
            H265NaluType::CraNut => "CRA_NUT",
            H265NaluType::VpsNut => "VPS",
            H265NaluType::SpsNut => "SPS",
            H265NaluType::PpsNut => "PPS",
            H265NaluType::AudNut => "AUD",
            H265NaluType::EosNut => "EOS",
            H265NaluType::EobNut => "EOB",
            H265NaluType::FdNut => "FD",
            H265NaluType::PrefixSei => "PREFIX_SEI",
            H265NaluType::SuffixSei => "SUFFIX_SEI",
            H265NaluType::Unknown => "UNKNOWN",
        }
    }

    /// 是否为 I帧 (IDR/CRA/BLA)
    pub fn is_idr(&self) -> bool {
        matches!(
            self,
            H265NaluType::IdrWRadl | H265NaluType::IdrNLp | H265NaluType::CraNut
        )
    }

    /// 是否为参数集 (VPS/SPS/PPS)
    pub fn is_parameter_set(&self) -> bool {
        matches!(
            self,
            H265NaluType::VpsNut | H265NaluType::SpsNut | H265NaluType::PpsNut
        )
    }

    /// 是否为尾随图像 (P/B帧)
    pub fn is_trail(&self) -> bool {
        let v = *self as u8;
        v <= 9
    }
}

// ===================== § NALU 信息结构 =====================

/// H.265 NALU 单元信息（轻量级，仅存储元数据指针）
#[derive(Debug, Clone)]
pub struct H265NaluInfo {
    /// NALU 类型
    pub nalu_type: H265NaluType,
    /// 在原始数据中的起始偏移
    pub offset: usize,
    /// NALU 数据长度（含起始码）
    pub len: usize,
    /// 层 ID (0-63)
    pub layer_id: u8,
    /// 时间层级 (1-7)
    pub temporal_id: u8,
}

impl H265NaluInfo {
    /// 是否为 I帧关键帧
    pub fn is_idr(&self) -> bool {
        self.nalu_type.is_idr()
    }

    /// 是否为参数集
    pub fn is_parameter_set(&self) -> bool {
        self.nalu_type.is_parameter_set()
    }
}

// ===================== § 检测与分类函数 =====================

/// 快速检测数据是否为 H.265 Annex B 码流
///
/// 检测策略（按优先级）：
/// 1. 查找起始码 00 00 00 01 或 00 00 01
/// 2. 解析2字节 NAL 头，提取 nal_unit_type (bit14-9)
/// 3. 验证 forbidden_zero_bit (bit15) = 0
/// 4. 验证 nal_unit_type 在合法范围 (0-40)
///
/// 与 H.264 的区别：
/// - H.264 在起始码后1字节头的 & 0x1F 解析 nal_unit_type
/// - H.265 在起始码后2字节头的中提取 bit14-9
pub fn is_h265_bitstream(data: &[u8]) -> bool {
    if data.len() < 6 {
        return false;
    }

    // 查找第一个起始码
    for i in 0..data.len().saturating_sub(3) {
        let remaining = data.len() - i;

        let start_len = if remaining >= 4 && data[i..i + 4] == [0x00, 0x00, 0x00, 0x01] {
            4
        } else if remaining >= 3 && data[i..i + 3] == [0x00, 0x00, 0x01] {
            3
        } else {
            continue;
        };

        // 起始码后至少需要2字节 H.265 NAL 头
        if i + start_len + 2 > data.len() {
            continue;
        }

        let b0 = data[i + start_len];
        let b1 = data[i + start_len + 1];

        // 校验 forbidden_zero_bit = 0
        if (b0 & 0x80) != 0 {
            continue;
        }

        // 提取 nal_unit_type (bit14-9 of the 16-bit NAL header)
        let header = ((b0 as u16) << 8) | (b1 as u16);
        let nut = ((header >> 9) & NALU_TYPE_MASK) as u8;

        // 验证 NAL unit type 在合法 H.265 范围
        if nut <= 40 && nut != 10 && nut != 11 && nut != 12 && nut != 13 && nut != 14 && nut != 15 {
            // 额外验证：VPS=32, SPS=33, PPS=34 是非常可靠的 H.265 标记
            if nut == 32 || nut == 33 || nut == 34 || nut == 19 || nut == 20 {
                return true;
            }
            // 对于其他类型，需要更多样本确认
            // 检查是否有 VPS/SPS/PPS 在数据中
            if contains_h265_param_set(&data[i..]) {
                return true;
            }
        }

        // 只检查第一个起始码位置，避免遍历整个大帧
        break;
    }

    false
}

/// 检查数据中是否包含 H.265 参数集 (VPS/SPS/PPS)
fn contains_h265_param_set(data: &[u8]) -> bool {
    let mut pos = 0;
    while pos + 4 <= data.len() {
        let start_len = if data[pos..].starts_with(&[0x00, 0x00, 0x00, 0x01]) {
            4
        } else if data[pos..].starts_with(&[0x00, 0x00, 0x01]) {
            3
        } else {
            pos += 1;
            continue;
        };

        if pos + start_len + 2 <= data.len() {
            let b0 = data[pos + start_len];
            let b1 = data[pos + start_len + 1];
            let header = ((b0 as u16) << 8) | (b1 as u16);
            let nut = ((header >> 9) & NALU_TYPE_MASK) as u8;
            if nut == 32 || nut == 33 || nut == 34 {
                return true;
            }
        }
        pos += start_len + 1;
    }
    false
}

/// 解析 H.265 码流，返回所有 NALU 信息列表
///
/// # Arguments
/// * `data` - H.265 Annex B 格式的原始字节数据
///
/// # Returns
/// 包含所有 NALU 元数据的列表（按码流中的出现顺序）
pub fn parse_h265_nalu_units(data: &[u8]) -> Vec<H265NaluInfo> {
    let mut nalus = Vec::new();
    let mut pos = 0usize;

    while pos + 3 <= data.len() {
        // 查找起始码
        let start_len = if pos + 4 <= data.len()
            && data[pos] == 0x00
            && data[pos + 1] == 0x00
            && data[pos + 2] == 0x00
            && data[pos + 3] == 0x01
        {
            4
        } else if data[pos] == 0x00 && data[pos + 1] == 0x00 && data[pos + 2] == 0x01 {
            3
        } else {
            pos += 1;
            continue;
        };

        // 需要至少2字节头
        if pos + start_len + 2 > data.len() {
            break;
        }

        let header_start = pos + start_len;
        let b0 = data[header_start];
        let b1 = data[header_start + 1];

        let header = ((b0 as u16) << 8) | (b1 as u16);
        let nut = ((header >> 9) & NALU_TYPE_MASK) as u8;
        let layer_id = ((header >> 3) & 0x3F) as u8;
        let temporal_id = (header & 0x07) as u8;

        // 查找下一个起始码（确定当前 NALU 的结束位置）
        let nalu_data_start = pos;
        let mut nalu_end = data.len();
        for j in (header_start + 2)..data.len().saturating_sub(2) {
            if j + 3 <= data.len() && data[j] == 0x00 && data[j + 1] == 0x00 && data[j + 2] == 0x01
            {
                nalu_end = j;
                break;
            }
            if j + 4 <= data.len()
                && data[j] == 0x00
                && data[j + 1] == 0x00
                && data[j + 2] == 0x00
                && data[j + 3] == 0x01
            {
                nalu_end = j;
                break;
            }
        }

        nalus.push(H265NaluInfo {
            nalu_type: H265NaluType::from(nut),
            offset: nalu_data_start,
            len: nalu_end - nalu_data_start,
            layer_id,
            temporal_id,
        });

        pos = nalu_end;
    }

    nalus
}

/// 分类 H.265 帧并返回详细的 NALU 信息
///
/// 判定规则（参考 H.265 spec §7.4.2.4.4）：
/// - 包含 IDR_W_RADL/IDR_N_LP → I帧
/// - 包含 CRA_NUT → I帧（Clean Random Access）
/// - 仅包含 TRAIL_N/TRAIL_R 等 → P/B帧
/// - 仅包含参数集(VPS/SPS/PPS) → 不返回帧类型 (None)，由上层处理
///
/// # Returns
/// (帧类型, NALU信息列表)
pub fn classify_h265_frame_with_info(data: &[u8]) -> (Option<VideoFrameType>, Vec<H265NaluInfo>) {
    let nalus = parse_h265_nalu_units(data);

    if nalus.is_empty() {
        return (None, vec![]);
    }

    let has_idr = nalus.iter().any(|n| n.nalu_type.is_idr());
    let has_vcl = nalus
        .iter()
        .any(|n| n.nalu_type.is_trail() || n.nalu_type.is_idr());
    let _has_param = nalus.iter().any(|n| n.nalu_type.is_parameter_set());
    let only_params = nalus.iter().all(|n| {
        n.nalu_type.is_parameter_set()
            || matches!(
                n.nalu_type,
                H265NaluType::PrefixSei | H265NaluType::SuffixSei | H265NaluType::AudNut
            )
    });

    let frame_type = if has_idr {
        Some(VideoFrameType::IFrame)
    } else if only_params {
        // 纯参数集，上层需要缓存（VPS/SPS/PPS），但帧本身不是完整图像帧
        None
    } else if has_vcl {
        Some(VideoFrameType::PFrame)
    } else {
        None
    };

    (frame_type, nalus)
}

// ===================== § 单元测试 =====================

#[cfg(test)]
mod tests {
    use super::*;

    /// 构造一个最小的 H.265 IDR 帧用于测试
    fn make_h265_idr_frame() -> Vec<u8> {
        let mut data = Vec::new();
        // VPS (nut=32)
        data.extend_from_slice(&[0x00, 0x00, 0x00, 0x01]);
        let vps_header: u16 = (32u16 << 9) | 1; // nut=32, lid=0, tid=1
        data.extend_from_slice(&vps_header.to_be_bytes());
        data.extend_from_slice(&[0xAA; 10]); // VPS payload

        // SPS (nut=33)
        data.extend_from_slice(&[0x00, 0x00, 0x00, 0x01]);
        let sps_header: u16 = (33u16 << 9) | 1;
        data.extend_from_slice(&sps_header.to_be_bytes());
        data.extend_from_slice(&[0xBB; 15]); // SPS payload

        // PPS (nut=34)
        data.extend_from_slice(&[0x00, 0x00, 0x00, 0x01]);
        let pps_header: u16 = (34u16 << 9) | 1;
        data.extend_from_slice(&pps_header.to_be_bytes());
        data.extend_from_slice(&[0xCC; 5]); // PPS payload

        // IDR_W_RADL (nut=19)
        data.extend_from_slice(&[0x00, 0x00, 0x00, 0x01]);
        let idr_header: u16 = (19u16 << 9) | 1;
        data.extend_from_slice(&idr_header.to_be_bytes());
        data.extend_from_slice(&[0xDD; 50]); // IDR payload

        data
    }

    /// 构造一个最小的 H.265 P帧
    fn make_h265_p_frame() -> Vec<u8> {
        let mut data = Vec::new();
        // TRAIL_R (nut=1)
        data.extend_from_slice(&[0x00, 0x00, 0x00, 0x01]);
        let trail_header: u16 = (1u16 << 9) | 1;
        data.extend_from_slice(&trail_header.to_be_bytes());
        data.extend_from_slice(&[0xEE; 30]);

        data
    }

    #[test]
    fn test_is_h265_bitstream_positive() {
        let data = make_h265_idr_frame();
        assert!(
            is_h265_bitstream(&data),
            "H265 IDR frame should be detected as H265"
        );
    }

    #[test]
    fn test_is_h265_bitstream_negative_for_h264() {
        // H264 IDR: 00 00 00 01 65 (IDR, nri=3)
        let h264_idr = [0x00, 0x00, 0x00, 0x01, 0x65, 0x88, 0x84, 0x00, 0xFF];
        assert!(
            !is_h265_bitstream(&h264_idr),
            "H264 should NOT be detected as H265"
        );
    }

    #[test]
    fn test_is_h265_bitstream_short_data() {
        assert!(!is_h265_bitstream(&[0x00, 0x00, 0x00]), "Too short");
        assert!(!is_h265_bitstream(&[]), "Empty");
    }

    #[test]
    fn test_parse_h265_nalu_units_from_idr() {
        let data = make_h265_idr_frame();
        let nalus = parse_h265_nalu_units(&data);
        assert!(
            nalus.len() >= 4,
            "Expected at least 4 NALUs (VPS+SPS+PPS+IDR), got {}",
            nalus.len()
        );

        // 检查 VPS
        assert_eq!(nalus[0].nalu_type, H265NaluType::VpsNut);
        // 检查 IDR
        let idr_nalu = nalus.iter().find(|n| n.nalu_type.is_idr());
        assert!(idr_nalu.is_some(), "Should have an IDR NALU");
    }

    #[test]
    fn test_classify_h265_idr_frame() {
        let data = make_h265_idr_frame();
        let (frame_type, nalus) = classify_h265_frame_with_info(&data);
        assert_eq!(frame_type, Some(VideoFrameType::IFrame));
        assert!(!nalus.is_empty());
    }

    #[test]
    fn test_classify_h265_p_frame() {
        let data = make_h265_p_frame();
        let (frame_type, _nalus) = classify_h265_frame_with_info(&data);
        assert_eq!(frame_type, Some(VideoFrameType::PFrame));
    }

    #[test]
    fn test_h265_nalu_type_from() {
        assert_eq!(H265NaluType::from(0), H265NaluType::TrailN);
        assert_eq!(H265NaluType::from(19), H265NaluType::IdrWRadl);
        assert_eq!(H265NaluType::from(20), H265NaluType::IdrNLp);
        assert_eq!(H265NaluType::from(32), H265NaluType::VpsNut);
        assert_eq!(H265NaluType::from(33), H265NaluType::SpsNut);
        assert_eq!(H265NaluType::from(34), H265NaluType::PpsNut);
        assert_eq!(H265NaluType::from(255), H265NaluType::Unknown);
    }

    #[test]
    fn test_h265_nalu_type_methods() {
        assert!(H265NaluType::IdrWRadl.is_idr());
        assert!(H265NaluType::IdrNLp.is_idr());
        assert!(!H265NaluType::TrailR.is_idr());

        assert!(H265NaluType::VpsNut.is_parameter_set());
        assert!(H265NaluType::SpsNut.is_parameter_set());
        assert!(H265NaluType::PpsNut.is_parameter_set());
        assert!(!H265NaluType::TrailR.is_parameter_set());

        assert!(H265NaluType::TrailN.is_trail());
        assert!(H265NaluType::RaslR.is_trail());
    }

    #[test]
    fn test_h265_empty_data() {
        let (frame_type, nalus) = classify_h265_frame_with_info(&[]);
        assert_eq!(frame_type, None);
        assert!(nalus.is_empty());
    }

    #[test]
    fn test_h265_forbidden_bit_rejection() {
        // 构造一个 forbidden_zero_bit=1 的非法 NAL (bit15=1)
        let mut data = vec![0x00, 0x00, 0x00, 0x01];
        let header: u16 = (1 << 15) | (19u16 << 9) | 1; // f=1 (illegal), nut=19
        data.extend_from_slice(&header.to_be_bytes());
        data.extend_from_slice(&[0xFF; 10]);
        assert!(!is_h265_bitstream(&data), "f=1 should be rejected");
    }
}
