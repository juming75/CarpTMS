//! / 视频流管理器
// 统一管理所有视频流的生命周期

use super::distributors::FlvStreamManager;
use super::distributors::HlsStreamManager;
use super::gb28181_stream::Gb28181StreamHandler;
use super::jt1078::stream::Jt1078StreamHandler;
use super::media_hub::{AvPacket, CodecType, PacketType};
use super::stream_id::StreamId;
use super::{AudioCodec, StreamType, VideoCodec, VideoFrame, VideoFrameType, VideoStreamInfo};
use crate::protocols::jt1078::{Jt1078Header, Jt1078ParsedFrame};

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::RwLock;
use tracing::{debug, error, info, trace, warn};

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
    /// [视频质量监控] 延迟统计（stream_id -> 平均延迟ms）
    latency_stats: Arc<RwLock<HashMap<String, u64>>>,
    /// [视频质量监控] 丢帧统计（stream_id -> 丢帧数）
    drop_frame_stats: Arc<RwLock<HashMap<String, u64>>>,
    /// [视频质量监控] 质量评分（stream_id -> 评分0-100）
    quality_scores: Arc<RwLock<HashMap<String, u8>>>,
    /// PTS 累积偏移（stream_id -> 累计毫秒）
    /// 使用设备 JT1078 帧头的 last_frame_interval 累积计算，替代墙钟时间
    pts_offset: Arc<RwLock<HashMap<String, u64>>>,
    /// [方案B] codec 状态机锁定（stream_id -> 已锁定 VideoCodec）
    ///
    /// 与 xiaoyu 的 `StreamState.codec_locked` 对齐：
    /// 一旦从真实码流拿到 Strong 证据（SPS/PPS/VPS），就持久化锁定，
    /// 后续帧不再逐帧重判，避免 P 帧阶段（无参数集特征）反复横跳。
    /// 关键规则：
    ///   - 仅 Strong 证据可锁定
    ///   - H264 一旦锁定永不降级为 H265（H264 判定更可靠）
    ///   - H265 锁定后若出现 H264 SPS/PPS 强证据，允许升级为 H264
    codec_locks: Arc<RwLock<HashMap<String, VideoCodec>>>,
    // =====================================================================
    // ★ [阶段三] 热路径优化：last_activity 节流 + 120帧汇总统计
    // =====================================================================
    /// last_activity 写入节流（stream_id → 最后写入 UNIX 秒数）
    /// 5s 内的重复帧跳过 streams 写锁获取（每帧减少一次 RwLock<HashMap> write）
    last_activity_throttle: Arc<dashmap::DashMap<String, u64>>,
    /// 120 帧汇总统计（对齐 xiaoyu 纪律：每 ~120 帧打一条 info 汇总）
    /// key=stream_id, val=(frames_atomic, keyframes_atomic, bytes_atomic, start_instant_atomic_via_secs)
    frame_summary: Arc<dashmap::DashMap<String, (AtomicU64, AtomicU64, AtomicU64, AtomicU64)>>,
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
            latency_stats: Arc::new(RwLock::new(HashMap::new())),
            drop_frame_stats: Arc::new(RwLock::new(HashMap::new())),
            quality_scores: Arc::new(RwLock::new(HashMap::new())),
            pts_offset: Arc::new(RwLock::new(HashMap::new())),
            codec_locks: Arc::new(RwLock::new(HashMap::new())),
            last_activity_throttle: Arc::new(dashmap::DashMap::new()),
            frame_summary: Arc::new(dashmap::DashMap::new()),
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
            self.codec_locks.write().await.remove(stream_id);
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
        let (rx, _gop_snapshot, _sub_meta) = self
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

        let (rx, gop_snapshot, _sub_meta) = self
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
            // ★ [阶段一] 帧过短：非异常情况（TCP分片粘包残留），降为 debug
            debug!(
                "[VSM-ENTRY] Frame too short: terminal={} len={} (need >=4)",
                terminal_no, data.len()
            );
            return Err(StreamError::InvalidData("Frame too short".to_string()));
        }

        // 检测协议类型：JT1078帧以"01cd"(0x30316364)开头，RTP包以0x80开头
        let is_jt1078 = data[0] == 0x30 && data[1] == 0x31 && data[2] == 0x63 && data[3] == 0x64;
        let is_rtp = (data[0] & 0xC0) == 0x80 && (data[0] & 0x3F) <= 31;

        // ★ [阶段一] 每帧入口info→trace。这是之前最大的日志IO瓶颈：25fps×8车=每秒200+条格式化输出
        trace!(
            "[VSM-ENTRY] handle_jt1078_frame: terminal={} len={} protocol={} first4={:02X}{:02X}{:02X}{:02X}",
            terminal_no,
            data.len(),
            if is_jt1078 { "JT1078" } else if is_rtp { "RTP" } else { "Unknown" },
            data[0], data[1], data[2], data[3]
        );

        // [RAW-DUMP 诊断] 环境变量 CARPTMS_RAW_DUMP_DIR 设置时，把端口收到的原始帧
        // （含 JT1078 帧头，未经后端任何处理）写入指定目录，用于对比
        // "端口原始数据格式" vs "后端处理后数据格式"。最多 dump 3000 帧。
        if let Ok(dump_dir) = std::env::var("CARPTMS_RAW_DUMP_DIR") {
            static INIT_DUMP: OnceLock<bool> = OnceLock::new();
            INIT_DUMP.get_or_init(|| {
                let _ = std::fs::create_dir_all(&dump_dir);
                info!("[RAW-DUMP] 已启用原始帧 dump 到 {}", dump_dir);
                true
            });
            static RAW_DUMP_COUNT: AtomicUsize = AtomicUsize::new(0);
            let idx = RAW_DUMP_COUNT.fetch_add(1, Ordering::Relaxed);
            if idx < 3000 {
                let safe_terminal = terminal_no.replace(|c: char| !c.is_ascii_alphanumeric(), "_");
                let path = format!("{}/raw_{}_{:05}.bin", dump_dir, safe_terminal, idx);
                if let Err(e) = std::fs::write(&path, data) {
                    error!("[RAW-DUMP] write failed: {}", e);
                }
            }
        }

        // [P2监控] 记录帧接收统计
        let frame_start = std::time::Instant::now();
        let frame_size = data.len();

        // ★ [阶段三 P3-extra C] 删除每帧 debug_event(serde_json)：
        //   旧代码每帧构造 JSON Value（4 个键 + u32 格式化成 0xHHHHHHHH 字符串 + format! heap）
        //   25fps × 8ch = 每秒 200 次 300B~800B serde_json 堆分配 + ser 开销。
        //   等价日志信息已下沉到 trace!("[VSM-ENTRY] ...")（L485），
        //   且 120 帧汇总 info! 已覆盖监控需求；这里不再双写。

        let (_channel_id, stream_id) = if is_jt1078 && data.len() >= 16 {
            // [改动3] 统一用 Jt1078ParsedFrame 解析通道号，修正国标/厂商帧头布局差异：
            //   - 国标标准帧：通道号在 data[14]（logic_channel），data[5] 是 M+PT 负载类型
            //   - 厂商变体帧：通道号在 data[5] 低 5 位
            // 旧代码无条件用 `data[5] & 0x1F`，对国标帧取到的是 PT&0x1F（如 PT=96→0，PT=98→2），
            // 导致国标帧 stream_id 通道号错乱 → codec_locks 按错误 key 存取 → 锁定失效。
            let raw_ch = Jt1078ParsedFrame::parse(data)
                .map(|f| f.logic_channel())
                .unwrap_or_else(|| data[5] & 0x1F);
            // 使用帧头中的实际通道号，自动识别所有通道(ch1, ch2, ch3...)
            let ch = if raw_ch == 0 { 1u8 } else { raw_ch };
            let actual_stream_id = format!("{}_ch{}", terminal_no, ch);
            // ★ [阶段一] 每帧 channel 映射 info→trace（只在流首次创建时打印 info，其余每帧都是冗余）
            trace!(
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

        // =================================================================
        // ★ [阶段一+三] 流注册+在线维护（合并了原来两段重复的写锁）
        //   - 先读后写：99% 热路径（流已存在+刚更新过）不进入写锁
        //   - last_activity 节流：每 5s 写一次 HashMap，不再每帧写
        // =================================================================
        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);

        // [阶段三] 先读后写：尝试只读检查，99% 热路径（流已存在、在线、5s内更新过）
        // 不获取写锁，直接跳过热路径。
        let needs_write = {
            let streams = self.streams.read().await;
            match streams.get(&stream_id) {
                None => true, // 不存在，需创建 → 进写锁
                Some(s) if !s.online => true, // 离线 → 重新激活
                Some(_) => {
                    // 已存在且在线：检查 last_activity 是否已超过 5s 节流窗
                    match self.last_activity_throttle.get(&stream_id) {
                        Some(v) if now_secs - *v < 5 => false, // 节流窗内 → 跳过写锁
                        _ => true, // 超过 5s 或 首次记录 → 需要写
                    }
                }
            }
        };

        if needs_write {
            // ★ [沪A88888修复 v3.0] 初始编码固定为 H264，不信任任何标志位。
            let video_codec = VideoCodec::H264;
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
                    // 初始化 120 帧汇总计数器
                    self.frame_summary.insert(
                        stream_id.clone(),
                        (AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(now_secs)),
                    );
                    self.last_activity_throttle.insert(stream_id.clone(), now_secs);
                },
                Some(s) => {
                    if !s.online {
                        info!(
                            "[VSM-STREAM] Reactivating stream to online: stream_id={} (was offline)",
                            stream_id
                        );
                        s.online = true;
                    }
                    s.last_activity_at = Some(SystemTime::now());
                    drop(streams); // 尽早释放写锁
                    // 记录节流时间戳（DashMap 无锁化，不跟 RwLock 串行）
                    self.last_activity_throttle.insert(stream_id.clone(), now_secs);
                },
            }
        } else {
            // 热路径：节流窗内，无需任何写锁 — 直接跳过
            trace!(
                "[VSM-STREAM] THROTTLE-HIT stream={} last_write={}s ago",
                stream_id, now_secs - self.last_activity_throttle.get(&stream_id).map(|v| *v).unwrap_or(0)
            );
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

        // P1: H.265 检测 v2.0 — 真实码流证据优先（修复沪A88888误判）
        //   L0: 码流双向检测（detect_codec_from_bitstream，最高优先级，强证据可推翻一切）
        //   L1: 已注册的流信息 codec（次高，仅码流无Strong证据时生效）
        //   L2: data_type bit4 (厂商扩展) — 仅 L0+L1 都无有效信息时兜底
        //
        // ★ 旧逻辑问题：L1 厂商标志如果先设为 H265，就直接跳过 L3 码流检测，
        //                导致真实 H.264 数据（含SPS=7）永远无法纠错 → 前端永远黑屏闪烁
        // [方案B] Codec 状态机锁定（对齐 xiaoyu StreamState.codec_locked）
        //
        // 核心思路：codec 判定不应每帧重新表决（无状态），而应「一次 Strong 证据锁定，
        // ★ [P0-2 严格 1:1 对齐 xiaoyu]
        //   xiaoyu 只有「单层 StreamState.sniff()」做唯一编码权威，
        //   绝无外层 VSM 第二层 codec_locks / resolve_codec 表决。
        //
        //   因此：VSM 层彻底放弃独立的 resolve_codec() 嗅探与 codec_locks 写入。
        //   每帧的编码判定改为【只读】MediaHub 的 StreamState（由 MediaHub.handle_packet
        //   内的 sniff_nal_and_lock_codec 唯一负责）：
        //     ① 若 MediaHub 已锁定 → 复用其结果；
        //     ② 若 MediaHub 尚未锁定 → 用 H264 作为临时初值，
        //        真正的锁定由 MediaHub 收到 AvPacket 后内部逐 NAL 嗅探完成。
        //   如此 VSM ↔ MediaHub 两层永远不会出现"VSM 锁 H265 / MediaHub 锁 H264"的
        //   分层不一致，前端永远拿到同一权威编码。
        let codec = if is_jt1078 {
            self.media_hub
                .get_stream_codec_and_prefix(&stream_id)
                .await
                .filter(|meta| meta.codec_locked)
                .map(|meta| meta.detected_codec)
                .unwrap_or(VideoCodec::H264)
        } else {
            VideoCodec::H264
        };

        // ★ [阶段一+三] 上一段 needs_write=true/false 已统一完成在线维护和 last_activity 节流。
        // 彻底删除原第二段重复的 streams 写锁获取（每帧减 2 次 RwLock 读+写）。

        if is_jt1078 {
            // 处理JT1078原始帧
            // [RTP-透传改造] 优先用 jt1078_handler.process_frame_with_rtp_ts
            //   让 RTP 解包链路记录并返回 90kHz PTS，直接填入 AvPacket.pts。

            // P1.2: 从 JT1078 帧头提取 PTS（ms，已单调递增）
            let frame_pts_ms = if let Some(std_h) =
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

            // ★ [RTP-透传改造] 90kHz 转换：ms × 90 = 90kHz ticks
            //   0 表示时间戳未知（前端 fallback wall clock）
            let rtp_timestamp_90k: u64 = frame_pts_ms.saturating_mul(90).max(1);

            // 处理 JT1078 帧：传入 rtp_timestamp_90k，让 stream.rs 内部 RTP 解包链路记录
            if let Some((frame, decoded_rtp_ts)) = self
                .jt1078_handler
                .process_frame_with_rtp_ts(data, rtp_timestamp_90k)
                .await
            {
                // =====================================================================
                // ★ [QA根因二修复] 移除 is_garbage_jt1078_payload 预检（花屏兜底 v1.1）。
                //
                //   旧规则："只有 1 个 Annex-B start code 且首 NAL 是 IDR/SPS/PPS → 丢弃"
                //     假设错误：终端完全可能发"裸 IDR 单 NAL"合法关键帧
                //     （SPS/PPS 周期内联或靠参数集缓存补足），按 SC 数杀帧会导致
                //     IDR 饥饿 → 前端长期只收 P 帧 → CH1 几乎无法辨识。
                //
                //   新策略（对齐 xiaoyu）：
                //     假 IDR / 残差帧统一交给 MediaHub 的 MIN_IDR_BYTES=800 +
                //     MIN_P_BYTES=48 两条尺寸门限，且 [VSM-xiaoyu-GATE] info/debug
                //     日志立即可见，不再按 start code 数量做帧级静默丢弃。
                // =====================================================================

                // ★ [阶段一] 去掉每帧 debug_event（serde_json 序列化开销巨大）。
                // 所有已诊断信息整合进下面的 120 帧 summary。
                self.update_framerate(&stream_id).await;

                let is_h264 = codec == VideoCodec::H264
                    || super::h264_nalu::is_h264_bitstream(&frame);
                let is_h265 = !is_h264
                    && (codec == VideoCodec::H265
                        || super::h265_nalu::is_h265_bitstream(&frame));
                let (packet_type, is_keyframe, is_audio) = if !is_h264 && !is_h265 {
                    (PacketType::Audio(CodecType::G711A), false, true)
                } else {
                    let ct = if is_h264 { CodecType::H264 } else { CodecType::H265 };
                    let kf = contains_keyframe_evidence(&frame);
                    (PacketType::Video(ct), kf, false)
                };
                let frame_len = frame.len();
                // ★ [RTP-透传改造] 使用从 stream.rs RTP 解包返回的 90kHz PTS
                //   decoded_rtp_ts 来自 stream.rs 内部记录，与 ws_handler 透传一致
                let pts_90k = decoded_rtp_ts;
                let pkt = AvPacket::new(
                    stream_id.clone(),
                    bytes::Bytes::from(frame),
                    pts_90k,
                    packet_type,
                    is_keyframe,
                    0,
                );
                if is_audio {
                    trace!(
                        "[VSM-MH-AUDIO] DIRECT stream={} pts_90k={} {}B",
                        stream_id, pts_90k, pkt.data.len()
                    );
                } else if is_keyframe {
                    // ★ [阶段一 xiaoyu纪律] 关键帧 info 保留（xiaoyu 也是每 key 一行）
                    info!(
                        "[VSM-MH-KEYFRAME] DIRECT IFrame stream={} pts_90k={} {}B codec={:?}",
                        stream_id, pts_90k, pkt.data.len(), codec
                    );
                }

                // =================================================================
                // ★ [阶段一+三] 120帧汇总（对齐 xiaoyu：每约 120 帧一行 summary info）
                // =================================================================
                // 原子计数：无锁，每帧 O(1) fetch_add
                if let Some(summary) = self.frame_summary.get(&stream_id) {
                    let (total_r, key_r, bytes_r, _) = summary.value();
                    let total = total_r.fetch_add(1, Ordering::Relaxed) + 1;
                    if is_keyframe { key_r.fetch_add(1, Ordering::Relaxed); }
                    let total_bytes = bytes_r.fetch_add(frame_len as u64, Ordering::Relaxed)
                                         + frame_len as u64;
                    // 每 120 帧打一条 info（xiaoyu 纪律：不再每帧刷屏）
                    if total % 120 == 0 {
                        let start_r = summary.value().3.load(Ordering::Relaxed);
                        let elapsed = now_secs.saturating_sub(start_r).max(1);
                        let fps = total / elapsed;
                        let kbps = (total_bytes * 8) / elapsed / 1024; // kbps
                        info!(
                            "[VSM-SUMMARY-120F] stream={} frames={} keys={} elapsed={}s approx_fps={} approx_kbps={} codec={:?} keyframe_locked={}",
                            stream_id, total, key_r.load(Ordering::Relaxed),
                            elapsed, fps, kbps, codec, matches!(codec, VideoCodec::H264)
                        );
                    }
                }

                if let Err(e) = self.media_hub.handle_packet(pkt).await {
                    warn!(
                        "[VSM-MH] DIRECT handle_packet FAILED stream={}: {}",
                        stream_id, e
                    );
                }
            } else {
                // ★ [阶段一] 丢帧 WARN：降为 debug + 1/1000 采样。
                //   频繁丢帧是"设备端 TCP 粘包/FU-A 重组还没收尾"的正常情况，
                //   每 1000 次才打一条 debug 即可。
                static DROP_COUNTER: AtomicUsize = AtomicUsize::new(0);
                let cnt = DROP_COUNTER.fetch_add(1, Ordering::Relaxed);
                if cnt % 1000 == 0 {
                    debug!(
                        "[VSM-FRAME-SAMPLED] process_frame returned None (1/1000 sample): total_drops_since_boot={} stream_id={} terminal_no={} data_len={} data_type_hex={:02X}",
                        cnt, stream_id, terminal_no, data.len(),
                        if data.len() > 4 { data[4] } else { 0 }
                    );
                }
            }
        } else if is_rtp {
            // 处理RTP封装帧（GB/T 28181：PS 解复用优先，单包可能产出 0..n 帧）
            if let Ok(frames) = self.gb28181_handler.process_rtp_packet_multi(data).await {
                // [P1-1 直通 xiaoyu] GB/T 28181 每帧直接 AvPacket → MediaHub.handle_packet
                // 时基：wall-clock ms * 90 → 90kHz；多帧连续时 +3000 (~30fps)
                let mut pts_90k = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0)
                    .saturating_mul(90)
                    .max(1);
                for frame in frames {
                    self.update_framerate(&stream_id).await;
                    // frame: VideoFrame { data: Bytes, codec: VideoCodec, frame_type }
                    let payload: &[u8] = frame.data.as_ref();
                    let is_h264 = frame.codec == VideoCodec::H264
                        || super::h264_nalu::is_h264_bitstream(payload);
                    let is_h265 = !is_h264
                        && (frame.codec == VideoCodec::H265
                            || super::h265_nalu::is_h265_bitstream(payload));
                    let ct = if is_h265 { CodecType::H265 } else { CodecType::H264 };
                    let kf = matches!(frame.frame_type, VideoFrameType::IFrame)
                        || contains_keyframe_evidence(payload);
                    let pkt = AvPacket::new(
                        stream_id.clone(),
                        frame.data, // Bytes 所有权转移（零深 copy）
                        pts_90k,
                        PacketType::Video(ct),
                        kf,
                        0,
                    );
                    if kf {
                        info!(
                            "[VSM-MH-GB28181] DIRECT IFrame stream={} pts_90k={} {}B codec={:?}",
                            stream_id, pts_90k, pkt.data.len(), ct
                        );
                    }
                    if let Err(e) = self.media_hub.handle_packet(pkt).await {
                        warn!(
                            "[VSM-MH-GB28181] DIRECT handle_packet FAILED stream={}: {}",
                            stream_id, e
                        );
                    }
                    pts_90k = pts_90k.saturating_add(3000); // ~33ms → 90kHz 3000 tick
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


    /// P3: 推送帧到 MediaHub（统一广播路由，移除 mpsc 双路由）
    ///
    /// ★ [音频接线 xiaoyu] 同时处理 Video/Audio：
    ///   - frame_type == AudioFrame → PacketType::Audio(G711A)（与 JT1078 主链路 L753 规则一致）
    ///   - 否则按 Video(...)，按 frame.codec 映射 H264/H265/AV1
    ///   此前 distribute_frame / distribute_frame_or_create 公开 API 推的音频帧也会被
    ///   PacketType::Video 包装 → MediaHub 当视频丢/前端吞，无声音。修正后，所有进入
    ///   push_frame_to_subscribers 的 AudioFrame 都走正确的"与视频并行的音频广播链路"，
    ///   前端 ws.onmessage 0xAA 前缀收到后直接送 G711/AAC 解码器（g711Decoder/aacDecoder）。
    async fn push_frame_to_subscribers(&self, stream_id: &str, frame: VideoFrame) {
        // P3: 仅通过 MediaHub 广播，移除旧 mpsc 循环
        // H.265 检测逻辑已在 handle_jt1078_frame 中处理

        // [诊断日志] 首帧推送 — 记录帧类型和编码，便于排查"帧到达但前端无画面/无声音"
        if frame.sequence == 0
            || frame.frame_type == VideoFrameType::IFrame
            || frame.frame_type == VideoFrameType::AudioFrame
        {
            info!(
                "[VSM-PUSH] stream={} frame_type={:?} codec={:?} len={} seq={} pts={}",
                stream_id, frame.frame_type, frame.codec, frame.data.len(), frame.sequence, frame.timestamp
            );
        }

        // ★ [音频接线] 与 JT1078 主链路 (handle_jt1078_frame L751-753) 对称：
        //   AudioFrame →走 PacketType::Audio(G711A)，通过同一 MediaHub 广播（AvPacket），
        //   订阅者端 (ws_handler) 按 packet_type=Audio 走 0xAA 前缀二进制并行通道。
        //   注：JT1078 设备 99% 的音频通道为 G711A；若未来 AAC/G711U 来源接入，
        //   在生成 VideoFrame 前先识别，再在此处按扩展字段分支。
        if frame.frame_type == VideoFrameType::AudioFrame {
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
                    "[VSM-PUSH-AUDIO] Failed to push audio frame to MediaHub for stream {}: {}",
                    stream_id, e
                );
            }
            return;
        }

        let codec = match frame.codec {
            VideoCodec::H265 => super::media_hub::CodecType::H265,
            VideoCodec::Av1 => super::media_hub::CodecType::Av1,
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
                "[VSM-PUSH] Failed to push frame to MediaHub for stream {}: {}",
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

        // [方案B] 清理 codec 锁定状态（避免跨会话错误锁定）
        {
            let mut codec_locks = self.codec_locks.write().await;
            for stream_id in &stream_ids {
                codec_locks.remove(stream_id);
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
        let mut codec_locks = self.codec_locks.write().await;

        for stream_id in &inactive_streams {
            latency.remove(stream_id);
            scores.remove(stream_id);
            drop_frames.remove(stream_id);
            framerate.remove(stream_id);
            pts.remove(stream_id);
            codec_locks.remove(stream_id);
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

/// [次问C] NALU 关键帧**真实证据**检测（H.264 + H.265 双管线）。
///
/// **语义变更：不再把参数集（SPS/PPS/VPS）算作『keyframe』。**
/// 背景：CH6 出现大量 16B 对齐的微小参数包（112B/208B/224B/368B/448B/32B），
/// 它们其实就是 SPS/PPS 的周期性重复 + VPS/SPS/PPS(HEVC)，原本命中了旧规则里的
///   "nal_type == 7(SPS) || 8(PPS) → 判 keyframe"
/// 导致：
///   1) KEYFRAME 虚高 45%+（截图里 "IFrame 虚高 45%" 直接对应）
///   2) [VSM-SUMMARY-120F] keys/total 比例完全乱（误导后续诊断）
///   3) 影响 GopCache 提前插入逻辑 + 前端对 "首 IDR 到达" 的时机判断。
///
/// 对齐 xiaoyu 的严格判定标准：**只有真正的画面帧（IDR / CRA / 或超大的疑似 I slice）才算 keyframe**。
///
/// 判定顺序：
/// 1. 扫 Annex-B 起始码后的 NALU 头：
///    - H264: nal_type=5 必为 IDR；nal_type=1(P slice) 时若 payload 很大也视作疑似大 I
///    - H265: nut=19/20(两类 IDR) / 21(CRA)
/// 2. 裸 NAL 兼容（无起始码）：按 byte&0x1F / ((u16<<8|u16)>>9)&0x3F 取类型做和 (1) 相同判断
/// 3. [弱兜底] SPS/PPS/VPS 本身 **绝不判为 keyframe**。参数集存在的唯一目的是让下一帧
///    在 decode 前有配置，解码顺序上不是画面关键帧，仅表示 "GOP 即将开始"。
fn contains_keyframe_evidence(data: &[u8]) -> bool {
    if data.is_empty() {
        return false;
    }

    // ---------------------------------------------------------------
    // [弱证据] 裸 NAL（无起始码）。
    // 部分厂商帧直接传裸 NAL（如 SPS=0x67、PPS=0x68、IDR=0x65），不包含 00 00 01 前缀。
    // 注意：只有 IDR/HEVC IDR/CRA 才判 keyframe；SPS/PPS/VPS 明确排除。
    // ---------------------------------------------------------------
    if data.len() >= 1 {
        let first_byte = data[0];
        let fz = (first_byte >> 7) & 0x01;
        if fz == 0 {
            let h264_nal_type = first_byte & 0x1F;
            // H.264: 只认 5 (IDR) 为真实画面关键帧；7(SPS)/8(PPS) 明确不算。
            if h264_nal_type == 5 {
                return true;
            }
            // H.265: 需要 2 字节头 (b0,b1)；nut=(header>>9)&0x3F。
            // 只认 IDR_W_RADL(19)/IDR_N_LP(20)/CRA(21)；VPS(32)/SPS(33)/PPS(34) 明确不算。
            if data.len() >= 2 {
                let b0 = data[0];
                let b1 = data[1];
                if (b0 & 0x80) == 0 {
                    let header = ((b0 as u16) << 8) | (b1 as u16);
                    let h265_nut = ((header >> 9) & 0x3F) as u8;
                    if matches!(h265_nut, 19 | 20 | 21) {
                        return true;
                    }
                }
            }
        }
        // 命中合法 H.264 NAL 非关键帧：P/B(1..5之外) 这类 → 快速返回 false，避免扫到后面 00 00 01 假命中
        if fz == 0 && matches!(h264_nal_type_of(first_byte), 1..=15 | 24..=31) {
            return false;
        }
    }

    // ---------------------------------------------------------------
    // Annex-B 起始码路径 (00 00 00 01 / 00 00 01)
    //   同样：SPS/PPS/VPS 只打 trace（不在此判断内），**只判真实画面 I slice**。
    // ---------------------------------------------------------------
    if data.len() < 4 {
        return false;
    }
    let i_max = data.len().saturating_sub(3);
    let mut i = 0;
    while i < i_max {
        let sc4 = i + 4 <= data.len()
            && data[i] == 0
            && data[i + 1] == 0
            && data[i + 2] == 0
            && data[i + 3] == 1;
        let sc3 = !sc4 && data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1;
        if !sc4 && !sc3 {
            i += 1;
            continue;
        }

        let start_len = if sc4 { 4 } else { 3 };
        let hdr_pos = i + start_len;
        if hdr_pos >= data.len() {
            break;
        }

        // --- H.265（先试，2 字节头）---
        // IDR_W_RADL=19, IDR_N_LP=20, CRA=21
        if hdr_pos + 2 <= data.len() {
            let b0 = data[hdr_pos];
            let b1 = data[hdr_pos + 1];
            if (b0 & 0x80) == 0 {
                let header = ((b0 as u16) << 8) | (b1 as u16);
                let h265_nut = ((header >> 9) & 0x3F) as u8;
                if matches!(h265_nut, 19 | 20 | 21) {
                    return true;
                }
            }
        }

        // --- H.264（后试，1 字节头）---
        // 只有 5 (IDR) 是画面关键帧；SPS=7 / PPS=8 / SEI=6 / AUD=9 全部不算。
        let nal_byte = data[hdr_pos];
        let h264_nal_type = nal_byte & 0x1F;
        if h264_nal_type == 5 {
            return true;
        }

        i = hdr_pos + 1;
    }
    false
}

/// 辅助函数：提取 H.264 NALU 类型（低5位）
#[inline]
fn h264_nal_type_of(byte: u8) -> u8 {
    byte & 0x1F
}

/// ★ [花屏兜底 v1.1] 检测 JT1078 payload 是否为"单 SC + IDR/SPS/PPS type"的垃圾帧。
///
/// ch98 加密/私有数据：ensure_annexb 后是 `[00 00 00 01][950B高熵]`（SC 数=1）。
/// 高熵首字节 & 0x1F 随机落到 5/7/8，被前端误判为假 IDR/SPS/PPS 触发 `drop fake-IDR`
/// 警告并持续污染 GOP。真实 H.264 I 帧必含 SPS+PPS+IDR（SC 数≥3）；
/// 真实 P 帧是 type=1（不会被本规则命中）。JT1078 分片裸 NAL（SC 数=0）也保留，
/// 让后续 NAL 嗅探判定。
///
/// 返回 `true` 表示应丢弃该帧（垃圾），`false` 表示正常帧。
fn is_garbage_jt1078_payload(frame: &[u8]) -> bool {
    if frame.len() < 8 {
        return false; // 太短，不判定为垃圾，让后续处理
    }
    // 统计 Annex-B start code (00 00 00 01 / 00 00 01) 数量
    let mut sc_count = 0usize;
    let mut first_nal_type: Option<u8> = None;
    let i_max = frame.len().saturating_sub(3);
    let mut i = 0;
    while i < i_max {
        let sc4 = i + 4 <= frame.len()
            && frame[i] == 0 && frame[i + 1] == 0
            && frame[i + 2] == 0 && frame[i + 3] == 1;
        let sc3 = !sc4 && frame[i] == 0 && frame[i + 1] == 0 && frame[i + 2] == 1;
        if !sc4 && !sc3 {
            i += 1;
            continue;
        }
        let sc_len = if sc4 { 4 } else { 3 };
        let hdr_pos = i + sc_len;
        if first_nal_type.is_none() && hdr_pos < frame.len() {
            first_nal_type = Some(frame[hdr_pos] & 0x1F);
        }
        sc_count += 1;
        // 跳到下一个 SC 候选位置（简单跳过，避免 O(n²)）
        i = hdr_pos + 1;
    }
    // 判定：只有 1 个 SC，且首 NAL type 是关键帧类型（IDR=5 / SPS=7 / PPS=8）→ 垃圾
    if sc_count == 1 {
        if let Some(t) = first_nal_type {
            if t == 5 || t == 7 || t == 8 {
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
        // ======= H.264 带起始码测试 =======
        // [次问C 新语义] SPS/NAL type=7 是参数集，**不再判为 keyframe**。
        //   只有画面帧 IDR(type=5) / HEVC IDR(19/20) / CRA(21) 才算。
        assert!(
            !contains_keyframe_evidence(&[0x00, 0x00, 0x00, 0x01, 0x67, 0x42, 0x00, 0x1e]),
            "H.264 SPS must NOT be marked keyframe (CH6 虚高 45% 根因)"
        );
        // H.264 PPS type=8 → 参数集，NOT keyframe
        assert!(
            !contains_keyframe_evidence(&[0x00, 0x00, 0x01, 0x68, 0xCE, 0x38]),
            "H.264 PPS must NOT be marked keyframe"
        );
        // H.264 IDR(type=5) 三字节起始码 → keyframe ✅
        assert!(contains_keyframe_evidence(&[0x00, 0x00, 0x01, 0x65, 0x88, 0x84]));
        // H.264 纯 P 帧 (NALU type 1) → 不命中
        assert!(!contains_keyframe_evidence(&[0x00, 0x00, 0x00, 0x01, 0x41, 0x9a, 0x2b]));

        // ======= H.264 裸NALU测试（非标终端兼容）=======
        // H.264 裸 SPS (0x67, nal_type=7) → 参数集 → NOT keyframe
        assert!(
            !contains_keyframe_evidence(&[0x67, 0x42, 0x00, 0x1e]),
            "H.264 裸 SPS must NOT be marked keyframe"
        );
        // H.264 裸 IDR (0x65, nal_type=5) → ✅
        assert!(contains_keyframe_evidence(&[0x65, 0x88, 0x84]));
        // H.264 裸 PPS (0x68, nal_type=8) → 参数集 → NOT
        assert!(
            !contains_keyframe_evidence(&[0x68, 0xCE, 0x38, 0x80]),
            "H.264 裸 PPS must NOT be marked keyframe"
        );
        // H.264 裸 P帧 (0x41, nal_type=1) → 不命中
        assert!(!contains_keyframe_evidence(&[0x41, 0x9a, 0x2b]));
        // H.264 裸 FU-A (0x3C, nal_type=28) → 不命中
        assert!(!contains_keyframe_evidence(&[0x3C, 0x81, 0x40, 0x00]));

        // ======= 空/短数据测试 =======
        assert!(!contains_keyframe_evidence(&[]));
        assert!(!contains_keyframe_evidence(&[0x00, 0x00, 0x01]));

        // ======= H.265 带起始码测试 =======
        // [次问C 新语义] VPS(32)/SPS(33)/PPS(34) → 参数集 → **NOT keyframe**。
        // H.265 VPS (nut=32): header = (32<<9)|1 = 0x4001 → NOT
        assert!(
            !contains_keyframe_evidence(&[0x00, 0x00, 0x00, 0x01, 0x40, 0x01, 0xFF]),
            "H.265 VPS must NOT be marked keyframe (CH6 32B微小虚帧根因)"
        );
        // H.265 SPS (nut=33): header = (33<<9)|1 = 0x4201 → NOT
        assert!(
            !contains_keyframe_evidence(&[0x00, 0x00, 0x00, 0x01, 0x42, 0x01, 0xFF]),
            "H.265 SPS must NOT be marked keyframe"
        );
        // H.265 PPS (nut=34): header = (34<<9)|1 = 0x4401 → NOT
        assert!(
            !contains_keyframe_evidence(&[0x00, 0x00, 0x00, 0x01, 0x44, 0x01, 0xFF]),
            "H.265 PPS must NOT be marked keyframe"
        );
        // H.265 IDR_W_RADL (nut=19): header = (19<<9)|1 = 0x2601 → ✅
        assert!(contains_keyframe_evidence(&[0x00, 0x00, 0x00, 0x01, 0x26, 0x01, 0xFF]));
        // H.265 IDR_N_LP (nut=20): header = (20<<9)|1 = 0x2801 → ✅
        assert!(contains_keyframe_evidence(&[0x00, 0x00, 0x00, 0x01, 0x28, 0x01, 0xFF]));
        // H.265 CRA (nut=21): header = (21<<9)|1 = 0x2A01 → ✅（Random Access 也是可随机接入画面帧）
        assert!(contains_keyframe_evidence(&[0x00, 0x00, 0x00, 0x01, 0x2A, 0x01, 0xFF]));
        // H.265 TRAIL_R P帧 (nut=1): header = (1<<9)|1 = 0x0201 → 不命中
        assert!(!contains_keyframe_evidence(&[0x00, 0x00, 0x00, 0x01, 0x02, 0x01, 0xFF]));

        // ======= H.265 裸NALU测试 =======
        // H.265 裸 VPS (nut=32): 0x4001 → NOT keyframe
        assert!(
            !contains_keyframe_evidence(&[0x40, 0x01, 0xFF]),
            "H.265 裸 VPS must NOT be marked keyframe"
        );
        // H.265 裸 IDR_W_RADL (nut=19): 0x2601 → ✅
        assert!(contains_keyframe_evidence(&[0x26, 0x01, 0xFF]));
        // H.265 裸 CRA (nut=21): 0x2A01 → ✅
        assert!(contains_keyframe_evidence(&[0x2A, 0x01, 0xFF]));
        // H.265 裸 TRAIL_R P帧 (nut=1): 0x0201 → 不命中
        assert!(!contains_keyframe_evidence(&[0x02, 0x01, 0xFF]));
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
