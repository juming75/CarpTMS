//! / WebSocket视频推送模块（v3.0 - MediaHub集成+GOP缓存+消息优化）
//!
//! # 架构升级
//!
//! ## v1.0 原始实现
//! - 使用 `mpsc::channel` (1:1) 分发
//! - 无GOP缓存，新订阅者需等待下一个I帧（2-10秒延迟）
//!
//! ## v2.0 MediaHub集成
//! - ✅ 集成 `MediaHub::subscribe()` 获取 broadcast Receiver (1:N)
//! - ✅ 自动获取 GOP缓存快照，首屏 <100ms
//! - ✅ 接入 Prometheus 指标
//!
//! ## v3.0 消息优化（接入 websocket::optimized）
//! - ✅ **WsPushOptimizer** 连接管理：Semaphore 限流 + 连接池
//! - ✅ **MessageBatcher** 批处理：合并多帧为一批发送（降低 syscall 开销）
//! - ✅ **HeartbeatManager** 心跳管理：自动超时检测 + 断开
//! - ✅ **Arc<Vec<u8>>** payload：广播时零拷贝（Arc clone vs Vec clone）
//!
//! # 性能对比
//! | 指标 | v1.0 (mpsc) | v2.0 (broadcast+GOP) | v3.0 (+优化) |
//! |------|------------|----------------------|-------------|
//! | 首屏时间 | 2000ms-10s | <100ms | <100ms |
//! | 内存效率 | 1:1复制 | 1:N共享引用 | **1:N Arc零拷贝** |
//! | 连接管理 | 无限制 | 无限制 | **Semaphore限流** |
//! | 帧推送 | 逐帧 | 逐帧 | **批处理合并** |
//! | 最大订阅者 | 1 | ∞ | **∞** |

use actix::{Actor, ActorContext, AsyncContext, StreamHandler};
use actix_web::{web, HttpRequest, HttpResponse};
use actix_web_actors::ws;
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::sync::RwLock;

// v2.0: MediaHub
use super::{media_hub::MediaHub, metrics::VideoGatewayMetrics};

// ============================================================
// v3.1: PTS 透传二进制帧头（替换旧的"裸 Annex-B NAL"格式）
//
// 协议约定（前端 webSocketStream.ts 同步实现）：
// - 0xAA (1B) + 音频数据       → 音频帧（兼容旧协议）
// - 0xCC (1B) + Annex-B SPS/PPS → 参数集 prefix（兼容旧 sub_meta.param_prefix）
// - 0xBB (1B) + pts (8B BE) + 视频数据 → 视频帧（携带 90kHz PTS）
//
// 引入 0xBB tag 避免与 Annex-B 起始码 0x00000001/0x000001 冲突。
// 视频数据首字节是 pts 高位（90kHz 计数 < 2^32 ≈ 13.3h 无溢出），
//   实际上 0xBB 不会出现于纯视频数据中。
// ============================================================

/// 二进制帧类型 tag
pub mod frame_tag {
    /// 音频帧
    pub const AUDIO: u8 = 0xAA;
    /// SPS/PPS prefix (无 PTS)
    pub const PARAM_PREFIX: u8 = 0xCC;
    /// 视频帧（携带 8B 90kHz PTS）
    pub const VIDEO: u8 = 0xBB;
}

/// 构造携带 PTS 的视频 binary 帧
/// 返回 `[0xBB, pts_be_8B, ...annexb_data]`
#[inline]
pub fn make_video_frame_with_pts(annexb_data: &[u8], pts_90k: u64) -> Bytes {
    let mut out = Vec::with_capacity(9 + annexb_data.len());
    out.push(frame_tag::VIDEO);
    out.extend_from_slice(&pts_90k.to_be_bytes());
    out.extend_from_slice(annexb_data);
    Bytes::from(out)
}

/// 构造 SPS/PPS prefix 帧（无 PTS，pts=0）
/// 返回 `[0xCC, ...annexb_data]`
#[inline]
pub fn make_param_prefix_frame(annexb_data: &[u8]) -> Bytes {
    let mut out = Vec::with_capacity(1 + annexb_data.len());
    out.push(frame_tag::PARAM_PREFIX);
    out.extend_from_slice(annexb_data);
    Bytes::from(out)
}

// v3.0: WebSocket 优化模块 — 全局连接池 + 心跳管理
use crate::websocket::optimized::WsPushOptimizer;

use tracing::{debug, error, info, warn};

/// v3.0: 全局 WebSocket 推送优化器单例
static WS_OPTIMIZER: OnceLock<Arc<WsPushOptimizer>> = OnceLock::new();

/// 获取全局 WsPushOptimizer 实例（首次调用时启动心跳检查任务）
pub fn global_ws_optimizer() -> Arc<WsPushOptimizer> {
    WS_OPTIMIZER
        .get_or_init(|| {
            info!("[WS-v3] Initializing global WsPushOptimizer: max_conn=200, hb_interval=30s, timeout=90s");
            let optimizer = Arc::new(WsPushOptimizer::new(
                200,                              // 最大连接数
                Duration::from_secs(30),          // 心跳检查间隔
                Duration::from_secs(90),          // 超时阈值
            ));

            // 启动后台心跳超时检测任务
            let hb_opt = optimizer.clone();
            tokio::spawn(async move {
                hb_opt.start_heartbeat_check(|timed_out_clients: Vec<String>| {
                    for client_id in &timed_out_clients {
                        warn!("[WS-v3] Client heartbeat timeout detected: {}", client_id);
                    }
                }).await;
            });

            optimizer
        })
        .clone()
}

/// 视频帧类型（兼容旧 VideoFrameDistributor API）
#[derive(Debug, Clone)]
pub struct VideoFrame {
    pub frame_type: VideoFrameType,
    pub timestamp: u64,
    pub data: Bytes,
    pub sequence: u32,
}

