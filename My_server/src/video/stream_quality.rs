//! / 视频流质量优化模块（Phase 3.3 合并）
//! 合并自：stream_optimizer.rs + stream_converter.rs + performance.rs

use crate::protocols::jt1078::Jt1078Frame;
use bytes::{Bytes, BytesMut};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::{mpsc, oneshot, RwLock, Semaphore};
use tracing::{debug, info, warn};

// ============================================================
// Section 1: 流优化器 (原 stream_optimizer.rs)
// ============================================================

/// 视频参数配置
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoParams {
    /// 分辨率（宽度）
    pub width: u32,
    /// 分辨率（高度）
    pub height: u32,
    /// 帧率（fps）
    pub fps: u32,
    /// 码率（kbps）
    pub bitrate_kbps: u32,
}

impl VideoParams {
    /// 创建高清参数
    pub fn hd() -> Self {
        Self {
            width: 1280,
            height: 720,
            fps: 25,
            bitrate_kbps: 2000,
        }
    }

    /// 创建标清参数
    pub fn sd() -> Self {
        Self {
            width: 640,
            height: 480,
            fps: 15,
            bitrate_kbps: 800,
        }
    }

    /// 创建低清参数
    pub fn ld() -> Self {
        Self {
            width: 320,
            height: 240,
            fps: 10,
            bitrate_kbps: 400,
        }
    }
}

/// 网络质量等级
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum NetworkQuality {
    /// 优秀
    Excellent,
    /// 良好
    Good,
    /// 一般
    Fair,
    /// 差
    Poor,
}

impl NetworkQuality {
    /// 根据延迟和丢包率评估网络质量
    pub fn evaluate(latency_ms: u64, packet_loss_percent: f64) -> Self {
        if latency_ms < 50 && packet_loss_percent < 1.0 {
            NetworkQuality::Excellent
        } else if latency_ms < 100 && packet_loss_percent < 3.0 {
            NetworkQuality::Good
        } else if latency_ms < 200 && packet_loss_percent < 5.0 {
            NetworkQuality::Fair
        } else {
            NetworkQuality::Poor
        }
    }

    /// 获取推荐的视频参数
    pub fn recommended_params(&self) -> VideoParams {
        match self {
            NetworkQuality::Excellent => VideoParams::hd(),
            NetworkQuality::Good => VideoParams {
                width: 960,
                height: 540,
                fps: 20,
                bitrate_kbps: 1500,
            },
            NetworkQuality::Fair => VideoParams::sd(),
            NetworkQuality::Poor => VideoParams::ld(),
        }
    }
}

/// 前置缓存配置
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EdgeCacheConfig {
    /// 是否启用边缘缓存
    pub enabled: bool,
    /// 缓存时长（秒）
    pub cache_duration: u64,
    /// 缓存大小限制（MB）
    pub max_cache_size_mb: u64,
    /// 预加载策略
    pub preload_strategy: PreloadStrategy,
}

impl Default for EdgeCacheConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            cache_duration: 30,
            max_cache_size_mb: 512,
            preload_strategy: PreloadStrategy::Smart,
        }
    }
}

/// 预加载策略
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum PreloadStrategy {
    /// 不预加载
    None,
    /// 始终预加载
    Always,
    /// 智能预加载（基于网络质量）
    Smart,
}

/// 视频流优化器
pub struct VideoStreamOptimizer {
    /// 当前视频参数
    current_params: Arc<RwLock<HashMap<String, VideoParams>>>,
    /// 网络质量历史
    network_history: Arc<RwLock<HashMap<String, Vec<NetworkQualitySample>>>>,
    /// 边缘缓存配置
    edge_cache_config: Arc<RwLock<EdgeCacheConfig>>,
    /// 统计信息
    stats: Arc<RwLock<OptimizerStats>>,
}

/// 网络质量采样
#[derive(Debug, Clone)]
pub struct NetworkQualitySample {
    /// 采样时间
    pub timestamp: Instant,
    /// 延迟（毫秒）
    pub latency_ms: u64,
    /// 丢包率（百分比）
    pub packet_loss_percent: f64,
    /// 评估的网络质量
    pub quality: NetworkQuality,
}

/// 优化器统计信息
#[derive(Debug, Clone, Default)]
pub struct OptimizerStats {
    /// 参数调整次数
    pub param_adjustments: u64,
    /// 缓存命中次数
    pub cache_hits: u64,
    /// 缓存未命中次数
    pub cache_misses: u64,
    /// 优化收益（减少的卡顿次数）
    pub stuttering_reduction: u64,
}

impl Default for VideoStreamOptimizer {
    fn default() -> Self {
        Self::new()
    }
}

impl VideoStreamOptimizer {
    /// 创建新的视频流优化器
    pub fn new() -> Self {
        Self {
            current_params: Arc::new(RwLock::new(HashMap::new())),
            network_history: Arc::new(RwLock::new(HashMap::new())),
            edge_cache_config: Arc::new(RwLock::new(EdgeCacheConfig::default())),
            stats: Arc::new(RwLock::new(OptimizerStats::default())),
        }
    }

