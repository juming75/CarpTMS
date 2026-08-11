//! / 视频流转换器基础接口和通用类型

use crate::video::{AudioCodec, StreamType, VideoCodec, VideoFrame};
use async_trait::async_trait;
use bytes::{Bytes, BytesMut};
use std::sync::Arc;
use tokio::sync::mpsc;

/// 流转换器配置
#[derive(Debug, Clone)]
pub struct TranscodeConfig {
    /// 视频编解码格式
    pub video_codec: VideoCodec,
    /// 音频编解码格式
    pub audio_codec: Option<AudioCodec>,
    /// 视频比特率 (kbps)
    pub video_bitrate: u32,
    /// 音频比特率 (kbps)
    pub audio_bitrate: u32,
    /// 帧率 (fps)
    pub framerate: f32,
    /// 分辨率 (宽, 高)
    pub resolution: (u16, u16),
    /// 是否启用硬件加速
    pub hardware_acceleration: bool,
    /// GOP 大小(关键帧间隔)
    pub gop_size: u32,
    /// HLS TS 分段时长(秒)
    pub hls_segment_duration: u32,
    /// HLS 分段数量
    pub hls_segment_count: u32,
}

impl Default for TranscodeConfig {
    fn default() -> Self {
        Self {
            video_codec: VideoCodec::H264,
            audio_codec: Some(AudioCodec::Aac),
            video_bitrate: 2000, // 2Mbps
            audio_bitrate: 128,  // 128kbps
            framerate: 25.0,
            resolution: (1920, 1080),
            hardware_acceleration: false,
            gop_size: 30, // 每秒1个关键帧
            hls_segment_duration: 5,
            hls_segment_count: 10,
        }
    }
}

/// 流输出数据
#[derive(Debug, Clone)]
pub struct StreamOutput {
    /// 输出类型
    pub output_type: StreamType,
    /// 数据块(零拷贝)
    pub data: Bytes,
    /// 时间戳
    pub timestamp: u64,
    /// 是否为关键帧
    pub is_key_frame: bool,
    /// 分片索引(HLS用)
    pub segment_index: Option<u32>,
    /// 总分片数(HLS用)
    pub total_segments: Option<u32>,
}

impl StreamOutput {
    /// 创建新的输出数据
    pub fn new(output_type: StreamType, data: Vec<u8>, timestamp: u64, is_key_frame: bool) -> Self {
        Self {
            output_type,
            data: Bytes::from(data),
            timestamp,
            is_key_frame,
            segment_index: None,
            total_segments: None,
        }
    }

    /// 使用零拷贝 Bytes 创建输出数据
    pub fn from_bytes(
        output_type: StreamType,
        data: Bytes,
        timestamp: u64,
        is_key_frame: bool,
    ) -> Self {
        Self {
            output_type,
            data,
            timestamp,
            is_key_frame,
            segment_index: None,
            total_segments: None,
        }
    }

    /// 设置分片信息(HLS用)
    pub fn with_segments(mut self, index: u32, total: u32) -> Self {
        self.segment_index = Some(index);
        self.total_segments = Some(total);
        self
    }
}

/// 流转换器 trait
#[async_trait]
pub trait StreamTranscoder: Send + Sync {
    /// 获取转换器名称
    fn name(&self) -> &'static str;

    /// 获取输出流类型
    fn output_type(&self) -> StreamType;

    /// 获取转换器配置
    fn config(&self) -> &TranscodeConfig;

    /// 设置转换器配置
    async fn set_config(&self, config: TranscodeConfig);

    /// 批量帧处理管线（v3.0: 替代 process_frame() 单帧模式）
    ///
    /// 消费 frame_rx 接收器，内部编排完整协议初始化 + 逐帧编码，
    /// 输出通过 get_output_channel() 返回的通道发送给下游。
    async fn process_frames(&self, frame_rx: mpsc::Receiver<VideoFrame>);

    /// 获取流输出通道
    async fn get_output_channel(&self) -> Option<mpsc::Receiver<StreamOutput>>;

    /// 启动转换器
    async fn start(&self) -> Result<(), TranscodeError>;

    /// 停止转换器
    async fn stop(&self) -> Result<(), TranscodeError>;

    /// 获取转换器状态
    async fn status(&self) -> TranscoderStatus;
}