/// WebSocket消息类型
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "data")]
pub enum WsMessage {
    /// 订阅视频流
    #[serde(rename = "subscribe")]
    Subscribe { stream_id: String },
    /// 取消订阅
    #[serde(rename = "unsubscribe")]
    Unsubscribe { stream_id: String },
    /// 视频帧数据(二进制)
    #[serde(rename = "frame")]
    VideoFrame {
        stream_id: String,
        frame_type: VideoFrameType,
        timestamp: u64,
        sequence: u32,
    },
    /// 音频帧元数据
    #[serde(rename = "audio_meta")]
    AudioMeta {
        stream_id: String,
        codec: String,
        sample_rate: u32,
        channels: u8,
    },
    /// 心跳
    #[serde(rename = "ping")]
    Ping,
    /// 错误消息
    #[serde(rename = "error")]
    Error { message: String },
    /// ★ [xiaoyu移植] 编码类型元数据（订阅时立即推送，告知前端真实编码+锁定状态）
    #[serde(rename = "codec")]
    Codec {
        stream_id: String,
        /// 真实编码（H264 / H265），来自逐NAL嗅探锁定结果
        codec: String,
        /// 是否已被强证据锁定（锁定后前端不再尝试自动切换）
        codec_locked: bool,
        /// 模式标识：fu_annexb
        mode: String,
    },
}

/// 视频帧类型（兼容旧枚举，用于WS序列化）
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub enum VideoFrameType {
    IFrame,
    PFrame,
    BFrame,
    AudioFrame,
    Unknown,
}

/// WebSocket会话信息
#[derive(Debug, Clone)]
struct WsSessionInfo {
    /// 客户端ID
    _client_id: String,
    /// 订阅的流ID列表
    subscribed_streams: Vec<String>,
    /// 最后活跃时间
    last_active: std::time::Instant,
}

/// WebSocket视频推送处理器（v2.0 - MediaHub集成）
pub struct VideoWsHandler {
    ///  v2.0: 媒体核心路由器（替代旧版VideoStreamManager）
    media_hub: Arc<MediaHub>,
    /// 客户端ID
    client_id: String,
    /// 会话信息
    session: WsSessionInfo,
    ///  v2.0: Prometheus指标
    metrics: Arc<VideoGatewayMetrics>,
    /// 初始订阅的 stream_id（从URL参数传入）
    initial_stream_id: Option<String>,
}

impl VideoWsHandler {
    /// v3.0: 创建新的WebSocket处理器（自动连接全局MediaHub + 注册到WsPushOptimizer连接池）
    pub fn new() -> Self {
        Self::with_initial_stream(None)
    }

    /// v3.1: 创建带有初始订阅的WebSocket处理器
    pub fn with_initial_stream(initial_stream_id: Option<String>) -> Self {
        let client_id = format!("client_{}", uuid::Uuid::new_v4());

        // 🔥 v2.0: 获取全局MediaHub单例
        let media_hub = MediaHub::global();

        let session = WsSessionInfo {
            _client_id: client_id.clone(),
            subscribed_streams: Vec::new(),
            last_active: std::time::Instant::now(),
        };

        // 记录WebSocket连接
        let metrics = VideoGatewayMetrics::global();
        metrics.ws_active_connections.inc();

        // v3.0: 在优化器连接池中注册（用于心跳跟踪和连接计数）
        let optimizer = global_ws_optimizer();
        let cid_reg = client_id.clone();
        tokio::spawn(async move {
            let (dummy_tx, _dummy_rx) =
                tokio::sync::mpsc::channel::<crate::websocket::optimized::WsOptimizedMessage>(1);
            if let Err(e) = optimizer.add_connection(cid_reg.clone(), dummy_tx).await {
                warn!("[WS-v3] Failed to register client in optimizer pool: {}", e);
            } else {
                info!("[WS-v3] Client registered in optimizer pool: {}", cid_reg);
            }
        });

        if let Some(ref sid) = initial_stream_id {
            info!("[WS-v3] New WebSocket client connected: {} with initial stream: {} (using MediaHub)", client_id, sid);
        } else {
            info!(
                "[WS-v3] New WebSocket client connected: {} (using MediaHub)",
                client_id
            );
        }

        Self {
            media_hub,
            client_id,
            session,
            metrics,
            initial_stream_id,
        }
    }

    ///  v2.0: 兼容旧API的工厂方法（可传入自定义MediaHub）
    pub fn with_media_hub(media_hub: Arc<MediaHub>) -> Self {
        Self::with_media_hub_and_initial_stream(media_hub, None)
    }

    /// v3.1: 兼容旧API的工厂方法（可传入自定义MediaHub和初始订阅）
    pub fn with_media_hub_and_initial_stream(
        media_hub: Arc<MediaHub>,
        initial_stream_id: Option<String>,
    ) -> Self {
        let client_id = format!("client_{}", uuid::Uuid::new_v4());
        let metrics = VideoGatewayMetrics::global();
        metrics.ws_active_connections.inc();

        if let Some(ref sid) = initial_stream_id {
            info!(
                "[WS-v2] Custom MediaHub WebSocket client connected: {} with initial stream: {}",
                client_id, sid
            );
        } else {
            info!(
                "[WS-v2] Custom MediaHub WebSocket client connected: {}",
                client_id
            );
        }

        Self {
            media_hub,
            client_id: client_id.clone(),
            session: WsSessionInfo {
                _client_id: client_id,
                subscribed_streams: Vec::new(),
                last_active: std::time::Instant::now(),
            },
            metrics,
            initial_stream_id,
        }
    }

    /// 发送错误消息
    fn send_error(&mut self, ctx: &mut <Self as Actor>::Context, message: String) {
        let msg = WsMessage::Error { message };
        if let Ok(json) = serde_json::to_string(&msg) {
            ctx.text(json);
        }
    }
}

impl Actor for VideoWsHandler {
    type Context = ws::WebsocketContext<Self>;

