//! HLS (HTTP Live Streaming) 视频流转换器
// 将 RTP/JT1078 流转换为 HLS 格式(TS 分片 + M3U8 播放列表)

use crate::video::transcoders::{
    mod_base::{FrameBufferPool, TranscodeError, TranscoderStatus},
    StreamOutput, StreamTranscoder, TranscodeConfig,
};
use crate::video::{AudioCodec, StreamType, VideoCodec, VideoFrame, VideoFrameType};
use async_trait::async_trait;
use bytes::{BufMut, Bytes, BytesMut};
use std::collections::VecDeque;
use std::sync::Arc;
use tokio::sync::{mpsc, Mutex, RwLock};
use tokio::task::JoinHandle;
use tracing::{debug, error, info, trace};
// chrono::Utc 未使用,移除导入

/// TS 分片信息
#[derive(Debug, Clone)]
struct TsSegment {
    /// 分片索引
    index: u32,
    /// 分片数据(零拷贝)
    data: Bytes,
    /// 起始时间戳
    start_timestamp: u64,
    /// 结束时间戳
    end_timestamp: u64,
    /// 时长(秒)
    duration: f64,
    /// 是否包含关键帧
    has_key_frame: bool,
}

impl TsSegment {
    /// 创建新的 TS 分片
    fn new(index: u32, data: Bytes, start_ts: u64, end_ts: u64, has_key: bool) -> Self {
        let duration = if end_ts > start_ts {
            (end_ts - start_ts) as f64 / 1000.0 // 转换为秒
        } else {
            5.0 // 默认5秒
        };

        Self {
            index,
            data,
            start_timestamp: start_ts,
            end_timestamp: end_ts,
            duration,
            has_key_frame: has_key,
        }
    }

    /// 获取分片时长(秒)
    fn duration(&self) -> f64 {
        self.duration
    }
}

/// M3U8 播放列表
#[derive(Debug, Clone)]
struct M3u8Playlist {
    /// 版本
    version: u32,
    /// 分片列表
    segments: VecDeque<TsSegment>,
    /// 最大分片数量
    max_segments: usize,
    /// 分片时长(秒)
    segment_duration: u32,
    /// 目标时长(秒)
    target_duration: f64,
    /// 是否为直播流
    is_live: bool,
    /// 列表序列号
    media_sequence: u32,
}

impl M3u8Playlist {
    /// 创建新的播放列表
    fn new(max_segments: usize, segment_duration: u32, is_live: bool) -> Self {
        Self {
            version: 3,
            segments: VecDeque::with_capacity(max_segments),
            max_segments,
            segment_duration,
            target_duration: segment_duration as f64,
            is_live,
            media_sequence: 0,
        }
    }

    /// 添加分片
    fn add_segment(&mut self, segment: TsSegment) {
        self.segments.push_back(segment);

        // 移除超出限制的分片
        while self.segments.len() > self.max_segments {
            self.segments.pop_front();
            self.media_sequence += 1;
        }
    }

    /// 生成 M3U8 内容
    fn generate(&self) -> String {
        let mut playlist = String::new();

        // 播放列表头部
        playlist.push_str("#EXTM3U\n");
        playlist.push_str(&format!("#EXT-X-VERSION:{}\n", self.version));

        // 根据实际分片时长动态计算 TARGETDURATION
        let actual_target = self
            .segments
            .iter()
            .map(|s| {
                let dur = if s.end_timestamp > s.start_timestamp {
                    (s.end_timestamp - s.start_timestamp) as f64 / 1000.0
                } else {
                    s.duration()
                };
                dur
            })
            .fold(self.target_duration, f64::max);
        playlist.push_str(&format!(
            "#EXT-X-TARGETDURATION:{:.0}\n",
            actual_target.ceil()
        ));
        playlist.push_str(&format!("#EXT-X-MEDIA-SEQUENCE:{}\n", self.media_sequence));

        // 所有分片含关键帧 → 支持独立加载/seek
        let all_independent =
            !self.segments.is_empty() && self.segments.iter().all(|s| s.has_key_frame);
        if all_independent {
            playlist.push_str("#EXT-X-INDEPENDENT-SEGMENTS\n");
        }

        if self.is_live {
            playlist.push_str("#EXT-X-PLAYLIST-TYPE:EVENT\n");
        }

        // 分片信息（使用 start_timestamp/end_timestamp 提供准确时长）
        for segment in &self.segments {
            playlist.push_str(&format!("#EXTINF:{:.3},\n", segment.duration()));
            playlist.push_str(&format!("segment_{}.ts\n", segment.index));
        }

        if self.is_live {
            playlist.push_str("#EXT-X-ENDLIST\n");
        }

        playlist
    }

    /// 获取分片数量
    fn segment_count(&self) -> usize {
        self.segments.len()
    }

    /// 获取最新的分片索引
    fn latest_segment_index(&self) -> Option<u32> {
        self.segments.back().map(|s| s.index)
    }
}

/// TS 包适配器
struct TsAdapter {
    /// PAT (Program Association Table)
    pat: Vec<u8>,
    /// PMT (Program Map Table)
    pmt: Vec<u8>,
    /// 自增计数器
    continuity_counter: u8,
    /// [H.265/AV1] 当前视频编码格式（用于决定 PMT video stream_type）
    video_codec: VideoCodec,
    /// [AAC] 当前音频编码格式（用于决定 PMT audio stream_type）
    audio_codec: Option<AudioCodec>,
}

