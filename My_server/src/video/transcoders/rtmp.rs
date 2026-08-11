//! RTMP (Real-Time Messaging Protocol) 视频流转换器
// 将 RTP/JT1078 流转换为 RTMP 格式

use bytes::{BufMut, Bytes, BytesMut};

/// 扩展 BytesMut 的 trait
trait BytesMutExt {
    fn put_u24_be(&mut self, val: u32);
}

impl BytesMutExt for BytesMut {
    fn put_u24_be(&mut self, val: u32) {
        self.put_u8(((val >> 16) & 0xFF) as u8);
        self.put_u8(((val >> 8) & 0xFF) as u8);
        self.put_u8((val & 0xFF) as u8);
    }
}

use crate::video::transcoders::{
    mod_base::{FrameBufferPool, TranscodeError, TranscoderStatus},
    StreamOutput, StreamTranscoder, TranscodeConfig,
};
use crate::video::{StreamType, VideoFrame, VideoFrameType};
use async_trait::async_trait;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, Mutex, RwLock};
use tokio::task::JoinHandle;
use tracing::{debug, error, info};

/// RTMP 消息类型（RFC 1945 / Adobe RTMP 规范）
/// 当前活跃: Audio(8), Video(9), SetChunkSize(1), UserControl(4), Acknowledgement(3)
/// 预留: Abort(2), WindowAckSize(5), SetPeerBandwidth(6), DataAMF3(18), SharedObject(19), Command(20)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
#[allow(dead_code)]
enum RtmpMessageType {
    SetChunkSize = 1,
    Abort = 2,
    Acknowledgement = 3,
    UserControl = 4,
    WindowAckSize = 5,
    SetPeerBandwidth = 6,
    Audio = 8,
    Video = 9,
    DataAMF3 = 18,
    SharedObject = 19,
    Command = 20,
}

/// RTMP 头类型（Type0/Type1 已激活，Type2 协议预留用于低延迟推流优化，Type3 用于帧内续块优化）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum RtmpHeaderType {
    Type0 = 0, // 11 字节头（首帧）
    Type1 = 1, // 7 字节头（后续帧，复用 stream_id）
    #[allow(dead_code)]
    Type2 = 2, // 3 字节头（timestamp delta 变化，msg_len/msg_type 不变，协议预留）
    Type3 = 3, // 1 字节头（帧内续块，仅 fmt+cs_id）
}

/// RTMP 块头
struct RtmpChunkHeader {
    /// 块流 ID
    pub cs_id: u32,
    /// 时间戳
    pub timestamp: u32,
    /// 消息长度
    pub msg_len: u32,
    /// 消息类型
    pub msg_type: RtmpMessageType,
    /// 流 ID
    pub stream_id: u32,
}

impl RtmpChunkHeader {
    /// 编码块头
    pub fn encode(&self, header_type: RtmpHeaderType) -> Vec<u8> {
        let mut buf = BytesMut::new();

        match header_type {
            RtmpHeaderType::Type0 => {
                // 格式: [fmt(2bits) cs_id(6bits)][timestamp(3bytes)][msg_len(3bytes)][msg_type(1byte)][stream_id(4bytes)]
                let fmt_cs_id = (self.cs_id & 0x3F) as u8;
                buf.put_u8(fmt_cs_id);

                buf.put_u24_be(self.timestamp);
                buf.put_u24_be(self.msg_len);
                buf.put_u8(self.msg_type as u8);
                buf.put_u32_le(self.stream_id);
            },
            RtmpHeaderType::Type1 => {
                // 格式: [fmt(2bits) cs_id(6bits)][timestamp_delta(3bytes)][msg_len(3bytes)][msg_type(1byte)]
                let fmt_cs_id = (1 << 6) | ((self.cs_id & 0x3F) as u8);
                buf.put_u8(fmt_cs_id);

                buf.put_u24_be(self.timestamp);
                buf.put_u24_be(self.msg_len);
                buf.put_u8(self.msg_type as u8);
            },
            RtmpHeaderType::Type2 => {
                // 格式: [fmt(2bits) cs_id(6bits)][timestamp_delta(3bytes)]
                let fmt_cs_id = (2 << 6) | ((self.cs_id & 0x3F) as u8);
                buf.put_u8(fmt_cs_id);

                buf.put_u24_be(self.timestamp);
            },
            RtmpHeaderType::Type3 => {
                // 格式: [fmt(2bits) cs_id(6bits)]
                let fmt_cs_id = (3 << 6) | ((self.cs_id & 0x3F) as u8);
                buf.put_u8(fmt_cs_id);
            },
        }

        buf.to_vec()
    }
}

