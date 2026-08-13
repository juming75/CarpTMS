//! / 视频流管理和转发服务
//!
//! # 架构设计（参考《全栈Rust车载视频网关架构设计指南》）
//!
//! ## 核心模块分层
//! - **接入层**: tcp_codec (tokio_util::codec零拷贝) + udp_reassembly (分片重组)
//! - **媒体核心层**: media_hub (统一路由+GOP缓存+broadcast分发)
//! - **分发层**: ws_handler, flv_server, hls_server
//! - **优化层**: gcc (GCC拥塞控制+自适应码率+丢帧), performance (零拷贝帧池)
//!

#![allow(deprecated)]
//! # 快速开始
//! ```ignore
//! use crate::video::media_hub::MediaHub;
//!
//! // 创建MediaHub（核心路由器）
//! let hub = MediaHub::with_default_config();
//!
//! // 接收JT1078帧并路由到订阅者
//! let packet = AvPacket::from_jt1078(device_id, channel, data, data_type, seq);
//! hub.handle_packet(packet).await?;
//!
//! // 客户端订阅流（自动获取GOP缓存加速首屏）
//! let (mut rx, gop) = hub.subscribe("device_ch1").await?;
//! ```

pub mod config;
pub mod distributors;
pub mod errors;
pub mod gb28181_ps;
pub mod gb28181_stream;
/// [Phase 1.2] GB28181 PTZ 云台控制（A5 指令码 + MANSCDP）
pub mod gb28181_ptz;
/// [Phase 1.2] GB28181 设备目录查询/订阅/层级目录
pub mod gb28181_catalog;
/// [Phase 1.2] GB28181 历史录像回放（Play/Pause/FastForward/Seek）
pub mod gb28181_playback;
/// [Phase 1.2] GB28181 语音广播/对讲
pub mod gb28181_voice;
pub mod gcc;
/// 🔑 H.264 NALU 工具模块 — 全链路码流感知
/// (终端 H.264 NALU → JT1078 帧 → VideoStreamManager → GOP 缓存 → WebSocket 透传 → 前端播放器)
pub mod h264_nalu;
/// 🔑 P1: H.265/HEVC NALU 工具模块 — 全链路 H.265 码流感知
/// (终端 H.265 NALU → JT1078 帧 → VideoStreamManager → GOP 缓存 → WebSocket 透传 → 前端播放器)
pub mod h265_nalu;
/// 🔑 P1: AV1 OBU 工具模块 — 全链路 AV1 码流感知
/// (终端 AV1 OBU → JT1078 帧 → VideoStreamManager → GOP 缓存 → WebSocket 透传 → 前端播放器)
pub mod av1_obu;
/// JT1078 视频协议完整实现（流处理/命令API/设备管理/服务器）
pub mod jt1078;
/// 🔥 NEW: 媒体核心路由层（基于架构指南第3章）
pub mod media_hub;
/// 🔥 NEW: Prometheus 监控指标（28个核心指标覆盖全链路）
pub mod metrics;
pub mod recording;
pub mod rtp;
/// [P0.2] SRTP 安全模块（RFC 3711 + SM4 国密扩展：密钥推导 / RTP 载荷加密 / SDES 协商）
pub mod rtcp;
pub mod srtp;
pub mod security;
pub mod service;
pub mod sip_server;
pub mod stream_auth;
/// 🔥 NEW: 统一流标识符类型（消除分散的 format!("{}_ch{}", ...)）
pub mod stream_id;
/// [PERF] 流指标追踪器（从 VideoStreamManager 拆分的质量监控+帧率统计组件）
pub mod stream_metrics;
pub mod stream_monitor;
/// Phase 3.3: 视频流质量优化模块（合并自 stream_optimizer + stream_converter + performance）
pub mod stream_quality;
/// 🔥 NEW: TCP零拷贝Codec（基于架构指南2.1节）
pub mod tcp_codec;
pub mod timeout;
// ==================== Phase 3 高级扩展模块 ====================
/// Phase 3.3: 压测框架 + 多核UDP服务器（合并自 benchmark + multi_core）
pub mod bench;
/// 🔥 P0: 视频链路健康监控（零帧检测 + 低帧率告警）
pub mod health_monitor;
/// 🔑 P1: 终端指纹库 — 自动识别厂商/型号，加速新终端适配
pub mod terminal_fingerprint;
pub mod transcoders;
pub mod udp_reassembly;
/// 🔑 NEW: UDP分片重组（基于架构指南2.2节）
pub mod video_cache;
pub mod video_encryption;
pub mod video_manager;
/// 🔥 NEW: WebRTC 适配层 (RTP FU-A + SRTP + spawn_blocking)
pub mod webrtc_adapter;
/// 🔥 NEW: WebRTC SDP/ICE 信令层 (§5: Offer/Answer/Candidate + JT808联动)
pub mod webrtc_signaling;
pub mod ws_handler;