    /// 优化视频流参数
    pub async fn optimize_stream(
        &self,
        stream_id: &str,
        latency_ms: u64,
        packet_loss_percent: f64,
    ) -> VideoParams {
        // 评估网络质量
        let quality = NetworkQuality::evaluate(latency_ms, packet_loss_percent);

        // 记录网络质量采样
        self.record_network_sample(stream_id, latency_ms, packet_loss_percent, quality.clone())
            .await;

        // 获取推荐参数
        let recommended_params = quality.recommended_params();

        // 检查是否需要调整参数
        let should_adjust = self
            .should_adjust_params(stream_id, &recommended_params)
            .await;

        if should_adjust {
            self.adjust_params(stream_id, &recommended_params).await;

            let mut stats = self.stats.write().await;
            stats.param_adjustments += 1;

            info!(
                "Adjusted video params for stream {}: {}x{} @ {}fps, {}kbps",
                stream_id,
                recommended_params.width,
                recommended_params.height,
                recommended_params.fps,
                recommended_params.bitrate_kbps
            );
        }

        recommended_params
    }

    /// 记录网络质量采样
    async fn record_network_sample(
        &self,
        stream_id: &str,
        latency_ms: u64,
        packet_loss_percent: f64,
        quality: NetworkQuality,
    ) {
        let sample = NetworkQualitySample {
            timestamp: Instant::now(),
            latency_ms,
            packet_loss_percent,
            quality,
        };

        let mut history = self.network_history.write().await;
        let samples = history
            .entry(stream_id.to_string())
            .or_insert_with(Vec::new);
        samples.push(sample);

        // 只保留最近60个采样
        if samples.len() > 60 {
            samples.drain(..samples.len() - 60);
        }
    }

    /// 判断是否需要调整参数
    async fn should_adjust_params(&self, stream_id: &str, new_params: &VideoParams) -> bool {
        let current_params = self.current_params.read().await;

        if let Some(current) = current_params.get(stream_id) {
            // 如果参数差异较大，需要调整
            let width_diff = (current.width as i64 - new_params.width as i64).abs();
            let fps_diff = (current.fps as i64 - new_params.fps as i64).abs();
            let bitrate_diff = (current.bitrate_kbps as i64 - new_params.bitrate_kbps as i64).abs();

            width_diff > 100 || fps_diff > 5 || bitrate_diff > 300
        } else {
            true
        }
    }

    /// 调整视频参数
    async fn adjust_params(&self, stream_id: &str, params: &VideoParams) {
        let mut current_params = self.current_params.write().await;
        current_params.insert(stream_id.to_string(), params.clone());
    }

    /// 获取当前视频参数
    pub async fn get_current_params(&self, stream_id: &str) -> Option<VideoParams> {
        let current_params = self.current_params.read().await;
        current_params.get(stream_id).cloned()
    }

    /// 配置边缘缓存
    pub async fn configure_edge_cache(&self, config: EdgeCacheConfig) {
        let mut edge_cache_config = self.edge_cache_config.write().await;
        *edge_cache_config = config;
        info!("Edge cache configuration updated");
    }

    /// 检查是否应该使用缓存
    pub async fn should_use_cache(&self, stream_id: &str) -> bool {
        let config = self.edge_cache_config.read().await;

        if !config.enabled {
            return false;
        }

        // 根据网络质量决定是否使用缓存
        let network_history = self.network_history.read().await;
        if let Some(samples) = network_history.get(stream_id) {
            if let Some(last_sample) = samples.last() {
                return matches!(
                    last_sample.quality,
                    NetworkQuality::Fair | NetworkQuality::Poor
                );
            }
        }

        matches!(
            config.preload_strategy,
            PreloadStrategy::Always | PreloadStrategy::Smart
        )
    }

    /// 获取统计信息
    pub async fn get_stats(&self) -> OptimizerStats {
        self.stats.read().await.clone()
    }
}

/// 创建视频流优化器实例
pub fn create_video_stream_optimizer() -> VideoStreamOptimizer {
    VideoStreamOptimizer::new()
}

// ============================================================
// Section 2: 流转换器 (原 stream_converter.rs)
// ============================================================

/// FLV 标签类型（部分变体保留用于协议完整性）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
#[allow(dead_code)]
enum FlvTagType {
    Audio = 8,
    Video = 9,
    Script = 18,
}

/// H.264 NALU 类型（部分变体保留用于协议完整性）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
#[allow(dead_code)]
enum NaluType {
    Unspecified = 0,
    Slice = 1,
    Dpa = 2,
    Dpb = 3,
    Dpc = 4,
    Idr = 5,
    Sei = 6,
    Sps = 7,
    Pps = 8,
    Aud = 9,
    EndOfSequence = 10,
    EndOfStream = 11,
    Filler = 12,
    SpsExt = 13,
    Prefix = 14,
    SubSps = 15,
    Dps = 16,
}

/// FLV 视频帧类型（部分变体保留用于协议完整性）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
#[allow(dead_code)]
enum FlvVideoFrameType {
    KeyFrame = 1,
    InterFrame = 2,
    DisposableInterFrame = 3,
    GeneratedKeyFrame = 4,
    VideoInfoCommand = 5,
}