/// RTMP 转换器配置
#[derive(Debug, Clone)]
pub struct RtmpConfig {
    /// RTMP 端口
    pub port: u16,
    /// 应用名称
    pub app: String,
    /// 流名称
    pub stream_name: String,
    /// 是否为推流模式
    pub is_push_mode: bool,
}

impl Default for RtmpConfig {
    fn default() -> Self {
        Self {
            port: 1935,
            app: "live".to_string(),
            stream_name: "stream".to_string(),
            is_push_mode: false,
        }
    }
}

/// RTMP 转换器
pub struct RtmpTranscoder {
    /// 转换器配置
    config: Arc<RwLock<TranscodeConfig>>,
    /// RTMP 配置
    rtmp_config: Arc<RwLock<RtmpConfig>>,
    /// 输出通道
    output_tx: Arc<Mutex<Option<mpsc::Sender<StreamOutput>>>>,
    /// 运行状态
    status: Arc<RwLock<TranscoderStatus>>,
    /// 任务句柄
    task_handle: Arc<Mutex<Option<JoinHandle<()>>>>,
    /// 缓冲区池（v3.0: 已接入 convert_frame_to_rtmp() 块封装零重分配编码流）
    buffer_pool: Arc<FrameBufferPool>,
    /// 时间戳计数器
    timestamp_counter: Arc<Mutex<u32>>,
    /// 块大小
    chunk_size: Arc<Mutex<u32>>,
    /// 首个块是否已发送（Type0→Type1 切换跟踪）
    first_chunk_sent: Arc<Mutex<bool>>,
}

impl RtmpTranscoder {
    /// 创建新的 RTMP 转换器
    pub fn new(config: TranscodeConfig, rtmp_config: RtmpConfig) -> Self {
        Self {
            config: Arc::new(RwLock::new(config)),
            rtmp_config: Arc::new(RwLock::new(rtmp_config)),
            output_tx: Arc::new(Mutex::new(None)),
            status: Arc::new(RwLock::new(TranscoderStatus::Idle)),
            task_handle: Arc::new(Mutex::new(None)),
            buffer_pool: Arc::new(FrameBufferPool::new(1024 * 1024, 20)), // 1MB 缓冲区
            timestamp_counter: Arc::new(Mutex::new(0)),
            chunk_size: Arc::new(Mutex::new(4096)), // 默认 4KB 块
            first_chunk_sent: Arc::new(Mutex::new(false)),
        }
    }

    /// 设置块大小
    pub async fn set_chunk_size(&self, size: u32) {
        let mut cs = self.chunk_size.lock().await;
        *cs = size;
    }

    /// 将视频帧转换为 RTMP 消息（v3.0: 智能块头 + buffer_pool 零重分配编码流）
    ///
    /// **块头策略：**
    ///   - 首个帧的第一块 → Type0 (12B, 含 stream_id)
    ///   - 后续帧的第一块 → Type1 (8B, 复用 stream_id)
    ///   - 帧内续块（同消息分割） → Type3 (1B, 仅 fmt+cs_id)  ← 节省 7B/续块
    async fn convert_frame_to_rtmp(&self, frame: VideoFrame) -> Result<Vec<u8>, TranscodeError> {
        let msg_type = match frame.frame_type {
            VideoFrameType::AudioFrame => RtmpMessageType::Audio,
            _ => RtmpMessageType::Video,
        };

        let mut timestamp = self.timestamp_counter.lock().await;
        let ts = *timestamp;
        *timestamp = timestamp.wrapping_add(40); // 40ms
        drop(timestamp);

        // 首帧/随帧 块头策略
        let mut first = self.first_chunk_sent.lock().await;
        let msg_header_type = if *first {
            RtmpHeaderType::Type1
        } else {
            *first = true;
            RtmpHeaderType::Type0
        };
        drop(first);

        // 创建 RTMP 头
        let header = RtmpChunkHeader {
            cs_id: 4, // 视频流 ID
            timestamp: ts,
            msg_len: frame.data.len() as u32,
            msg_type,
            stream_id: 1,
        };

        let chunk_header = header.encode(msg_header_type);
        let continuation_header = header.encode(RtmpHeaderType::Type3);

        // ===== v3.0: 从 buffer_pool 获取预分配缓冲区 =====
        let chunk_size = *self.chunk_size.lock().await;
        let estimated_capacity = chunk_header.len()
            + frame.data.len()
            + (frame.data.len() / chunk_size as usize + 1) * continuation_header.len();
        let mut rtmp_data = self
            .buffer_pool
            .acquire()
            .await
            .unwrap_or_else(|| BytesMut::with_capacity(estimated_capacity));

        for (i, chunk) in frame.data.chunks(chunk_size as usize).enumerate() {
            if i == 0 {
                rtmp_data.extend_from_slice(&chunk_header);
            } else {
                rtmp_data.extend_from_slice(&continuation_header);
            }
            rtmp_data.extend_from_slice(chunk);
        }

        let result = rtmp_data.to_vec();
        self.buffer_pool.release(rtmp_data).await;

        Ok(result)
    }

