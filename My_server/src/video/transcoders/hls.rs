//! HLS (HTTP Live Streaming) 视频流转换器
// 将 RTP/JT1078 流转换为 HLS 格式(TS 分片 + M3U8 播放列表)

use crate::video::transcoders::{
    mod_base::{FrameBufferPool, TranscodeError, TranscoderStatus},
    StreamOutput, StreamTranscoder, TranscodeConfig,
};
use crate::video::{StreamType, VideoFrame, VideoFrameType};
use async_trait::async_trait;
use bytes::{BufMut, Bytes, BytesMut};
use std::collections::VecDeque;
use std::sync::Arc;
use tokio::sync::{mpsc, Mutex, RwLock};
use tokio::task::JoinHandle;
use tracing::{debug, error, info};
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
}

impl TsAdapter {
    /// 创建新的 TS 适配器
    fn new() -> Self {
        Self {
            pat: Self::create_pat(),
            pmt: Self::create_pmt(),
            continuity_counter: 0,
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

    /// 创建 PMT 表（包含G.711音频流）
    fn create_pmt() -> Vec<u8> {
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

        // 视频流: stream_type = 0x1B (H.264), reserved + elementary_PID = 0x0101
        pmt.extend_from_slice(&[0x1B, 0xE1, 0x01, 0xF0]);

        // 音频流: stream_type = 0x03 (G.711 A-law), reserved + elementary_PID = 0x0102
        pmt.extend_from_slice(&[0x03, 0xE1, 0x02, 0xF0]);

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
        }
    }

    /// 完成 TS 分片并添加到播放列表（v3.0: buffer_pool 零重分配 TS 复用）
    async fn finalize_segment(&self, timestamp: u64) -> Result<(), TranscodeError> {
        let mut video_buffer = self.video_segment_buffer.lock().await;
        let video_data = video_buffer.clone().freeze();
        video_buffer.clear();

        let mut audio_buffer = self.audio_segment_buffer.lock().await;
        let audio_data = audio_buffer.clone().freeze();
        audio_buffer.clear();

        let start_time = self.segment_start_time.lock().await.take();
        let has_key = {
            let mut hk = self.segment_has_key_frame.lock().await;
            let val = *hk;
            *hk = false;
            val
        };

        if let Some(start_ts) = start_time {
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
                let audio_slice = if !audio_data.is_empty() {
                    Some(&audio_data)
                } else {
                    None
                };
                ts_adapter.write_ts_stream(
                    &video_data,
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
                        "video_size": video_data.len(),
                        "audio_size": audio_data.len(),
                        "ts_size": segment.data.len(),
                    }),
                );
                if let Err(e) = tx.send(output).await {
                    error!("[HLS-v3.0] Failed to send segment to output channel: {}", e);
                }
            }

            debug!("[HLS-v3.0] segment {} finalized, duration {:.2}s, has_key_frame={}, video_size={}, audio_size={}", 
                index, duration, has_key, video_data.len(), audio_data.len());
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
            crate::utils::log::debug_event(
                "D",
                "HLS process_frames_impl received frame",
                serde_json::json!({
                    "frame_type": format!("{:?}", frame.frame_type),
                    "frame_len": frame.data.len(),
                    "status": format!("{:?}", status),
                }),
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
        let config = self.config.read().await;
        let segment_duration_ms = config.hls_segment_duration as u64 * 1000;
        let max_video_segment_size = 10 * 1024 * 1024; // 10MB
        let max_audio_segment_size = 1 * 1024 * 1024; // 1MB

        // 检查是否需要开始新分片（仅视频帧触发）
        let is_video = frame.frame_type != VideoFrameType::AudioFrame;

        if is_video {
            let mut segment_start = self.segment_start_time.lock().await;
            let should_finalize = segment_start.is_some()
                && (frame.timestamp - segment_start.unwrap_or(0) >= segment_duration_ms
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
            let mut audio_buffer = self.audio_segment_buffer.lock().await;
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
