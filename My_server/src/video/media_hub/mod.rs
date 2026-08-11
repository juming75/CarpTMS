//! / MediaHub - 媒体核心路由层
//!
//! 基于《全栈Rust车载视频网关架构设计指南》第3章设计
//! 核心职责：
//! 1. 统一管理所有视频流的生命周期
//! 2. 维护GOP缓存，支持快速首屏渲染
//! 3. 基于tokio::sync::broadcast实现零拷贝多订阅者分发
//! 4. 音视频时间戳同步（Audio Master模式）
//! 5. 流超时自动淘汰（防止内存泄漏）

use bytes::Bytes;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, RwLock};
use tracing::{debug, info, warn};

use super::stream_id::StreamId;

/// 视频数据类型（与JT1078协议对齐）
/// 统一类型：以 protocols::jt1078::VideoDataType 为唯一真源
pub use crate::protocols::jt1078::VideoDataType;

// ===================== Phase 6 submodules =====================
// gop_cache: GOP cache + stats; av_sync: A/V sync state machine;
// tests / phase5_e2e_tests: test modules.
mod av_sync;
mod gop_cache;

use av_sync::AvSyncState;
pub use av_sync::{AvSyncStatus, VideoSyncAction};
use gop_cache::GopCache;
pub use gop_cache::GopCacheStats;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod phase5_e2e_tests;

/// 编解码器类型
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodecType {
    H264,
    H265,
    AAC,
    G711A,
    G711U,
}

/// 包类型
#[derive(Debug, Clone, PartialEq)]
pub enum PacketType {
    Video(CodecType),
    Audio(CodecType),
}

/// NALU 元数据（Phase 3.2: 后端解析一次，前端免重复解析）
#[derive(Debug, Clone, serde::Serialize)]
pub struct NaluInfo {
    /// NALU 类型 (1=Non-IDR, 5=IDR, 7=SPS, 8=PPS, etc.)
    pub nalu_type: u8,
    /// NALU 数据长度（字节）
    pub size: usize,
    /// NALU 在 AvPacket.data 中的起始偏移
    pub offset: usize,
}

/// AVPacket - 标准化媒体包（架构指南核心数据结构）
///
/// 设计原则：
/// - 使用Bytes实现引用计数零拷贝
/// - 统一音视频包格式，便于路由和转发
/// - 携带完整的时间戳信息用于A/V Sync
/// - Phase 3.2: 携带 nalu_units 元数据，后端解析一次传给前端
#[derive(Debug, Clone)]
pub struct AvPacket {
    /// 流唯一标识 (格式: "deviceID_channel")
    pub stream_id: String,
    /// 媒体数据（Bytes零拷贝）
    pub data: Bytes,
    /// 显示时间戳 (90kHz时钟基准)
    pub pts: u64,
    /// 解码时间戳
    pub dts: u64,
    /// 是否为关键帧(I帧/IDR帧)
    pub is_keyframe: bool,
    /// 包类型
    pub packet_type: PacketType,
    /// 序列号（用于丢包检测）
    pub sequence: u32,
    /// 接收时间（用于计算端到端延迟）
    pub received_at: std::time::Instant,
    /// Phase 3.2: NALU 元数据（后端解析一次，前端免重复解析）
    pub nalu_units: Option<Vec<NaluInfo>>,
}

impl AvPacket {
    /// 创建新的AVPacket
    pub fn new(
        stream_id: String,
        data: Bytes,
        pts: u64,
        packet_type: PacketType,
        is_keyframe: bool,
        sequence: u32,
    ) -> Self {
        let dts = pts; // 默认pts=dts，后续由MediaHub调整
        Self {
            stream_id,
            data,
            pts,
            dts,
            is_keyframe,
            packet_type,
            sequence,
            received_at: std::time::Instant::now(),
            nalu_units: None,
        }
    }