impl TsAdapter {
    /// 创建新的 TS 适配器
    fn new() -> Self {
        let video_codec = VideoCodec::H264;
        let audio_codec: Option<AudioCodec> = None;
        Self {
            pat: Self::create_pat(),
            pmt: Self::create_pmt(video_codec, audio_codec),
            continuity_counter: 0,
            video_codec,
            audio_codec,
        }
    }

    /// 当 codec 发生变化时重建 PMT 缓存
    fn update_codecs(&mut self, video_codec: VideoCodec, audio_codec: Option<AudioCodec>) {
        if self.video_codec != video_codec || self.audio_codec != audio_codec {
            self.video_codec = video_codec;
            self.audio_codec = audio_codec;
            self.pmt = Self::create_pmt(video_codec, audio_codec);
        }
    }

    /// 创建 PAT 表
    fn create_pat() -> Vec<u8> {
        // 简化的 PAT,包含一个 program
        let mut pat = Vec::new();
        pat.extend_from_slice(&[0x47]); // sync byte

        // transport_scrambling_control (2bits) + payload_unit_start_indicator (1bit) +
        // transport_priority (1bit) + PID (13bits)
        pat.extend_from_slice(&[0x40, 0x00]); // PID = 0x0000 (PAT)

        // adaptation_field_control (2bits) + continuity_counter (4bits)
        pat.push(0x10); // no adaptation field, continuity_counter = 0

        // pointer_field (payload_unit_start_indicator=1 时需要)
        pat.push(0x00); // pointer = 0

        // table_id
        pat.push(0x00);

        // section_syntax_indicator + private_bit + reserved + section_length
        pat.extend_from_slice(&[0xB0, 0x0D]); // section_length = 13

        // transport_stream_id
        pat.extend_from_slice(&[0x00, 0x01]);

        // version + current_next_indicator + section_number + last_section_number
        pat.push(0xC1);

        // program_number
        pat.extend_from_slice(&[0x00, 0x01]);

        // reserved + PMT_PID
        pat.extend_from_slice(&[0xE0, 0x01, 0x00]); // PMT PID = 0x0100

        // CRC32 (简化版)
        pat.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]);

        // 填充到 188 字节
        while pat.len() < 188 {
            pat.push(0xFF);
        }

        pat
    }

    /// 创建 PMT 表（根据视频/音频 codec 选择 stream_type）
    fn create_pmt(video_codec: VideoCodec, audio_codec: Option<AudioCodec>) -> Vec<u8> {
        // 视频 stream_type: H.264=0x1B, H.265=0x24, AV1=0x06
        let video_stream_type: u8 = match video_codec {
            VideoCodec::H265 => 0x24, // HEVC
            VideoCodec::Av1 => 0x06,  // AV1 (PES private data, 实践中最常见)
            _ => 0x1B,                // H.264 (AVC)
        };
        // 音频 stream_type: AAC=0x0F, G.711=0x03
        let audio_stream_type: u8 = match audio_codec {
            Some(AudioCodec::Aac) => 0x0F, // AAC ADTS
            _ => 0x03,                      // G.711 A-law
        };

        let mut pmt = Vec::new();
        pmt.extend_from_slice(&[0x47]); // sync byte

        // PID = 0x0100 (PMT)
        pmt.extend_from_slice(&[0x40, 0x01]);

        // no adaptation field, continuity_counter = 0
        pmt.push(0x10);

        // pointer_field = 0
        pmt.push(0x00);

        // table_id = 0x02 (PMT)
        pmt.push(0x02);

        // section_syntax_indicator + reserved + section_length
        pmt.extend_from_slice(&[0xB0, 0x1D]); // section_length = 29 (包含音频)

        // program_number
        pmt.extend_from_slice(&[0x00, 0x01]);

        // version + current_next_indicator + section_number + last_section_number
        pmt.push(0xC1);

        // PCR_PID = 0x0101 (视频PID)
        pmt.extend_from_slice(&[0xE1, 0x01, 0x00]);

        // program_info_length = 0
        pmt.extend_from_slice(&[0xF0, 0x00]);

        // 视频流: stream_type 按 codec 选择, reserved + elementary_PID = 0x0101
        pmt.extend_from_slice(&[video_stream_type, 0xE1, 0x01, 0xF0]);

        // 音频流: stream_type 按 codec 选择, reserved + elementary_PID = 0x0102
        pmt.extend_from_slice(&[audio_stream_type, 0xE1, 0x02, 0xF0]);

        // CRC32 (简化版)
        pmt.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]);

        // 填充到 188 字节
        while pmt.len() < 188 {
            pmt.push(0xFF);
        }

        pmt
    }

    /// 将数据封装为 TS 包
    fn encapsulate(&mut self, data: &[u8], pid: u16, is_key_frame: bool) -> Vec<u8> {
        const TS_PACKET_SIZE: usize = 188;
        const TS_PAYLOAD_SIZE: usize = 184;

        let mut packets = Vec::new();
        let data_offset = 0;

        for chunk in data.chunks(TS_PAYLOAD_SIZE) {
            let mut packet = BytesMut::with_capacity(TS_PACKET_SIZE);

            // sync byte
            packet.put_u8(0x47);

            // payload_unit_start_indicator (关键帧或第一个包)
            let pusi = if data_offset == 0 || is_key_frame {
                0x80
            } else {
                0x00
            };

            // PID (13 bits)
            let pid_high = ((pid >> 8) & 0x1F) as u8;
            let pid_low = (pid & 0xFF) as u8;

            packet.put_u8(pusi | pid_high);
            packet.put_u8(pid_low);

            // adaptation_field_control + continuity_counter
            packet.put_u8(0x10 | self.continuity_counter);

            // payload
            packet.put_slice(chunk);

            // padding
            while packet.len() < TS_PACKET_SIZE {
                packet.put_u8(0xFF);
            }

            packets.extend_from_slice(&packet);

            self.continuity_counter = (self.continuity_counter + 1) % 16;
        }

        packets
    }

    /// v3.0: 将 TS 流写入预分配的 BytesMut 缓冲区（配合 buffer_pool 零重分配）
    fn write_ts_stream(
        &mut self,
        video_data: &[u8],
        audio_data: Option<&[u8]>,
        is_key_frame: bool,
        buf: &mut BytesMut,
    ) {
        // PAT
        buf.extend_from_slice(&self.pat);

        // PMT
        buf.extend_from_slice(&self.pmt);

        // 视频流(PID = 0x0101)
        buf.extend_from_slice(&self.encapsulate(video_data, 0x0101, is_key_frame));

        // 音频流(PID = 0x0102)
        if let Some(audio) = audio_data {
            buf.extend_from_slice(&self.encapsulate(audio, 0x0102, false));
        }
    }
}