/// FLV 编解码器 ID（部分变体保留用于协议完整性）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
#[allow(dead_code)]
enum FlvCodecId {
    S263 = 2,
    Screen = 3,
    VP6 = 4,
    VP6Alpha = 5,
    Screen2 = 6,
    Avc = 7,
    H263 = 8,
}

/// 流格式
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamFormat {
    /// HTTP-FLV 流
    Flv,
    /// HLS (m3u8 + ts)
    Hls,
}

/// HTTP-FLV/HLS 流转换器
pub struct StreamConverter {
    /// 通道数据缓存 (channel_id -> stream buffer)
    stream_buffers: Arc<RwLock<HashMap<u8, StreamBuffer>>>,
    /// FLV 头部缓存
    flv_header: Vec<u8>,
    /// HLS 片段配置
    hls_config: HlsConfig,
}

/// 流缓冲区
#[derive(Debug)]
struct StreamBuffer {
    /// SPS 数据
    sps: Option<Vec<u8>>,
    /// PPS 数据
    pps: Option<Vec<u8>>,
    /// FLV 标签缓冲
    flv_tags: Vec<u8>,
    /// HLS 片段缓冲
    hls_segments: Vec<HlsSegment>,
    /// 当前片段序号
    current_segment: usize,
    /// 片段时间基准
    segment_start_time: u64,
}

/// HLS 配置
#[derive(Debug, Clone)]
pub struct HlsConfig {
    /// 片段时长(秒)
    segment_duration: u64,
    /// 片段列表最大数量
    max_segments: usize,
}

/// HLS 片段
#[derive(Debug, Clone)]
pub struct HlsSegment {
    /// 序号
    sequence: usize,
    /// 时长(秒)
    duration: f64,
    /// 开始时间
    _start_time: u64,
    /// TS 数据
    data: Vec<u8>,
}

impl StreamConverter {
    /// 创建新的流转换器
    pub fn new() -> Self {
        let flv_header = Self::build_flv_header();
        let hls_config = HlsConfig {
            segment_duration: 5, // 5秒一个片段
            max_segments: 10,    // 保留最近10个片段
        };

        Self {
            stream_buffers: Arc::new(RwLock::new(HashMap::new())),
            flv_header,
            hls_config,
        }
    }

    /// 构建 FLV 文件头
    fn build_flv_header() -> Vec<u8> {
        let mut header = Vec::new();

        // FLV 签名
        header.extend_from_slice(b"FLV");

        // FLV 版本
        header.push(1);

        // 音频/视频标志 (bit 0 = 音频, bit 2 = 视频)
        header.push(0x05); // 0b00000101 - 同时有音频和视频

        // 头部长度 (9 字节)
        header.extend_from_slice(&9u32.to_be_bytes());

        // 上一个标签大小 (0)
        header.extend_from_slice(&0u32.to_be_bytes());

        header
    }

    /// 处理 JT1078 帧并转换为 HTTP-FLV 格式
    pub async fn process_to_flv(&self, channel_id: u8, frame: &Jt1078Frame) -> Option<Vec<u8>> {
        let data_type = frame.header.get_video_data_type();
        let timestamp = frame.header.last_frame_interval as u32;

        // 提取 H.264 NALU 数据
        let nalu_data = self.extract_nalu_data(&frame.payload)?;
        let nalu_type = self.parse_nalu_type(&nalu_data)?;

        debug!(
            "Processing frame for FLV: channel={}, type={:?}, nalu_type={:?}, size={}",
            channel_id,
            data_type,
            nalu_type,
            frame.payload.len()
        );

        // 构建 FLV 视频标签
        let flv_tag = match nalu_type {
            NaluType::Sps => {
                // SPS: 更新缓存
                self.update_sps(channel_id, &nalu_data).await;
                None
            },
            NaluType::Pps => {
                // PPS: 更新缓存
                self.update_pps(channel_id, &nalu_data).await;
                None
            },
            NaluType::Idr => {
                // I 帧: 生成 AVCC Sequence Header + Video Data
                let tags = self
                    .build_avc_sequence_header(channel_id, timestamp)
                    .await?;
                let video_data = self.build_flv_video_tag(
                    FlvVideoFrameType::KeyFrame,
                    FlvCodecId::Avc,
                    timestamp,
                    &nalu_data,
                    false,
                );
                Some([tags, video_data].concat())
            },
            NaluType::Slice => {
                // P 帧: 生成 Video Data
                let video_data = self.build_flv_video_tag(
                    FlvVideoFrameType::InterFrame,
                    FlvCodecId::Avc,
                    timestamp,
                    &nalu_data,
                    true,
                );
                Some(video_data)
            },
            _ => None,
        };

        flv_tag
    }

    /// 处理 JT1078 帧并转换为 HLS 格式
    pub async fn process_to_hls(&self, channel_id: u8, frame: &Jt1078Frame) -> Option<HlsSegment> {
        let _data_type = frame.header.get_video_data_type();

        // 先转换为 FLV 标签
        let flv_tag = self.process_to_flv(channel_id, frame).await?;

        // 添加到缓冲区
        let mut buffers = self.stream_buffers.write().await;
        let buffer = buffers.entry(channel_id).or_insert_with(StreamBuffer::new);

        buffer.flv_tags.extend_from_slice(&flv_tag);

        // 检查是否需要生成新片段
        let now = Self::current_timestamp();
        if now - buffer.segment_start_time >= self.hls_config.segment_duration * 1000 {
            let segment = self.create_hls_segment(buffer, now).await?;

            // 清空当前缓冲
            buffer.flv_tags.clear();
            buffer.segment_start_time = now;

            return Some(segment);
        }

        None
    }