    /// 从JT1078原始帧创建AVPacket（兼容层）
    /// P1.2: jts_pts 来自 JT1078 帧头 last_frame_interval 累积值（毫秒），替代墙钟时间
    pub fn from_jt1078(
        terminal_no: &str,
        channel_id: u8,
        data: Bytes,
        data_type: VideoDataType,
        sequence: u32,
        jts_pts: u64,
    ) -> Self {
        let stream_id = StreamId::new(terminal_no, channel_id).into_string();

        let (is_keyframe, packet_type) = match data_type {
            VideoDataType::IFrame => (true, PacketType::Video(CodecType::H264)),
            VideoDataType::PFrame => (false, PacketType::Video(CodecType::H264)),
            VideoDataType::BFrame => (false, PacketType::Video(CodecType::H264)),
            VideoDataType::AudioFrame => (false, PacketType::Audio(CodecType::G711A)),
            VideoDataType::Transparent | VideoDataType::Unknown => {
                (false, PacketType::Video(CodecType::H264))
            },
        };

        Self {
            stream_id,
            data,
            pts: jts_pts,
            dts: jts_pts,
            is_keyframe,
            packet_type,
            sequence,
            received_at: std::time::Instant::now(),
            nalu_units: None,
        }
    }
}

/// 单个流的状态管理
struct MediaStream {
    /// GOP帧缓存
    gop_cache: GopCache,
    /// broadcast发送端（多订阅者支持）
    tx: broadcast::Sender<AvPacket>,
    /// 音视频同步状态
    av_sync: AvSyncState,
    /// 创建时间
    created_at: Instant,
    /// 最后接收数据时间（用于超时检测）
    last_activity: Instant,
    /// 总接收字节数
    total_bytes: u64,
    /// 总接收帧数
    total_frames: u64,
    /// 关键帧计数
    keyframe_count: u64,
    /// 流配置
    config: StreamConfig,
    /// Phase 3 (P2): GCC 自适应丢帧控制器（按需初始化）
    frame_drop: Option<super::gcc::FrameDropController>,
    /// Phase 3 (P1): 视频加密器（按需初始化）
    encryptor: Option<Arc<super::video_encryption::VideoEncryptor>>,
}

/// 单流配置
#[derive(Debug, Clone)]
pub struct StreamConfig {
    /// 广播通道容量
    pub broadcast_capacity: usize,
    /// 超时时间（无数据自动清理）
    pub timeout_secs: u64,
    /// 是否启用GOP缓存
    pub enable_gop_cache: bool,
    /// 是否启用A/V同步
    pub enable_av_sync: bool,
    /// A/V同步阈值（毫秒；唇音同步场景用 AvSyncState::LIP_SYNC_THRESHOLD_MS=40）
    pub sync_threshold_ms: i64,
    /// Phase 3 (P2): 是否启用自适应丢帧（GCC联动）
    pub enable_qos: bool,
    /// Phase 3 (P1): 是否启用视频加密
    pub enable_encryption: bool,
}

impl Default for StreamConfig {
    fn default() -> Self {
        Self {
            broadcast_capacity: 1024,
            timeout_secs: 30, // 30秒超时
            enable_gop_cache: true,
            enable_av_sync: true,
            sync_threshold_ms: 100, // 默认100ms；严格唇音同步可设 40
            enable_qos: false,        // Phase 3: GCC丢帧默认关闭，按需启用
            enable_encryption: false, // Phase 3 (P1): 加密默认关闭，按需启用
        }
    }
}

impl MediaStream {
    fn new(config: &StreamConfig) -> Self {
        let (tx, _) = broadcast::channel(config.broadcast_capacity);
        Self {
            gop_cache: GopCache::new(),
            tx,
            av_sync: AvSyncState::with_sync_threshold(config.sync_threshold_ms),
            created_at: Instant::now(),
            last_activity: Instant::now(),
            total_bytes: 0,
            total_frames: 0,
            keyframe_count: 0,
            config: config.clone(),
            frame_drop: if config.enable_qos {
                Some(super::gcc::FrameDropController::new(300_000))
            } else {
                None
            },
            encryptor: if config.enable_encryption {
                Some(Arc::new(super::video_encryption::VideoEncryptor::new(
                    super::video_encryption::EncryptionAlgorithm::Aes256Gcm,
                )))
            } else {
                None
            },
        }
    }