impl Default for TsAdapter {
    fn default() -> Self {
        Self::new()
    }
}

/// 构建 AAC ADTS 头（7 字节，无 CRC）
///
/// 参数: `aac_frame_len` — 原始 AAC 帧数据长度（不含 ADTS 头）
/// 返回: 7 字节 ADTS 头，frame_length = 7 + aac_frame_len
///
/// 默认参数: profile=AAC-LC(1), sampling_freq_index=4(44100Hz), channel_config=2(stereo)
fn build_adts_header(aac_frame_len: usize) -> [u8; 7] {
    let frame_length = (7 + aac_frame_len) as u16;
    let profile: u8 = 1; // AAC-LC (audio_object_type - 1)
    let freq_index: u8 = 4; // 44100 Hz
    let channel_config: u8 = 2; // stereo

    let mut header = [0u8; 7];
    // Byte 0-1: syncword(0xFFF) + id(0) + layer(00) + protection_absent(1)
    header[0] = 0xFF;
    header[1] = 0xF1;
    // Byte 2: profile(2) + sampling_freq_index(4) + private(1) + channel_config_high(1)
    header[2] = ((profile & 0x3) << 6)
        | ((freq_index & 0xF) << 2)
        | (0 << 1)
        | ((channel_config >> 2) & 0x1);
    // Byte 3: channel_config_low(2) + original(0) + home(0) + copyright(0) + copyright_start(0) + frame_length_high(2)
    header[3] = ((channel_config & 0x3) << 6) | (((frame_length >> 11) & 0x3) as u8);
    // Byte 4: frame_length_mid(8)
    header[4] = ((frame_length >> 3) & 0xFF) as u8;
    // Byte 5: frame_length_low(3) + buffer_fullness_high(5, 0x1F)
    header[5] = (((frame_length & 0x7) << 5) as u8) | 0x1F;
    // Byte 6: buffer_fullness_low(6, 0x3F) + number_of_raw_data_blocks(2, 0x00)
    header[6] = 0xFC;
    header
}

/// 从 H.265 NALU 信息提取 RBSP 数据（去掉起始码和 2 字节 NAL 头）
fn extract_h265_rbsp<'a>(
    data: &'a [u8],
    nalu: &'a crate::video::h265_nalu::H265NaluInfo,
) -> &'a [u8] {
    let start = nalu.offset;
    let end = nalu.offset + nalu.len;
    if end > data.len() || start + 6 > end {
        return &[];
    }
    // 确定起始码长度 (3 或 4 字节)
    let start_code_len = if start + 4 <= data.len() && data[start..start + 4] == [0, 0, 0, 1] {
        4
    } else if start + 3 <= data.len() && data[start..start + 3] == [0, 0, 1] {
        3
    } else {
        return &[];
    };
    let rbsp_start = start + start_code_len + 2; // 跳过起始码 + 2 字节 NAL 头
    if rbsp_start > end {
        return &[];
    }
    &data[rbsp_start..end]
}

