//! FU-A fragment reassembly (split from h264_nalu.rs - Phase 6)

use super::*;

// ===================== § FU-A 分片重组 =====================

/// FU-A 分片状态（用于跨帧重组）
#[derive(Debug)]
pub struct FuAReassembler {
    /// 当前重组中的 NALU 数据
    current_nalu: Vec<u8>,
    /// 当前重组的 NALU 类型
    current_nalu_type: u8,
    /// 当前重组的 NALU 头（保留 original NALU 的 forbidden_zero 和 nal_ref_idc）
    current_nalu_header: u8,
    /// 是否正在重组中
    in_progress: bool,
    /// 首个分片到达的瞬时（用于超时检测）
    first_fragment_time: Option<std::time::Instant>,
    /// 单 NALU 最大大小限制（字节）
    max_size: usize,
    /// 重组超时（从首分片到尾分片）；pub(crate) 供单元测试注入短超时
    pub(crate) timeout: std::time::Duration,
}

impl Default for FuAReassembler {
    fn default() -> Self {
        Self {
            current_nalu: Vec::new(),
            current_nalu_type: 0,
            current_nalu_header: 0,
            in_progress: false,
            first_fragment_time: None,
            max_size: 2 * 1024 * 1024, // 2MB
            timeout: std::time::Duration::from_millis(500),
        }
    }
}

impl FuAReassembler {
    /// 创建新的 FU-A 重组器
    pub fn new() -> Self {
        Self::default()
    }

    /// 处理 FU-A 分片，返回完整的 NALU 数据（含起始码）
    ///
    /// # 参数
    /// - `nalu`: FU-A NALU 单元
    ///
    /// # 返回
    /// - `Some(Vec<u8>)`: 完整的 NALU 数据（含 Annex-B 起始码），仅在收到结束分片时返回
    /// - `None`: 分片正在重组中
    pub fn process_fu_a(&mut self, nalu: &H264NaluUnit) -> Option<Vec<u8>> {
        let rbsp = nalu.rbsp();
        if rbsp.len() < 2 {
            tracing::warn!("[FU-A] Invalid FU-A: RBSP too short ({} bytes)", rbsp.len());
            return None;
        }

        // FU-A 头结构 (RFC 6184):
        // bit 7: start_bit - 1=第一个分片, 0=后续分片
        // bit 6: end_bit - 1=最后一个分片, 0=后续分片
        // bit 5: reserved (必须为0)
        // bits 4-0: original_nal_unit_type (被分片的原始 NALU 类型)
        let fu_header = rbsp[0];
        let start_bit = (fu_header >> 7) & 0x01;
        let end_bit = (fu_header >> 6) & 0x01;

        // original_nal_unit_type 从 FU header 低5位提取（不是 rbsp[1]）
        let original_nal_type = fu_header & 0x1F;

        debug!(
            "[FU-A] Processing: start_bit={}, end_bit={}, original_type={}, data_len={}",
            start_bit,
            end_bit,
            original_nal_type,
            rbsp.len()
        );

        if start_bit == 1 {
            // 开始新的 NALU 重组
            self.reset();
            self.in_progress = true;
            self.first_fragment_time = Some(std::time::Instant::now());
            self.current_nalu_type = original_nal_type;

            // 构造原始 NALU 头：保留 original NALU 的 forbidden_zero 和 nal_ref_idc
            // nalu.header_byte 格式: [forbidden_zero(1)][nal_ref_idc(2)][fu_type(5)=28]
            // 新头格式: [forbidden_zero(1)][nal_ref_idc(2)][original_nal_type(5)]
            self.current_nalu_header = (nalu.header_byte & 0xE0) | original_nal_type;

            // 初始化 NALU 数据：头字节 + FU-A payload（跳过 FU header，即 rbsp[0]）
            // rbsp 布局: [FU header (1B)][FU payload...], NALU header 已由 header_byte 承载
            self.current_nalu = vec![self.current_nalu_header];
            self.current_nalu.extend_from_slice(&rbsp[1..]);
        } else if self.in_progress {
            // 超时检测：首分片后超过 timeout 仍未收到尾分片，丢弃当前重组
            if let Some(start) = self.first_fragment_time {
                if start.elapsed() > self.timeout {
                    tracing::warn!(
                        "[FU-A] Reassembly timeout: {}ms elapsed, dropping partial NALU (type={})",
                        start.elapsed().as_millis(),
                        self.current_nalu_type
                    );
                    self.reset();
                    return None;
                }
            }

            // 大小限制检测（rbsp[1..] = 去掉 FU header 后的 payload）
            let new_len = self
                .current_nalu
                .len()
                .saturating_add(rbsp.len().saturating_sub(1));
            if new_len > self.max_size {
                tracing::warn!(
                    "[FU-A] Reassembled NALU exceeds max size: {} > {} bytes, dropping",
                    new_len,
                    self.max_size
                );
                self.reset();
                return None;
            }

            // 继续重组：追加数据（跳过 FU header，即 rbsp[0]）
            self.current_nalu.extend_from_slice(&rbsp[1..]);
        } else {
            // 非起始分片但不在重组中，丢弃
            tracing::warn!("[FU-A] Received continuation fragment without start, discarding");
            return None;
        }

        if end_bit == 1 {
            // 结束分片：返回完整的 NALU
            self.in_progress = false;

            let mut result = Vec::with_capacity(4 + self.current_nalu.len());
            // 添加 Annex-B 4字节起始码
            result.extend_from_slice(&[0x00, 0x00, 0x00, 0x01]);
            result.extend_from_slice(&self.current_nalu);

            debug!(
                "[FU-A] Reassembled NALU: type={}, total_len={}",
                self.current_nalu_type,
                result.len()
            );

            // 清空缓存
            self.reset();

            Some(result)
        } else {
            None
        }
    }

    /// 重置重组器状态
    pub fn reset(&mut self) {
        self.current_nalu.clear();
        self.current_nalu_type = 0;
        self.current_nalu_header = 0;
        self.in_progress = false;
    }

    /// 是否正在重组中
    pub fn is_in_progress(&self) -> bool {
        self.in_progress
    }
}