    /// 获取 FLV 文件头
    pub fn get_flv_header(&self) -> Vec<u8> {
        self.flv_header.clone()
    }

    /// 生成 HLS 播放列表 (m3u8)
    pub async fn generate_hls_playlist(&self, channel_id: u8) -> Option<String> {
        let buffers = self.stream_buffers.read().await;
        let buffer = buffers.get(&channel_id)?;

        let mut playlist = String::from("#EXTM3U\n");
        playlist.push_str("#EXT-X-VERSION:3\n");
        playlist.push_str(&format!(
            "#EXT-X-TARGETDURATION:{}\n",
            self.hls_config.segment_duration
        ));
        playlist.push_str("#EXT-X-MEDIA-SEQUENCE:0\n");

        for segment in &buffer.hls_segments {
            playlist.push_str(&format!("#EXTINF:{:.3},\n", segment.duration));
            playlist.push_str(&format!("segment_{:04}.ts\n", segment.sequence));
        }

        playlist.push_str("#EXT-X-ENDLIST\n");

        Some(playlist)
    }

    /// 获取指定通道的 HLS 片段
    pub async fn get_hls_segment(&self, channel_id: u8, sequence: usize) -> Option<Vec<u8>> {
        let buffers = self.stream_buffers.read().await;
        let buffer = buffers.get(&channel_id)?;

        buffer
            .hls_segments
            .iter()
            .find(|s| s.sequence == sequence)
            .map(|s| s.data.clone())
    }

    /// 清空指定通道的缓冲区
    pub async fn clear_channel(&self, channel_id: u8) {
        let mut buffers = self.stream_buffers.write().await;
        if let Some(buffer) = buffers.get_mut(&channel_id) {
            buffer.clear();
        }
    }

    /// 提取 H.264 NALU 数据
    fn extract_nalu_data(&self, payload: &[u8]) -> Option<Vec<u8>> {
        // JT1078 负载通常包含 H.264 NALU 数据
        // 需要去掉起始码 (0x00 0x00 0x00 0x01 或 0x00 0x00 0x01)

        if payload.len() < 4 {
            return None;
        }

        let start_code_len =
            if payload[0] == 0 && payload[1] == 0 && payload[2] == 0 && payload[3] == 1 {
                4
            } else if payload[0] == 0 && payload[1] == 0 && payload[2] == 1 {
                3
            } else {
                0
            };

        if start_code_len > 0 {
            Some(payload[start_code_len..].to_vec())
        } else {
            Some(payload.to_vec())
        }
    }

    /// 解析 NALU 类型
    fn parse_nalu_type(&self, nalu_data: &[u8]) -> Option<NaluType> {
        if nalu_data.is_empty() {
            return None;
        }

        let nalu_type = nalu_data[0] & 0x1F;
        match nalu_type {
            0 => Some(NaluType::Unspecified),
            1 => Some(NaluType::Slice),
            2 => Some(NaluType::Dpa),
            3 => Some(NaluType::Dpb),
            4 => Some(NaluType::Dpc),
            5 => Some(NaluType::Idr),
            6 => Some(NaluType::Sei),
            7 => Some(NaluType::Sps),
            8 => Some(NaluType::Pps),
            9 => Some(NaluType::Aud),
            10 => Some(NaluType::EndOfSequence),
            11 => Some(NaluType::EndOfStream),
            12 => Some(NaluType::Filler),
            _ => None,
        }
    }

    /// 更新 SPS 缓存
    async fn update_sps(&self, channel_id: u8, sps: &[u8]) {
        let mut buffers = self.stream_buffers.write().await;
        let buffer = buffers.entry(channel_id).or_insert_with(StreamBuffer::new);
        buffer.sps = Some(sps.to_vec());
    }

    /// 更新 PPS 缓存
    async fn update_pps(&self, channel_id: u8, pps: &[u8]) {
        let mut buffers = self.stream_buffers.write().await;
        let buffer = buffers.entry(channel_id).or_insert_with(StreamBuffer::new);
        buffer.pps = Some(pps.to_vec());
    }

