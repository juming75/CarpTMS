//! AV1 OBU 解析模块 — 全链路 AV1 码流感知
//!
//! # 在全链路中的位置
//! ```text
//! 终端 AV1 OBU → JT1078 帧解析 → VideoStreamManager → GOP 缓存 → WebSocket 透传 → 前端播放器
//!       ↑                                    ↑                   ↑
//!       └─ parse_av1_obu_units()             └─ codec auto-detect  └─ OBU_SEQUENCE_HEADER 注入
//! ```
//!
//! # AV1 OBU (Open Bitstream Unit) 格式
//! AV1 使用 OBU 而非 NALU。OBU Header 是 1 字节（MSB 优先）：
//! ```text
//! bit0(MSB): obu_forbidden_bit = 0
//! bit1-4:    obu_type (4 bits)
//! bit5:      obu_extension_flag
//! bit6:      obu_has_size_field
//! bit7(LSB): reserved = 0
//! ```
//!
//! # OBU 类型速查
//! | OBU Type | 名称                | 含义                    |
//! |----------|---------------------|-------------------------|
//! | 1        | SEQUENCE_HEADER     | 序列头（类似 SPS）      |
//! | 2        | TEMPORAL_DELIMITER   | 访问单元分隔符          |
//! | 3        | FRAME_HEADER        | 帧头                    |
//! | 4        | TILE_GROUP          | Tile 组                 |
//! | 5        | METADATA            | 元数据                  |
//! | 6        | FRAME               | 帧数据（含帧头）        |
//! | 7        | REDUNDANT_FRAME_HDR | 冗余帧头                |
//! | 8        | TILE_LIST           | Tile 列表               |
//! | 15       | PADDING             | 填充                    |
//!
//! # 与 H.264/H.265 的关键区别
//! - H.264/H.265 使用 Annex-B 起始码 (00 00 00 01) 分隔 NALU
//! - AV1 使用 OBU 格式（header + LEB128 size），无起始码
//! - AV1 关键帧判定：OBU_SEQUENCE_HEADER 后跟 OBU_FRAME 通常是关键帧
//! - AV1 OBU size 使用 LEB128 变长编码

// ===================== § OBU 类型枚举 =====================

/// AV1 OBU 类型
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Av1ObuType {
    /// 1: 序列头（类似 SPS）
    SequenceHeader = 1,
    /// 2: 访问单元分隔符
    TemporalDelimiter = 2,
    /// 3: 帧头
    FrameHeader = 3,
    /// 4: Tile 组
    TileGroup = 4,
    /// 5: 元数据
    Metadata = 5,
    /// 6: 帧数据（含帧头）
    Frame = 6,
    /// 7: 冗余帧头
    RedundantFrameHeader = 7,
    /// 8: Tile 列表
    TileList = 8,
    /// 15: 填充
    Padding = 15,
    /// 未知类型
    Unknown = 0,
}

impl From<u8> for Av1ObuType {
    fn from(val: u8) -> Self {
        match val {
            1 => Self::SequenceHeader,
            2 => Self::TemporalDelimiter,
            3 => Self::FrameHeader,
            4 => Self::TileGroup,
            5 => Self::Metadata,
            6 => Self::Frame,
            7 => Self::RedundantFrameHeader,
            8 => Self::TileList,
            15 => Self::Padding,
            _ => Self::Unknown,
        }
    }
}

// ===================== § OBU 信息结构 =====================

/// OBU 单元信息（轻量级，仅存储元数据指针）
#[derive(Debug, Clone)]
pub struct Av1ObuInfo {
    /// OBU 类型
    pub obu_type: Av1ObuType,
    /// OBU 类型原始值
    pub obu_type_raw: u8,
    /// 在原始数据中的起始偏移
    pub offset: usize,
    /// OBU 数据长度（含 header + extension + size_field + payload）
    pub len: usize,
}

// ===================== § 检测与解析函数 =====================

