//! H.264 NALU type enum (split from h264_nalu.rs - Phase 6)

use super::*;

// ===================== § NALU 类型枚举 =====================

/// H.264 NALU 类型
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum NaluType {
    /// 非关键帧 (P/B 切片)
    NonIdr = 1,
    /// 数据分区A
    Dpa = 2,
    /// 数据分区B
    Dpb = 3,
    /// 数据分区C
    Dpc = 4,
    /// 关键帧 (IDR 切片)
    Idr = 5,
    /// 补充增强信息 (SEI)
    Sei = 6,
    /// 序列参数集 (SPS)
    Sps = 7,
    /// 图像参数集 (PPS)
    Pps = 8,
    /// 访问单元分隔符 (AUD)
    Aud = 9,
    /// 序列结束
    EndOfSequence = 10,
    /// 码流结束
    EndOfStream = 11,
    /// 填充数据
    Filler = 12,
    /// 序列参数集扩展
    SpsExt = 13,
    /// 前缀 NALU
    Prefix = 14,
    /// 子集序列参数集
    SubsetSps = 15,
    /// STAP-A (Single-Time Aggregation Packet) - RTP聚合包
    StapA = 24,
    /// STAP-B
    StapB = 25,
    /// MTAP16 (Multi-Time Aggregation Packet)
    Mtap16 = 26,
    /// MTAP24
    Mtap24 = 27,
    /// FU-A (Fragmentation Unit) - RTP分片包
    FuA = 28,
    /// FU-B
    FuB = 29,
    /// 未知类型
    Unknown = 255,
}

impl NaluType {
    /// 从 u8 解析 NALU 类型
    pub fn from_u8(val: u8) -> Self {
        match val & NALU_TYPE_MASK {
            1 => NaluType::NonIdr,
            2 => NaluType::Dpa,
            3 => NaluType::Dpb,
            4 => NaluType::Dpc,
            5 => NaluType::Idr,
            6 => NaluType::Sei,
            7 => NaluType::Sps,
            8 => NaluType::Pps,
            9 => NaluType::Aud,
            10 => NaluType::EndOfSequence,
            11 => NaluType::EndOfStream,
            12 => NaluType::Filler,
            13 => NaluType::SpsExt,
            14 => NaluType::Prefix,
            15 => NaluType::SubsetSps,
            24 => NaluType::StapA,
            25 => NaluType::StapB,
            26 => NaluType::Mtap16,
            27 => NaluType::Mtap24,
            28 => NaluType::FuA,
            29 => NaluType::FuB,
            _ => NaluType::Unknown,
        }
    }

    /// 人类可读的类型名
    pub fn name(&self) -> &'static str {
        match self {
            NaluType::NonIdr => "Non-IDR(P/B)",
            NaluType::Dpa => "DPA",
            NaluType::Dpb => "DPB",
            NaluType::Dpc => "DPC",
            NaluType::Idr => "IDR(I)",
            NaluType::Sei => "SEI",
            NaluType::Sps => "SPS",
            NaluType::Pps => "PPS",
            NaluType::Aud => "AUD",
            NaluType::EndOfSequence => "EndOfSeq",
            NaluType::EndOfStream => "EndOfStream",
            NaluType::Filler => "Filler",
            NaluType::SpsExt => "SPS-Ext",
            NaluType::Prefix => "Prefix",
            NaluType::SubsetSps => "SubsetSPS",
            NaluType::StapA => "STAP-A",
            NaluType::StapB => "STAP-B",
            NaluType::Mtap16 => "MTAP16",
            NaluType::Mtap24 => "MTAP24",
            NaluType::FuA => "FU-A",
            NaluType::FuB => "FU-B",
            NaluType::Unknown => "Unknown",
        }
    }

    /// 是否为关键帧 (IDR)
    pub fn is_idr(&self) -> bool {
        matches!(self, NaluType::Idr)
    }

    /// 是否为参数集 (SPS/PPS)
    pub fn is_parameter_set(&self) -> bool {
        matches!(self, NaluType::Sps | NaluType::Pps | NaluType::SubsetSps)
    }

    /// 是否为视频帧 NALU (IDR / Non-IDR)
    pub fn is_video_slice(&self) -> bool {
        matches!(self, NaluType::Idr | NaluType::NonIdr)
    }

    /// 是否为 RTP 聚合/分片类型 (24-29)
    pub fn is_rtp_container(&self) -> bool {
        matches!(
            self,
            NaluType::StapA
                | NaluType::StapB
                | NaluType::Mtap16
                | NaluType::Mtap24
                | NaluType::FuA
                | NaluType::FuB
        )
    }

    /// 是否为分片类型 (FU-A/FU-B)
    pub fn is_fragment(&self) -> bool {
        matches!(self, NaluType::FuA | NaluType::FuB)
    }
}