pub use config::{Gb28181Config, Jt1078Config, ServerConfig, StreamConfig, VideoConfig};
pub use errors::{ErrorSeverity, ServiceError};
pub use gcc::{
    create_bitrate_controller, AdaptiveBitrateController, AdaptiveBitrateStats,
    BitrateAdjustmentEvent, BitrateConfig, NetworkMeasurement, NetworkQuality,
};
// Phase 3.3: 视频流分发服务器合并导出（原 flv_server + hls_server + rtmp_server + tcp_stream_server）
pub use distributors::{
    configure_flv_routes, configure_hls_routes, configure_rtmp_routes, configure_tcp_stream_routes,
    create_flv_manager, create_hls_manager, create_rtmp_manager, create_tcp_stream_server,
    FlvStreamManager, HlsServerConfig, HlsStreamManager, RtmpServerConfig, RtmpStreamManager,
    TcpStreamServer, TcpStreamServerConfig,
};
pub use gb28181_stream::Gb28181StreamHandler;
// Phase 1.2: GB28181 业务功能补全导出
pub use gb28181_ptz::{
    build_aux_switch_cmd, build_direction_cmd, build_focus_cmd, build_iris_cmd, build_ptz_manscdp,
    build_preset_cmd, build_scan_cmd, build_stop_cmd, build_zoom_cmd, from_hex, to_hex,
    validate_ptz_cmd, parse_ptz_manscdp, PresetOp, PtzCommandCode, PtzControlInfo, PtzDirection,
};
pub use gb28181_catalog::{
    build_catalog_query, build_catalog_subscribe, parse_catalog_response, CatalogEventType,
    CatalogItem, CatalogResponse, CatalogTree,
};
pub use gb28181_playback::{
    build_playback_control, build_playback_sdp, parse_playback_control, PlaybackControl,
    PlaybackControlInfo, PlaybackSession, PlaybackState,
};
pub use gb28181_voice::{
    build_voice_sdp, parse_sdp_session_name, parse_sdp_ssrc, parse_voice_mode, VoiceMode,
    VoiceSession, VoiceSessionState,
};
// Phase 3.3: GCC 拥塞控制 + 自适应丢帧导出（合并自 gcc_adaptive + gcc_congestion + adaptive_bitrate）
pub use gcc::{DropDecision, DropLevel, FrameDropController, FrameDropStats};
pub use gcc::{
    GccConfig, GccController, GccState, OveruseDetector, TwccFeedbackPacket, TwccPacketStatus,
};
pub use jt1078::stream::Jt1078StreamHandler;
// P1: H.265 NALU 工具模块导出
pub use h265_nalu::{
    classify_h265_frame_with_info, is_h265_bitstream, parse_h265_nalu_units, H265NaluInfo,
    H265NaluType,
};
// Phase 3.3: 多核UDP服务器导出（合并自 multi_core → bench）
pub use bench::{MultiCoreConfig, MultiCoreTotalStats, MultiCoreUdpServer, WorkerStats};
pub use recording::{
    PlaybackRequest, RecordingConfig, RecordingFormat, RecordingManager, RecordingMetadata,
    RecordingState,
};
pub use rtp::RtpPacket;
pub use rtcp::{RtcpPacket, RtcpSenderReport, RtcpType, SrtcpProtector};
pub use srtp::{
    context_from_sdes, derive_keys, derive_session_key, generate_sdes_params, DtlsFingerprint,
    SdesParams, SrtpCryptoContext, SrtpKeyMaterial, SrtpSuite, LABEL_SRTP_AUTH, LABEL_SRTP_ENC,
    LABEL_SRTP_SALT, LABEL_SRTCP_AUTH, LABEL_SRTCP_ENC, LABEL_SRTCP_SALT,
};
pub use security::{
    detect_sql_injection, escape_sql_string, mask_address, mask_bank_card, mask_email,
    mask_id_card, mask_password, mask_phone, mask_plate, AuditAction, AuditLogEntry, SensitiveData,
    SensitiveDataType,
};
pub use service::{create_and_start_video_service, VideoService};
pub use sip_server::{
    Gb28181SipServer, SipServerError, SipServerState, SipSession, SipSessionState,
};
pub use stream_auth::{create_token_manager, StreamAuthMiddleware, TokenManager}; // P3: 导出流鉴权模块
pub use stream_monitor::{
    create_stream_monitor, Alert, AlertLevel, MonitoringMetrics, StreamMediaMonitor,
};
pub use stream_quality::{
    create_video_stream_optimizer, EdgeCacheConfig, NetworkQuality as VideoNetworkQuality,
    OptimizerStats, VideoParams, VideoStreamOptimizer,
};
pub use stream_quality::{
    FrameError, FrameTask, GpuAcceleratedTranscoder, GpuType, MultiThreadFrameProcessor,
    PerformanceMonitor, PerformanceStats, PoolStats, TranscodeError, TranscoderStatus,
    ZeroCopyFramePool,
};
pub use stream_quality::{HlsConfig, HlsSegment, StreamConverter, StreamFormat};
pub use timeout::{
    retry_with_backoff, retry_with_timeout, with_fallback, with_timeout, with_timeout_ignore_error,
    ConnectTimeout, RequestTimeout, RetryConfig, TimeoutConfig,
};
pub use transcoders::{
    FlvTranscoder, HlsTranscoder, RtmpTranscoder, StreamOutput, StreamTranscoder, TranscodeConfig,
};
pub use video_cache::{
    create_video_cache, create_video_cache_with_config, CacheStats, VideoCacheConfig,
    VideoStreamCache,
};
pub use video_encryption::{create_video_encryptor, EncryptionAlgorithm, VideoEncryptor};
pub use video_manager::VideoStreamManager;
// Phase 1 (P0): WebRTC 适配层和信令层导出
pub use webrtc_adapter::{
    packetize_in_blocking, H264Packetizer, H265Packetizer, RtpHeader, RtpPacketizer, RtpTask,
    SrtpCipherSuite, SrtpConfig, SrtpSession, WebRtcAdapter,
};
pub use webrtc_signaling::{
    build_jt808_9101_request, generate_rtc_config, handle_signaling, IceCandidateCollector,
    IceServerConfig, Jt808VideoRequest, MediaAction, SignalResult, WebRtcSignal,
};
#[allow(deprecated)]
pub use ws_handler::{
    configure_video_ws_routes, create_frame_distributor, VideoFrameDistributor, VideoWsHandler,
};
// ========== 🔥 架构指南优化模块导出 ==========
pub use media_hub::{
    AvPacket, AvSyncStatus, CodecType, GopCacheStats, MediaHub, MediaHubConfig, MediaHubStats,
    NaluInfo, PacketType, SingleStreamStats, StreamConfig as MediaStreamConfig, StreamError,
    VideoDataType,
};
pub use tcp_codec::{Jt1078FrameData, Jt1078TcpCodec, Jt808Codec};
// VideoDataType 统一从 protocols::jt1078 经 media_hub 导出，避免重复
pub use udp_reassembly::{
    BufferStats, CleanupResult, ReassemblyConfig, ReassemblyStats, UdpReassembly,
};
// P1: 终端指纹库导出
pub use terminal_fingerprint::{
    extract_features, BehavioralQuirk, FingerprintMatch, FingerprintStats, FrameFeatures,
    ProtocolVersion, SimEncoding, TerminalFingerprintStore, TerminalVendor,
};