/// 从 OBU header 字节获取类型
///
/// OBU header bit 布局（MSB 优先）:
///   bit0: forbidden, bit1-4: type, bit5: extension, bit6: has_size, bit7: reserved
/// 类型在 bit1-4，右移 3 位后取低 4 位
pub fn get_obu_type(header_byte: u8) -> u8 {
    (header_byte >> 3) & 0x0F
}

/// 检测是否为 AV1 码流
///
/// AV1 低开销格式直接以 OBU 开始（无起始码）：
/// - OBU_TEMPORAL_DELIMITER (type=2) → header byte = 0x12 (type=2, has_size=1)
/// - OBU_SEQUENCE_HEADER (type=1) → header byte = 0x0A (type=1, has_size=1)
/// - OBU_FRAME (type=6) → header byte = 0x32 (type=6, has_size=1)
///
/// 注意：AV1 不使用 00 00 00 01 起始码，因此不会被 H.264/H.265 检测器误判
pub fn is_av1_bitstream(data: &[u8]) -> bool {
    if data.is_empty() {
        return false;
    }
    let first_type = get_obu_type(data[0]);
    matches!(first_type, 1 | 2 | 6)
}

/// 读取 LEB128 编码的值
///
/// AV1 OBU size 字段使用 LEB128 变长编码：
/// 每字节低 7 位是数据，最高位为 1 表示后续还有字节
///
/// # Returns
/// (解码值, 占用字节数)
fn read_leb128(data: &[u8]) -> (usize, usize) {
    let mut value = 0usize;
    let mut bytes_read = 0;

    for (i, &byte) in data.iter().enumerate() {
        value |= ((byte & 0x7F) as usize) << (7 * i);
        bytes_read = i + 1;
        if (byte & 0x80) == 0 {
            break;
        }
    }

    (value, bytes_read)
}

/// 解析 AV1 OBU 单元
///
/// # Arguments
/// * `data` - AV1 OBU 格式的原始字节数据
///
/// # Returns
/// 包含所有 OBU 元数据的列表（按码流中的出现顺序）
pub fn parse_av1_obu_units(data: &[u8]) -> Vec<Av1ObuInfo> {
    let mut units = Vec::new();
    let mut offset = 0;

    while offset < data.len() {
        let header = data[offset];
        let obu_type_raw = get_obu_type(header);
        let has_extension = (header & 0x04) != 0;
        let has_size = (header & 0x02) != 0;

        let mut pos = offset + 1; // 跳过 header byte

        // 跳过 extension header（1 字节）
        if has_extension && pos < data.len() {
            pos += 1;
        }

        // 读取 OBU size (LEB128 编码)
        let (obu_size, size_bytes) = if has_size {
            if pos < data.len() {
                read_leb128(&data[pos..])
            } else {
                break;
            }
        } else {
            // 无 size 字段，剩余全部是 payload
            (data.len() - pos, 0)
        };

        pos += size_bytes;

        // 计算 OBU 总长度（header + extension + size_field + payload）
        let header_and_size_len = pos - offset;
        let total_len = header_and_size_len + obu_size;

        units.push(Av1ObuInfo {
            obu_type: Av1ObuType::from(obu_type_raw),
            obu_type_raw,
            offset,
            len: total_len,
        });

        offset = pos + obu_size;
    }

    units
}

/// 提取 OBU_SEQUENCE_HEADER 数据
///
/// 返回从 OBU header 开始的完整 OBU 数据（含 header + size_field + payload），
/// 可直接用于 av1C 的 configOBUs 字段或 TS 分片前置注入。
pub fn extract_sequence_header(data: &[u8]) -> Option<Vec<u8>> {
    let units = parse_av1_obu_units(data);
    for unit in &units {
        if unit.obu_type == Av1ObuType::SequenceHeader {
            let end = unit.offset + unit.len;
            if end <= data.len() {
                return Some(data[unit.offset..end].to_vec());
            }
        }
    }
    None
}