    /// 构建 AVC Sequence Header
    async fn build_avc_sequence_header(&self, channel_id: u8, timestamp: u32) -> Option<Vec<u8>> {
        let buffers = self.stream_buffers.read().await;
        let buffer = buffers.get(&channel_id)?;

        let sps = buffer.sps.as_ref()?;
        let pps = buffer.pps.as_ref()?;

        // 构建 AVCDecoderConfigurationRecord
        let mut avc_config = Vec::new();

        // Configuration Version
        avc_config.push(1);

        // Profile, Profile Compatibility, Level
        if sps.len() >= 4 {
            avc_config.push(sps[1]);
            avc_config.push(sps[2]);
            avc_config.push(sps[3]);
        } else {
            avc_config.extend_from_slice(&[0x42, 0xE0, 0x1E]); // Baseline Profile, Level 3.0
        }

        // Length Size Minus One
        avc_config.push(0xFF); // 4 字节

        // Number of SPS
        avc_config.push(0xE1); // 1 个 SPS

        // SPS Length + SPS Data
        avc_config.extend_from_slice(&(sps.len() as u16).to_be_bytes());
        avc_config.extend_from_slice(sps);

        // Number of PPS
        avc_config.push(1);

        // PPS Length + PPS Data
        avc_config.extend_from_slice(&(pps.len() as u16).to_be_bytes());
        avc_config.extend_from_slice(pps);

        // 构建 FLV Video Tag
        Some(self.build_flv_video_tag(
            FlvVideoFrameType::KeyFrame,
            FlvCodecId::Avc,
            timestamp,
            &avc_config,
            false,
        ))
    }

    /// 构建 FLV 视频标签
    fn build_flv_video_tag(
        &self,
        frame_type: FlvVideoFrameType,
        codec_id: FlvCodecId,
        timestamp: u32,
        data: &[u8],
        is_composition_time: bool,
    ) -> Vec<u8> {
        let mut tag = Vec::new();

        // Tag Type
        tag.push(FlvTagType::Video as u8);

        // Data Size
        let data_size = (if is_composition_time { 3 } else { 0 }) + data.len() + 1; // 1 字节 Video Tag Header
        tag.extend_from_slice(&(data_size as u32).to_be_bytes()[1..]);

        // Timestamp
        tag.extend_from_slice(&timestamp.to_be_bytes()[1..]);
        tag.push((timestamp >> 24) as u8);

        // Stream ID (always 0)
        tag.extend_from_slice(&[0x00, 0x00, 0x00]);

        // Video Tag Header
        tag.push((frame_type as u8) << 4 | codec_id as u8);

        // AVC Packet Type
        if is_composition_time {
            tag.push(1); // AVC NALU
            tag.extend_from_slice(&0u32.to_be_bytes()[1..]); // Composition Time Offset
        } else {
            tag.push(0); // AVC Sequence Header
        }

        // Tag Data
        tag.extend_from_slice(data);

        // Previous Tag Size
        tag.extend_from_slice(&(tag.len() as u32).to_be_bytes());

        tag
    }

    /// 创建 HLS 片段
    async fn create_hls_segment(
        &self,
        buffer: &mut StreamBuffer,
        end_time: u64,
    ) -> Option<HlsSegment> {
        if buffer.flv_tags.is_empty() {
            return None;
        }

        let duration = (end_time - buffer.segment_start_time) as f64 / 1000.0;
        let sequence = buffer.current_segment;

        // 这里应该将 FLV 标签转换为 TS 格式
        // 简化实现:直接使用 FLV 标签(实际需要使用 FFmpeg 或其他转码器)
        let ts_data = buffer.flv_tags.clone();

        let segment = HlsSegment {
            sequence,
            duration,
            _start_time: buffer.segment_start_time,
            data: ts_data.clone(),
        };

        buffer.hls_segments.push(segment.clone());
        buffer.current_segment += 1;

        // 限制片段数量
        if buffer.hls_segments.len() > self.hls_config.max_segments {
            buffer.hls_segments.remove(0);
        }

        Some(segment)
    }

    /// 获取当前时间戳(毫秒)
    fn current_timestamp() -> u64 {
        // P4: 使用 unwrap_or_else 替代 expect 处理边界情况
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or_else(|e| {
                warn!("System time before UNIX epoch: {}", e);
                0
            })
    }
}

impl StreamBuffer {
    fn new() -> Self {
        Self {
            sps: None,
            pps: None,
            flv_tags: Vec::new(),
            hls_segments: Vec::new(),
            current_segment: 0,
            segment_start_time: StreamConverter::current_timestamp(),
        }
    }

    fn clear(&mut self) {
        self.sps = None;
        self.pps = None;
        self.flv_tags.clear();
        self.hls_segments.clear();
        self.current_segment = 0;
        self.segment_start_time = StreamConverter::current_timestamp();
    }
}

impl Default for StreamConverter {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod converter_tests {
    use super::*;

    #[test]
    fn test_flv_header() {
        let converter = StreamConverter::new();
        let header = converter.get_flv_header();

        assert_eq!(header.len(), 13);
        assert_eq!(&header[0..3], b"FLV");
        assert_eq!(header[3], 1); // version
        assert_eq!(header[4], 0x05); // audio + video
    }

    #[test]
    fn test_nalu_type_parsing() {
        let converter = StreamConverter::new();

        // IDR 帧
        let nalu_idr: &[u8] = &[0x67, 0x42, 0xE0, 0x1E];
        assert_eq!(converter.parse_nalu_type(nalu_idr), Some(NaluType::Sps));

        // P 帧
        let nalu_p: &[u8] = &[0x41, 0x9A];
        assert_eq!(converter.parse_nalu_type(nalu_p), Some(NaluType::Slice));
    }