use tracing::info;

/// 视频流类型
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum StreamType {
    /// JT1078实时视频流
    JT1078,
    /// GB28181实时视频流
    GB28181,
    /// GB28181历史视频回放
    GB28181Playback,
    /// JT1078历史视频回放 (§P0 0x9207)
    JT1078Playback,
    /// HTTP-FLV流
    HttpFlv,
    /// HLS流
    Hls,
    /// RTMP流
    Rtmp,
    /// WebRTC流
    WebRtc,
}

/// 视频编解码格式
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum VideoCodec {
    /// H.264/AVC
    H264,
    /// H.265/HEVC
    H265,
    /// MPEG4
    Mpeg4,
    /// MJPEG
    Mjpeg,
    /// VP8
    Vp8,
    /// VP9
    Vp9,
    /// AV1
    Av1,
}

/// 音频编解码格式
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum AudioCodec {
    /// AAC
    Aac,
    /// G.711 A-law
    G711A,
    /// G.711 μ-law
    G711U,
    /// G.726
    G726,
    /// Opus
    Opus,
    /// PCMU
    Pcmu,
    /// PCMA
    Pcma,
}

/// 视频流信息
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct VideoStreamInfo {
    /// 流ID
    pub stream_id: String,
    /// 终端号
    pub terminal_no: String,
    /// 通道ID
    pub channel_id: u8,
    /// 流类型
    pub stream_type: StreamType,
    /// 视频编解码格式
    pub video_codec: VideoCodec,
    /// 音频编解码格式
    pub audio_codec: Option<AudioCodec>,
    /// 视频分辨率
    pub resolution: Option<(u16, u16)>,
    /// 帧率
    pub framerate: Option<f32>,
    /// 比特率 (kbps)
    pub bitrate: Option<u32>,
    /// 在线状态
    pub online: bool,
    /// 连接的客户端数量
    pub client_count: usize,
    /// 最后一次活动（收帧或推流）的时间戳
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_activity_at: Option<std::time::SystemTime>,
}