    /// 启动 RTMP 服务器(简化版)
    ///
    /// # P0 修复
    /// 使用内部 shutdown flag 控制 accept 循环退出。
    async fn start_rtmp_server(&self) -> Result<(), TranscodeError> {
        let rtmp_config = self.rtmp_config.read().await;
        let addr = format!("0.0.0.0:{}", rtmp_config.port);

        let listener = TcpListener::bind(&addr).await.map_err(TranscodeError::Io)?;

        info!("RTMP server listening on {}", addr);

        let status = self.status.clone();
        tokio::spawn(async move {
            loop {
                // P0 修复: 通过 status 检查是否需要退出
                if *status.read().await == TranscoderStatus::Idle {
                    break;
                }

                match listener.accept().await {
                    Ok((socket, addr)) => {
                        debug!("RTMP connection from {}", addr);
                        tokio::spawn(async move {
                            if let Err(e) = perform_rtmp_handshake(socket).await {
                                error!("RTMP handshake failed for {}: {}", addr, e);
                            }
                        });
                    },
                    Err(e) => {
                        if *status.read().await == TranscoderStatus::Idle {
                            break;
                        }
                        error!("RTMP accept error: {}", e);
                        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    },
                }
            }
            info!("RTMP server accept loop stopped");
        });

        Ok(())
    }

    /// 批量帧处理管线（v3.0: 替代 process_frame() 单帧模式）
    ///
    /// 自动管理 RTMP 块封装（Type0 首帧含 stream_id → Type1 后续帧复用）
    /// 输出通过 `self.output_tx` 发送给下游
    async fn process_frames_impl(&self, mut frame_rx: mpsc::Receiver<VideoFrame>) {
        info!("RTMP transcoder frame processor started");

        while let Some(frame) = frame_rx.recv().await {
            let status = *self.status.read().await;
            if status == TranscoderStatus::Idle || status == TranscoderStatus::Error {
                break;
            }

            match self.convert_frame_to_rtmp(frame.clone()).await {
                Ok(rtmp_data) => {
                    let output = StreamOutput::from_bytes(
                        StreamType::Rtmp,
                        Bytes::from(rtmp_data),
                        frame.timestamp,
                        frame.frame_type == VideoFrameType::IFrame,
                    );

                    // 先获取发送器，然后释放锁
                    let tx = self.output_tx.lock().await.clone();
                    if let Some(tx) = tx {
                        if let Err(e) = tx.send(output).await {
                            error!("Failed to send RTMP output: {}", e);
                        }
                    }
                },
                Err(e) => {
                    error!("Failed to convert frame to RTMP: {}", e);
                },
            }
        }

        info!("RTMP transcoder frame processor stopped");
    }
}

#[async_trait]
impl StreamTranscoder for RtmpTranscoder {
    fn name(&self) -> &'static str {
        "RTMP"
    }

    fn output_type(&self) -> StreamType {
        StreamType::Rtmp
    }

    fn config(&self) -> &TranscodeConfig {
        use std::sync::OnceLock;
        static DEFAULT_CONFIG: OnceLock<TranscodeConfig> = OnceLock::new();
        DEFAULT_CONFIG.get_or_init(TranscodeConfig::default)
    }

    async fn set_config(&self, config: TranscodeConfig) {
        let mut cfg = self.config.write().await;
        *cfg = config;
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

        // 启动 RTMP 服务器
        self.start_rtmp_server().await?;

        info!("RTMP transcoder started");
        Ok(())
    }

    async fn stop(&self) -> Result<(), TranscodeError> {
        *self.status.write().await = TranscoderStatus::Idle;

        let mut handle = self.task_handle.lock().await;
        if let Some(h) = handle.take() {
            h.abort();
        }

        info!("RTMP transcoder stopped");
        Ok(())
    }

    async fn status(&self) -> TranscoderStatus {
        *self.status.read().await
    }
}