/// 转换器状态
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranscoderStatus {
    /// 未启动
    Idle,
    /// 运行中
    Running,
    /// 暂停
    Paused,
    /// 错误
    Error,
}

/// 转换错误
#[derive(Debug, thiserror::Error)]
pub enum TranscodeError {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Unsupported codec: {0:?}")]
    UnsupportedCodec(VideoCodec),

    #[error("Invalid frame data")]
    InvalidFrameData,

    #[error("Transcoder not initialized")]
    NotInitialized,

    #[error("Transcoder already running")]
    AlreadyRunning,

    #[error("Internal error: {0}")]
    Internal(String),
}

/// 帧缓冲区池（v3.0: BytesMut 可写缓冲，支持转码器零重分配编码流）
///
/// **池策略：**
///   - `acquire()`: 弹出预分配 `BytesMut::with_capacity(buffer_size)`，长度归零可自由写入
///   - `release()`: 清空并归还，保留容量供下次复用
///   - 池耗尽时回退到 `BytesMut::with_capacity()` 新分配
pub struct FrameBufferPool {
    /// 缓冲区池（可写 BytesMut）
    pool: Arc<tokio::sync::RwLock<Vec<BytesMut>>>,
    /// 最大池容量（缓冲区个数）
    max_size: usize,
    /// 每个缓冲区预分配容量（字节数）
    buffer_size: usize,
}

impl FrameBufferPool {
    /// 创建新的缓冲区池
    pub fn new(buffer_size: usize, pool_size: usize) -> Self {
        let mut pool = Vec::with_capacity(pool_size);
        for _ in 0..pool_size {
            pool.push(BytesMut::with_capacity(buffer_size));
        }

        Self {
            pool: Arc::new(tokio::sync::RwLock::new(pool)),
            max_size: pool_size,
            buffer_size,
        }
    }

    /// 从池中获取可写缓冲区（长度=0，容量≥buffer_size）
    ///
    /// 优先从池中弹出已有缓冲区，池空时回退到新分配。
    pub async fn acquire(&self) -> Option<BytesMut> {
        let mut pool = self.pool.write().await;
        pool.pop()
            .or_else(|| Some(BytesMut::with_capacity(self.buffer_size)))
    }

    /// 归还缓冲区到池中（清空内容，保留预分配容量）
    pub async fn release(&self, mut buffer: BytesMut) {
        let mut pool = self.pool.write().await;
        if pool.len() < self.max_size {
            buffer.clear();
            pool.push(buffer);
        }
        // 池已满则丢弃（buffer 超出作用域后自动释放内存）
    }

    /// 获取池状态（可用数量, 最大容量）
    pub async fn status(&self) -> (usize, usize) {
        let pool = self.pool.read().await;
        (pool.len(), self.max_size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_transcode_config_default() {
        let config = TranscodeConfig::default();
        assert_eq!(config.video_codec, VideoCodec::H264);
        assert_eq!(config.video_bitrate, 2000);
        assert_eq!(config.framerate, 25.0);
    }

    #[test]
    fn test_stream_output_creation() {
        let data = vec![1, 2, 3, 4, 5];
        let output = StreamOutput::new(StreamType::HttpFlv, data, 1000, true);

        assert_eq!(output.output_type, StreamType::HttpFlv);
        assert_eq!(output.timestamp, 1000);
        assert!(output.is_key_frame);
        assert!(output.data.len() == 5);
    }

    #[tokio::test]
    async fn test_frame_buffer_pool() {
        let pool = FrameBufferPool::new(1024, 10);

        // 池创建时预分配全部缓冲区
        let (available, max) = pool.status().await;
        assert_eq!(available, 10);
        assert_eq!(max, 10);

        // 获取缓冲区（长度=0，容量≥1024）
        let buffer = pool.acquire().await;
        assert!(buffer.is_some());
        let buf = buffer.unwrap();
        assert_eq!(buf.len(), 0);
        assert!(buf.capacity() >= 1024);
        let (available, _) = pool.status().await;
        assert_eq!(available, 9);

        // 归还缓冲区后回到预分配水位
        pool.release(buf).await;
        let (available, _) = pool.status().await;
        assert_eq!(available, 10);
    }
}