/// HLS 转换器
pub struct HlsTranscoder {
    /// 转换器配置
    config: Arc<RwLock<TranscodeConfig>>,
    /// 输出通道
    output_tx: Arc<Mutex<Option<mpsc::Sender<StreamOutput>>>>,
    /// 运行状态
    status: Arc<RwLock<TranscoderStatus>>,
    /// 任务句柄
    task_handle: Arc<Mutex<Option<JoinHandle<()>>>>,
    /// 缓冲区池（v3.0: 已接入 finalize_segment() TS 分片零重分配编码流）
    buffer_pool: Arc<FrameBufferPool>,
    /// TS 适配器
    ts_adapter: Arc<Mutex<TsAdapter>>,
    /// M3U8 播放列表
    playlist: Arc<RwLock<M3u8Playlist>>,
    /// 当前视频分片缓冲区
    video_segment_buffer: Arc<Mutex<BytesMut>>,
    /// 当前音频分片缓冲区
    audio_segment_buffer: Arc<Mutex<BytesMut>>,
    /// 当前分片开始时间戳
    segment_start_time: Arc<Mutex<Option<u64>>>,
    /// 分片计数器
    segment_counter: Arc<Mutex<u32>>,
    /// 当前分片是否包含关键帧
    segment_has_key_frame: Arc<Mutex<bool>>,
    /// [P0修复] 缓存的 SPS 帧（所有帧都尝试缓存，不限 I 帧）
    cached_sps: Arc<Mutex<Option<Bytes>>>,
    /// [P0修复] 缓存的 PPS 帧（所有帧都尝试缓存，不限 I 帧）
    cached_pps: Arc<Mutex<Option<Bytes>>>,
    /// [H.265] 缓存的 VPS 帧
    cached_vps: Arc<Mutex<Option<Bytes>>>,
    /// [H.265/AV1] 当前视频编码格式
    video_codec: Arc<Mutex<VideoCodec>>,
}

impl HlsTranscoder {
    /// 创建新的 HLS 转换器
    pub fn new(config: TranscodeConfig) -> Self {
        let playlist = M3u8Playlist::new(
            config.hls_segment_count as usize,
            config.hls_segment_duration,
            true, // 直播流
        );

        Self {
            config: Arc::new(RwLock::new(config)),
            output_tx: Arc::new(Mutex::new(None)),
            status: Arc::new(RwLock::new(TranscoderStatus::Idle)),
            task_handle: Arc::new(Mutex::new(None)),
            buffer_pool: Arc::new(FrameBufferPool::new(2 * 1024 * 1024, 10)), // 2MB 缓冲区
            ts_adapter: Arc::new(Mutex::new(TsAdapter::new())),
            playlist: Arc::new(RwLock::new(playlist)),
            video_segment_buffer: Arc::new(Mutex::new(BytesMut::with_capacity(5 * 1024 * 1024))), // 5MB 视频分片
            audio_segment_buffer: Arc::new(Mutex::new(BytesMut::with_capacity(1 * 1024 * 1024))), // 1MB 音频分片
            segment_start_time: Arc::new(Mutex::new(None)),
            segment_counter: Arc::new(Mutex::new(0)),
            segment_has_key_frame: Arc::new(Mutex::new(false)),
            cached_sps: Arc::new(Mutex::new(None)),
            cached_pps: Arc::new(Mutex::new(None)),
            cached_vps: Arc::new(Mutex::new(None)),
            video_codec: Arc::new(Mutex::new(VideoCodec::H264)),
        }
    }