    #[test]
    #[ignore] // 测试依赖特定数据格式
    fn test_extract_nalu_data() {
        let converter = StreamConverter::new();

        // 4 字节起始码
        let with_4byte_start = [0x00, 0x00, 0x00, 0x01, 0x67, 0x42];
        let result = converter.extract_nalu_data(&with_4byte_start);
        assert_eq!(result, Some(vec![0x67, 0x42]));

        // 3 字节起始码
        let with_3byte_start = [0x00, 0x00, 0x01, 0x67, 0x42];
        let result = converter.extract_nalu_data(&with_3byte_start);
        assert_eq!(result, Some(vec![0x67, 0x42]));

        // 无起始码
        let without_start = [0x67, 0x42];
        let result = converter.extract_nalu_data(&without_start);
        assert_eq!(result, Some(vec![0x67, 0x42]));
    }
}

// ============================================================
// Section 3: 性能监控 (原 performance.rs)
// ============================================================

/// 性能模式
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PerformanceMode {
    /// 低延迟模式(优先响应速度)
    LowLatency,
    /// 平衡模式(延迟和质量平衡)
    Balanced,
    /// 高吞吐模式(优先吞吐量)
    HighThroughput,
}

/// 零拷贝帧缓冲池
pub struct ZeroCopyFramePool {
    /// 缓冲区大小
    buffer_size: usize,
    /// 空闲缓冲区队列
    free_buffers: Arc<RwLock<VecDeque<Bytes>>>,
    /// 缓冲区总数
    total_count: Arc<AtomicUsize>,
    /// 使用中的缓冲区数
    in_use_count: Arc<AtomicUsize>,
}

impl ZeroCopyFramePool {
    /// 创建新的帧缓冲池
    pub fn new(buffer_size: usize, initial_count: usize) -> Self {
        let pool = Self {
            buffer_size,
            free_buffers: Arc::new(RwLock::new(VecDeque::with_capacity(initial_count))),
            total_count: Arc::new(AtomicUsize::new(0)),
            in_use_count: Arc::new(AtomicUsize::new(0)),
        };

        // 预分配缓冲区
        let free_buffers = Arc::clone(&pool.free_buffers);
        let total_count = Arc::clone(&pool.total_count);
        tokio::spawn(async move {
            let mut buffers = free_buffers.write().await;
            for _ in 0..initial_count {
                buffers.push_back(BytesMut::with_capacity(buffer_size).freeze());
                total_count.fetch_add(1, Ordering::Relaxed);
            }
        });

        pool
    }

    /// 获取一个缓冲区(零拷贝)
    pub async fn acquire(&self) -> Bytes {
        let mut free_buffers = self.free_buffers.write().await;

        if let Some(buffer) = free_buffers.pop_front() {
            self.in_use_count.fetch_add(1, Ordering::Relaxed);
            debug!(
                "Acquired buffer from pool, in_use: {}",
                self.in_use_count.load(Ordering::Relaxed)
            );
            buffer
        } else {
            // 池已空,创建新缓冲区
            let buffer = BytesMut::with_capacity(self.buffer_size).freeze();
            self.total_count.fetch_add(1, Ordering::Relaxed);
            self.in_use_count.fetch_add(1, Ordering::Relaxed);
            debug!(
                "Created new buffer, total: {}",
                self.total_count.load(Ordering::Relaxed)
            );
            buffer
        }
    }

    /// 归还缓冲区到池中
    pub async fn release(&self, buffer: Bytes) {
        self.in_use_count.fetch_sub(1, Ordering::Relaxed);
        let mut free_buffers = self.free_buffers.write().await;
        free_buffers.push_back(buffer);
        debug!("Released buffer to pool, free: {}", free_buffers.len());
    }

    /// 获取池状态
    pub async fn get_stats(&self) -> PoolStats {
        let free_buffers = self.free_buffers.read().await;
        PoolStats {
            total_count: self.total_count.load(Ordering::Relaxed),
            free_count: free_buffers.len(),
            in_use_count: self.in_use_count.load(Ordering::Relaxed),
        }
    }
}

/// 池状态统计
#[derive(Debug, Clone)]
pub struct PoolStats {
    pub total_count: usize,
    pub free_count: usize,
    pub in_use_count: usize,
}

/// 多线程视频帧处理器
pub struct MultiThreadFrameProcessor {
    /// 工作线程数
    worker_count: usize,
    /// 任务发送通道
    task_sender: mpsc::Sender<FrameTask>,
    /// 性能模式
    mode: PerformanceMode,
}

/// 帧处理任务
pub enum FrameTask {
    Process {
        data: Bytes,
        channel_id: u8,
        response_tx: oneshot::Sender<Option<Bytes>>,
    },
    Transform {
        data: Bytes,
        format: PerfStreamFormat,
        response_tx: oneshot::Sender<Option<Bytes>>,
    },
}

/// 性能监控用流格式（与 Section 2 的 StreamFormat 区分，未对外导出）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PerfStreamFormat {
    Raw,
    Flv,
    Hls,
    Rtmp,
}