/// 构建 AV1CodecConfigurationRecord (av1C)
///
/// 格式（ISO/IEC 14496-15 AV1 配置记录）：
/// ```text
/// Byte 0: marker(1bit=1) | version(7bit=1) = 0x81
/// Byte 1: seq_profile(3bit) | seq_level_idx_0(5bit)
/// Byte 2: seq_tier_0(1bit) | high_bitdepth(1bit) | twelve_bit(1bit) | monochrome(1bit)
///         | chroma_subsampling_x(1bit) | chroma_subsampling_y(1bit) | chroma_sample_position(2bit)
/// Byte 3: reserved(3bit=0) | initial_presentation_delay_present(1bit) | reserved(4bit=0)
/// Byte 4+: configOBUs (OBU_SEQUENCE_HEADER 原始数据)
/// ```
///
/// 简化版：默认 Main Profile (0), Level 0, 8-bit, 4:2:0
/// 完整实现需从 OBU_SEQUENCE_HEADER bitstream 解析 profile/level 等信息
pub fn build_av1c(sequence_header: &[u8]) -> Vec<u8> {
    let seq_profile: u8 = 0;
    let seq_level_idx_0: u8 = 0;
    let seq_tier_0: u8 = 0;
    let high_bitdepth: u8 = 0;
    let twelve_bit: u8 = 0;
    let monochrome: u8 = 0;
    let chroma_subsampling_x: u8 = 1;
    let chroma_subsampling_y: u8 = 1;
    let chroma_sample_position: u8 = 0;

    let mut av1c = Vec::with_capacity(4 + sequence_header.len());
    // Byte 0: marker(1=1) | version(7=1) = 0x81
    av1c.push(0x81);
    // Byte 1: seq_profile(3) | seq_level_idx_0(5)
    av1c.push((seq_profile << 5) | seq_level_idx_0);
    // Byte 2: seq_tier_0(1) | high_bitdepth(1) | twelve_bit(1) | monochrome(1)
    //         | chroma_subsampling_x(1) | chroma_subsampling_y(1) | chroma_sample_position(2)
    av1c.push(
        (seq_tier_0 << 7)
            | (high_bitdepth << 6)
            | (twelve_bit << 5)
            | (monochrome << 4)
            | (chroma_subsampling_x << 3)
            | (chroma_subsampling_y << 2)
            | chroma_sample_position,
    );
    // Byte 3: reserved(3=0) | initial_presentation_delay_present(1=0) | reserved(4=0)
    av1c.push(0x00);
    // configOBUs: 原始 sequence_header OBU 数据
    av1c.extend_from_slice(sequence_header);

    av1c
}

/// 判断 OBU 是否为关键帧
///
/// AV1 中 SequenceHeader 后的第一个 Frame OBU 通常是关键帧。
/// 简化判定：Frame 或 FrameHeader 类型视为可能的关键帧。
pub fn is_av1_keyframe(obu_type: Av1ObuType) -> bool {
    matches!(obu_type, Av1ObuType::Frame | Av1ObuType::FrameHeader)
}

// ===================== § 单元测试 =====================

#[cfg(test)]
mod tests {
    use super::*;

    /// 构造一个最小的 AV1 SequenceHeader OBU
    fn make_av1_seq_header_obu() -> Vec<u8> {
        // OBU_SEQUENCE_HEADER: type=1, has_size=1 → header=0x0A
        // size=4 (LEB128), payload=4 字节
        vec![0x0A, 0x04, 0x01, 0x02, 0x03, 0x04]
    }

    /// 构造一个最小的 AV1 关键帧（TD + SeqHeader + Frame）
    fn make_av1_keyframe() -> Vec<u8> {
        let mut data = Vec::new();
        // OBU_TEMPORAL_DELIMITER: type=2, has_size=1 → header=0x12, size=0
        data.extend_from_slice(&[0x12, 0x00]);
        // OBU_SEQUENCE_HEADER: type=1, has_size=1 → header=0x0A
        data.extend_from_slice(&[0x0A, 0x04, 0x01, 0x02, 0x03, 0x04]);
        // OBU_FRAME: type=6, has_size=1 → header=0x32
        data.extend_from_slice(&[0x32, 0x05, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE]);
        data
    }