    /// [P0修复] 尝试从帧数据中缓存 SPS/PPS
    /// JT1078 终端可能将 SPS/PPS 作为独立帧发送（被分类为 PFrame/Unknown）
    /// 所有帧都尝试缓存，确保参数集不丢失
    ///
    /// 关键修复：必须按 NALU 起始码切分出**单个** NALU 再缓存，
    /// 否则 SPS|PPS|IDR 多 NALU 拼包时，缓存的 SPS 会混入 PPS/IDR 数据，
    /// 导致 TS 分片产生垃圾码流 → 花屏/解码器报错。
    async fn try_cache_parameter_sets(&self, data: &[u8]) {
        // [H.265 检测] 必须在 H.264 解析之前检查 — H.265 NAL 头(2字节)被 H.264
        // 解析器(1字节头)解析时会产生错误但合法的 NALU 类型：
        //   H.265 VPS(type=32) → H.264 byte 0x40 → type=0 (Unspecified)
        //   H.265 SPS(type=33) → H.264 byte 0x42 → type=2 (partition D)
        //   H.265 PPS(type=34) → H.264 byte 0x44 → type=4 (partition B)
        //   H.265 IDR(type=19) → H.264 byte 0x26 → type=6 (SEI)
        // 因此旧的 "all Unknown" 检测条件会漏检，改用专用检测函数。
        if crate::video::h265_nalu::is_h265_bitstream(data) {
            // 更新当前 codec 为 H.265
            *self.video_codec.lock().await = VideoCodec::H265;

            // 解析 H.265 NALU，缓存 VPS/SPS/PPS
            let nalus = crate::video::h265_nalu::parse_h265_nalu_units(data);
            for nalu in &nalus {
                match nalu.nalu_type {
                    crate::video::h265_nalu::H265NaluType::VpsNut => {
                        // VPS — 缓存 RBSP
                        let rbsp = extract_h265_rbsp(data, nalu);
                        if !rbsp.is_empty() {
                            let mut cached = self.cached_vps.lock().await;
                            if cached.is_none() {
                                info!("[HLS] Cached H.265 VPS NALU (RBSP {} bytes)", rbsp.len());
                            }
                            *cached = Some(Bytes::copy_from_slice(rbsp));
                        }
                    },
                    crate::video::h265_nalu::H265NaluType::SpsNut => {
                        // SPS — 缓存 RBSP
                        let rbsp = extract_h265_rbsp(data, nalu);
                        if !rbsp.is_empty() {
                            let mut cached = self.cached_sps.lock().await;
                            if cached.is_none() {
                                info!("[HLS] Cached H.265 SPS NALU (RBSP {} bytes)", rbsp.len());
                            }
                            *cached = Some(Bytes::copy_from_slice(rbsp));
                        }
                    },
                    crate::video::h265_nalu::H265NaluType::PpsNut => {
                        // PPS — 缓存 RBSP
                        let rbsp = extract_h265_rbsp(data, nalu);
                        if !rbsp.is_empty() {
                            let mut cached = self.cached_pps.lock().await;
                            if cached.is_none() {
                                info!("[HLS] Cached H.265 PPS NALU (RBSP {} bytes)", rbsp.len());
                            }
                            *cached = Some(Bytes::copy_from_slice(rbsp));
                        }
                    },
                    _ => {},
                }
            }
            return; // H.265 流不缓存 H.264 SPS/PPS
        }

        // [AV1 检测] AV1 使用 OBU 格式（无起始码），不会触发 H.265 检测器
        // AV1 OBU_SEQUENCE_HEADER 类似 H.264 SPS，缓存后用于关键帧前置注入
        if crate::video::av1_obu::is_av1_bitstream(data) {
            *self.video_codec.lock().await = VideoCodec::Av1;
            // 缓存 OBU_SEQUENCE_HEADER（完整 OBU，含 header + size + payload）
            if let Some(seq_header) = crate::video::av1_obu::extract_sequence_header(data) {
                let mut cached = self.cached_sps.lock().await;
                if cached.is_none() {
                    info!(
                        "[HLS] Cached AV1 OBU_SEQUENCE_HEADER ({} bytes)",
                        seq_header.len()
                    );
                }
                *cached = Some(Bytes::from(seq_header));
            }
            return; // AV1 流不缓存 H.264 SPS/PPS
        }

        // 使用已有的 H.264 NALU 解析器按起始码正确切分
        let nalus = crate::video::h264_nalu::parse_h264_nalu_units(data);

        for nalu in &nalus {
            match nalu.nalu_type {
                crate::video::h264_nalu::NaluType::Sps => {
                    let mut cached = self.cached_sps.lock().await;
                    // 只缓存单个 NALU 的 RBSP 数据（去掉起始码和 NAL 头）
                    let sps_rbsp = nalu.rbsp();
                    if !sps_rbsp.is_empty() {
                        if cached.is_none() {
                            info!(
                                "[HLS] Cached SPS NALU (single NALU, RBSP {} bytes, profile={:02X} level={:02X})",
                                sps_rbsp.len(),
                                sps_rbsp.get(0).copied().unwrap_or(0),
                                sps_rbsp.get(2).copied().unwrap_or(0)
                            );
                        }
                        *cached = Some(Bytes::copy_from_slice(sps_rbsp));
                    }
                },
                crate::video::h264_nalu::NaluType::Pps => {
                    let mut cached = self.cached_pps.lock().await;
                    let pps_rbsp = nalu.rbsp();
                    if !pps_rbsp.is_empty() {
                        if cached.is_none() {
                            info!("[HLS] Cached PPS NALU (single NALU, RBSP {} bytes)", pps_rbsp.len());
                        }
                        *cached = Some(Bytes::copy_from_slice(pps_rbsp));
                    }
                },
                _ => {},
            }
        }
    }

    /// 获取缓存的 SPS
    async fn get_cached_sps(&self) -> Option<Bytes> {
        self.cached_sps.lock().await.clone()
    }

    /// 获取缓存的 PPS
    async fn get_cached_pps(&self) -> Option<Bytes> {
        self.cached_pps.lock().await.clone()
    }

    /// [H.265] 获取缓存的 VPS
    async fn get_cached_vps(&self) -> Option<Bytes> {
        self.cached_vps.lock().await.clone()
    }