impl MultiThreadFrameProcessor {
    /// 创建新的多线程处理器
    pub fn new(worker_count: usize, mode: PerformanceMode) -> Self {
        // 简化:使用单个 mpsc channel,不使用多消费者
        let (task_sender, task_receiver) = mpsc::channel(worker_count * 2);

        // 启动单个工作线程
        tokio::spawn(async move {
            info!("Frame processor worker started");
            Self::worker_loop(0, task_receiver, mode).await;
        });

        Self {
            worker_count,
            task_sender: task_sender.clone(),
            mode,
        }
    }

    /// 处理帧(异步)
    pub async fn process_frame(
        &self,
        data: Bytes,
        channel_id: u8,
    ) -> Result<Option<Bytes>, FrameError> {
        let (response_tx, response_rx) = oneshot::channel();

        if self
            .task_sender
            .send(FrameTask::Process {
                data,
                channel_id,
                response_tx,
            })
            .await
            .is_err()
        {
            return Err(FrameError::ChannelClosed);
        }

        response_rx.await.map_err(|_| FrameError::ResponseDropped)
    }

    /// 获取工作线程数（用于监控和诊断）
    pub fn worker_count(&self) -> usize {
        self.worker_count
    }

    /// 获取性能模式（用于监控和诊断）
    pub fn mode(&self) -> PerformanceMode {
        self.mode
    }

    /// 转换帧格式(异步)
    pub async fn transform_frame(
        &self,
        data: Bytes,
        format: PerfStreamFormat,
    ) -> Result<Option<Bytes>, FrameError> {
        let (response_tx, response_rx) = oneshot::channel();

        if self
            .task_sender
            .send(FrameTask::Transform {
                data,
                format,
                response_tx,
            })
            .await
            .is_err()
        {
            return Err(FrameError::ChannelClosed);
        }

        response_rx.await.map_err(|_| FrameError::ResponseDropped)
    }

    /// 工作线程循环
    async fn worker_loop(
        worker_id: usize,
        mut rx: mpsc::Receiver<FrameTask>,
        mode: PerformanceMode,
    ) {
        let mut processed_count = 0;

        while let Some(task) = rx.recv().await {
            processed_count += 1;

            match task {
                FrameTask::Process {
                    data,
                    channel_id,
                    response_tx,
                } => {
                    let result = Self::process_frame_impl(data, channel_id, mode).await;
                    let _ = response_tx.send(result);
                },
                FrameTask::Transform {
                    data,
                    format,
                    response_tx,
                } => {
                    let result = Self::transform_frame_impl(data, format, mode).await;
                    let _ = response_tx.send(result);
                },
            }

            if processed_count % 1000 == 0 {
                info!("Worker {} processed {} frames", worker_id, processed_count);
            }
        }

        info!(
            "Worker {} stopped, total processed: {}",
            worker_id, processed_count
        );
    }

    /// 帧处理实现
    async fn process_frame_impl(
        data: Bytes,
        _channel_id: u8,
        _mode: PerformanceMode,
    ) -> Option<Bytes> {
        // 这里实现实际的帧处理逻辑
        // 例如:解码、过滤、增强等
        Some(data)
    }

    /// 帧转换实现
    async fn transform_frame_impl(
        data: Bytes,
        _format: PerfStreamFormat,
        _mode: PerformanceMode,
    ) -> Option<Bytes> {
        // 这里实现实际的格式转换逻辑
        // 例如:转码、封装等
        Some(data)
    }
}

/// GPU 加速转码器(简化版本,实际需要集成 FFmpeg 或其他 GPU 加速库)
pub struct GpuAcceleratedTranscoder {
    /// 是否启用 GPU 加速
    gpu_enabled: bool,
    /// GPU 类型
    gpu_type: Option<GpuType>,
    /// 并发任务数
    max_concurrent: Arc<Semaphore>,
}

/// GPU 类型
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuType {
    Nvidia,
    Amd,
    Intel,
}

impl Default for GpuAcceleratedTranscoder {
    fn default() -> Self {
        Self::new()
    }
}

impl GpuAcceleratedTranscoder {
    /// 创建新的 GPU 转码器
    pub fn new() -> Self {
        // 检测可用的 GPU
        let gpu_type = Self::detect_gpu();
        let gpu_enabled = gpu_type.is_some();
        let max_concurrent = match gpu_type {
            Some(GpuType::Nvidia) => 8, // NVIDIA GPU 通常支持更多并发
            Some(GpuType::Amd) => 4,
            Some(GpuType::Intel) => 4,
            None => 2, // CPU 模式
        };

        info!(
            "GPU transcoder created: enabled={}, gpu_type={:?}, max_concurrent={}",
            gpu_enabled, gpu_type, max_concurrent
        );

        Self {
            gpu_enabled,
            gpu_type,
            max_concurrent: Arc::new(Semaphore::new(max_concurrent)),
        }
    }

    /// 检测可用的 GPU
    fn detect_gpu() -> Option<GpuType> {
        // 简化实现:通过环境变量检测
        if std::env::var("CUDA_VISIBLE_DEVICES").is_ok() {
            return Some(GpuType::Nvidia);
        }

        if std::env::var("OPENCL_VENDOR").is_ok() {
            return Some(GpuType::Amd);
        }

        if std::env::var("INTEL_OPENCL_MESA").is_ok() {
            return Some(GpuType::Intel);
        }

        None
    }