    #[test]
    fn test_get_obu_type() {
        assert_eq!(get_obu_type(0x0A), 1); // SequenceHeader
        assert_eq!(get_obu_type(0x12), 2); // TemporalDelimiter
        assert_eq!(get_obu_type(0x32), 6); // Frame
    }

    #[test]
    fn test_is_av1_bitstream_positive() {
        assert!(is_av1_bitstream(&[0x12, 0x00])); // TD
        assert!(is_av1_bitstream(&[0x0A, 0x04])); // SeqHeader
        assert!(is_av1_bitstream(&[0x32])); // Frame
    }

    #[test]
    fn test_is_av1_bitstream_negative() {
        // H.264/H.265 起始码不应被检测为 AV1
        assert!(!is_av1_bitstream(&[0x00, 0x00, 0x00, 0x01, 0x67]));
        assert!(!is_av1_bitstream(&[]));
        // type=3 (FrameHeader) 不在检测范围
        assert!(!is_av1_bitstream(&[0x1A]));
    }

    #[test]
    fn test_read_leb128() {
        // value=0, 1 byte
        assert_eq!(read_leb128(&[0x00]), (0, 1));
        // value=4, 1 byte
        assert_eq!(read_leb128(&[0x04]), (4, 1));
        // value=127, 1 byte
        assert_eq!(read_leb128(&[0x7F]), (127, 1));
        // value=128, 2 bytes: 0x80 (continue) 0x01
        assert_eq!(read_leb128(&[0x80, 0x01]), (128, 2));
    }

    #[test]
    fn test_parse_av1_obu_units() {
        let data = make_av1_keyframe();
        let units = parse_av1_obu_units(&data);
        assert_eq!(units.len(), 3);
        assert_eq!(units[0].obu_type, Av1ObuType::TemporalDelimiter);
        assert_eq!(units[1].obu_type, Av1ObuType::SequenceHeader);
        assert_eq!(units[2].obu_type, Av1ObuType::Frame);
    }

    #[test]
    fn test_extract_sequence_header() {
        let data = make_av1_keyframe();
        let seq = extract_sequence_header(&data);
        assert!(seq.is_some());
        let seq = seq.unwrap();
        // 应包含完整的 OBU（header + size + payload）
        assert_eq!(seq[0], 0x0A); // header
    }

    #[test]
    fn test_extract_sequence_header_none() {
        // 无 SequenceHeader 的数据
        let data = vec![0x12, 0x00, 0x32, 0x02, 0xAA, 0xBB];
        assert!(extract_sequence_header(&data).is_none());
    }

    #[test]
    fn test_build_av1c() {
        let seq_header = make_av1_seq_header_obu();
        let av1c = build_av1c(&seq_header);
        assert_eq!(av1c[0], 0x81); // marker + version
        assert_eq!(av1c[3], 0x00); // reserved + delay
        // configOBUs 应为原始 seq_header 数据
        assert_eq!(&av1c[4..], &seq_header[..]);
    }

    #[test]
    fn test_is_av1_keyframe() {
        assert!(is_av1_keyframe(Av1ObuType::Frame));
        assert!(is_av1_keyframe(Av1ObuType::FrameHeader));
        assert!(!is_av1_keyframe(Av1ObuType::SequenceHeader));
        assert!(!is_av1_keyframe(Av1ObuType::TemporalDelimiter));
    }

    #[test]
    fn test_av1_obu_type_from() {
        assert_eq!(Av1ObuType::from(1), Av1ObuType::SequenceHeader);
        assert_eq!(Av1ObuType::from(2), Av1ObuType::TemporalDelimiter);
        assert_eq!(Av1ObuType::from(6), Av1ObuType::Frame);
        assert_eq!(Av1ObuType::from(15), Av1ObuType::Padding);
        assert_eq!(Av1ObuType::from(99), Av1ObuType::Unknown);
    }

    #[test]
    fn test_av1_not_misdetected_as_h265() {
        // AV1 码流不应被 H.265 检测器误判（无起始码）
        let av1_data = make_av1_keyframe();
        assert!(
            !crate::video::h265_nalu::is_h265_bitstream(&av1_data),
            "AV1 bitstream should NOT be detected as H265"
        );
    }
}
