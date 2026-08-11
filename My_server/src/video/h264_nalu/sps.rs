//! H.264 SPS parameter set parsing (split from h264_nalu.rs - Phase 6)

use super::*;

// ===================== § SPS 参数解析 =====================

/// H.264 SPS 解析结果 — 从序列参数集中提取视频编码信息
#[derive(Debug, Clone, Default)]
pub struct SpsInfo {
    /// 编码档次 (66=Baseline, 77=Main, 88=Extended, 100=High)
    pub profile_idc: u8,
    /// 兼容性标志
    pub constraint_flags: u8,
    /// 编码级别 (10=1, 11=1.1, ..., 40=4.0, 51=5.1)
    pub level_idc: u8,
    /// 画面宽度 (像素)
    pub width: u16,
    /// 画面高度 (像素)
    pub height: u16,
    /// 帧率 (fps)，从 timing_info 或估算
    pub fps: f32,
    /// 是否成功解析
    pub valid: bool,
}

impl SpsInfo {
    /// 从 SPS NALU RBSP 数据解析编码信息
    ///
    /// 解析流程：
    /// 1. 跳过起始码和 NAL 头字节
    /// 2. 读取 profile_idc (1B), constraint_flags (1B), level_idc (1B)
    /// 3. ue(v) 解码 seq_parameter_set_id
    /// 4. High profile 额外字段
    /// 5. ue(v) 解码 log2_max_frame_num_minus4
    /// 6. ue(v) 解码 pic_order_cnt_type
    /// 7. ue(v) 解码 num_ref_frames
    /// 8. ue(v) 解码 pic_width_in_mbs_minus1 / pic_height_in_map_units_minus1
    /// 9. 读取 frame_mbs_only_flag, etc.
    pub fn from_sps_nalu(nalu: &H264NaluUnit) -> Self {
        let rbsp = nalu.rbsp();
        if rbsp.len() < 4 {
            return SpsInfo::default();
        }

        let profile_idc = rbsp[0];
        let constraint_flags = rbsp[1];
        let level_idc = rbsp[2];

        // 简单的 Golomb 解码器 (仅处理此函数需要的字段)
        let mut pos: usize = 3; // 跳过 profile_idc, constraint_flags, level_idc (各1字节)
        let mut bit_pos: u8 = 0;

        // 辅助函数：读1位
        let read_bit = |data: &[u8], pos: &mut usize, bp: &mut u8| -> bool {
            if *pos >= data.len() {
                return false;
            }
            let bit = (data[*pos] >> (7 - *bp)) & 0x01;
            *bp += 1;
            if *bp >= 8 {
                *bp = 0;
                *pos += 1;
            }
            bit != 0
        };

        // 辅助函数：读 ue(v) (Exponential-Golomb encoded unsigned integer)
        let read_ue = |data: &[u8], pos: &mut usize, bp: &mut u8| -> Option<u32> {
            let mut leading_zeros: u32 = 0;
            // 计数前导 0
            loop {
                if *pos >= data.len() {
                    return None;
                }
                if !read_bit(data, pos, bp) {
                    leading_zeros += 1;
                } else {
                    break;
                }
                if leading_zeros > 31 {
                    return None;
                }
            }
            // 读 leading_zeros 个比特作为值
            let mut value: u32 = 0;
            for _ in 0..leading_zeros {
                if *pos >= data.len() {
                    return None;
                }
                value = (value << 1) | (read_bit(data, pos, bp) as u32);
            }
            Some((1u32 << leading_zeros) - 1 + value)
        };

        // Skip: seq_parameter_set_id (ue(v))
        if read_ue(rbsp, &mut pos, &mut bit_pos).is_none() {
            return SpsInfo {
                profile_idc,
                constraint_flags,
                level_idc,
                valid: false,
                ..Default::default()
            };
        }

        // High profile extras (profile_idc >= 100)
        if profile_idc == 100
            || profile_idc == 110
            || profile_idc == 122
            || profile_idc == 244
            || profile_idc == 44
            || profile_idc == 83
            || profile_idc == 86
            || profile_idc == 118
            || profile_idc == 128
            || profile_idc == 138
        {
            // chroma_format_idc (ue(v))
            if read_ue(rbsp, &mut pos, &mut bit_pos).is_none() {
                return SpsInfo {
                    profile_idc,
                    constraint_flags,
                    level_idc,
                    valid: false,
                    ..Default::default()
                };
            }
            let chroma_format_idc_pos = pos;
            let chroma_format_idc = if chroma_format_idc_pos + 1 <= rbsp.len() {
                // 已读，跳过
                rbsp.get(chroma_format_idc_pos - 1).copied().unwrap_or(1)
            } else {
                1
            };

            if chroma_format_idc == 3 {
                // separate_colour_plane_flag (1 bit)
                let _ = read_bit(rbsp, &mut pos, &mut bit_pos);
            }
            // bit_depth_luma_minus8 (ue(v)) + bit_depth_chroma_minus8 (ue(v))
            let _ = read_ue(rbsp, &mut pos, &mut bit_pos);
            let _ = read_ue(rbsp, &mut pos, &mut bit_pos);
            // qpprime_y_zero_transform_bypass_flag (1 bit)
            let _ = read_bit(rbsp, &mut pos, &mut bit_pos);
            // seq_scaling_matrix_present_flag (1 bit)
            let _scaling = read_bit(rbsp, &mut pos, &mut bit_pos);
        }

        // log2_max_frame_num_minus4 (ue(v))
        let _ = read_ue(rbsp, &mut pos, &mut bit_pos);
        // pic_order_cnt_type (ue(v))
        let pic_order_cnt_type = read_ue(rbsp, &mut pos, &mut bit_pos);
        // Skip pic_order_cnt related fields
        if pic_order_cnt_type == Some(0) {
            // log2_max_pic_order_cnt_lsb_minus4 (ue(v))
            let _ = read_ue(rbsp, &mut pos, &mut bit_pos);
        } else if pic_order_cnt_type == Some(1) {
            // delta_pic_order_always_zero_flag (1 bit)
            let _ = read_bit(rbsp, &mut pos, &mut bit_pos);
            // offset_for_non_ref_pic (se(v))
            let _ = read_ue(rbsp, &mut pos, &mut bit_pos);
            // offset_for_top_to_bottom_field (se(v))
            let _ = read_ue(rbsp, &mut pos, &mut bit_pos);
            // num_ref_frames_in_pic_order_cnt_cycle (ue(v))
            let num_ref = read_ue(rbsp, &mut pos, &mut bit_pos);
            for _ in 0..num_ref.unwrap_or(0) {
                let _ = read_ue(rbsp, &mut pos, &mut bit_pos);
            }
        }

        // num_ref_frames (ue(v))
        let _ = read_ue(rbsp, &mut pos, &mut bit_pos);
        // gaps_in_frame_num_value_allowed_flag (1 bit)
        let _ = read_bit(rbsp, &mut pos, &mut bit_pos);

        // pic_width_in_mbs_minus1 (ue(v)) → width in macroblocks
        let pic_width_mbs = read_ue(rbsp, &mut pos, &mut bit_pos);
        // pic_height_in_map_units_minus1 (ue(v)) → height in macroblocks
        let pic_height_units = read_ue(rbsp, &mut pos, &mut bit_pos);
        // frame_mbs_only_flag (1 bit)
        let frame_mbs_only = read_bit(rbsp, &mut pos, &mut bit_pos);

        let width = match pic_width_mbs {
            Some(w) => (w as u16 + 1) * 16,
            None => 0,
        };
        let height_raw = match pic_height_units {
            Some(h) => (h as u16 + 1) * 16,
            None => 0,
        };
        let height = if frame_mbs_only {
            height_raw
        } else {
            // interlaced: height = 2 * height_in_map_units
            // Skip: mb_adaptive_frame_field_flag (1 bit)
            let _ = read_bit(rbsp, &mut pos, &mut bit_pos);
            height_raw * 2
        };

        // Skip: direct_8x8_inference_flag + frame_cropping_flag
        let _ = read_bit(rbsp, &mut pos, &mut bit_pos);
        let _frame_crop = read_bit(rbsp, &mut pos, &mut bit_pos);

        // Attempt to read vui_parameters_present_flag
        let vui_present = read_bit(rbsp, &mut pos, &mut bit_pos);
        let mut fps: f32 = 0.0;
        if vui_present {
            // Skip: aspect_ratio_info_present_flag → aspect_ratio_idc
            let ar_present = read_bit(rbsp, &mut pos, &mut bit_pos);
            if ar_present {
                // aspect_ratio_idc: read 8 bits
                let mut ar_idc: u8 = 0;
                for _ in 0..8 {
                    ar_idc = (ar_idc << 1) | (read_bit(rbsp, &mut pos, &mut bit_pos) as u8);
                }
                if ar_idc == 255 {
                    // extended SAR: 16 + 16 bits
                    for _ in 0..32 {
                        let _ = read_bit(rbsp, &mut pos, &mut bit_pos);
                    }
                }
            }

            // overscan_info_present_flag + video_signal_type_present_flag
            let _ = read_bit(rbsp, &mut pos, &mut bit_pos);
            let vs_present = read_bit(rbsp, &mut pos, &mut bit_pos);
            if vs_present {
                // video_format(3) + video_full_range_flag(1) + colour_description_present_flag(1)
                for _ in 0..5 {
                    let _ = read_bit(rbsp, &mut pos, &mut bit_pos);
                }
                let color_present = read_bit(rbsp, &mut pos, &mut bit_pos);
                if color_present {
                    // colour_primaries(8) + transfer_characteristics(8) + matrix_coefficients(8)
                    for _ in 0..24 {
                        let _ = read_bit(rbsp, &mut pos, &mut bit_pos);
                    }
                }
            }

            // chroma_loc_info_present_flag + timing_info_present_flag
            let _ = read_bit(rbsp, &mut pos, &mut bit_pos);
            let timing_present = read_bit(rbsp, &mut pos, &mut bit_pos);
            if timing_present {
                // num_units_in_tick(32) + time_scale(32)
                let mut num_units: u32 = 0;
                let mut time_scale: u32 = 0;
                for _ in 0..32 {
                    num_units = (num_units << 1) | (read_bit(rbsp, &mut pos, &mut bit_pos) as u32);
                }
                for _ in 0..32 {
                    time_scale =
                        (time_scale << 1) | (read_bit(rbsp, &mut pos, &mut bit_pos) as u32);
                }
                if time_scale > 0 && num_units > 0 {
                    fps = (time_scale as f32) / (2.0 * num_units as f32);
                }
                // fixed_frame_rate_flag(1)
                let _ = read_bit(rbsp, &mut pos, &mut bit_pos);
            }
        }

        debug!(
            "[H264-SPS] profile={} level={} resolution={}x{} fps={:.1}",
            profile_idc, level_idc, width, height, fps
        );

        SpsInfo {
            profile_idc,
            constraint_flags,
            level_idc,
            width,
            height,
            fps,
            valid: width > 0 && height > 0,
        }
    }
}