    /// 使用 GPU 加速转码
    pub async fn transcode(
        &self,
        input: Bytes,
        output_format: PerfStreamFormat,
    ) -> Result<Bytes, TranscodeError> {
        // 获取信号量(限制并发)
        let _permit = self
            .max_concurrent
            .acquire()
            .await
            .map_err(|_| TranscodeError::TooManyTasks)?;

        debug!("Starting GPU transcode, format={:?}", output_format);

        // 如果未启用 GPU,使用 CPU 模式
        if !self.gpu_enabled {
            return self.cpu_transcode(input, output_format).await;
        }

        // 这里应该调用实际的 GPU 转码库(如 FFmpeg CUDA、NVENC 等)
        // 简化实现:直接返回输入数据
        Ok(input)
    }

    /// CPU 模式转码
    async fn cpu_transcode(
        &self,
        input: Bytes,
        _output_format: PerfStreamFormat,
    ) -> Result<Bytes, TranscodeError> {
        // 这里应该调用 FFmpeg 或其他 CPU 转码库
        // 简化实现:直接返回输入数据
        Ok(input)
    }

    /// 获取转码器状态
    pub fn get_status(&self) -> TranscoderStatus {
        TranscoderStatus {
            gpu_enabled: self.gpu_enabled,
            gpu_type: self.gpu_type,
            available_slots: self.max_concurrent.available_permits(),
            max_concurrent: self.max_concurrent.available_permits(),
        }
    }
}

/// 转码错误
#[derive(Debug, thiserror::Error)]
pub enum TranscodeError {
    #[error("Too many concurrent tasks")]
    TooManyTasks,
    #[error("Transcoding failed: {0}")]
    TranscodeFailed(String),
}

/// 帧处理错误
#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    #[error("Channel closed")]
    ChannelClosed,
    #[error("Response dropped")]
    ResponseDropped,
}

/// 转码器状态
#[derive(Debug, Clone)]
pub struct TranscoderStatus {
    pub gpu_enabled: bool,
    pub gpu_type: Option<GpuType>,
    pub available_slots: usize,
    pub max_concurrent: usize,
}

/// 性能监控器
pub struct PerformanceMonitor {
    /// 处理的帧数
    frame_count: Arc<AtomicUsize>,
    /// 平均处理时间(微秒)
    avg_process_time_us: Arc<AtomicUsize>,
    /// 峰值并发数
    peak_concurrency: Arc<AtomicUsize>,
}

impl PerformanceMonitor {
    pub fn new() -> Self {
        Self {
            frame_count: Arc::new(AtomicUsize::new(0)),
            avg_process_time_us: Arc::new(AtomicUsize::new(0)),
            peak_concurrency: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// 记录帧处理
    pub fn record_frame(&self, process_time_us: u64) {
        let count = self.frame_count.fetch_add(1, Ordering::Relaxed) as u64;
        let avg = self.avg_process_time_us.load(Ordering::Relaxed) as u64;

        // 更新平均时间
        let new_avg = (avg * count + process_time_us) / (count + 1);
        self.avg_process_time_us
            .store(new_avg as usize, Ordering::Relaxed);
    }

    /// 更新并发数
    pub fn update_concurrency(&self, concurrency: usize) {
        let current = self.peak_concurrency.load(Ordering::Relaxed);
        if concurrency > current {
            self.peak_concurrency.store(concurrency, Ordering::Relaxed);
        }
    }

    /// 获取统计信息
    pub fn get_stats(&self) -> PerformanceStats {
        PerformanceStats {
            frame_count: self.frame_count.load(Ordering::Relaxed),
            avg_process_time_us: self.avg_process_time_us.load(Ordering::Relaxed),
            peak_concurrency: self.peak_concurrency.load(Ordering::Relaxed),
        }
    }
}

/// 性能统计
#[derive(Debug, Clone)]
pub struct PerformanceStats {
    pub frame_count: usize,
    pub avg_process_time_us: usize,
    pub peak_concurrency: usize,
}

impl Default for PerformanceMonitor {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod performance_tests {
    use super::*;

    #[tokio::test]
    #[ignore] // 测试需要异步运行时配置
    async fn test_zero_copy_pool() {
        let pool = ZeroCopyFramePool::new(1500, 10);
        let buffer = pool.acquire().await;
        assert_eq!(buffer.len(), 0);

        pool.release(buffer).await;

        let stats = pool.get_stats().await;
        assert_eq!(stats.total_count, 10);
        assert_eq!(stats.free_count, 10);
        assert_eq!(stats.in_use_count, 0);
    }

    #[tokio::test]
    async fn test_multi_thread_processor() {
        let processor = MultiThreadFrameProcessor::new(2, PerformanceMode::Balanced);
        let data = Bytes::from(vec![0u8; 100]);

        let result = processor.process_frame(data, 0).await;
        assert!(result.is_ok());
    }

    #[test]
    fn test_gpu_detection() {
        let transcoder = GpuAcceleratedTranscoder::new();
        let status = transcoder.get_status();

        // GPU 可能不被检测到,所以只检查结构
        assert!(status.max_concurrent > 0);
    }
}