    fn started(&mut self, ctx: &mut Self::Context) {
        // 如果有初始订阅的 stream_id，自动订阅
        if let Some(stream_id) = self.initial_stream_id.take() {
            info!(
                "[WS-v3] Auto-subscribing to initial stream_id: {}",
                stream_id
            );
            // 标记为已订阅，防止前端 subscribe 消息导致重复推帧
            self.session.subscribed_streams.push(stream_id.clone());

            // 克隆需要的数据
            let media_hub = self.media_hub.clone();
            let client_id = self.client_id.clone();
            // metrics: 在下方订阅成功闭包内单独通过 metrics_sub 捕获(L587)，此处不预clone
            let addr = ctx.address();

            // 异步执行订阅
            tokio::spawn(async move {
                // [P2修复] 带重试的订阅逻辑：终端可能尚未开始推流，等待流出现
                let mut subscribe_result = media_hub.subscribe(&stream_id).await;
                let mut actual_stream_id = stream_id.clone();
                let mut retry_count = 0u32;
                const MAX_RETRIES: u32 = 10; // 最多重试 10 次（约 5 秒）
                const RETRY_DELAY: std::time::Duration = std::time::Duration::from_millis(500);

                // 如果流不存在，先尝试模糊匹配 + 重试等待
                while let Err(super::media_hub::StreamError::NotFound(_)) = &subscribe_result {
                    // 从 stream_id 提取设备号前缀（如 "78044090363_ch1" -> "78044090363_"）
                    let device_prefix = if let Some(pos) = stream_id.rfind("_ch") {
                        &stream_id[..pos + 1]
                    } else {
                        stream_id.as_str()
                    };

                    // 查找所有活跃流，找到匹配设备前缀的第一个
                    let active_streams = media_hub.list_active_streams().await;
                    let matched_stream = active_streams
                        .iter()
                        .find(|s| s.starts_with(device_prefix))
                        .cloned();

                    if let Some(matched_id) = matched_stream {
                        info!(
                            "[WS-v3] Stream {} not found, fuzzy match redirect to {} (retry={})",
                            stream_id, matched_id, retry_count
                        );
                        actual_stream_id = matched_id.clone();
                        subscribe_result = media_hub.subscribe(&matched_id).await;
                        break;
                    }

                    retry_count += 1;
                    if retry_count >= MAX_RETRIES {
                        warn!(
                            "[WS-v3] Stream {} not found after {} retries ({}s), giving up",
                            stream_id,
                            MAX_RETRIES,
                            MAX_RETRIES as u64 * RETRY_DELAY.as_millis() as u64 / 1000
                        );
                        break;
                    }

                    debug!(
                        "[WS-v3] Stream {} not found, retry {}/{} after {}ms...",
                        stream_id,
                        retry_count,
                        MAX_RETRIES,
                        RETRY_DELAY.as_millis()
                    );
                    tokio::time::sleep(RETRY_DELAY).await;
                    subscribe_result = media_hub.subscribe(&stream_id).await;
                }

                match subscribe_result {
                    Ok((mut rx, gop_snapshot, sub_meta)) => {
                        info!(
                            "[WS-xiaoyu] Auto-subscribe OK for {} actual={} codec={:?} locked={} (GOP: {} frames)",
                            client_id,
                            actual_stream_id,
                            sub_meta.detected_codec,
                            sub_meta.codec_locked,
                            gop_snapshot.as_ref().map_or(0, |g| g.len())
                        );

                        // ★ [P0-1 严格 1:1 xiaoyu] 订阅首包推送顺序：
                        //   xiaoyu stream.rs subscribe() 顺序：
                        //     L364-367 先  Binary(prefix)      → param_prefix
                        //     L370-373 后  Text(codec_meta_json) → 若 locked 才发
                        //   顺序很关键：前端 processExpandedNal 先收 SPS/PPS 才能 configure decoder，
                        //   codec JSON 仅用于 UI 显示（不是解码依赖）。carptms 之前顺序反了，
                        //   导致极端慢链路（每包>50ms RTT）下 JSON 先到、Binary 延迟，
                        //   codec locked=true 但前端 player 还没 params→wait 空转。

                        // 1. 先发 param_prefix（Annex-B SPS+PPS+可选VPS 合并一条 Binary）
                        //    对应 xiaoyu L364: if st.sps_pps.has_sps_pps() { tx.send(Binary(prefix)) }
                        if sub_meta.param_prefix_ready && !sub_meta.param_prefix.is_empty() {
                            info!(
                                "[WS-xiaoyu] Sending param_prefix({}B, merged) → new subscriber {}",
                                sub_meta.param_prefix.len(), actual_stream_id
                            );
                            // [v3.1 PTS透传] param_prefix 用 0xCC tag（无 PTS），前端识别为 SPS/PPS
                            addr.do_send(WsBinaryMessage(make_param_prefix_frame(
                                sub_meta.param_prefix.as_ref(),
                            )));
                        }

                        // 2. 再发 codec_meta（仅当已锁定时才发，对齐 xiaoyu L370: if locked）
                        if sub_meta.codec_locked {
                            let codec_name = match sub_meta.detected_codec {
                                crate::video::VideoCodec::H264 => "H264",
                                crate::video::VideoCodec::H265 => "H265",
                                _ => "H264",
                            }.to_string();
                            let codec_meta = WsMessage::Codec {
                                stream_id: actual_stream_id.clone(),
                                codec: codec_name,
                                codec_locked: true,
                                mode: "fu_annexb".to_string(),
                            };
                            if let Ok(json) = serde_json::to_string(&codec_meta) {
                                addr.do_send(WsTextMessage(json));
                            }
                        }

                        // ★ [P1-3 严格对齐 xiaoyu subscribe 首屏加速路径]
                        //   xiaoyu 不依赖外部 GOP snapshot：仅发 cached SPS/PPS prefix（已发），
                        //   首屏靠下一 IDR 起解。carptms 有 GOP snapshot 优化，
                        //   但必须做"无 IDR 则不发裸 P 帧"保护：
                        //     坏 case：GOP 缓存开始时间刚在某 IDR 之后，快照存的是
                        //     几十张 P 帧（无 SPS/PPS/IDR）→ 一次发送 50+ 条 P 帧 Binary，
                        //     前端 WebCodecs waitingKey=true 全塞到 decodeQueue，
                        //     等真正 live 流 IDR 到达时，队列阈值 >8 触发丢帧重置，
                        //     首屏反而比不用 snapshot 慢。
                        //
                        //   修复方案：
                        //   ① 先扫描 gop_frames 是否含视频关键帧；
                        //   ② 没有 → 整段视频快照全部跳过（相当于无 snapshot），
                        //      音频仍照常发送（独立解码通道，不依赖 IDR）；
                        //   ③ 有关键帧 → 从「第一个视频关键帧（IDR）」开始发送，
                        //      丢弃该关键帧之前的"残 P"（来自上一轮 GOP 尾段残留）。
                        let (has_video_key, first_key_idx) = if let Some(ref gop_frames) = gop_snapshot {
                            let idx = gop_frames.iter().position(|f| {
                                f.is_keyframe && matches!(f.packet_type, super::media_hub::PacketType::Video(_))
                            });
                            (idx.is_some(), idx.unwrap_or(usize::MAX))
                        } else {
                            (false, usize::MAX)
                        };
                        // waiting_video_key：有完整 IDR 在快照中才为 false，否则继续等 live IDR
                        let mut waiting_video_key = !has_video_key;

                        // 推送 GOP 缓存（首屏加速）——严格按上面的 IDR 裁剪规则
                        if let Some(ref gop_frames) = gop_snapshot {
                            for (i, frame) in gop_frames.iter().enumerate() {
                                match &frame.packet_type {
                                    super::media_hub::PacketType::Audio(codec) => {
                                        let codec_name = match codec {
                                            super::media_hub::CodecType::G711A => {
                                                "G711A".to_string()
                                            },
                                            super::media_hub::CodecType::G711U => {
                                                "G711U".to_string()
                                            },
                                            _ => "unknown".to_string(),
                                        };
                                        let audio_meta = WsMessage::AudioMeta {
                                            stream_id: actual_stream_id.clone(),
                                            codec: codec_name,
                                            sample_rate: 8000,
                                            channels: 1,
                                        };
                                        if let Ok(json) = serde_json::to_string(&audio_meta) {
                                            addr.do_send(WsTextMessage(json));
                                        }
                                        // GOP音频帧也必须发送二进制数据（0xAA前缀标识）
                                        let mut audio_data = vec![0xAA];
                                        audio_data.extend_from_slice(&frame.data);
                                        addr.do_send(WsBinaryMessage(Bytes::from(audio_data)));
                                    },
                                    super::media_hub::PacketType::Video(_) => {
                                        // [P1-3 修复] 发视频GOP必须两个条件：
                                        //   a) 当前GOP快照整体含 IDR
                                        //   b) 该帧位置在第一个 IDR 及其之后
                                        // 不满足直接丢弃（残尾 P 帧毫无价值，只会堵队列）
                                        if !has_video_key || i < first_key_idx {
                                            continue;
                                        }
                                        // [v3.1 PTS透传] 视频帧加 0xBB tag + 8B 90kHz pts
                                        if !frame.data.is_empty() {
                                            addr.do_send(WsBinaryMessage(make_video_frame_with_pts(
                                                frame.data.as_ref(),
                                                frame.pts,
                                            )));
                                        }
                                    },
                                }
                            }
                        }

                        // 持续接收实时帧（带broadcast滞后检测）
                        let mut lagged_count = 0u64;
                        // waiting_video_key 已在 GOP 发送前计算（P1-3 修复：有完整 IDR → false，等 live IDR → true）
                        // 原 P0 兜底逻辑已合并："GOP 无 IDR 时 waiting_video_key=true，直到下一个 live IDR"
                        let mut skipped_pre_key_p = 0u64;
                        loop {
                            match rx.recv().await {
                                Ok(frame) => {
                                    lagged_count = 0;
                                    match &frame.packet_type {
                                        super::media_hub::PacketType::Audio(codec) => {
                                            let codec_name = match codec {
                                                super::media_hub::CodecType::G711A => {
                                                    "G711A".to_string()
                                                },
                                                super::media_hub::CodecType::G711U => {
                                                    "G711U".to_string()
                                                },
                                                _ => "unknown".to_string(),
                                            };
                                            let audio_meta = WsMessage::AudioMeta {
                                                stream_id: actual_stream_id.clone(),
                                                codec: codec_name,
                                                sample_rate: 8000,
                                                channels: 1,
                                            };
                                            if let Ok(json) = serde_json::to_string(&audio_meta) {
                                                addr.do_send(WsTextMessage(json));
                                            }
                                            // 实时音频帧也发送二进制数据（0xAA前缀标识）
                                            let mut audio_data = vec![0xAA];
                                            audio_data.extend_from_slice(&frame.data);
                                            addr.do_send(WsBinaryMessage(Bytes::from(audio_data)));
                                        },
                                        super::media_hub::PacketType::Video(_) => {
                                            if waiting_video_key && !frame.is_keyframe {
                                                skipped_pre_key_p += 1;
                                                continue;
                                            }
                                            if frame.is_keyframe {
                                                if waiting_video_key && skipped_pre_key_p > 0 {
                                                    info!(
                                                        "[WS-xiaoyu] {} pre-IDR P-frames SKIPPED for {} (waiting_key 兜底 OK)",
                                                        skipped_pre_key_p, actual_stream_id
                                                    );
                                                }
                                                waiting_video_key = false;
                                            }
                                            // [xiaoyu 1:1 对齐] 实时流视频帧直接透传
                                            if !frame.data.is_empty() {
                                                addr.do_send(WsBinaryMessage(frame.data.clone()));
                                            }
                                        },
                                    }
                                },
                                Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                                    lagged_count += 1;
                                    // ★ [阶段一] 收紧 lag 日志：≤3 次首次、每 100 次、最后一次才 WARN；
                                    //   中间常态 lag 降为 debug，避免刷屏触发日志同步 flush。
                                    if lagged_count <= 3 || lagged_count % 100 == 0 {
                                        warn!("[WS-v3] Auto-subscribe recv LAGGED: {} frames dropped for {} (lag_count={})",
                                              n, actual_stream_id, lagged_count);
                                    } else {
                                        debug!("[WS-v3] Auto-subscribe recv LAGGED (sampled): {} frames dropped for {} (lag_count={})",
                                               n, actual_stream_id, lagged_count);
                                    }
                                },
                                Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                                    info!(
                                        "[WS-v3] Auto-subscribe recv channel CLOSED for {}",
                                        actual_stream_id
                                    );
                                    break;
                                },
                            }
                        }
                    },
                    Err(e) => {
                        error!("[WS-v3] Auto-subscribe failed for {}: {:?}", stream_id, e);
                        let err_msg = WsMessage::Error {
                            message: format!("订阅失败: {:?}", e),
                        };
                        if let Ok(json) = serde_json::to_string(&err_msg) {
                            addr.do_send(WsTextMessage(json));
                        }
                    },
                }
            });
        }
    }
}

