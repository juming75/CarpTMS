//! H.264 payload detection / frame classification (split from h264_nalu.rs - Phase 6)

use super::*;

// ===================== § 管线辅助函数 =====================

/// 检测给定的 JT1078 帧载荷是否包含 H.264 码流数据
///
/// 判断标准：载荷以 Annex B 起始码 (0x00000001 或 0x000001) 开头
///
/// 在全链路中的使用位置：Jt1078StreamHandler::process_frame() → FrameBuffer::add_frame()
pub fn detect_h264_in_payload(payload: &[u8]) -> bool {
    is_h264_bitstream(payload)
}

/// 从载荷中提取所有 H.264 NALU 类型名称 (用于日志诊断)
pub fn describe_h264_payload(payload: &[u8]) -> String {
    if payload.len() < 4 {
        return "too short (<4B)".to_string();
    }
    let nalus = parse_h264_nalu_units(payload);
    if nalus.is_empty() {
        "no NALU found".to_string()
    } else {
        nalus
            .iter()
            .map(|n| format!("{}({}B)", n.type_name(), n.data.len()))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// 从 JT1078 载荷中提取所需的参数集 (SPS/PPS) 用于新订阅者注入
///
/// 返回值: `(sps_nalu, pps_nalu)` — 完整的 NALU 字节数据 (含起始码)
pub fn extract_parameter_sets(payload: &[u8]) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
    let nalus = parse_h264_nalu_units(payload);
    let sps = nalus
        .iter()
        .find(|n| n.nalu_type == NaluType::Sps)
        .map(|n| n.data.clone());
    let pps = nalus
        .iter()
        .find(|n| n.nalu_type == NaluType::Pps)
        .map(|n| n.data.clone());
    (sps, pps)
}

/// 检测 NALU 类型名称 — 用于 VideoStreamManager 推送帧时的类型标记
///
/// # 根因修复 (2026-07-31)
/// 终端发送 FU-A (type 28) 和 STAP-A (type 24) 格式的 H.264 数据，
/// 原实现仅检测 Idr/NonIdr，导致 FU-A/STAP-A 被跳过，所有帧被标记为 PFrame，
/// FrameBuffer 永远等不到 I 帧，视频无法显示。
///
/// 新实现：
/// - FU-A: 从 FU header 提取原始 NAL 类型（低5位），判断是否为 IDR (type 5)
/// - STAP-A: 解析聚合包中的子 NALU，检查是否包含 IDR
pub fn classify_h264_frame(payload: &[u8]) -> Option<super::VideoFrameType> {
    let nalus = parse_h264_nalu_units(payload);

    // 第一遍：检查标准 NALU 类型（Idr/NonIdr）
    for nalu in &nalus {
        match nalu.nalu_type {
            NaluType::Idr => return Some(super::VideoFrameType::IFrame),
            NaluType::NonIdr => return Some(super::VideoFrameType::PFrame),
            NaluType::Sps | NaluType::Pps | NaluType::Sei | NaluType::Aud => continue,
            _ => {}, // 继续检查 FU-A/STAP-A
        }
    }

    // 第二遍：检查 FU-A 和 STAP-A
    for nalu in &nalus {
        match nalu.nalu_type {
            NaluType::FuA | NaluType::FuB => {
                // FU-A/FU-B 结构：[FU indicator (1B)][FU header (1B)][FU payload...]
                // FU header 低5位 = 原始 NAL 类型
                let rbsp = nalu.rbsp();
                if rbsp.len() >= 2 {
                    let fu_header = rbsp[1];
                    let original_nal_type = fu_header & 0x1F;
                    if original_nal_type == 5 {
                        // IDR slice
                        return Some(super::VideoFrameType::IFrame);
                    } else if matches!(original_nal_type, 1 | 2 | 3 | 4) {
                        // Non-IDR slice
                        return Some(super::VideoFrameType::PFrame);
                    }
                }
            },
            NaluType::StapA => {
                // STAP-A 结构：[STAP header (1B)][length (2B)][NALU][length (2B)][NALU]...
                // 解析聚合包中的子 NALU
                if let Some(frame_type) = classify_stap_a_content(nalu) {
                    return Some(frame_type);
                }
            },
            _ => {},
        }
    }

    None // 无法分类
}

/// 解析 STAP-A 聚合包内容，判断帧类型
fn classify_stap_a_content(nalu: &H264NaluUnit) -> Option<super::VideoFrameType> {
    let rbsp = nalu.rbsp();
    let mut offset = 0;

    while offset + 2 <= rbsp.len() {
        // 读取 NALU 长度（2字节大端）
        let nalu_len = ((rbsp[offset] as usize) << 8) | (rbsp[offset + 1] as usize);
        offset += 2;

        if offset + nalu_len > rbsp.len() {
            break;
        }

        let sub_nalu_data = &rbsp[offset..offset + nalu_len];
        offset += nalu_len;

        if !sub_nalu_data.is_empty() {
            let header_byte = sub_nalu_data[0];
            let nal_type = header_byte & 0x1F;

            match nal_type {
                5 => return Some(super::VideoFrameType::IFrame), // IDR
                1 | 2 | 3 | 4 => return Some(super::VideoFrameType::PFrame), // Non-IDR
                7 | 8 | 6 | 9 => continue,                       // SPS/PPS/SEI/AUD - 继续检查下一个
                _ => continue,
            }
        }
    }

    None
}

/// 组合分类：一次 NALU 解析同时返回帧类型和 NALU 单元列表（避免热路径双重解析）
///
/// # 返回值
/// - `(Option<VideoFrameType>, Vec<H264NaluUnit>)`:
///   - 帧类型（None = 无法分类）
///   - 解析后的 NALU 单元列表（可用于日志或参数集提取）
///
/// # 性能对比
/// | 方式                        | NALU解析次数/帧 |
/// |-----------------------------|----------------|
/// | classify + parse_h264_nalu_units (旧) | 2次 |
/// | classify_h264_frame_with_info (新)    | 1次 |
pub fn classify_h264_frame_with_info(
    payload: &[u8],
) -> (Option<super::VideoFrameType>, Vec<H264NaluUnit>) {
    let nalus = parse_h264_nalu_units(payload);
    let frame_type = classify_frame_type_from_nalus(&nalus);
    (frame_type, nalus)
}

/// 从已解析的 NALU 列表中判断帧类型（支持 FU-A/STAP-A）
pub(crate) fn classify_frame_type_from_nalus(
    nalus: &[H264NaluUnit],
) -> Option<super::VideoFrameType> {
    // 第一遍：检查标准 NALU 类型（Idr/NonIdr）
    for nalu in nalus {
        match nalu.nalu_type {
            NaluType::Idr => return Some(super::VideoFrameType::IFrame),
            NaluType::NonIdr => return Some(super::VideoFrameType::PFrame),
            NaluType::Sps | NaluType::Pps | NaluType::Sei | NaluType::Aud => continue,
            _ => {},
        }
    }

    // 第二遍：检查 FU-A 和 STAP-A
    for nalu in nalus {
        match nalu.nalu_type {
            NaluType::FuA | NaluType::FuB => {
                let rbsp = nalu.rbsp();
                if rbsp.len() >= 2 {
                    let fu_header = rbsp[1];
                    let original_nal_type = fu_header & 0x1F;
                    if original_nal_type == 5 {
                        return Some(super::VideoFrameType::IFrame);
                    } else if matches!(original_nal_type, 1 | 2 | 3 | 4) {
                        return Some(super::VideoFrameType::PFrame);
                    }
                }
            },
            NaluType::StapA => {
                if let Some(frame_type) = classify_stap_a_content(nalu) {
                    return Some(frame_type);
                }
            },
            _ => {},
        }
    }

    None
}
