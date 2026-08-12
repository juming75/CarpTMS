//! / 视频流管理器
// 统一管理所有视频流的生命周期

use super::distributors::FlvStreamManager;
use super::distributors::HlsStreamManager;
use super::distributors::RtmpStreamManager;
use super::gb28181_stream::Gb28181StreamHandler;
use super::jt1078::stream::Jt1078StreamHandler;
use super::stream_id::StreamId;
use super::{AudioCodec, StreamType, VideoCodec, VideoFrame, VideoFrameType, VideoStreamInfo};
use crate::protocols::jt1078::Jt1078Header;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::RwLock;
use tracing::{debug, info, warn};

/// 视频流管理器
///
/// # P3 统一路由架构
/// 所有帧通过 MediaHub (tokio::sync::broadcast) 分发，移除旧 mpsc 双路由。
/// 订阅者通过 `MediaHub::subscribe()` 获取 broadcast::Receiver。
pub struct VideoStreamManager {
    /// JT1078流处理器
    jt1078_handler: Arc<Jt1078StreamHandler>,
    /// GB28181流处理器
    gb28181_handler: Arc<Gb28181StreamHandler>,
    /// 流信息列表
    streams: Arc<RwLock<HashMap<String, VideoStreamInfo>>>,
    /// P3: MediaHub 单例引用（统一分发路由）
    media_hub: Arc<super::media_hub::MediaHub>,
    // Frame rate statistics (stream_id -> FrameRateStats)
    framerate_stats: Arc<RwLock<HashMap<String, FrameRateStats>>>,
    /// 总帧率（所有流的聚合帧率）
    total_framerate: Arc<RwLock<u64>>,
    /// FLV流管理器（并行路由）
    flv_manager: Arc<FlvStreamManager>,
    /// HLS流管理器（并行路由）
    hls_manager: Arc<HlsStreamManager>,
    /// RTMP流管理器（并行路由）
    rtmp_manager: Arc<RtmpStreamManager>,
    /// [视频质量监控] 延迟统计（stream_id -> 平均延迟ms）
    latency_stats: Arc<RwLock<HashMap<String, u64>>>,
    /// [视频质量监控] 丢帧统计（stream_id -> 丢帧数）
    drop_frame_stats: Arc<RwLock<HashMap<String, u64>>>,
    /// [视频质量监控] 质量评分（stream_id -> 评分0-100）
    quality_scores: Arc<RwLock<HashMap<String, u8>>>,
    /// PTS 累积偏移（stream_id -> 累计毫秒）
    /// 使用设备 JT1078 帧头的 last_frame_interval 累积计算，替代墙钟时间
    pts_offset: Arc<RwLock<HashMap<String, u64>>>,
}

/// 流控制命令
#[derive(Debug, Clone)]
pub enum StreamCommand {
    /// 开始播放
    Start,
    /// 暂停播放
    Pause,
    /// 停止播放
    Stop,
    /// 切换通道
    SwitchChannel(u8),
    /// 调整码率
    AdjustBitrate(u32),
    /// 截图
    Capture,
}

impl VideoStreamManager {
    /// 获取全局单例 — 所有 JT1078/GB28181 handler 共享同一个实例
    /// 保证 GOP 帧缓存、订阅列表、客户端连接在同一个实例中管理
    ///
    /// > Phase4-B3: 新代码请优先从 `ServiceContainer.integration.video_stream_manager` 获取。
    /// > 此方法保留为向后兼容层，内部仍使用同一 OnceLock 实例。
    pub fn global() -> Arc<Self> {
        static INSTANCE: std::sync::OnceLock<Arc<VideoStreamManager>> = std::sync::OnceLock::new();
        Arc::clone(INSTANCE.get_or_init(|| Arc::new(VideoStreamManager::new())))
    }

