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
use crate::video::rtp::RtpPacket;
use bytes::Bytes;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::RwLock;
use tracing::{debug, error, info, warn};

/// JT1078视频流处理器（纯协议解析器，不做GOP缓存）
///
/// Phase 3: FrameBuffer 已移除，每帧即时输出。GOP 缓存由 media_hub::GopCache 统一管理。
pub struct Jt1078StreamHandler {
    protocol: Jt1078Protocol,
    /// RTP包序列号 (channel_id -> 序列)
    rtp_sequence: Arc<RwLock<HashMap<u8, u16>>>,
    /// 时间戳 (channel_id -> timestamp)
    timestamp: Arc<RwLock<HashMap<u8, u32>>>,
    /// 分包重组缓冲区 (channel_id -> FragmentedFrameBuffer)
    fragmented_buffers: Arc<RwLock<HashMap<u8, FragmentedFrameBuffer>>>,
    /// 标准分包重组缓冲区 (channel_id -> StandardFragmentedFrameBuffer)
    /// 用于 JT/T 1078-2016 §5.4 带序号化重组
    standard_fragmented_buffers: Arc<RwLock<HashMap<u8, StandardFragmentedFrameBuffer>>>,
}

// ============================================================
// FragmentedFrameBuffer — JT1078 应用层分包重组
// ============================================================