    /// 完成 TS 分片并添加到播放列表（v3.0: buffer_pool 零重分配 TS 复用）
    async fn finalize_segment(&self, timestamp: u64) -> Result<(), TranscodeError> {
        let mut video_buffer = self.video_segment_buffer.lock().await;
        let video_data = video_buffer.clone().freeze();
        let video_size = video_data.len();
        video_buffer.clear();

        let mut audio_buffer = self.audio_segment_buffer.lock().await;
        let audio_data = audio_buffer.clone().freeze();
        let audio_size = audio_data.len();
        audio_buffer.clear();

        let start_time = self.segment_start_time.lock().await.take();
        let has_key = {
            let mut hk = self.segment_has_key_frame.lock().await;
            let val = *hk;
            *hk = false;
            val
        };

        if let Some(start_ts) = start_time {
            // [P0修复] 当分片包含关键帧时，确保 SPS/PPS 在视频数据前
            // 某些 JT1078 终端将 SPS/PPS 作为独立帧发送，需要在 I 帧前插入
            //
            // 缓存的 SPS/PPS 是 RBSP 数据（已去掉起始码和 NAL 头字节），
            // 写入 TS 时需重建完整 NALU: 起始码 + NAL头 + RBSP
            // H.264: SPS NAL 头 = 0x67 (forbidden=0, nal_ref_idc=3, type=7)
            //        PPS NAL 头 = 0x68 (forbidden=0, nal_ref_idc=3, type=8)
            // H.265: NAL 头为 2 字节, VPS=0x40 0x01, SPS=0x42 0x01, PPS=0x44 0x01
            let video_codec = *self.video_codec.lock().await;
            let final_video_data = if has_key {
                match video_codec {
                    VideoCodec::H265 => {
                        // H.265: 插入 VPS + SPS + PPS
                        let vps = self.get_cached_vps().await;
                        let sps = self.get_cached_sps().await;
                        let pps = self.get_cached_pps().await;
                        if vps.is_some() || sps.is_some() || pps.is_some() {
                            // 额外容量: 每个参数集 +6 字节 (4B 起始码 + 2B NAL 头)
                            let vps_extra = vps.as_ref().map_or(0, |v| v.len() + 6);
                            let sps_extra = sps.as_ref().map_or(0, |s| s.len() + 6);
                            let pps_extra = pps.as_ref().map_or(0, |p| p.len() + 6);
                            let mut enriched = BytesMut::with_capacity(
                                vps_extra + sps_extra + pps_extra + video_data.len(),
                            );
                            if let Some(vps_rbsp) = &vps {
                                // 起始码 + NAL头(0x40 0x01=VPS) + RBSP
                                enriched.extend_from_slice(&[0x00, 0x00, 0x00, 0x01, 0x40, 0x01]);
                                enriched.extend_from_slice(vps_rbsp);
                            }
                            if let Some(sps_rbsp) = &sps {
                                // 起始码 + NAL头(0x42 0x01=SPS) + RBSP
                                enriched.extend_from_slice(&[0x00, 0x00, 0x00, 0x01, 0x42, 0x01]);
                                enriched.extend_from_slice(sps_rbsp);
                            }
                            if let Some(pps_rbsp) = &pps {
                                // 起始码 + NAL头(0x44 0x01=PPS) + RBSP
                                enriched.extend_from_slice(&[0x00, 0x00, 0x00, 0x01, 0x44, 0x01]);
                                enriched.extend_from_slice(pps_rbsp);
                            }
                            enriched.extend_from_slice(&video_data);
                            enriched.freeze()
                        } else {
                            video_data
                        }
                    },
                    VideoCodec::Av1 => {
                        // AV1: 插入 OBU_SEQUENCE_HEADER（直接使用 OBU 格式，无需起始码/NAL头）
                        // 缓存的 cached_sps 包含完整 OBU（header + LEB128 size + payload）
                        let sps = self.get_cached_sps().await;
                        if let Some(seq_header) = &sps {
                            let mut enriched =
                                BytesMut::with_capacity(seq_header.len() + video_data.len());
                            enriched.extend_from_slice(seq_header);
                            enriched.extend_from_slice(&video_data);
                            enriched.freeze()
                        } else {
                            video_data
                        }
                    },
                    _ => {
                        // H.264: 插入 SPS + PPS
                        let sps = self.get_cached_sps().await;
                        let pps = self.get_cached_pps().await;
                        if sps.is_some() || pps.is_some() {
                            // 额外容量: 每个参数集 +5 字节 (4B 起始码 + 1B NAL 头)
                            let sps_extra = sps.as_ref().map_or(0, |s| s.len() + 5);
                            let pps_extra = pps.as_ref().map_or(0, |p| p.len() + 5);
                            let mut enriched = BytesMut::with_capacity(
                                sps_extra + pps_extra + video_data.len(),
                            );
                            if let Some(sps_rbsp) = &sps {
                                // 起始码 + NAL头(0x67=SPS) + RBSP
                                enriched.extend_from_slice(&[0x00, 0x00, 0x00, 0x01, 0x67]);
                                enriched.extend_from_slice(sps_rbsp);
                            }
                            if let Some(pps_rbsp) = &pps {
                                // 起始码 + NAL头(0x68=PPS) + RBSP
                                enriched.extend_from_slice(&[0x00, 0x00, 0x00, 0x01, 0x68]);
                                enriched.extend_from_slice(pps_rbsp);
                            }
                            enriched.extend_from_slice(&video_data);
                            enriched.freeze()
                        } else {
                            video_data
                        }
                    },
                }
            } else {
                video_data
            };

            let mut counter = self.segment_counter.lock().await;
            let index = *counter;
            *counter += 1;
            drop(counter);

            // v3.0: 从 buffer_pool 获取预分配缓冲区，TS 复用写入后再 freeze 零拷贝到 Bytes
            let mut ts_buf = self
                .buffer_pool
                .acquire()
                .await
                .unwrap_or_else(|| BytesMut::with_capacity(2 * 1024 * 1024));
            {
                let mut ts_adapter = self.ts_adapter.lock().await;
                // 更新 PMT codec（如果 codec 变化则重建 PMT 缓存）
                let audio_codec = self.config.read().await.audio_codec;
                ts_adapter.update_codecs(video_codec, audio_codec);
                let audio_slice = if !audio_data.is_empty() {
                    Some(&audio_data)
                } else {
                    None
                };
                ts_adapter.write_ts_stream(
                    &final_video_data,
                    audio_slice.map(|v| &**v),
                    has_key,
                    &mut ts_buf,
                );
            }
            let ts_bytes = ts_buf.freeze(); // 零拷贝：BytesMut → Bytes 共享底层分配
            let segment = TsSegment::new(index, ts_bytes, start_ts, timestamp, has_key);
            let duration = segment.duration();

            // 添加到播放列表
            let mut playlist = self.playlist.write().await;
            playlist.add_segment(segment.clone());
            let segment_count = playlist.segments.len() as u32;
            drop(playlist);

            // 发送 TS 分片到输出通道，供下游写入磁盘
            if let Some(tx) = self.output_tx.lock().await.as_ref() {
                let output = StreamOutput::from_bytes(
                    StreamType::Hls,
                    segment.data.clone(),
                    timestamp,
                    has_key,
                )
                .with_segments(index, segment_count);
                crate::utils::log::debug_event(
                    "D",
                    "HLS segment finalized",
                    serde_json::json!({
                        "segment_index": index,
                        "segment_count": segment_count,
                        "duration": duration,
                        "has_key": has_key,
                        "video_size": video_size,
                        "audio_size": audio_size,
                        "ts_size": segment.data.len(),
                    }),
                );
                if let Err(e) = tx.send(output).await {
                    error!("[HLS-v3.0] Failed to send segment to output channel: {}", e);
                }
            }

            // [诊断日志] 分片完成 — 关键帧分片用 info 级别，普通分片用 debug
            if has_key {
                info!(
                    "[HLS-v3.0] segment {} finalized (KEY FRAME): duration={:.2}s video={}B audio={}B ts={}B codec={:?} total_segments={}",
                    index, duration, video_size, audio_size, segment.data.len(), video_codec, segment_count
                );
            } else {
                debug!(
                    "[HLS-v3.0] segment {} finalized: duration={:.2}s has_key=false video={}B audio={}B",
                    index, duration, video_size, audio_size
                );
            }
        }

        Ok(())
    }