    /// 创建新的视频流管理器(使用默认配置)
    /// P3: 订阅/分发全部通过 MediaHub 统一路由
    pub fn new() -> Self {
        Self {
            jt1078_handler: Arc::new(Jt1078StreamHandler::new()),
            gb28181_handler: Arc::new(Gb28181StreamHandler::new(5060, 10000, 20000)),
            streams: Arc::new(RwLock::new(HashMap::new())),
            media_hub: super::media_hub::MediaHub::global(),
            framerate_stats: Arc::new(RwLock::new(HashMap::new())),
            total_framerate: Arc::new(RwLock::new(0)),
            flv_manager: super::distributors::create_flv_manager(),
            hls_manager: super::distributors::create_hls_manager(
                super::distributors::HlsServerConfig::default(),
            ),
            rtmp_manager: super::distributors::create_rtmp_manager(
                super::distributors::RtmpServerConfig::default(),
            ),
            latency_stats: Arc::new(RwLock::new(HashMap::new())),
            drop_frame_stats: Arc::new(RwLock::new(HashMap::new())),
            quality_scores: Arc::new(RwLock::new(HashMap::new())),
            pts_offset: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// 创建新的视频流管理器(带配置)
    pub fn with_config(_max_streams: usize, _frame_buffer_size: usize) -> Self {
        Self::new()
    }

    /// 获取 FLV 流管理器（供 HTTP 路由注入）
    pub fn flv_manager(&self) -> Arc<FlvStreamManager> {
        self.flv_manager.clone()
    }

    /// 获取 HLS 流管理器（供 HTTP 路由注入）
    pub fn hls_manager(&self) -> Arc<HlsStreamManager> {
        self.hls_manager.clone()
    }

    /// 创建新的视频流
    pub async fn create_stream(
        &self,
        terminal_no: String,
        channel_id: u8,
        stream_type: StreamType,
    ) -> Result<String, StreamError> {
        self.create_stream_with_codec(terminal_no, channel_id, stream_type, VideoCodec::H264)
            .await
    }

    /// 创建新的视频流(带编码格式)
    pub async fn create_stream_with_codec(
        &self,
        terminal_no: String,
        channel_id: u8,
        stream_type: StreamType,
        video_codec: VideoCodec,
    ) -> Result<String, StreamError> {
        let stream_id = StreamId::new(&terminal_no, channel_id).into_string();

        let stream_info = VideoStreamInfo {
            stream_id: stream_id.clone(),
            terminal_no: terminal_no.clone(),
            channel_id,
            stream_type,
            video_codec,
            audio_codec: Some(super::AudioCodec::G711A),
            resolution: None,
            framerate: None,
            bitrate: None,
            online: true,
            client_count: 0,
            last_activity_at: Some(SystemTime::now()),
        };

        let mut streams = self.streams.write().await;
        streams.insert(stream_id.clone(), stream_info);

        // P3: 同步在 MediaHub 中注册流（确保 subscribe 不会报 "NotFound"）
        if let Err(e) = self.media_hub.create_stream(stream_id.clone()).await {
            if !matches!(e, super::media_hub::StreamError::AlreadyExists(_)) {
                warn!(
                    "[P3] MediaHub create_stream failed for {}: {}",
                    stream_id, e
                );
            }
        }

        info!("Created stream: {} (type: {:?})", stream_id, stream_type);
        Ok(stream_id)
    }

    /// 删除视频流
    ///
    /// 同步清理 VideoStreamManager 与 MediaHub 的流状态，避免状态不一致。
    pub async fn remove_stream(&self, stream_id: &str) -> Result<(), StreamError> {
        let mut streams = self.streams.write().await;
        if let Some(removed) = streams.remove(stream_id) {
            info!(
                "[VSM-DISC] stream removed: stream_id={} terminal_no={} channel={} online={} client_count={} codec={:?}",
                stream_id, removed.terminal_no, removed.channel_id,
                removed.online, removed.client_count, removed.video_codec
            );
            // 同步清理 MediaHub 中的对应流（避免僵尸流占用 broadcast channel）
            if let Err(e) = self.media_hub.remove_stream(stream_id).await {
                if !matches!(e, super::media_hub::StreamError::NotFound(_)) {
                    warn!(
                        "[VSM-DISC] MediaHub remove_stream failed for {}: {:?}",
                        stream_id, e
                    );
                }
            }
            // 清理质量统计
            self.latency_stats.write().await.remove(stream_id);
            self.quality_scores.write().await.remove(stream_id);
            self.drop_frame_stats.write().await.remove(stream_id);
            self.framerate_stats.write().await.remove(stream_id);
            self.pts_offset.write().await.remove(stream_id);
            Ok(())
        } else {
            warn!(
                "[VSM-DISC] remove_stream failed (not found): stream_id={}",
                stream_id
            );
            Err(StreamError::StreamNotFound(stream_id.to_string()))
        }
    }

    /// 获取流信息
    ///
    /// 从 MediaHub 同步真实的 online 状态与 subscriber_count，避免 VSM 本地状态滞后。
    pub async fn get_stream(&self, stream_id: &str) -> Option<VideoStreamInfo> {
        let mut streams = self.streams.write().await;
        if let Some(stream) = streams.get_mut(stream_id) {
            // 从 MediaHub 同步真实状态
            let exists_in_hub = self.media_hub.stream_exists(stream_id).await;
            if !exists_in_hub {
                // MediaHub 已清理但 VSM 仍保留 → 流已离线
                stream.online = false;
                stream.client_count = 0;
            } else {
                // 同步真实的订阅者计数
                let active_streams = self.media_hub.list_active_streams().await;
                if !active_streams.contains(&stream_id.to_string()) {
                    stream.online = false;
                }
            }
        }
        streams.get(stream_id).cloned()
    }

    /// 获取所有流
    ///
    /// 返回前从 MediaHub 同步真实状态，确保 API 响应的 online/client_count 准确。
    pub async fn get_all_streams(&self) -> Vec<VideoStreamInfo> {
        let active_streams = self.media_hub.list_active_streams().await;
        let active_set: std::collections::HashSet<String> = active_streams.into_iter().collect();

        let mut streams = self.streams.write().await;
        for stream in streams.values_mut() {
            let in_hub = active_set.contains(&stream.stream_id);
            if !in_hub {
                stream.online = false;
                stream.client_count = 0;
            }
        }
        streams.values().cloned().collect()
    }

    /// P3: 客户端订阅流 — 通过 MediaHub 统一路由
    ///
    /// 返回 broadcast::Receiver<AvPacket>，自动包含 GOP 缓存快照用于冷启动加速。
    /// 不再使用 mpsc channel，避免双路由帧复制。
    pub async fn subscribe_stream(
        &self,
        _client_id: String,
        stream_id: String,
    ) -> Result<tokio::sync::broadcast::Receiver<super::media_hub::AvPacket>, StreamError> {
        // 自动创建流（如不存在）
        {
            let mut streams = self.streams.write().await;
            if !streams.contains_key(&stream_id) {
                let (dev_id, ch_id) = parse_stream_id(&stream_id);
                let stream_info = VideoStreamInfo {
                    stream_id: stream_id.clone(),
                    terminal_no: dev_id,
                    channel_id: ch_id,
                    stream_type: StreamType::JT1078,
                    video_codec: VideoCodec::H264,
                    audio_codec: Some(AudioCodec::G711A),
                    resolution: None,
                    framerate: None,
                    bitrate: None,
                    online: true,
                    client_count: 0,
                    last_activity_at: Some(SystemTime::now()),
                };
                streams.insert(stream_id.clone(), stream_info);
                info!("Auto-created stream on subscribe: {}", stream_id);
            }
        }

        // P3: 通过 MediaHub 统一订阅（广播模式 + GOP 缓存）
        let (rx, _gop_snapshot) = self
            .media_hub
            .subscribe(&stream_id)
            .await
            .map_err(|e| StreamError::InternalError(e.to_string()))?;

        // 更新流的客户端计数与活动状态
        let mut streams = self.streams.write().await;
        if let Some(stream) = streams.get_mut(&stream_id) {
            stream.client_count += 1;
            stream.last_activity_at = Some(SystemTime::now());
            if !stream.online {
                stream.online = true;
                info!(
                    "[VSM-SUB] Reactivating stream to online on subscribe: stream_id={}",
                    stream_id
                );
            }
        }

        info!(
            "[VSM-SUB] Subscribed to stream {} via MediaHub (broadcast)",
            stream_id
        );
        Ok(rx)
    }

    /// 更新流的编码格式
    pub async fn update_stream_codec(
        &self,
        stream_id: &str,
        video_codec: VideoCodec,
    ) -> Result<(), StreamError> {
        let mut streams = self.streams.write().await;
        if let Some(stream) = streams.get_mut(stream_id) {
            stream.video_codec = video_codec;
            info!("Updated stream {} codec to {:?}", stream_id, video_codec);
            Ok(())
        } else {
            Err(StreamError::StreamNotFound(stream_id.to_string()))
        }
    }

    /// P3: 订阅流(简化版) — 通过 MediaHub 统一路由
    ///
    /// 返回 broadcast::Receiver<AvPacket>，MediaHub 自动提供 GOP 缓存快照。
    pub async fn subscribe_stream_simple(
        &self,
        stream_id: &str,
        _client_id: &str,
    ) -> Result<tokio::sync::broadcast::Receiver<super::media_hub::AvPacket>, StreamError> {
        self.subscribe_stream(_client_id.to_string(), stream_id.to_string())
            .await
    }

    /// P3: 订阅流并提供 GOP 快照（冷启动加速）
    ///
    /// MediaHub 内置 GOP 缓存，subscribe() 即返回 Option<Vec<AvPacket>> GOP 快照。
    /// 无需再从 jt1078_handler 获取 GOP。
    pub async fn subscribe_with_gop_snapshot(
        &self,
        stream_id: &str,
        client_id: &str,
    ) -> Result<
        (
            tokio::sync::broadcast::Receiver<super::media_hub::AvPacket>,
            Option<Vec<super::media_hub::AvPacket>>,
        ),
        StreamError,
    > {
        // 自动创建流（如不存在）
        {
            let mut streams = self.streams.write().await;
            if !streams.contains_key(stream_id) {
                let (dev_id, ch_id) = parse_stream_id(stream_id);
                let stream_info = VideoStreamInfo {
                    stream_id: stream_id.to_string(),
                    terminal_no: dev_id,
                    channel_id: ch_id,
                    stream_type: StreamType::JT1078,
                    video_codec: VideoCodec::H264,
                    audio_codec: Some(AudioCodec::G711A),
                    resolution: None,
                    framerate: None,
                    bitrate: None,
                    online: true,
                    client_count: 0,
                    last_activity_at: Some(SystemTime::now()),
                };
                streams.insert(stream_id.to_string(), stream_info);
                info!(
                    "[P3] Auto-created stream on subscribe_with_gop: {}",
                    stream_id
                );
            }
        }

        let (rx, gop_snapshot) = self
            .media_hub
            .subscribe(stream_id)
            .await
            .map_err(|e| StreamError::InternalError(e.to_string()))?;

        // 更新流的客户端计数与活动状态
        let mut streams = self.streams.write().await;
        if let Some(stream) = streams.get_mut(stream_id) {
            stream.client_count += 1;
            stream.last_activity_at = Some(SystemTime::now());
            if !stream.online {
                stream.online = true;
                info!(
                    "[VSM-SUB] Reactivating stream to online on subscribe_with_gop: stream_id={}",
                    stream_id
                );
            }
        }

        if gop_snapshot.is_some() {
            info!(
                "[P3 GOP-SNAPSHOT] Cold-start: {} received {} GOP frames for stream {}",
                client_id,
                gop_snapshot.as_ref().map(|g| g.len()).unwrap_or(0),
                stream_id
            );
        }

        Ok((rx, gop_snapshot))
    }

    /// P3: 客户端取消订阅
    ///
    /// 注意：MediaHub 使用 broadcast channel，Receiver drop 自动退订。
    /// 此方法仅更新 client_count 统计（best-effort）。
    pub async fn unsubscribe_stream(&self, _client_id: &str, stream_id: &str) {
        // 更新流的客户端计数
        let mut streams = self.streams.write().await;
        if let Some(stream) = streams.get_mut(stream_id) {
            let prev_count = stream.client_count;
            stream.client_count = stream.client_count.saturating_sub(1);
            info!(
                "[VSM-DISC] unsubscribe: client={} stream_id={} client_count {} -> {} online={}",
                _client_id, stream_id, prev_count, stream.client_count, stream.online
            );
        } else {
            warn!(
                "[VSM-DISC] unsubscribe: stream NOT FOUND client={} stream_id={}",
                _client_id, stream_id
            );
        }

        // MediaHub broadcast Receiver 在 drop 时自动取消订阅，无需显式操作
    }

    /// 处理JT1078视频帧（使用实际设备ID）
    /// 支持JT1078原始帧和RTP封装帧两种格式
    ///
    /// # P1 增强
    /// - 终端指纹自动学习：每次收到帧时提取特征并更新指纹库
    /// - H.265 自动检测：检测 data_type bit4 标记或码流特征
    /// # P2 增强
    /// - 端到端监控：帧接收统计、发布成功率、GOP缓存状态
    pub async fn handle_jt1078_frame(
        &self,
        data: &[u8],
        terminal_no: &str,
    ) -> Result<(), StreamError> {
        if data.len() < 4 {
            return Err(StreamError::InvalidData("Frame too short".to_string()));
        }

        // 检测协议类型：JT1078帧以"01cd"(0x30316364)开头，RTP包以0x80开头
        let is_jt1078 = data[0] == 0x30 && data[1] == 0x31 && data[2] == 0x63 && data[3] == 0x64;
        let is_rtp = (data[0] & 0xC0) == 0x80 && (data[0] & 0x3F) <= 31;

        // [P2监控] 记录帧接收统计
        let frame_start = std::time::Instant::now();
        let frame_size = data.len();

        crate::utils::log::debug_event(
            "C",
            "VideoStreamManager handle_jt1078_frame",
            serde_json::json!({
                "terminal_no": terminal_no,
                "frame_len": data.len(),
                "is_jt1078": is_jt1078,
                "is_rtp": is_rtp,
                "first4": format!("0x{:08X}", u32::from_be_bytes([data[0], data[1], data[2], data[3]])),
            }),
        );

        let (_channel_id, stream_id) = if is_jt1078 && data.len() >= 16 {
            // JT1078-2016标准：逻辑通道号为字节5的低5位(范围1-39)
            let raw_ch = data[5] & 0x1F;
            // 使用帧头中的实际通道号，自动识别所有通道(ch1, ch2, ch3...)
            let ch = if raw_ch == 0 { 1u8 } else { raw_ch };
            let actual_stream_id = format!("{}_ch{}", terminal_no, ch);
            info!(
                "[JT1078-CHANNEL] device={} raw_channel={} -> effective_channel={} stream_id={}",
                terminal_no, raw_ch, ch, actual_stream_id
            );
            (ch, actual_stream_id)
        } else if is_rtp && data.len() >= 12 {
            let ssrc = u32::from_be_bytes([data[8], data[9], data[10], data[11]]);
            (0, format!("{}_ssrc_{}", terminal_no, ssrc))
        } else {
            return Err(StreamError::InvalidData(
                "Unknown protocol format".to_string(),
            ));
        };

        // [P0修复] 检查流注册与 online 状态 — 未注册时自动创建，确保前端列表可见
        {
            // 从 JT1078 data_type 推断编码: 0x1x=H264, 0x2x=H265, 默认 H264
            let codec = if is_jt1078 && data.len() >= 8 {
                match data[7] & 0xF0 {
                    0x20 => VideoCodec::H265,
                    _ => VideoCodec::H264,
                }
            } else {
                VideoCodec::H264
            };
            let video_codec = codec;

            let mut streams = self.streams.write().await;
            match streams.get_mut(&stream_id) {
                None => {
                    let stream_info = VideoStreamInfo {
                        stream_id: stream_id.clone(),
                        terminal_no: terminal_no.to_string(),
                        channel_id: _channel_id,
                        stream_type: StreamType::JT1078,
                        video_codec,
                        audio_codec: Some(AudioCodec::G711A),
                        resolution: None,
                        framerate: None,
                        bitrate: None,
                        online: true,
                        client_count: 0,
                        last_activity_at: Some(SystemTime::now()),
                    };
                    streams.insert(stream_id.clone(), stream_info);
                    info!(
                        "[VSM-STREAM] Auto-created stream on frame arrival: stream_id={} terminal_no={} channel={} codec={:?}",
                        stream_id, terminal_no, _channel_id, video_codec
                    );
                    if let Err(e) = self.media_hub.create_stream(stream_id.clone()).await {
                        if !matches!(e, super::media_hub::StreamError::AlreadyExists(_)) {
                            warn!("[VSM-STREAM] MediaHub create_stream failed: {}", e);
                        }
                    }
                },
                Some(s) if !s.online => {
                    warn!(
                        "[VSM-STREAM] frame received but stream OFFLINE: stream_id={} terminal_no={} (reactivating)",
                        stream_id, terminal_no
                    );
                    s.online = true;
                    s.last_activity_at = Some(SystemTime::now());
                },
                Some(s) => {
                    s.last_activity_at = Some(SystemTime::now());
                    debug!(
                        "[VSM-STREAM] frame for active stream: stream_id={} terminal_no={}",
                        stream_id, terminal_no
                    );
                },
            }
        }

        // P1: 终端指纹自动学习（每个GT1078帧都提取特征）
        if is_jt1078 && data.len() >= 16 {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let features = super::terminal_fingerprint::extract_features(
                data,
                if data.len() >= 20 { 20 } else { 17 },
            );
            super::terminal_fingerprint::TerminalFingerprintStore::global()
                .learn(terminal_no, &features, now)
                .await;
        }

        // P1: H.265 检测 — 多层策略
        //   L1: data_type bit4 (厂商扩展，锐明等)
        //   L2: 已注册的流信息 codec
        //   L3: 码流特征自检测（h265_nalu::is_h265_bitstream）
        let codec = if is_jt1078 && data.len() >= 5 {
            let mut detected = VideoCodec::H264;

            // L1: 厂商扩展标记
            let data_type = data[4];
            if (data_type & 0x10) != 0 {
                detected = VideoCodec::H265;
                tracing::debug!(
                    "[H265-DETECT] device={} stream={} detected via data_type bit4",
                    terminal_no,
                    stream_id
                );
            }

            // L2: 已注册流信息（最高优先级，覆盖L1）
            let info_codec = {
                let streams = self.streams.read().await;
                streams.get(&stream_id).map(|s| s.video_codec)
            };
            if let Some(registered_codec) = info_codec {
                if registered_codec != detected {
                    tracing::debug!(
                        "[H265-DETECT] stream {} codec {:?} overrides {:?}",
                        stream_id,
                        registered_codec,
                        detected
                    );
                }
                registered_codec
            } else {
                detected
            }
        } else {
            VideoCodec::H264
        };

        // --- 修复: 收到帧时，强制将流状态更新为在线 ---
        {
            let mut streams = self.streams.write().await;
            if let Some(stream) = streams.get_mut(&stream_id) {
                if !stream.online {
                    info!(
                        "[VSM-STREAM] Reactivating stream to online: stream_id={} (was offline due to stop/disconnect)",
                        stream_id
                    );
                    stream.online = true;
                }
                // 更新最后活动时间
                stream.last_activity_at = Some(SystemTime::now());
            }
        }

        if is_jt1078 {
            // 处理JT1078原始帧
            if let Some(frame) = self.jt1078_handler.process_frame(data).await {
                // P1.2: 从 JT1078 帧头提取 PTS
                // 国标帧：8B 时间戳（ms）天然单调递增，直接作为 PTS；
                // 厂商变体：回退 last_frame_interval 毫秒累积计算替代墙钟
                let frame_pts = if let Some(std_h) =
                    crate::protocols::jt1078::StdJt1078Header::parse(data)
                {
                    std_h.timestamp.unwrap_or(0)
                } else if data.len() >= 15 {
                    let interval_ms = Jt1078Header::from_bytes(data)
                        .map(|h| h.last_frame_interval as u64)
                        .unwrap_or(0);
                    let mut offsets = self.pts_offset.write().await;
                    let entry = offsets.entry(stream_id.clone()).or_insert(0);
                    *entry += interval_ms.max(1);
                    *entry
                } else {
                    0
                };
                crate::utils::log::debug_event(
                    "D",
                    "JT1078 frames decoded",
                    serde_json::json!({
                        "terminal_no": terminal_no,
                        "stream_id": stream_id,
                        "frame_count": 1,
                        "codec": format!("{:?}", codec),
                        "pts": frame_pts,
                    }),
                );
                // 更新流帧率统计（修复：JT1078路径此前绕过update_framerate）
                self.update_framerate(&stream_id).await;
                self.push_processed_frames(&stream_id, vec![frame], codec, frame_pts)
                    .await;
            } else {
                // [P0修复] 帧解析失败 — 升级为 warn 级别，便于排查黑屏/花屏
                warn!(
                    "[VSM-FRAME] process_frame returned None (frame dropped): stream_id={} terminal_no={} data_len={} data_type_hex={:02X} header_first4={:02X}{:02X}{:02X}{:02X}",
                    stream_id,
                    terminal_no,
                    data.len(),
                    if data.len() > 4 { data[4] } else { 0 },
                    if data.len() > 0 { data[0] } else { 0 },
                    if data.len() > 1 { data[1] } else { 0 },
                    if data.len() > 2 { data[2] } else { 0 },
                    if data.len() > 3 { data[3] } else { 0 },
                );
            }
        } else if is_rtp {
            // 处理RTP封装帧（GB/T 28181：PS 解复用优先，单包可能产出 0..n 帧）
            if let Ok(frames) = self.gb28181_handler.process_rtp_packet_multi(data).await {
                for frame in frames {
                    self.update_framerate(&stream_id).await;
                    self.push_frame_to_subscribers(&stream_id, frame).await;
                }
            }
        }

        // [P2监控] 记录帧处理完成统计
        let process_time = frame_start.elapsed();
        if process_time.as_millis() > 100 {
            // 处理时间超过100ms时告警
            warn!(
                "[VIDEO-PERF] Slow frame processing: stream_id={}, size={}B, time={}ms",
                stream_id,
                frame_size,
                process_time.as_millis()
            );
        } else {
            debug!(
                "[VIDEO-PERF] Frame processed: stream_id={}, size={}B, time={}ms",
                stream_id,
                frame_size,
                process_time.as_millis()
            );
        }

        // [视频质量监控] 更新延迟和帧率统计
        self.update_quality_stats(&stream_id, process_time.as_millis() as u64)
            .await;

        Ok(())
    }

    /// [视频质量监控] 更新视频质量统计
    async fn update_quality_stats(&self, stream_id: &str, process_time_ms: u64) {
        let mut latency = self.latency_stats.write().await;
        let current_latency = latency.get(stream_id).copied().unwrap_or(0);
        // 使用移动平均（平滑处理）
        let new_latency = if current_latency == 0 {
            process_time_ms
        } else {
            (current_latency * 9 + process_time_ms) / 10 // 90%旧值 + 10%新值
        };
        latency.insert(stream_id.to_string(), new_latency);

        // 计算质量评分（基于延迟）
        let mut scores = self.quality_scores.write().await;
        let score = if new_latency < 50 {
            100 // 优秀
        } else if new_latency < 100 {
            90 // 良好
        } else if new_latency < 200 {
            70 // 一般
        } else if new_latency < 500 {
            50 // 较差
        } else {
            30 // 差
        };
        scores.insert(stream_id.to_string(), score);

        debug!(
            "[VIDEO-QUALITY] stream_id={}, avg_latency={}ms, quality_score={}/100",
            stream_id, new_latency, score
        );
    }

    /// [视频质量监控] 获取所有流的质量统计
    pub async fn get_quality_stats(&self) -> HashMap<String, serde_json::Value> {
        let latency = self.latency_stats.read().await;
        let drop_frames = self.drop_frame_stats.read().await;
        let scores = self.quality_scores.read().await;

        let mut result = HashMap::new();
        for (stream_id, score) in scores.iter() {
            result.insert(
                stream_id.clone(),
                serde_json::json!({
                    "stream_id": stream_id,
                    "avg_latency_ms": latency.get(stream_id).copied().unwrap_or(0),
                    "drop_frames": drop_frames.get(stream_id).copied().unwrap_or(0),
                    "quality_score": score,
                }),
            );
        }
        result
    }

    /// 推送处理后的帧序列到订阅者
    ///
    /// # P1增强: 全链路数据流 (H.264/H.265 NALU → WebSocket 透传 → 前端播放器)
    /// ```text
    /// GOP buffer raw bytes → codec dispatch →
    ///   h264: h264_nalu::classify_h264_frame_with_info()
    ///   h265: h265_nalu::classify_h265_frame_with_info()
    ///   → VideoFrame { frame_type, codec, timestamp, data, sequence }
    ///   → push_frame_to_subscribers() [双路由: mpsc订阅者 + MediaHub]
    ///   → MediaHub [broadcast + GOP缓存 + SPS/PPS/VPS参数集]
    ///   → VideoWsHandler [WebSocket JSON元数据 + 二进制 NALU]
    ///   → 前端播放器 [MSE/WASM解码器渲染]
    /// ```
    async fn push_processed_frames(
        &self,
        stream_id: &str,
        frames: Vec<Vec<u8>>,
        codec: VideoCodec,
        base_pts: u64,
    ) {
        // P1.2: 使用设备 JT1078 帧头时间戳（单调累积），替代墙钟 PTS
        // 每帧递增 33ms（~30fps）以区分帧间时序，在 90kHz 时基下为 t0+33ms
        let pts_base = if base_pts > 0 {
            base_pts
        } else {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or_else(|e| {
                    tracing::warn!("System time before UNIX epoch: {}, using 0", e);
                    0
                })
        };

        for (i, frame_data) in frames.iter().enumerate() {
            // P1: H.265/H.264 按 codec 分发到各自的 NAL 解析管线
            let is_h264 = super::h264_nalu::is_h264_bitstream(frame_data);
            let is_h265 = if !is_h264 {
                super::h265_nalu::is_h265_bitstream(frame_data)
            } else {
                false
            };

            if !is_h264 && !is_h265 {
                // 非视频数据 → 按音频处理
                let audio_frame = VideoFrame {
                    frame_type: VideoFrameType::AudioFrame,
                    timestamp: pts_base + i as u64 * 33,
                    data: bytes::Bytes::from(frame_data.clone()),
                    sequence: i as u32,
                    codec,
                };
                self.push_audio_frame_to_subscribers(stream_id, audio_frame)
                    .await;
                continue;
            }

            let (frame_type_opt, _pipeline_label, _param_count) = if is_h265 {
                // P1: H.265 管线
                let (ft, nalus) = super::h265_nalu::classify_h265_frame_with_info(frame_data);
                let pc = nalus.iter().filter(|n| n.is_parameter_set()).count();
                if pc > 0 {
                    tracing::debug!(
                        "[H265-PIPELINE] stream={} frame[{}] type={:?} nalus={} params={}",
                        stream_id,
                        i,
                        ft,
                        nalus.len(),
                        pc
                    );
                }
                (ft, "H265", pc)
            } else {
                // H.264 管线（原有逻辑）
                let (ft, nalus) = super::h264_nalu::classify_h264_frame_with_info(frame_data);
                let pc = nalus.iter().filter(|n| n.is_parameter_set()).count();
                if pc > 0 {
                    tracing::debug!(
                        "[H264-PIPELINE] stream={} frame[{}] type={:?} nalus={} params={}",
                        stream_id,
                        i,
                        ft,
                        nalus.len(),
                        pc
                    );
                }
                (ft, "H264", pc)
            };

            let frame_type = match frame_type_opt {
                Some(ft) => ft,
                None => {
                    // [P0修复] NALU 分类失败 — 仅在载荷中发现 SPS/IDR 起始码时才判定为 I 帧，
                    // 否则一律按 P 帧处理（is_keyframe=false）。
                    // 此前把每批首帧盲猜为 I 帧，GOP 中段接入时 P 帧被当作 GOP 起点，
                    // 前端 WebCodecs 以 P 帧起解 → 花屏。
                    let guessed = if contains_keyframe_evidence(frame_data) {
                        VideoFrameType::IFrame
                    } else {
                        VideoFrameType::PFrame
                    };
                    warn!(
                        "[VSM-FRAME] NALU classification FAILED, using evidence-based fallback ({:?}): stream_id={} frame_idx={} data_len={} first_bytes={:02X}{:02X}{:02X}{:02X}",
                        guessed, stream_id, i, frame_data.len(),
                        if !frame_data.is_empty() { frame_data[0] } else { 0 },
                        if frame_data.len() > 1 { frame_data[1] } else { 0 },
                        if frame_data.len() > 2 { frame_data[2] } else { 0 },
                        if frame_data.len() > 3 { frame_data[3] } else { 0 },
                    );
                    guessed
                }
            };

            let frame = VideoFrame {
                frame_type,
                timestamp: pts_base + i as u64 * 33,
                data: bytes::Bytes::from(frame_data.clone()),
                sequence: i as u32,
                codec,
            };

            self.push_frame_to_subscribers(stream_id, frame.clone())
                .await;

            let flv_mgr = self.flv_manager.clone();
            let hls_mgr = self.hls_manager.clone();
            let rtmp_mgr = self.rtmp_manager.clone();

            let flv_stream_id = stream_id.to_string();
            let flv_frame = frame.clone();
            tokio::spawn(async move {
                crate::utils::log::debug_event(
                    "D",
                    "push frame to FLV",
                    serde_json::json!({
                        "stream_id": flv_stream_id,
                        "frame_type": format!("{:?}", flv_frame.frame_type),
                        "frame_len": flv_frame.data.len(),
                    }),
                );
                if let Err(e) = flv_mgr.push_frame(&flv_stream_id, &flv_frame).await {
                    debug!("FLV push failed for {}: {}", flv_stream_id, e);
                }
            });

            let hls_stream_id = stream_id.to_string();
            let hls_frame = frame.clone();
            tokio::spawn(async move {
                crate::utils::log::debug_event(
                    "D",
                    "push frame to HLS",
                    serde_json::json!({
                        "stream_id": hls_stream_id,
                        "frame_type": format!("{:?}", hls_frame.frame_type),
                        "frame_len": hls_frame.data.len(),
                    }),
                );
                if let Err(e) = hls_mgr.push_frame(&hls_stream_id, &hls_frame).await {
                    debug!("HLS push failed for {}: {}", hls_stream_id, e);
                }
            });

            let rtmp_stream_id = stream_id.to_string();
            let rtmp_frame = frame.clone();
            tokio::spawn(async move {
                if let Err(e) = rtmp_mgr.push_frame(&rtmp_stream_id, &rtmp_frame).await {
                    debug!("RTMP push failed for {}: {}", rtmp_stream_id, e);
                }
            });
        }
    }

    /// P3: 推送音频帧到 MediaHub（统一广播路由）
    async fn push_audio_frame_to_subscribers(&self, stream_id: &str, frame: VideoFrame) {
        let av_packet = super::media_hub::AvPacket {
            stream_id: stream_id.to_string(),
            data: frame.data,
            pts: frame.timestamp,
            dts: frame.timestamp,
            is_keyframe: false,
            packet_type: super::media_hub::PacketType::Audio(super::media_hub::CodecType::G711A),
            sequence: frame.sequence,
            received_at: std::time::Instant::now(),
            nalu_units: None,
        };
        if let Err(e) = self.media_hub.handle_packet(av_packet).await {
            warn!(
                "[P3] Failed to push audio frame to MediaHub for stream {}: {}",
                stream_id, e
            );
        }
    }

    /// P3: 推送帧到 MediaHub（统一广播路由，移除 mpsc 双路由）
    async fn push_frame_to_subscribers(&self, stream_id: &str, frame: VideoFrame) {
        // P3: 仅通过 MediaHub 广播，移除旧 mpsc 循环
        // H.265 检测逻辑已在 handle_jt1078_frame 中处理
        let codec = match frame.codec {
            VideoCodec::H265 => super::media_hub::CodecType::H265,
            _ => super::media_hub::CodecType::H264,
        };
        let av_packet = super::media_hub::AvPacket {
            stream_id: stream_id.to_string(),
            data: frame.data,
            pts: frame.timestamp,
            dts: frame.timestamp,
            is_keyframe: frame.frame_type == VideoFrameType::IFrame,
            packet_type: super::media_hub::PacketType::Video(codec),
            sequence: frame.sequence,
            received_at: std::time::Instant::now(),
            nalu_units: None,
        };
        if let Err(e) = self.media_hub.handle_packet(av_packet).await {
            warn!(
                "[P3] Failed to push frame to MediaHub for stream {}: {}",
                stream_id, e
            );
        }
    }

    /// 获取JT1078处理器
    pub fn jt1078_handler(&self) -> &Jt1078StreamHandler {
        &self.jt1078_handler
    }

    /// 获取GB28181处理器
    pub fn gb28181_handler(&self) -> &Gb28181StreamHandler {
        &self.gb28181_handler
    }

    /// 控制流
    pub async fn control_stream(
        &self,
        stream_id: &str,
        command: StreamCommand,
    ) -> Result<(), StreamError> {
        let streams = self.streams.read().await;
        if !streams.contains_key(stream_id) {
            return Err(StreamError::StreamNotFound(stream_id.to_string()));
        }
        drop(streams);

        match command {
            StreamCommand::Start => {
                info!("Starting stream: {}", stream_id);
            },
            StreamCommand::Pause => {
                info!("Pausing stream: {}", stream_id);
            },
            StreamCommand::Stop => {
                info!("Stopping stream: {}", stream_id);
            },
            StreamCommand::SwitchChannel(channel) => {
                info!("Switching stream {} to channel {}", stream_id, channel);
            },
            StreamCommand::AdjustBitrate(bitrate) => {
                info!("Adjusting stream {} bitrate to {} kbps", stream_id, bitrate);
            },
            StreamCommand::Capture => {
                info!("Capturing frame from stream: {}", stream_id);
            },
        }

        Ok(())
    }

    /// P3: 获取统计信息（MediaHub 统一路由后简化）
    pub async fn get_statistics(&self) -> StreamStatistics {
        let streams = self.streams.read().await;

        let total_streams = streams.len();
        let active_streams = streams.values().filter(|s| s.online).count();
        // P3: client_count 仅作估计值（broadcast 模式下精确计数需从 MediaHub 获取）
        let total_clients: usize = streams.values().map(|s| s.client_count as usize).sum();
        let total_subscriptions = total_clients; // 简化：1 client = 1 subscription

        StreamStatistics {
            total_streams,
            active_streams,
            total_clients,
            total_subscriptions,
        }
    }

    /// 检查流是否存在
    ///
    /// 同时检查 VSM 和 MediaHub，任一存在即返回 true（避免 MediaHub 单独清理后 VSM 误判）。
    pub async fn stream_exists(&self, stream_id: &str) -> bool {
        let streams = self.streams.read().await;
        if streams.contains_key(stream_id) {
            true
        } else {
            // VSM 中不存在，检查 MediaHub（可能流在 MediaHub 自动创建）
            self.media_hub.stream_exists(stream_id).await
        }
    }

    /// P3: 停止所有流
    ///
    /// 同步停止 VSM 与 MediaHub 中的所有流，避免 MediaHub 残留活跃流。
    pub async fn stop_all_streams(&self) {
        let mut streams = self.streams.write().await;
        let total = streams.len();
        let stream_ids: Vec<String> = streams.keys().cloned().collect();
        for stream in streams.values_mut() {
            let was_online = stream.online;
            stream.online = false;
            stream.client_count = 0;
            info!(
                "[VSM-DISC] stop_all: stream_id={} terminal_no={} was_online={} -> online=false client_count=0",
                stream.stream_id, stream.terminal_no, was_online
            );
        }
        drop(streams); // 释放写锁，允许 MediaHub 操作

        // 同步清理 MediaHub 中对应的所有流
        for stream_id in &stream_ids {
            if let Err(e) = self.media_hub.remove_stream(stream_id).await {
                if !matches!(e, super::media_hub::StreamError::NotFound(_)) {
                    warn!(
                        "[VSM-DISC] MediaHub remove_stream failed during stop_all for {}: {:?}",
                        stream_id, e
                    );
                }
            }
        }

        info!(
            "[VSM-DISC] stop_all_streams complete: {} streams stopped (VSM + MediaHub)",
            total
        );
    }

    /// 清理不活动的流
    ///
    /// 修复：仅清理非在线、无客户端且超过一定时间未活动的流，避免误清理活跃流。
    /// 同步清理 MediaHub 中的对应流，避免僵尸流占用 broadcast channel。
    pub async fn cleanup_inactive_streams(&self) {
        let mut streams = self.streams.write().await;
        let now = SystemTime::now();
        // 定义活动超时时间（例如 5 分钟）
        let activity_timeout = std::time::Duration::from_secs(300);

        let inactive_streams: Vec<String> = streams
            .iter()
            .filter(|(_, stream)| {
                // 条件：
                // 1. 非在线
                // 2. 无客户端
                // 3. 最近 5 分钟内无活动（防并发时序问题）
                let is_online = stream.online;
                let has_clients = stream.client_count > 0;

                if is_online || has_clients {
                    return false;
                }

                // 检查最后活动时间
                match stream.last_activity_at {
                    Some(last_time) => {
                        match now.duration_since(last_time) {
                            Ok(duration) => duration > activity_timeout,
                            Err(_) => false, // 时间异常，保守不删除
                        }
                    },
                    None => true, // 从未活动过，可以清理
                }
            })
            .map(|(id, _)| id.clone())
            .collect();

        let cleaned_count = inactive_streams.len();
        for stream_id in &inactive_streams {
            if let Some(removed) = streams.remove(stream_id) {
                info!(
                    "[VSM-DISC] cleanup_inactive: removed stream_id={} terminal_no={} channel={} codec={:?} (was offline, 0 clients, inactive >5min)",
                    stream_id, removed.terminal_no, removed.channel_id, removed.video_codec
                );
            }
        }
        drop(streams); // 释放写锁

        // 同步清理 MediaHub 中的对应流（避免僵尸流）
        for stream_id in &inactive_streams {
            if let Err(e) = self.media_hub.remove_stream(stream_id).await {
                if !matches!(e, super::media_hub::StreamError::NotFound(_)) {
                    warn!(
                        "[VSM-DISC] MediaHub cleanup failed for {}: {:?}",
                        stream_id, e
                    );
                }
            }
        }

        // 同步清理质量统计
        let mut latency = self.latency_stats.write().await;
        let mut scores = self.quality_scores.write().await;
        let mut drop_frames = self.drop_frame_stats.write().await;
        let mut framerate = self.framerate_stats.write().await;
        let mut pts = self.pts_offset.write().await;

        for stream_id in &inactive_streams {
            latency.remove(stream_id);
            scores.remove(stream_id);
            drop_frames.remove(stream_id);
            framerate.remove(stream_id);
            pts.remove(stream_id);
        }

        let remaining_streams = self.streams.read().await;
        let remaining = remaining_streams.len();
        let remaining_active = remaining_streams.values().filter(|s| s.online).count();
        info!(
            "[VSM-DISC] cleanup_inactive_streams: cleaned={} remaining={} (active={})",
            cleaned_count, remaining, remaining_active
        );
    }

    /// 分发帧到流
    pub async fn distribute_frame(
        &self,
        stream_id: &str,
        frame: VideoFrame,
    ) -> Result<(), StreamError> {
        {
            let streams = self.streams.read().await;
            if !streams.contains_key(stream_id) {
                return Err(StreamError::StreamNotFound(stream_id.to_string()));
            }
        }

        // 更新流活动状态
        {
            let mut streams = self.streams.write().await;
            if let Some(stream) = streams.get_mut(stream_id) {
                stream.last_activity_at = Some(SystemTime::now());
                if !stream.online {
                    stream.online = true;
                    info!(
                        "[VSM-DIST] Reactivating stream to online on distribute: stream_id={}",
                        stream_id
                    );
                }
            }
        }

        self.update_framerate(stream_id).await;
        self.push_frame_to_subscribers(stream_id, frame).await;

        Ok(())
    }

    /// 分发帧到流（忽略流不存在错误，允许动态创建）
    pub async fn distribute_frame_or_create(
        &self,
        stream_id: &str,
        frame: VideoFrame,
    ) -> Result<(), StreamError> {
        {
            let streams = self.streams.read().await;
            if !streams.contains_key(stream_id) {
                drop(streams);
                return Ok(());
            }
        }

        // 更新流活动状态
        {
            let mut streams = self.streams.write().await;
            if let Some(stream) = streams.get_mut(stream_id) {
                stream.last_activity_at = Some(SystemTime::now());
                if !stream.online {
                    stream.online = true;
                    info!(
                        "[VSM-DIST] Reactivating stream to online on distribute_or_create: stream_id={}",
                        stream_id
                    );
                }
            }
        }

        self.update_framerate(stream_id).await;
        self.push_frame_to_subscribers(stream_id, frame).await;
        Ok(())
    }

    /// 处理GB28181 RTP包并分发（PS 解复用：单包可能产出 0..n 帧）
    pub async fn handle_gb28181_rtp(&self, data: &[u8], ssrc: u32) -> Result<(), StreamError> {
        let (stream_id, frames) = self
            .gb28181_handler
            .process_rtp_with_stream_id_multi(data, ssrc)
            .await?;
        for frame in frames {
            self.distribute_frame_or_create(&stream_id, frame).await?;
        }
        Ok(())
    }

    /// 更新帧率统计
    async fn update_framerate(&self, stream_id: &str) {
        let now = std::time::Instant::now();
        let mut framerate_stats = self.framerate_stats.write().await;

        if let Some(stats) = framerate_stats.get_mut(stream_id) {
            stats.total_frames += 1;
            let elapsed = now.duration_since(stats.last_update).as_secs_f64();
            if elapsed >= 1.0 {
                stats.current_fps = (stats.total_frames as f64) / elapsed;
                stats.total_frames = 0;
                stats.last_update = now;
            }
        } else {
            framerate_stats.insert(
                stream_id.to_string(),
                FrameRateStats {
                    stream_id: stream_id.to_string(),
                    current_fps: 0.0,
                    total_frames: 1,
                    last_update: now,
                },
            );
        }

        // 更新总帧率
        let total_fps: f64 = framerate_stats.values().map(|s| s.current_fps).sum();
        let mut total = self.total_framerate.write().await;
        *total = total_fps as u64;
    }

    /// 获取总帧率 (fps)
    pub async fn get_total_framerate(&self) -> u64 {
        *self.total_framerate.read().await
    }

    /// 获取指定流的帧率
    pub async fn get_stream_framerate(&self, stream_id: &str) -> f64 {
        let framerate_stats = self.framerate_stats.read().await;
        framerate_stats
            .get(stream_id)
            .map(|s| s.current_fps)
            .unwrap_or(0.0)
    }

    /// 获取所有流的帧率信息
    pub async fn get_all_framerates(&self) -> Vec<(String, f64)> {
        let framerate_stats = self.framerate_stats.read().await;
        framerate_stats
            .iter()
            .map(|(id, s)| (id.clone(), s.current_fps))
            .collect()
    }
}

/// 流统计信息
#[derive(Debug, Clone)]
pub struct StreamStatistics {
    pub total_streams: usize,
    pub active_streams: usize,
    pub total_clients: usize,
    pub total_subscriptions: usize,
}

/// 帧率统计信息
#[derive(Debug, Clone)]
pub struct FrameRateStats {
    /// 流ID
    pub stream_id: String,
    /// 当前帧率 (fps)
    pub current_fps: f64,
    /// 累计帧数
    pub total_frames: u64,
    /// 上次更新帧率的时间
    pub last_update: std::time::Instant,
}

/// 流管理错误
#[derive(Debug, thiserror::Error)]
pub enum StreamError {
    #[error("Stream not found: {0}")]
    StreamNotFound(String),
    #[error("Invalid data: {0}")]
    InvalidData(String),
    #[error("Client not found: {0}")]
    ClientNotFound(String),
    #[error("Internal error: {0}")]
    InternalError(String),
    #[error("Parse error: {0}")]
    ParseError(String),
    #[error("Network error: {0}")]
    NetworkError(String),
    #[error("Session not found: {0}")]
    SessionNotFound(String),
}

impl From<super::gb28181_stream::StreamError> for StreamError {
    fn from(e: super::gb28181_stream::StreamError) -> Self {
        match e {
            super::gb28181_stream::StreamError::ParseError(s) => StreamError::ParseError(s),
            super::gb28181_stream::StreamError::InvalidData(s) => StreamError::InvalidData(s),
            super::gb28181_stream::StreamError::NetworkError(s) => StreamError::NetworkError(s),
            super::gb28181_stream::StreamError::SessionNotFound(s) => {
                StreamError::SessionNotFound(s)
            },
        }
    }
}

impl Default for VideoStreamManager {
    fn default() -> Self {
        Self::new()
    }
}

/// 解析 stream_id 格式: "{terminal_no}_ch{channel}" → (terminal_no, channel_id)
/// 委托给 StreamId 类型统一实现
fn parse_stream_id(stream_id: &str) -> (String, u8) {
    let sid = StreamId::from(stream_id);
    (sid.terminal_no().to_string(), sid.channel_id())
}

/// NALU 分类失败时的关键帧证据检测：
/// 扫描 H.264 起始码（00 00 01 / 00 00 00 01）后的 NALU 头，
/// 发现 SPS(0x67)/PPS(0x68)/IDR(0x65) 才认为存在关键帧证据。
/// 用于避免把损坏/非标帧盲猜为 I 帧导致 GOP 起点错误（花屏）。
fn contains_keyframe_evidence(data: &[u8]) -> bool {
    if data.len() < 4 {
        return false;
    }
    for i in 0..data.len() - 3 {
        let sc3 = data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1;
        let sc4 = data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 0 && i + 4 < data.len() && data[i + 3] == 1;
        let nal_byte = if sc4 { Some(data[i + 4]) } else if sc3 { Some(data[i + 3]) } else { None };
        if let Some(b) = nal_byte {
            let nal_type = b & 0x1F;
            // 5=IDR slice, 7=SPS, 8=PPS
            if nal_type == 5 || nal_type == 7 || nal_type == 8 {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_contains_keyframe_evidence() {
        // SPS 起始码 00 00 00 01 67 → 命中
        assert!(contains_keyframe_evidence(&[0x00, 0x00, 0x00, 0x01, 0x67, 0x42, 0x00, 0x1e]));
        // IDR 三字节起始码 00 00 01 65 → 命中
        assert!(contains_keyframe_evidence(&[0x00, 0x00, 0x01, 0x65, 0x88, 0x84]));
        // 纯 P 帧 (NALU type 1) → 不命中
        assert!(!contains_keyframe_evidence(&[0x00, 0x00, 0x00, 0x01, 0x41, 0x9a, 0x2b]));
        // 空/短数据 → 不命中
        assert!(!contains_keyframe_evidence(&[]));
        assert!(!contains_keyframe_evidence(&[0x00, 0x00, 0x01]));
    }

    #[tokio::test]
    async fn test_create_and_get_stream() {
        let manager = VideoStreamManager::new();

        let stream_id = manager
            .create_stream("device001".to_string(), 1, StreamType::JT1078)
            .await
            .expect("Failed to create stream");

        let stream = manager.get_stream(&stream_id).await;
        assert!(stream.is_some());
        assert_eq!(
            stream
                .expect("Stream should exist after creation")
                .channel_id,
            1
        );
    }

    #[tokio::test]
    async fn test_subscribe_stream() {
        let manager = VideoStreamManager::new();

        let stream_id = manager
            .create_stream("device001".to_string(), 1, StreamType::JT1078)
            .await
            .expect("Failed to create stream for subscribe test");

        let _rx = manager
            .subscribe_stream("client001".to_string(), stream_id.clone())
            .await
            .expect("Failed to subscribe to stream");

        // 验证流信息更新
        let stream = manager.get_stream(&stream_id).await;
        assert_eq!(
            stream
                .expect("Stream should exist for client count check")
                .client_count,
            1
        );

        // 取消订阅
        manager.unsubscribe_stream("client001", &stream_id).await;

        // 验证客户端计数减少
        let stream = manager.get_stream(&stream_id).await;
        assert_eq!(
            stream
                .expect("Stream should exist after unsubscribe")
                .client_count,
            0
        );
    }

    #[tokio::test]
    async fn test_get_statistics() {
        let manager = VideoStreamManager::new();

        let stats = manager.get_statistics().await;
        assert_eq!(stats.total_streams, 0);
        assert_eq!(stats.active_streams, 0);
        assert_eq!(stats.total_clients, 0);

        manager
            .create_stream("device001".to_string(), 1, StreamType::JT1078)
            .await
            .expect("Failed to create stream for statistics test");

        let stats = manager.get_statistics().await;
        assert_eq!(stats.total_streams, 1);
        assert_eq!(stats.active_streams, 1);
    }
}