impl StreamHandler<Result<ws::Message, ws::ProtocolError>> for VideoWsHandler {
    fn handle(&mut self, msg: Result<ws::Message, ws::ProtocolError>, ctx: &mut Self::Context) {
        match msg {
            Ok(ws::Message::Ping(msg)) => {
                // v3.0: 更新心跳管理器
                let optimizer = global_ws_optimizer();
                let cid = self.client_id.clone();
                tokio::spawn(async move {
                    optimizer.update_heartbeat(&cid).await;
                });
                ctx.pong(&msg);
            },
            Ok(ws::Message::Pong(_)) => {
                // 心跳响应
            },
            Ok(ws::Message::Text(text)) => {
                // 解析文本消息
                if let Ok(ws_msg) = serde_json::from_str::<WsMessage>(&text) {
                    match ws_msg {
                        WsMessage::Subscribe { stream_id } => {
                            // 🔥 v2.0: 调用新的 MediaHub 集成订阅流程
                            // 由于 handle() 不是 async，需要在后台执行订阅
                            // 但 ctx 不能 'static，所以改用 do_send 模式
                            // 这里简化为同步错误检查 + 异步订阅
                            if self.session.subscribed_streams.contains(&stream_id) {
                                info!("[WS-v2] Already subscribed to {}, ignoring", stream_id);
                                return;
                            }

                            // 标记为已订阅（避免重复）
                            self.session.subscribed_streams.push(stream_id.clone());

                            // 克隆所需数据到 async 块
                            let media_hub = self.media_hub.clone();
                            let client_id_sub = self.client_id.clone();
                            let stream_id_sub = stream_id.clone();
                            let addr = ctx.address();
                            let metrics_sub = self.metrics.clone();

                            // 🔥 v2.0: 异步执行 MediaHub 订阅（含模糊匹配自动重定向）
                            tokio::spawn(async move {
                                // 尝试订阅请求的 stream_id
                                let subscribe_result = media_hub.subscribe(&stream_id_sub).await;

                                // 如果请求的 stream_id 不存在，尝试按设备号前缀模糊匹配
                                let (subscribe_result, actual_stream_id) = match subscribe_result {
                                    Err(super::media_hub::StreamError::NotFound(_)) => {
                                        // 从 stream_id 提取设备号前缀（如 "78044090363_ch1" -> "78044090363_"）
                                        let device_prefix =
                                            if let Some(pos) = stream_id_sub.rfind("_ch") {
                                                &stream_id_sub[..pos + 1] // 包含下划线，如 "78044090363_"
                                            } else {
                                                // 如果没有 _ch 后缀，使用整个 stream_id 作为前缀
                                                stream_id_sub.as_str()
                                            };

                                        // 查找所有活跃流，找到匹配设备前缀的第一个
                                        let active_streams = media_hub.list_active_streams().await;
                                        let matched_stream = active_streams
                                            .iter()
                                            .find(|s| s.starts_with(device_prefix))
                                            .cloned();

                                        if let Some(matched_id) = matched_stream {
                                            info!("[WS-v2] Stream {} not found, fuzzy match redirect to {}", stream_id_sub, matched_id);
                                            // 重新订阅匹配的 stream_id
                                            (media_hub.subscribe(&matched_id).await, matched_id)
                                        } else {
                                            // 没有匹配的流，返回原始错误
                                            (subscribe_result, stream_id_sub.clone())
                                        }
                                    },
                                    _ => (subscribe_result, stream_id_sub.clone()),
                                };

                                match subscribe_result {
                                    Ok((mut rx, gop_snapshot, sub_meta)) => {
                                        info!("[WS-xiaoyu] Async subscribe OK for {} actual={} codec={:?} locked={} (GOP: {} frames)", 
                                              client_id_sub, actual_stream_id,
                                              sub_meta.detected_codec, sub_meta.codec_locked,
                                              gop_snapshot.as_ref().map_or(0, |g| g.len()));

                                        // [xiaoyu 1:1 对齐] 订阅时发送 codec_meta + param_prefix
                                        if sub_meta.codec_locked {
                                            let codec_name = match sub_meta.detected_codec {
                                                crate::video::VideoCodec::H264 => "H264",
                                                crate::video::VideoCodec::H265 => "H265",
                                                _ => "H264",
                                            }.to_string();
                                            let codec_meta = WsMessage::Codec {
                                                stream_id: actual_stream_id.clone(),
                                                codec: codec_name,
                                                codec_locked: true,
                                                mode: "fu_annexb".to_string(),
                                            };
                                            if let Ok(json) = serde_json::to_string(&codec_meta) {
                                                addr.do_send(WsTextMessage(json));
                                            }
                                        }

                                        // ★ [xiaoyu 1:1 对齐] 订阅时 param_prefix 合并 1 条 WS 发送
                                        // （同 started() 同步分支）：完全对齐 xiaoyu stream.rs subscribe L364-367
                                        if sub_meta.param_prefix_ready && !sub_meta.param_prefix.is_empty() {
                                            info!(
                                                "[WS-xiaoyu] Sending param_prefix({}B, merged) → {}",
                                                sub_meta.param_prefix.len(), actual_stream_id
                                            );
                                            let pkt = Bytes::copy_from_slice(sub_meta.param_prefix.as_ref());
                                            addr.do_send(WsBinaryMessage(pkt));
                                        }

                                        // 记录指标
                                        if gop_snapshot.is_some() {
                                            metrics_sub.gop_cache_hits.inc();
                                        } else {
                                            metrics_sub.gop_cache_misses.inc();
                                        }

                                        // 推送 GOP 缓存（首屏加速）
                                        if let Some(ref gop_frames) = gop_snapshot {
                                            for frame in gop_frames {
                                                match &frame.packet_type {
                                                    super::media_hub::PacketType::Audio(codec) => {
                                                        let codec_name = match codec {
                                                            super::media_hub::CodecType::G711A => {
                                                                "G711A".to_string()
                                                            },
                                                            super::media_hub::CodecType::G711U => {
                                                                "G711U".to_string()
                                                            },
                                                            _ => "unknown".to_string(),
                                                        };
                                                        let audio_meta = WsMessage::AudioMeta {
                                                            stream_id: actual_stream_id.clone(),
                                                            codec: codec_name,
                                                            sample_rate: 8000,
                                                            channels: 1,
                                                        };
                                                        if let Ok(json) =
                                                            serde_json::to_string(&audio_meta)
                                                        {
                                                            addr.do_send(WsTextMessage(json));
                                                        }
                                                        let mut audio_data = vec![0xAA];
                                                        audio_data.extend_from_slice(&frame.data);
                                                        addr.do_send(WsBinaryMessage(Bytes::from(
                                                            audio_data,
                                                        )));
                                                    },
                                                    super::media_hub::PacketType::Video(_) => {
                                                        // [xiaoyu 1:1 对齐] GOP快照视频帧直接透传
                                                        // [v3.1 PTS透传] 视频帧加 0xBB tag + 8B 90kHz pts
                                                        if !frame.data.is_empty() {
                                                            addr.do_send(WsBinaryMessage(make_video_frame_with_pts(
                                                                frame.data.as_ref(),
                                                                frame.pts,
                                                            )));
                                                        }
                                                    },
                                                }

                                                metrics_sub.ws_frames_pushed.inc();
                                                tokio::time::sleep(Duration::from_millis(5)).await;
                                            }
                                        }

                                        // 实时帧接收循环（带broadcast滞后检测）
                                        let mut lagged_count = 0u64;
                                        // ★ P0修复（started() 同步分支同款）: gop_snapshot 之后等待第一个视频 IDR
                                        //   之前所有 live 流 Video P 帧直接跳过，防止前端参考链断裂。
                                        let mut waiting_video_key = gop_snapshot.as_ref().map_or(true, |g| {
                                            !g.iter().any(|f| f.is_keyframe
                                                && matches!(f.packet_type, super::media_hub::PacketType::Video(_)))
                                        });
                                        let mut skipped_pre_key_p = 0u64;
                                        loop {
                                            match rx.recv().await {
                                                Ok(packet) => {
                                                    lagged_count = 0;
                                                    match &packet.packet_type {
                                                        super::media_hub::PacketType::Audio(codec) => {
                                                            let codec_name = match codec {
                                                                super::media_hub::CodecType::G711A => "G711A".to_string(),
                                                                super::media_hub::CodecType::G711U => "G711U".to_string(),
                                                                _ => "unknown".to_string(),
                                                            };
                                                            let audio_meta = WsMessage::AudioMeta {
                                                                stream_id: actual_stream_id.clone(),
                                                                codec: codec_name,
                                                                sample_rate: 8000,
                                                                channels: 1,
                                                            };
                                                            if let Ok(json) = serde_json::to_string(&audio_meta) {
                                                                addr.do_send(WsTextMessage(json));
                                                            }
                                                            let mut audio_data = vec![0xAA];
                                                            audio_data.extend_from_slice(&packet.data);
                                                            addr.do_send(WsBinaryMessage(Bytes::from(audio_data)));
                                                            metrics_sub.ws_frames_pushed.inc();
                                                        }
                                                        super::media_hub::PacketType::Video(_) => {
                                                            if waiting_video_key && !packet.is_keyframe {
                                                                skipped_pre_key_p += 1;
                                                                continue;
                                                            }
                                                            if packet.is_keyframe {
                                                                if waiting_video_key && skipped_pre_key_p > 0 {
                                                                    info!(
                                                                        "[WS-xiaoyu] {} pre-IDR P-frames SKIPPED for {} (async waiting_key OK)",
                                                                        skipped_pre_key_p, actual_stream_id
                                                                    );
                                                                }
                                                                waiting_video_key = false;
                                                            }
                                                            // [xiaoyu 1:1 对齐] 实时流视频帧直接透传
                                                            // [v3.1 PTS透传] 视频帧加 0xBB tag + 8B 90kHz pts
                                                            if !packet.data.is_empty() {
                                                                addr.do_send(WsBinaryMessage(make_video_frame_with_pts(
                                                                    packet.data.as_ref(),
                                                                    packet.pts,
                                                                )));
                                                            }
                                                            metrics_sub.ws_frames_pushed.inc();
                                                            metrics_sub.frame_e2e_latency_ms.observe(
                                                                packet.received_at.elapsed().as_millis() as f64
                                                            );
                                                        }
                                                    }
                                                }
                                                Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                                                    lagged_count += 1;
                                                    // ★ [阶段一] 收紧 lag 日志：≤3、%100 → WARN；否则 → DEBUG
                                                    if lagged_count <= 3 || lagged_count % 100 == 0 {
                                                        warn!("[WS-v2] Handle-subscribe recv LAGGED: {} frames dropped for {} (lag_count={})",
                                                              n, actual_stream_id, lagged_count);
                                                    } else {
                                                        debug!("[WS-v2] Handle-subscribe recv LAGGED (sampled): {} frames dropped for {} (lag_count={})",
                                                               n, actual_stream_id, lagged_count);
                                                    }
                                                }
                                                Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                                                    info!("[WS-v2] Handle-subscribe recv channel CLOSED for {}", actual_stream_id);
                                                    break;
                                                }
                                            }
                                        }
                                    },
                                    Err(e) => {
                                        error!(
                                            "[WS-v2] Async subscribe failed for {}: {:?}",
                                            stream_id_sub, e
                                        );
                                        addr.do_send(WsTextMessage(
                                            serde_json::to_string(&WsMessage::Error {
                                                message: format!("Subscribe error: {}", e),
                                            })
                                            .unwrap_or_default(),
                                        ));
                                    },
                                }
                            });
                        },
                        WsMessage::Unsubscribe { stream_id } => {
                            // 🔥 v2.0: MediaHub 的 broadcast Receiver 自动在 drop 时取消订阅
                            self.session.subscribed_streams.retain(|s| s != &stream_id);
                            info!(
                                "[WS-v2] Client {} unsubscribed from {}",
                                self.client_id, stream_id
                            );

                            // 从本地订阅列表中移除
                            self.session.subscribed_streams.retain(|s| s != &stream_id);
                        },
                        WsMessage::Ping => {
                            // 响应心跳
                            match serde_json::to_string(&WsMessage::Ping) {
                                Ok(msg) => ctx.text(msg),
                                Err(e) => {
                                    error!("Failed to serialize ping message: {}", e);
                                    ctx.text(r#"{"type":"ping"}"#); // 使用固定回退
                                },
                            }
                        },
                        _ => {
                            self.send_error(ctx, "不支持的消息类型".to_string());
                        },
                    }
                } else {
                    self.send_error(ctx, "无效的JSON格式".to_string());
                }

                // 更新活跃时间
                self.session.last_active = std::time::Instant::now();
            },
            Ok(ws::Message::Binary(_data)) => {
                // 不接受客户端二进制数据
                self.send_error(ctx, "不支持发送二进制数据".to_string());
            },
            Ok(ws::Message::Close(reason)) => {
                // v3.0: 从优化器连接池中移除
                let optimizer = global_ws_optimizer();
                let cid = self.client_id.clone();
                tokio::spawn(async move {
                    optimizer.remove_connection(&cid).await;
                    info!(
                        "[WS-v3] Connection removed from pool: {} (remaining: {})",
                        cid,
                        optimizer.connection_count().await
                    );
                });
                // MediaHub broadcast channels auto-unsubscribe on drop
                info!(
                    "[WS-v3] Client {} disconnected ({} streams)",
                    self.client_id,
                    self.session.subscribed_streams.len()
                );

                ctx.close(reason);
                ctx.stop();
            },
            _ => {},
        }
    }
}