    /// 生成 M3U8 播放列表
    pub async fn get_playlist(&self) -> Result<String, TranscodeError> {
        let playlist = self.playlist.read().await;
        Ok(playlist.generate())
    }

    /// 获取当前分片数量
    pub async fn segment_count(&self) -> usize {
        let playlist = self.playlist.read().await;
        playlist.segment_count()
    }

    /// 获取最新分片的索引
    pub async fn latest_segment_index(&self) -> Option<u32> {
        let playlist = self.playlist.read().await;
        playlist.latest_segment_index()
    }

    /// 获取指定分片的数据
    pub async fn get_segment(&self, index: u32) -> Result<Option<Bytes>, TranscodeError> {
        let playlist = self.playlist.read().await;

        for segment in &playlist.segments {
            if segment.index == index {
                return Ok(Some(segment.data.clone()));
            }
        }

        Ok(None)
    }

    /// 批量帧处理管线（v3.0: 替代 process_frame() 单帧模式）
    ///
    /// 自动管理 TS 分片切割、M3U8 播放列表生成、PAT/PMT 复用
    /// 输出通过 `self.output_tx` 发送给下游
    async fn process_frames_impl(&self, mut frame_rx: mpsc::Receiver<VideoFrame>) {
        info!("HLS transcoder frame processor started");

        while let Some(frame) = frame_rx.recv().await {
            let status = *self.status.read().await;
            // ★ [阶段三 P3-extra C] 热路径删 debug_event(serde_json)，降为 trace 字面量
            trace!(
                "[HLS] recv frame_type={:?} len={} status={:?}",
                frame.frame_type, frame.data.len(), status
            );
            if status == TranscoderStatus::Idle || status == TranscoderStatus::Error {
                break;
            }

            match self.process_frame_internal(frame).await {
                Ok(outputs) => {
                    for output in outputs {
                        if let Some(tx) = self.output_tx.lock().await.as_ref() {
                            if let Err(e) = tx.send(output).await {
                                error!("Failed to send HLS output: {}", e);
                            }
                        }
                    }
                },
                Err(e) => {
                    error!("Failed to process frame for HLS: {}", e);
                },
            }
        }

        info!("HLS transcoder frame processor stopped");
    }