async fn perform_rtmp_handshake(mut socket: tokio::net::TcpStream) -> Result<(), String> {
    // RTMP Handshake: C0/S0 -> C1/S1 -> C2/S2
    // C0/S0: 1 byte version (0x03)
    // C1/S1: 4 bytes timestamp + 4 bytes zero + 1528 bytes random
    // C2/S2: echo of C1/S1

    // Step 1: Read C0 (1 byte, must be 0x03)
    let mut c0 = [0u8; 1];
    socket
        .read_exact(&mut c0)
        .await
        .map_err(|e| format!("read C0: {}", e))?;
    if c0[0] != 0x03 {
        return Err(format!("invalid RTMP version: {}", c0[0]));
    }
    debug!("RTMP handshake: received C0 (version=3)");

    // Step 2: Read C1 (1536 bytes: 4 timestamp + 4 zero + 1528 random)
    let mut c1 = [0u8; 1536];
    socket
        .read_exact(&mut c1)
        .await
        .map_err(|e| format!("read C1: {}", e))?;
    debug!("RTMP handshake: received C1 (1536 bytes)");

    // Step 3: Send S0 + S1 + S2
    // S0: version byte
    let s0 = [0x03u8];

    // S1: 4 bytes timestamp + 4 bytes zero + 1528 bytes random
    let mut s1 = [0u8; 1536];
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let ts = now.as_secs() as u32;
    s1[0..4].copy_from_slice(&ts.to_be_bytes());
    // bytes 4..8 are zero (already zero)
    // bytes 8..1536: fill with pseudo-random data
    for (i, byte) in s1[8..].iter_mut().enumerate() {
        *byte = ((i as u64).wrapping_mul(6364136223846793005) >> 24) as u8;
    }

    // S2: echo back C1 exactly
    let s2 = c1;

    // Write S0 + S1 + S2 together
    let mut response = Vec::with_capacity(1 + 1536 + 1536);
    response.push(s0[0]);
    response.extend_from_slice(&s1);
    response.extend_from_slice(&s2);
    socket
        .write_all(&response)
        .await
        .map_err(|e| format!("write S0+S1+S2: {}", e))?;
    debug!("RTMP handshake: sent S0+S1+S2 ({} bytes)", response.len());

    // Step 4: Read C2 (1536 bytes, should echo S1)
    let mut c2 = [0u8; 1536];
    socket
        .read_exact(&mut c2)
        .await
        .map_err(|e| format!("read C2: {}", e))?;
    debug!("RTMP handshake: received C2 (1536 bytes)");

    // Verify C2 timestamp matches S1 (first 4 bytes)
    let c2_ts = u32::from_be_bytes([c2[0], c2[1], c2[2], c2[3]]);
    if c2_ts != ts {
        debug!(
            "RTMP handshake: C2 timestamp mismatch (expected {}, got {}), continuing",
            ts, c2_ts
        );
    }

    info!("RTMP handshake completed successfully");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_rtmp_chunk_header() {
        let header = RtmpChunkHeader {
            cs_id: 4,
            timestamp: 1000,
            msg_len: 500,
            msg_type: RtmpMessageType::Video,
            stream_id: 1,
        };

        let encoded = header.encode(RtmpHeaderType::Type1);
        assert!(!encoded.is_empty());
    }

    #[tokio::test]
    async fn test_rtmp_transcoder_creation() {
        let config = TranscodeConfig::default();
        let rtmp_config = RtmpConfig::default();
        let transcoder = RtmpTranscoder::new(config, rtmp_config);

        assert_eq!(transcoder.name(), "RTMP");
        assert_eq!(transcoder.output_type(), StreamType::Rtmp);
    }

    #[test]
    fn test_rtmp_config_default() {
        let config = RtmpConfig::default();
        assert_eq!(config.port, 1935);
        assert_eq!(config.app, "live");
    }
}