/// 分包帧缓冲区（用于JT1078应用层分包重组）
///
/// 注意：博实结终端实际抓包验证表明，其分包帧的 payload 直接为 H.264 裸数据，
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
            ttl_secs: 10, // 10秒超时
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
            ttl_secs: 10,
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
fn parse_standard_fragment_header(payload: &[u8]) -> Option<(u8, u8, u16, usize)> {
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
        }
    }

    /// 处理JT1078视频帧（Phase 3: pass-through，每帧即时输出）
    ///
    /// 返回解码后的单帧 payload。每个完整帧到达后立即返回，不再缓等 I 帧。
    /// GOP 组装由 media_hub::GopCache 统一处理。
    pub async fn process_frame(&self, data: &[u8]) -> Option<Vec<u8>> {
        debug!(
            "[JT1078-PARSE] process_frame() called, data_len={}",
            data.len()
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

        // 国标帧优先路径（JT/T 1078-2016 严格解析）；厂商变体帧走原启发式路径
        match &frame {
            Jt1078ParsedFrame::Standard(h, payload) => {
                debug!(
                    "[JT1078-PARSE] STD frame: ch={}, data_type={:?}, mark={}, seq={}, payload={}B",
                    h.logic_channel,
                    h.video_data_type(),
                    h.subpackage_mark,
                    h.sequence,
                    payload.len()
                );
                let channel_id = h.logic_channel;
                let data_type = h.video_data_type();
                let frame_no = h.timestamp.unwrap_or(0) as u16;
                if h.is_atomic() {
                    return self
                        .process_complete_frame_with_header(
                            channel_id,
                            data_type,
                            frame_no,
                            payload.clone(),
                        )
                        .await;
                }
                // 国标分包（TCP 直连路径；UDP 路径已在重组层完成）
                return self
                    .process_fragmented_payload(
                        channel_id,
                        data_type,
                        frame_no,
                        payload.clone(),
                        h.is_last(),
                    )
                    .await;
            },
            Jt1078ParsedFrame::Vendor(f) => {
                debug!("[JT1078-PARSE] parse_frame OK: channel={}, data_type={:?}, payload_size={}, is_fragmented={}",
                    f.header.logic_channel, f.header.get_video_data_type(), f.payload.len(), f.header.is_fragmented());

                // JT1078 协议验证：打印帧头 hex dump（厂商 20B 布局）
                if data.len() >= 20 {
                    tracing::info!(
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
                    return self.process_fragmented_frame(channel_id, f).await;
                }

                return self.process_complete_frame(channel_id, f).await;
            },
        }
    }

    /// 处理完整帧（非分包帧）
    async fn process_complete_frame(&self, channel_id: u8, frame: &Jt1078Frame) -> Option<Vec<u8>> {
        let data_type = frame.header.get_video_data_type();
        let frame_no = frame.header.last_frame_interval;
        self.process_complete_frame_with_header(
            channel_id,
            data_type,
            frame_no,
            frame.payload.clone(),
        )
        .await
    }

    /// Phase 3 核心修改: 处理完整帧 — pass-through 模式
    ///
    /// 每个完整帧到达后立即分析和输出，不做 GOP 累积。
    /// 保留 NALU 解析用于 data_type 修正（博实结终端标记不可靠），
    /// 但不再缓存 SPS/PPS（由 GopCache::prepend_params_to_idr() 处理）。
    async fn process_complete_frame_with_header(
        &self,
        channel_id: u8,
        data_type: VideoDataType,
        _frame_no: u16,
        payload: Vec<u8>,
    ) -> Option<Vec<u8>> {
        // 透传/音频/Unknown: 直接输出，不需要 NALU 分析
        if matches!(
            data_type,
            VideoDataType::AudioFrame | VideoDataType::Transparent | VideoDataType::Unknown
        ) {
            if matches!(data_type, VideoDataType::Unknown) {
                warn!(
                    "[JT1078-PASS] ch={} unknown data type, skipping",
                    channel_id
                );
                return None;
            }
            let frame = Self::ensure_annexb(&payload);
            debug!(
                "[JT1078-PASS] ch={} {:?} pass-through, {}B",
                channel_id,
                data_type,
                frame.len()
            );
            return Some(frame);
        }

        // NALU 解析（用于 data_type 修正和 SPS/PPS 检测日志）
        let mut parsed_nalus: Vec<crate::video::h264_nalu::H264NaluUnit> = Vec::new();
        if !payload.is_empty() {
            let nalus = crate::video::h264_nalu::parse_h264_nalu_units(&payload);
            if !nalus.is_empty() {
                let nalu_types: Vec<_> = nalus.iter().map(|n| n.nalu_type as u8).collect();
                info!(
                    "[JT1078-SPS/PPS] ch={} parsed {} NALUs from payload ({}B), types={:?}",
                    channel_id,
                    nalus.len(),
                    payload.len(),
                    nalu_types
                );
                // Phase 3: SPS/PPS 检测保留日志，但不再独立缓存
                // GopCache::scan_params() 在 MediaHub 层统一处理
                for nalu in &nalus {
                    match nalu.nalu_type {
                        crate::video::h264_nalu::NaluType::Sps => {
                            info!(
                                "[JT1078-SPS/PPS] ch={} detected SPS ({} bytes)",
                                channel_id,
                                nalu.data.len()
                            );
                        },
                        crate::video::h264_nalu::NaluType::Pps => {
                            info!(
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
                // [v13修复] parse_h264_nalu_units返回空，根据JT1078帧头DataType重建NALU头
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
                    info!(
                        "[JT1078-SPS/PPS] ch={} reconstructed NALU header for {:?}, parsed {} NALUs ({}B), types={:?}",
                        channel_id, data_type, nalus_rebuilt.len(), reconstructed.len(), nalu_types
                    );
                    for nalu in &nalus_rebuilt {
                        match nalu.nalu_type {
                            crate::video::h264_nalu::NaluType::Sps => {
                                info!("[JT1078-SPS/PPS] ch={} detected SPS after reconstruction ({} bytes)",
                                    channel_id, nalu.data.len());
                            },
                            crate::video::h264_nalu::NaluType::Pps => {
                                info!("[JT1078-SPS/PPS] ch={} detected PPS after reconstruction ({} bytes)",
                                    channel_id, nalu.data.len());
                            },
                            _ => {},
                        }
                    }
                    parsed_nalus = nalus_rebuilt;
                } else {
                    let head_len = std::cmp::min(payload.len(), 8);
                    let head_hex: String = payload[..head_len]
                        .iter()
                        .map(|b| format!("{:02X}", b))
                        .collect::<Vec<_>>()
                        .join(" ");
                    info!(
                        "[JT1078-SPS/PPS] ch={} parse_h264_nalu_units returned EMPTY even after reconstruction ({}B) head=[{}]",
                        channel_id, payload.len(), head_hex
                    );
                }
            }
        }

        // [关键修复] 博实结终端实测：JT1078帧头DataType字段不可靠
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

        // Phase 3: 每帧即时输出 — 不做 GOP 累积
        let frame = Self::ensure_annexb(&payload);
        debug!(
            "[JT1078-PASS] ch={} {:?} pass-through (corrected from {:?}), {}B",
            channel_id,
            corrected_data_type,
            data_type,
            frame.len()
        );
        Some(frame)
    }

    /// 确保 H.264 Annex-B 起始码 (0x000001 或 0x00000001)
    fn ensure_annexb(data: &[u8]) -> Vec<u8> {
        if Self::starts_with_h264_start_code(data) {
            data.to_vec()
        } else {
            let mut with_sc = Vec::with_capacity(4 + data.len());
            with_sc.extend_from_slice(&[0x00, 0x00, 0x00, 0x01]);
            with_sc.extend_from_slice(data);
            with_sc
        }
    }

    /// 检查数据是否以 H.264 Annex-B 起始码开头 (0x000001 或 0x00000001)
    fn starts_with_h264_start_code(data: &[u8]) -> bool {
        if data.len() >= 4
            && data[0] == 0x00
            && data[1] == 0x00
            && data[2] == 0x00
            && data[3] == 0x01
        {
            return true;
        }
        if data.len() >= 3 && data[0] == 0x00 && data[1] == 0x00 && data[2] == 0x01 {
            return true;
        }
        false
    }

    /// 处理分包帧（JT1078应用层分包）
    ///
    /// 博实结终端实际抓包验证表明，其分包帧的 payload 直接为 H.264 裸数据，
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
        channel_id: u8,
        frame: &Jt1078Frame,
    ) -> Option<Vec<u8>> {
        let data_type = frame.header.get_video_data_type();
        let flags = frame.header.parse_frame_flags();
        let frame_no = frame.header.last_frame_interval;
        self.process_fragmented_payload(
            channel_id,
            data_type,
            frame_no,
            frame.payload.clone(),
            flags.last_packet,
        )
        .await
    }

    /// 分包重组核心逻辑（与帧头变体无关，国标/厂商分包均走此路径）
    async fn process_fragmented_payload(
        &self,
        channel_id: u8,
        data_type: VideoDataType,
        frame_no: u16,
        payload: Vec<u8>,
        is_last: bool,
    ) -> Option<Vec<u8>> {
        debug!(
            "[JT1078-FRAG] ch={} fragment: data_type={:?}, payload_size={}, is_last={}",
            channel_id,
            data_type,
            payload.len(),
            is_last
        );

        // 优先尝试标准分包头解析 (JT/T 1078-2016 §5.4)
        if let Some((total, seq, ts, data_offset)) = parse_standard_fragment_header(&payload) {
            return self
                .process_standard_fragmented_frame(
                    channel_id,
                    &payload,
                    data_type,
                    frame_no,
                    total,
                    seq,
                    ts,
                    data_offset,
                )
                .await;
        }

        // 检查当前分包是否以 H.264 起始码开头
        let has_start_code = Self::starts_with_h264_start_code(&payload);

        let mut fragmented_buffers = self.fragmented_buffers.write().await;

        // Phase 4: 清理超时缓冲区（10秒TTL）
        fragmented_buffers.retain(|ch_id, buf| {
            if buf.is_expired() {
                warn!("[JT1078-FRAG] ch={} fragment buffer expired after {}s ({} bytes), cleaning up to prevent memory leak",
                    ch_id, buf.created_at.elapsed().as_secs(), buf.current_size);
                false
            } else {
                true
            }
        });

        let frag_buf = fragmented_buffers
            .entry(channel_id)
            .or_insert_with(FragmentedFrameBuffer::new);

        // 隐式边界：已有缓存数据 + 新分包以起始码开头 → 先输出之前组装好的帧
        if !frag_buf.is_empty() && has_start_code {
            let prev_fragments = frag_buf.take_fragments();
            let frag_count = prev_fragments.len();
            // 先添加当前分包到新批次
            frag_buf.add_fragment(payload.clone());
            drop(fragmented_buffers);

            // 输出之前组装完的帧
            let complete_data: Vec<u8> = prev_fragments.into_iter().flatten().collect();
            let frame_data = Self::ensure_annexb(&complete_data);
            debug!(
                "[JT1078-FRAG] ch={} boundary-triggered output, {} fragments → {}B",
                channel_id,
                frag_count,
                complete_data.len()
            );
            return Some(frame_data);
        }

        // 添加当前分包
        if !frag_buf.add_fragment(payload.clone()) {
            warn!(
                "[JT1078-FRAG] ch={} failed to add fragment (buffer full)",
                channel_id
            );
            return None;
        }

        // 尾包到达：组装并输出
        if is_last {
            let complete_fragments = frag_buf.take_fragments();
            let frag_count = complete_fragments.len();
            drop(fragmented_buffers);

            let complete_data: Vec<u8> = complete_fragments.into_iter().flatten().collect();
            let frame_data = Self::ensure_annexb(&complete_data);
            debug!(
                "[JT1078-FRAG] ch={} last fragment output, {} fragments → {}B",
                channel_id,
                frag_count,
                complete_data.len()
            );
            return Some(frame_data);
        }

        // 继续缓存
        debug!(
            "[JT1078-FRAG] ch={} fragment buffered, {} fragments so far",
            channel_id,
            frag_buf.fragments.len()
        );
        None
    }

    /// 处理标准分包帧（JT/T 1078-2016 §5.4 带序号化重组）
    ///
    /// 与隐式重组不同，标准模式根据分包头中的总包数和序号进行有序重组，
    /// 支持乱序到达的分片按序号排列后拼接。
    async fn process_standard_fragmented_frame(
        &self,
        channel_id: u8,
        payload: &[u8],
        data_type: VideoDataType,
        frame_no: u16,
        total_packets: u8,
        seq: u8,
        timestamp: u16,
        data_offset: usize,
    ) -> Option<Vec<u8>> {
        let fragment_data = payload[data_offset..].to_vec();

        debug!(
            "[JT1078-FRAG-STD] ch={} seq={}/{} ts={} data_len={}",
            channel_id,
            seq,
            total_packets,
            timestamp,
            fragment_data.len()
        );

        let mut std_buffers = self.standard_fragmented_buffers.write().await;

        // 清理超时缓冲区
        std_buffers.retain(|ch_id, buf| {
            if buf.is_expired() {
                warn!(
                    "[JT1078-FRAG-STD] ch={} standard fragment buffer expired after {}s, cleaning up",
                    ch_id, buf.ttl_secs
                );
                false
            } else {
                true
            }
        });

        // 首包（seq=0）时创建新缓冲区
        if seq == 0 {
            std_buffers.insert(
                channel_id,
                StandardFragmentedFrameBuffer::new(total_packets, timestamp),
            );
        }

        let buffer = match std_buffers.get_mut(&channel_id) {
            Some(buf) => buf,
            None => {
                // seq!=0 但缓冲区不存在（可能首包丢失），创建降级缓冲区
                warn!(
                    "[JT1078-FRAG-STD] ch={} seq={} arrived without first packet, creating degraded buffer (total={})",
                    channel_id, seq, total_packets
                );
                std_buffers.insert(
                    channel_id,
                    StandardFragmentedFrameBuffer::new(total_packets, timestamp),
                );
                match std_buffers.get_mut(&channel_id) {
                    Some(buf) => buf,
                    None => {
                        // 理论上不可能到达此处（刚刚 insert 成功），防御性处理
                        error!("[JT1078-FRAG-STD] ch={} failed to create degraded buffer, dropping fragment", channel_id);
                        return None;
                    },
                }
            },
        };

        // 添加当前分片
        let is_complete = buffer.add_packet(seq, fragment_data);

        if is_complete {
            let complete_payload = buffer.assemble();
            std_buffers.remove(&channel_id);
            debug!(
                "[JT1078-FRAG-STD] ch={} all {} packets received, assembled {} bytes",
                channel_id,
                total_packets,
                complete_payload.len()
            );
            self.process_complete_frame_with_header(
                channel_id,
                data_type,
                frame_no,
                complete_payload,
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
    pub async fn frame_to_rtp(
        &self,
        channel_id: u8,
        frame_data: Vec<u8>,
        marker: bool,
    ) -> Vec<RtpPacket> {
        let mut packets = Vec::new();
        let max_payload = 1400; // 标准以太网 MTU - RTP/UDP/IP 开销

        let mut seq = {
            let mut seq_map = self.rtp_sequence.write().await;
            let seq = seq_map.entry(channel_id).or_insert(0);
            *seq = seq.wrapping_add(1);
            *seq
        };

        let timestamp = {
            let mut ts_map = self.timestamp.write().await;
            let ts = ts_map.entry(channel_id).or_insert(0);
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
                let channel_id = data[5];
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