    /// 处理单个视频帧
    async fn process_frame_internal(
        &self,
        frame: VideoFrame,
    ) -> Result<Vec<StreamOutput>, TranscodeError> {
        // 提前提取配置值并释放读锁，避免 finalize_segment 中的 config 读锁重入
        let (segment_duration_ms, audio_codec) = {
            let config = self.config.read().await;
            (config.hls_segment_duration as u64 * 1000, config.audio_codec)
        };
        let max_video_segment_size = 10 * 1024 * 1024; // 10MB
        let max_audio_segment_size = 1 * 1024 * 1024; // 1MB

        // 检查是否需要开始新分片（仅视频帧触发）
        let is_video = frame.frame_type != VideoFrameType::AudioFrame;

        if is_video {
            // [P0修复] 所有视频帧都尝试缓存 SPS/PPS（包括独立发送的参数集帧）
            self.try_cache_parameter_sets(&frame.data).await;

            let mut segment_start = self.segment_start_time.lock().await;
            // ★ [PANIC 修复] 用 saturating_sub 防止时间戳回退（设备 PTS 可能乱序/回退）导致 u64 减法溢出
            let elapsed_ms = match *segment_start {
                Some(start) if frame.timestamp >= start => frame.timestamp - start,
                Some(_) => 0, // 时间戳回退，按 0 进度处理（不 finalize）
                None => 0,
            };
            let should_finalize = segment_start.is_some()
                && (elapsed_ms >= segment_duration_ms
                    || frame.frame_type == VideoFrameType::IFrame);

            if should_finalize {
                self.finalize_segment(frame.timestamp).await?;
                *self.segment_start_time.lock().await = Some(frame.timestamp);
            } else if segment_start.is_none() {
                *segment_start = Some(frame.timestamp);
            }

            // 添加视频帧到当前分片
            let mut video_buffer = self.video_segment_buffer.lock().await;
            video_buffer.extend_from_slice(&frame.data);

            // 追踪关键帧
            if frame.frame_type == VideoFrameType::IFrame {
                let mut hk = self.segment_has_key_frame.lock().await;
                *hk = true;
            }

            // 检查视频分片大小
            if video_buffer.len() >= max_video_segment_size {
                drop(video_buffer);
                self.finalize_segment(frame.timestamp).await?;
                *self.segment_start_time.lock().await = Some(frame.timestamp);
            }
        } else {
            // 音频帧处理
            let is_aac = matches!(audio_codec, Some(AudioCodec::Aac));
            let mut audio_buffer = self.audio_segment_buffer.lock().await;
            if is_aac {
                // AAC: 在 TS 封装前添加 ADTS 头（7 字节），stream_type=0x0F
                let adts = build_adts_header(frame.data.len());
                audio_buffer.extend_from_slice(&adts);
            }
            audio_buffer.extend_from_slice(&frame.data);

            // 检查音频分片大小
            if audio_buffer.len() >= max_audio_segment_size {
                drop(audio_buffer);
                // 音频也可以触发分片结束
                let mut segment_start = self.segment_start_time.lock().await;
                if segment_start.is_some() {
                    self.finalize_segment(frame.timestamp).await?;
                    *segment_start = Some(frame.timestamp);
                }
            }
        }

        // 生成播放列表输出
        let playlist = self.playlist.read().await;
        let playlist_data = playlist.generate();
        let playlist_output = StreamOutput::from_bytes(
            StreamType::Hls,
            Bytes::from(playlist_data),
            frame.timestamp,
            is_video && frame.frame_type == VideoFrameType::IFrame,
        );

        Ok(vec![playlist_output])
    }
}

#[async_trait]
impl StreamTranscoder for HlsTranscoder {
    fn name(&self) -> &'static str {
        "HLS"
    }

    fn output_type(&self) -> StreamType {
        StreamType::Hls
    }

    fn config(&self) -> &TranscodeConfig {
        use std::sync::OnceLock;
        static DEFAULT_CONFIG: OnceLock<TranscodeConfig> = OnceLock::new();
        DEFAULT_CONFIG.get_or_init(TranscodeConfig::default)
    }

    async fn set_config(&self, config: TranscodeConfig) {
        let segment_count = config.hls_segment_count;
        let segment_duration = config.hls_segment_duration;

        let mut cfg = self.config.write().await;
        *cfg = config.clone();

        let mut playlist = self.playlist.write().await;
        playlist.max_segments = segment_count as usize;
        playlist.segment_duration = segment_duration;
        playlist.target_duration = segment_duration as f64;
    }

    async fn process_frames(&self, frame_rx: mpsc::Receiver<VideoFrame>) {
        self.process_frames_impl(frame_rx).await
    }

    async fn get_output_channel(&self) -> Option<mpsc::Receiver<StreamOutput>> {
        let (tx, rx) = mpsc::channel(100);
        let mut output_tx = self.output_tx.lock().await;
        *output_tx = Some(tx);
        Some(rx)
    }

    async fn start(&self) -> Result<(), TranscodeError> {
        let status = *self.status.read().await;
        if status == TranscoderStatus::Running {
            return Err(TranscodeError::AlreadyRunning);
        }

        *self.status.write().await = TranscoderStatus::Running;
        info!("HLS transcoder started");

        Ok(())
    }

    async fn stop(&self) -> Result<(), TranscodeError> {
        *self.status.write().await = TranscoderStatus::Idle;

        let mut handle = self.task_handle.lock().await;
        if let Some(h) = handle.take() {
            h.abort();
        }

        info!("HLS transcoder stopped");
        Ok(())
    }

    async fn status(&self) -> TranscoderStatus {
        *self.status.read().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_m3u8_playlist_generation() {
        let mut playlist = M3u8Playlist::new(10, 5, true);
        let segment = TsSegment::new(0, Bytes::from(vec![1, 2, 3]), 0, 5000, true);
        playlist.add_segment(segment);

        let m3u8 = playlist.generate();
        assert!(m3u8.contains("#EXTM3U"));
        assert!(m3u8.contains("#EXT-X-VERSION:3"));
        assert!(m3u8.contains("segment_0.ts"));
    }

    #[test]
    fn test_ts_adapter() {
        let adapter = TsAdapter::new();
        assert!(!adapter.pat.is_empty());
        assert!(!adapter.pmt.is_empty());
    }

    #[tokio::test]
    async fn test_hls_transcoder_creation() {
        let config = TranscodeConfig::default();
        let transcoder = HlsTranscoder::new(config);

        assert_eq!(transcoder.name(), "HLS");
        assert_eq!(transcoder.output_type(), StreamType::Hls);
    }
}