    /// Phase 3 (P2): 更新丢帧控制器的可用带宽（由外部 GCC 调用）
    pub fn update_qos_bandwidth(&mut self, bandwidth_bps: u64) {
        if let Some(ref mut fd) = self.frame_drop {
            fd.update_bandwidth(bandwidth_bps);
        }
    }

    /// Phase 3 (P2): 获取丢帧控制器统计
    pub fn frame_drop_stats(&self) -> Option<super::gcc::FrameDropStats> {
        self.frame_drop.as_ref().map(|fd| fd.get_stats())
    }

    /// 处理收到的AVPacket
    ///
    /// 核心流程：
    /// 1. 更新活动时间
    /// 2. A/V时间戳同步
    /// 3. GOP缓存管理
    /// 4. 广播给所有订阅者
    fn handle_packet(
        &mut self,
        packet: &mut AvPacket,
    ) -> Result<(), tokio::sync::broadcast::error::SendError<AvPacket>> {
        // 更新统计
        self.last_activity = Instant::now();
        self.total_bytes += packet.data.len() as u64;
        self.total_frames += 1;

        if packet.is_keyframe {
            self.keyframe_count += 1;
        }

        // A/V同步处理（v2.0 §6.2 Audio Master + 动态追赶）
        if self.config.enable_av_sync {
            match &packet.packet_type {
                PacketType::Audio(_) => {
                    self.av_sync.update_audio(packet.pts);
                },
                PacketType::Video(_) => {
                    let sync_action = self
                        .av_sync
                        .adjust_video_pts(packet.pts, packet.is_keyframe);
                    match sync_action {
                        VideoSyncAction::Skip => {
                            // 跳过此帧（不发送、不入GOP缓存）
                            debug!("[A/V Sync] Skip P/B frame (lagging)");
                            return Ok(());
                        },
                        VideoSyncAction::SeekNextIframe => {
                            // 跳到下一个I帧（清空GOP缓存，等待I帧）
                            if !packet.is_keyframe {
                                debug!("[A/V Sync] Seek to next I-frame, dropping non-keyframe");
                                return Ok(());
                            }
                            // I帧到达：清空旧GOP，正常处理
                            self.gop_cache = GopCache::new();
                            debug!("[A/V Sync] Seek complete - new I-frame received");
                        },
                        VideoSyncAction::Freeze => {
                            // 冻结帧：不发送当前帧（浏览器重复上一帧）
                            debug!(
                                "[A/V Sync] Freeze frame (ahead) stream={}",
                                packet.stream_id
                            );
                            return Ok(());
                        },
                        VideoSyncAction::Render => {
                            // 正常渲染
                        },
                    }
                },
            }
        }

        // GOP缓存
        if self.config.enable_gop_cache {
            self.gop_cache.add_frame(packet);
        }

        // Phase 3 (P2): GCC 自适应丢帧检查
        if let Some(ref mut fd) = self.frame_drop {
            let is_pframe = !packet.is_keyframe; // 简化：非关键帧视为P帧
            if fd.should_drop(packet.is_keyframe, is_pframe, false)
                == super::gcc::DropDecision::Drop
            {
                debug!("[MediaStream] Frame dropped by GCC (QoS)");
                return Ok(());
            }
        }

        // Phase 3 (P1): 视频加密（仅视频帧）
        let mut packet_to_send = packet.clone();
        if let Some(ref encryptor) = self.encryptor {
            if matches!(packet.packet_type, PacketType::Video(_)) {
                match tokio::task::block_in_place(|| {
                    tokio::runtime::Handle::current()
                        .block_on(encryptor.encrypt_frame(&packet.data, packet.pts))
                }) {
                    Ok(encrypted) => {
                        packet_to_send.data = encrypted.encrypted_data.into();
                        debug!("[MediaStream] Frame encrypted, key_id={}", encrypted.key_id);
                    },
                    Err(e) => {
                        warn!("[MediaStream] Encryption failed: {}", e);
                    },
                }
            }
        }

        // 广播给所有订阅者 (忽略返回值: usize = 接收者数量)
        let _ = self.tx.send(packet.clone());
        Ok(())
    }