/// 视频帧
/// P1-1优化: 使用Bytes实现零拷贝，减少内存复制开销
/// P1-H265: 添加 codec 字段支持 H.264/H.265 混流
#[derive(Debug, Clone)]
pub struct VideoFrame {
    /// 帧类型
    pub frame_type: VideoFrameType,
    /// 时间戳
    pub timestamp: u64,
    /// 数据 - P1-1优化: 使用Bytes实现零拷贝
    pub data: bytes::Bytes,
    /// 帧序号
    pub sequence: u32,
    /// 视频编解码格式 (P1: H.265支持)
    pub codec: VideoCodec,
}

impl VideoFrame {
    /// 从Vec创建VideoFrame（兼容旧代码，默认H264）
    pub fn from_vec(
        frame_type: VideoFrameType,
        timestamp: u64,
        data: Vec<u8>,
        sequence: u32,
    ) -> Self {
        Self {
            frame_type,
            timestamp,
            data: bytes::Bytes::from(data),
            sequence,
            codec: VideoCodec::H264,
        }
    }

    /// 从Vec创建VideoFrame（指定编码格式）
    pub fn from_vec_with_codec(
        frame_type: VideoFrameType,
        timestamp: u64,
        data: Vec<u8>,
        sequence: u32,
        codec: VideoCodec,
    ) -> Self {
        Self {
            frame_type,
            timestamp,
            data: bytes::Bytes::from(data),
            sequence,
            codec,
        }
    }

    /// 获取数据切片引用
    pub fn as_slice(&self) -> &[u8] {
        &self.data
    }
}

/// 视频帧类型（统一别名，复用 protocols::jt1078::VideoDataType 为唯一真实来源）
pub use crate::protocols::jt1078::VideoDataType as VideoFrameType;

/// 初始化视频服务
pub fn init_video_service() {
    info!("Initializing video streaming service...");
    // 初始化视频流管理器
    // 注意:实际的视频流管理器需要在有数据库连接的情况下初始化
    // 这里只做基础初始化,完整的初始化逻辑在 VideoService 中
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/video/mod_test.rs"
    ));
}

// P0 商业化冲刺 — 3个关键修复的单元测试
#[cfg(test)]
mod p0_tests;

// P0 商业化冲刺 — 视频流压力/并发测试
#[cfg(test)]
mod p0_stress;