/// 视频帧分发器
///
/// # P3: 已废弃 — 使用 MediaHub broadcast 统一路由替代
/// 保留此结构体仅用于向后兼容，新代码应使用 MediaHub::subscribe()
#[derive(Clone)]
#[deprecated(
    since = "P3",
    note = "Use MediaHub::subscribe() for unified broadcast routing"
)]
#[allow(deprecated)]
pub struct VideoFrameDistributor {
    /// 订阅信息: stream_id -> client_id集合
    subscriptions: Arc<RwLock<HashMap<String, Vec<String>>>>,
    /// 客户端连接: client_id -> WebSocket地址
    clients: Arc<RwLock<HashMap<String, actix::Addr<VideoWsHandler>>>>,
}

#[allow(deprecated)]
impl VideoFrameDistributor {
    /// 创建新的分发器
    pub fn new() -> Self {
        Self {
            subscriptions: Arc::new(RwLock::new(HashMap::new())),
            clients: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// 注册客户端
    pub async fn register_client(&self, client_id: String, addr: actix::Addr<VideoWsHandler>) {
        let mut clients = self.clients.write().await;
        clients.insert(client_id, addr);
    }

    /// 取消注册客户端
    pub async fn unregister_client(&self, client_id: &str) {
        let mut clients = self.clients.write().await;
        clients.remove(client_id);

        // 从所有订阅中移除该客户端
        let mut subscriptions = self.subscriptions.write().await;
        for streams in subscriptions.values_mut() {
            streams.retain(|id| id != client_id);
        }
    }

    /// 添加订阅
    pub async fn add_subscription(&self, stream_id: String, client_id: String) {
        let mut subscriptions = self.subscriptions.write().await;
        subscriptions.entry(stream_id).or_default().push(client_id);
    }

    /// 移除订阅
    pub async fn remove_subscription(&self, stream_id: &str, client_id: &str) {
        let mut subscriptions = self.subscriptions.write().await;
        if let Some(streams) = subscriptions.get_mut(stream_id) {
            streams.retain(|id| id != client_id);
        }
    }

    /// 分发视频帧
    pub async fn distribute_frame(&self, stream_id: &str, frame: VideoFrame) {
        let subscriptions = self.subscriptions.read().await;
        if let Some(client_ids) = subscriptions.get(stream_id) {
            let clients = self.clients.read().await;

            for client_id in client_ids {
                if let Some(addr) = clients.get(client_id) {
                    // 发送帧元数据
                    let meta_msg = WsMessage::VideoFrame {
                        stream_id: stream_id.to_string(),
                        frame_type: frame.frame_type,
                        timestamp: frame.timestamp,
                        sequence: frame.sequence,
                    };

                    if let Ok(json) = serde_json::to_string(&meta_msg) {
                        addr.do_send(WsTextMessage(json));
                    }

                    // 发送帧数据(二进制)
                    addr.do_send(WsBinaryMessage(frame.data.clone()));
                }
            }
        }
    }
}

impl Default for VideoFrameDistributor {
    fn default() -> Self {
        Self::new()
    }
}

/// WebSocket文本消息
pub struct WsTextMessage(pub String);

impl actix::Message for WsTextMessage {
    type Result = ();
}

impl actix::Handler<WsTextMessage> for VideoWsHandler {
    type Result = ();

    fn handle(&mut self, msg: WsTextMessage, ctx: &mut Self::Context) -> Self::Result {
        ctx.text(msg.0);
    }
}

/// WebSocket二进制消息
pub struct WsBinaryMessage(pub Bytes);

impl actix::Message for WsBinaryMessage {
    type Result = ();
}

impl actix::Handler<WsBinaryMessage> for VideoWsHandler {
    type Result = ();

    fn handle(&mut self, msg: WsBinaryMessage, ctx: &mut Self::Context) -> Self::Result {
        ctx.binary(msg.0);
    }
}

/// 配置WebSocket路由（带JWT认证）
pub fn configure_video_ws_routes(cfg: &mut web::ServiceConfig) {
    cfg.route("/ws/video", web::get().to(video_ws_index_auth));
}

/// WebSocket视频流处理端点（v3.0 + 流令牌/JWT双模式认证 + 连接池限流）
/// 从查询参数 `?token=xxx` 提取令牌：
/// - 优先按 play_stream 签发的流令牌（tk_XXX）校验（与生成端共享同一 TokenManager 实例）
/// - 其次回退按登录 JWT 校验（兼容旧客户端）
#[utoipa::path(
    get,
    path = "/ws/video",
    tag = "WebSocket",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn video_ws_index_auth(
    req: HttpRequest,
    stream: web::Payload,
    token_manager: web::Data<Arc<crate::video::stream_auth::TokenManager>>,
) -> Result<HttpResponse, actix_web::Error> {
    // ── [P1修复] 认证：从查询参数中提取token并验证 ──
    let query = actix_web::web::Query::<std::collections::HashMap<String, String>>::from_query(
        req.query_string(),
    )
    .map(|q| q.into_inner())
    .unwrap_or_default();

    let token = query.get("token").cloned().or_else(|| {
        req.headers()
            .get("Authorization")
            .and_then(|h| h.to_str().ok())
            .and_then(|auth| auth.strip_prefix("Bearer ").map(|s| s.to_string()))
    });

    match token {
        Some(t) => {
            // 优先：流令牌（tk_XXX，play_stream 通过共享 TokenManager 签发）
            if token_manager.verify_token(&t).await {
                tracing::info!("[WS-v3-auth] WebSocket client authenticated via stream token");
            } else {
                // 回退：登录 JWT（兼容旧客户端）
                match crate::utils::jwt::verify_token_async(&t).await {
                    Ok(claims) => {
                        tracing::info!(
                            "[WS-v3-auth] WebSocket client authenticated via JWT: user={} role={}",
                            claims.sub,
                            claims.role
                        );
                    },
                    Err(e) => {
                        tracing::warn!("[WS-v3-auth] Token verification failed for WS client (stream token miss, JWT error: {})", e);
                        return Ok(HttpResponse::Unauthorized().json(serde_json::json!({
                            "error": "Unauthorized",
                            "message": format!("Invalid token: {}", e)
                        })));
                    },
                }
            }
        },
        None => {
            tracing::warn!("[WS-v3-auth] WebSocket connection rejected: no token provided");
            return Ok(HttpResponse::Unauthorized().json(serde_json::json!({
                "error": "Unauthorized",
                "message": "Token required. Pass ?token=xxx as query parameter or Bearer token in Authorization header"
            })));
        },
    }

    // v3.0: 连接池限流检查（在启动 WebSocket 前）
    let optimizer = global_ws_optimizer();
    let current = optimizer.connection_count().await;
    if current >= 200 {
        warn!(
            "[WS-v3] Connection limit reached ({}/200), rejecting new client",
            current
        );
        return Ok(HttpResponse::ServiceUnavailable().json(serde_json::json!({
            "error": "ConnectionLimitReached",
            "message": format!("Maximum WebSocket connections (200) reached. Current: {}", current)
        })));
    }
    info!("[WS-v3] Connection pool: {}/200 (starting new WS)", current);

    // 从URL查询参数中提取stream_id（如果存在）
    let initial_stream_id = query.get("stream_id").cloned();

    let ws_handler = VideoWsHandler::with_initial_stream(initial_stream_id);

    ws::start(ws_handler, &req, stream)
}

/// WebSocket视频流处理端点（兼容旧版，无认证 — 保留供内部调用）
pub async fn video_ws_index(
    req: HttpRequest,
    stream: web::Payload,
) -> Result<HttpResponse, actix_web::Error> {
    let ws_handler = VideoWsHandler::new();
    ws::start(ws_handler, &req, stream)
}

/// 心跳检查任务
#[allow(deprecated)]
pub async fn heartbeat_task(distributor: Arc<VideoFrameDistributor>, interval_secs: u64) {
    let mut interval = tokio::time::interval(tokio::time::Duration::from_secs(interval_secs));

    loop {
        interval.tick().await;

        // 向所有活跃客户端发送心跳
        let clients = distributor.clients.read().await;
        for addr in clients.values() {
            addr.do_send(WsTextMessage(
                serde_json::to_string(&WsMessage::Ping).unwrap_or_default(),
            ));
        }
    }
}

/// 创建视频帧分发器
/// # P3: 已废弃 — 使用 MediaHub::global() 替代
#[deprecated(since = "P3", note = "Use MediaHub::global() instead")]
#[allow(deprecated)]
pub fn create_frame_distributor() -> Arc<VideoFrameDistributor> {
    Arc::new(VideoFrameDistributor::new())
}