    /// 判断是否已超时
    fn is_expired(&self, timeout_secs: u64) -> bool {
        self.last_activity.elapsed().as_secs() > timeout_secs
    }

    /// 获取流统计信息
    fn stats(&self) -> SingleStreamStats {
        SingleStreamStats {
            duration_secs: self.created_at.elapsed().as_secs() as u128, // u64 → u128 转换
            total_bytes: self.total_bytes,
            total_frames: self.total_frames,
            keyframe_count: self.keyframe_count,
            subscriber_count: self.tx.receiver_count(),
            gop_cache: self.gop_cache.stats(),
            av_sync: self.av_sync.get_status(),
            // Phase 3 (P2): 聚合真实丢帧统计
            frame_drop_stats: self.frame_drop_stats(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct SingleStreamStats {
    pub duration_secs: u128,
    pub total_bytes: u64,
    pub total_frames: u64,
    pub keyframe_count: u64,
    pub subscriber_count: usize,
    pub gop_cache: GopCacheStats,
    pub av_sync: AvSyncStatus,
    /// Phase 3 (P2): GCC 自适应丢帧统计（None 表示 QoS 未启用）
    pub frame_drop_stats: Option<super::gcc::FrameDropStats>,
}

/// MediaHub - 媒体核心路由器
///
/// 全局单例，统一管理所有视频流的接入、路由、分发
///
/// # 架构设计（参考《全栈Rust车载视频网关架构设计指南》第3章）
///
/// ```text
/// [JT1078 UDP] ──┐
/// [GB28181 RTP] ─┤──> [MediaHub] ──> [Subscriber A]
/// [TCP Server] ──┘               ├──> [Subscriber B]
///                                  └──> [Subscriber C]
/// ```
pub struct MediaHub {
    /// 所有活跃流: stream_id -> MediaStream
    streams: Arc<RwLock<HashMap<String, MediaStream>>>,
    /// 全局配置
    config: MediaHubConfig,
    /// 是否运行中
    running: Arc<std::sync::atomic::AtomicBool>,
    /// 启动时间（用于计算 uptime）
    started_at: std::time::Instant,
    /// Phase 3 (P2): GCC 拥塞控制器（全局，tokio::sync::Mutex 防止阻塞 tokio worker）
    gcc_controller: Arc<tokio::sync::Mutex<super::gcc::GccController>>,
}

/// MediaHub全局配置
#[derive(Debug, Clone)]
pub struct MediaHubConfig {
    /// 最大并发流数
    pub max_streams: usize,
    /// 单流默认配置
    pub stream_config: StreamConfig,
    /// 清理间隔（秒）
    pub cleanup_interval_secs: u64,
    /// 是否启用性能监控
    pub enable_monitoring: bool,
}

impl Default for MediaHubConfig {
    fn default() -> Self {
        Self {
            max_streams: 500, // 最大500路并发流
            stream_config: StreamConfig::default(),
            cleanup_interval_secs: 10, // 每10秒清理一次
            enable_monitoring: true,
        }
    }
}

/// MediaHub统计信息
#[derive(Debug, Clone)]
pub struct MediaHubStats {
    /// 当前活跃流数
    pub active_streams: usize,
    /// 总接收字节数
    pub total_bytes: u64,
    /// 总接收帧数
    pub total_frames: u64,
    /// 总订阅者数
    pub total_subscribers: usize,
    /// 各流详细统计
    pub streams_stats: HashMap<String, SingleStreamStats>,
    /// 启动时长(秒)
    pub uptime_secs: u128,
}

impl MediaHub {
    /// 创建新的MediaHub实例
    pub fn new(config: MediaHubConfig) -> Self {
        Self {
            streams: Arc::new(RwLock::new(HashMap::new())),
            config,
            running: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            started_at: std::time::Instant::now(),
            gcc_controller: Arc::new(tokio::sync::Mutex::new(
                super::gcc::GccController::with_default_config(),
            )),
        }
    }

    /// 使用默认配置创建MediaHub
    pub fn with_default_config() -> Self {
        Self::new(MediaHubConfig::default())
    }

    /// Phase 3 (P2): 处理 TWCC 反馈包
    pub async fn on_twcc_feedback(&self, feedback: super::gcc::TwccFeedbackPacket) {
        // P2.2: 限缩 GCC 锁作用域，在 .await 前释放（tokio::sync::Mutex 可跨 await 但不推荐）
        let current_bitrate = {
            let mut gcc = self.gcc_controller.lock().await;
            gcc.on_twcc_received(&feedback);
            gcc.get_bitrate_bps()
        }; // 锁在此处释放

        let mut streams = self.streams.write().await;
        for (_, stream) in streams.iter_mut() {
            stream.update_qos_bandwidth(current_bitrate);
        }

        info!(
            "[MediaHub-GCC] TWCC processed, current bitrate: {} bps",
            current_bitrate
        );
    }

    /// Phase 3 (P2): 获取 GCC 控制器统计
    pub async fn gcc_stats(&self) -> super::gcc::GccState {
        self.gcc_controller.lock().await.get_state().clone()
    }

    /// 获取全局MediaHub单例
    pub fn global() -> Arc<Self> {
        use std::sync::OnceLock;
        static MEDIA_HUB: OnceLock<Arc<MediaHub>> = OnceLock::new();
        MEDIA_HUB
            .get_or_init(|| Arc::new(MediaHub::with_default_config()))
            .clone()
    }

    /// 接收并路由AVPacket到对应流
    ///
    /// 这是MediaHub的核心方法，所有外部模块都通过此方法注入媒体数据
    ///
    /// # 参数
    /// - `packet`: 标准化的AVPacket
    ///
    /// # 返回
    /// - `Ok(())`: 成功广播给所有订阅者
    /// - `Err(StreamError)`: 流不存在或广播失败
    pub async fn handle_packet(&self, mut packet: AvPacket) -> Result<(), StreamError> {
        if !self.running.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(StreamError::NotRunning);
        }

        let stream_id = packet.stream_id.clone();

        let mut streams = self.streams.write().await;

        // 自动创建流（如不存在）
        if !streams.contains_key(&stream_id) {
            if streams.len() >= self.config.max_streams {
                return Err(StreamError::MaxStreamsReached(self.config.max_streams));
            }

            info!("[MediaHub] Auto-creating stream: {}", stream_id);
            streams.insert(
                stream_id.clone(),
                MediaStream::new(&self.config.stream_config),
            );
        }

        // 发送包到流
        if let Some(stream) = streams.get_mut(&stream_id) {
            stream
                .handle_packet(&mut packet)
                .map_err(|e| StreamError::BroadcastError(e.to_string()))
        } else {
            Err(StreamError::NotFound(stream_id))
        }
    }

    /// 批量处理AVPacket（高性能路径）
    ///
    /// 用于JT1078等一次性产生多个帧的场景（如GOP刷新）
    pub async fn handle_packets_batch(&self, packets: Vec<AvPacket>) -> Result<usize, StreamError> {
        let mut success_count = 0;

        for packet in packets {
            match self.handle_packet(packet).await {
                Ok(()) => success_count += 1,
                Err(e) => {
                    warn!("[MediaHub] Batch process error: {}", e);
                    // 继续处理剩余包
                },
            }
        }

        Ok(success_count)
    }

    /// 订阅指定流
    ///
    /// 返回broadcast::Receiver，调用方可循环recv()获取实时帧
    /// **重要**: 返回的Receiver必须持续消费，否则会导致背压积压
    ///
    /// # 参数
    /// - `stream_id`: 目标流ID
    ///
    /// # 返回
    /// - `Ok((Receiver, Option<Vec<AvPacket>>))`:
    ///   - Receiver: 实时帧接收器
    ///   - Option<Vec<AvPacket>>: 如果启用了GOP缓存，立即返回最近的GOP（加速首屏渲染）
    /// - `Err(StreamError)`: 错误
    pub async fn subscribe(
        &self,
        stream_id: &str,
    ) -> Result<(broadcast::Receiver<AvPacket>, Option<Vec<AvPacket>>), StreamError> {
        let streams = self.streams.read().await;

        match streams.get(stream_id) {
            Some(stream) => {
                let rx = stream.tx.subscribe();

                // 获取GOP缓存用于快速首屏渲染
                let gop_snapshot = if self.config.stream_config.enable_gop_cache {
                    Some(stream.gop_cache.get_recent_gop())
                } else {
                    None
                };

                debug!(
                    "[MediaHub] New subscriber on {} (total subscribers: {})",
                    stream_id,
                    stream.tx.receiver_count()
                );

                Ok((rx, gop_snapshot))
            },
            None => Err(StreamError::NotFound(stream_id.to_string())),
        }
    }

    /// 取消订阅
    ///
    /// 注意：实际上只需drop Receiver即可取消订阅
    /// 此方法主要用于日志记录和统计更新
    pub async fn unsubscribe(&self, _stream_id: &str) {
        // broadcast channel会自动清理closed receivers
        // 此处仅作日志记录
        debug!("[MediaHub] Unsubscribe requested (handled by drop)");
    }

    /// 手动创建流（预注册场景）
    pub async fn create_stream(&self, stream_id: String) -> Result<(), StreamError> {
        let mut streams = self.streams.write().await;

        if streams.contains_key(&stream_id) {
            return Err(StreamError::AlreadyExists(stream_id));
        }

        if streams.len() >= self.config.max_streams {
            return Err(StreamError::MaxStreamsReached(self.config.max_streams));
        }

        streams.insert(
            stream_id.clone(),
            MediaStream::new(&self.config.stream_config),
        );
        info!("[MediaHub] Stream created: {}", stream_id);

        Ok(())
    }

    /// 移除指定流
    pub async fn remove_stream(&self, stream_id: &str) -> Result<(), StreamError> {
        let mut streams = self.streams.write().await;

        if streams.remove(stream_id).is_some() {
            info!("[MediaHub] Stream removed: {}", stream_id);
            Ok(())
        } else {
            Err(StreamError::NotFound(stream_id.to_string()))
        }
    }

    /// 清理过期流（超时无数据的流）
    ///
    /// 应定期调用此方法（建议每10秒），防止内存泄漏
    pub async fn cleanup_expired_streams(&self) -> CleanupResult {
        let mut result = CleanupResult::default();

        let mut streams = self.streams.write().await;
        let timeout = self.config.stream_config.timeout_secs;

        let expired_ids: Vec<String> = streams
            .iter()
            .filter(|(_, stream)| stream.is_expired(timeout))
            .map(|(id, _)| id.clone())
            .collect();

        for stream_id in expired_ids {
            if let Some(stream) = streams.remove(&stream_id) {
                let stats = stream.stats();
                result
                    .removed_streams
                    .push((stream_id.clone(), stats.clone()));
                result.total_bytes_freed += stats.total_bytes;
                info!(
                    "[MediaHub] Cleaned up expired stream: {} (exceeded {}s timeout)",
                    stream_id, timeout
                );
            }
        }

        result.remaining_streams = streams.len();
        result
    }

    /// 获取指定流的统计信息
    pub async fn get_stream_stats(&self, stream_id: &str) -> Option<SingleStreamStats> {
        let streams = self.streams.read().await;
        streams.get(stream_id).map(|s| s.stats())
    }

    /// 获取全局统计信息
    pub async fn get_stats(&self) -> MediaHubStats {
        let streams = self.streams.read().await;

        let mut total_bytes = 0u64;
        let mut total_frames = 0u64;
        let mut total_subscribers = 0usize;
        let mut streams_stats = HashMap::new();

        for (id, stream) in streams.iter() {
            let stats = stream.stats();
            total_bytes += stats.total_bytes;
            total_frames += stats.total_frames;
            total_subscribers += stats.subscriber_count;
            streams_stats.insert(id.clone(), stats);
        }

        MediaHubStats {
            active_streams: streams.len(),
            total_bytes,
            total_frames,
            total_subscribers,
            streams_stats,
            uptime_secs: self.started_at.elapsed().as_secs() as u128,
        }
    }

    /// 检查流是否存在
    pub async fn stream_exists(&self, stream_id: &str) -> bool {
        self.streams.read().await.contains_key(stream_id)
    }

    /// 获取所有活跃流ID
    pub async fn list_active_streams(&self) -> Vec<String> {
        self.streams.read().await.keys().cloned().collect()
    }

    // ==================== Phase 3 (P2): GCC 拥塞控制 & 自适应丢帧 API ====================

    /// 聚合所有流的丢帧统计（供 QoS 监控面板使用）
    pub async fn aggregate_frame_drop_stats(&self) -> super::gcc::FrameDropStats {
        let streams = self.streams.read().await;
        let mut aggregated = super::gcc::FrameDropStats::default();

        for (_, stream) in streams.iter() {
            if let Some(ref fd) = stream.frame_drop {
                let s = fd.get_stats();
                aggregated.total_dropped += s.total_dropped;
                aggregated.dropped_iframes += s.dropped_iframes;
                aggregated.level_duration_secs =
                    aggregated.level_duration_secs.max(s.level_duration_secs);
                if s.drop_level as u8 > aggregated.drop_level as u8 {
                    aggregated.drop_level = s.drop_level;
                    aggregated.video_bitrate_bps = s.video_bitrate_bps;
                    aggregated.available_bandwidth_bps = s.available_bandwidth_bps;
                }
            }
        }
        aggregated
    }

    /// 更新指定流的 QoS 带宽（由外部 GCC 拥塞控制器周期性调用）
    ///
    /// GCC 控制器分析 TWCC 反馈包后，通过此方法将决策结果应用于实时流。
    /// 调用链: TWCC Feedback → GccController → update_qos_bandwidth → FrameDropController
    pub async fn update_stream_bandwidth(
        &self,
        stream_id: &str,
        bandwidth_bps: u64,
    ) -> Result<(), StreamError> {
        let mut streams = self.streams.write().await;
        match streams.get_mut(stream_id) {
            Some(stream) => {
                stream.update_qos_bandwidth(bandwidth_bps);
                debug!(
                    "[MediaHub] QoS bandwidth updated: {} → {} bps",
                    stream_id, bandwidth_bps
                );
                Ok(())
            },
            None => Err(StreamError::NotFound(stream_id.to_string())),
        }
    }

    // ========================================================================

    /// 停止MediaHub（释放所有资源）
    pub async fn stop(&self) {
        self.running
            .store(false, std::sync::atomic::Ordering::SeqCst);

        let mut streams = self.streams.write().await;
        let count = streams.len();
        streams.clear();

        info!("[MediaHub] Stopped. Cleaned up {} streams.", count);
    }

    /// 启动后台清理任务
    ///
    /// 应在服务启动时调用一次，会在后台周期性清理过期流
    pub fn start_cleanup_task(hub: Arc<Self>) -> tokio::task::JoinHandle<()> {
        let interval = hub.config.cleanup_interval_secs;

        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(interval));

            loop {
                ticker.tick().await;

                if !hub.running.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }

                match hub.cleanup_expired_streams().await {
                    result if !result.removed_streams.is_empty() => {
                        info!(
                            "[MediaHub-Cleanup] Removed {} streams ({} remaining)",
                            result.removed_streams.len(),
                            result.remaining_streams
                        );
                    },
                    _ => {
                        // 无过期流，静默
                    },
                }
            }

            info!("[MediaHub-Cleanup] Task stopped");
        })
    }
}

/// 清理结果
#[derive(Debug, Default, Clone)]
pub struct CleanupResult {
    /// 被移除的流列表：(stream_id, final_stats)
    pub removed_streams: Vec<(String, SingleStreamStats)>,
    /// 释放的总字节数
    pub total_bytes_freed: u64,
    /// 剩余活跃流数
    pub remaining_streams: usize,
}

/// MediaHub错误类型
#[derive(Debug, thiserror::Error)]
pub enum StreamError {
    #[error("Stream not found: {0}")]
    NotFound(String),

    #[error("Stream already exists: {0}")]
    AlreadyExists(String),

    #[error("Maximum streams reached: {0}")]
    MaxStreamsReached(usize),

    #[error("Broadcast error: {0}")]
    BroadcastError(String),

    #[error("MediaHub is not running")]
    NotRunning,

    #[error("Internal error: {0}")]
    Internal(String),
}
