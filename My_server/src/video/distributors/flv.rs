//! HTTP-FLV 流式输出模块 (原 distributors.rs Section 1)

use actix_web::{web, Error, HttpResponse};
use bytes::Bytes;
use futures_util::Stream;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tokio::sync::{mpsc, Mutex, RwLock};
use tracing::{debug, info, trace, warn};

use crate::video::transcoders::{FlvTranscoder, StreamOutput, StreamTranscoder, TranscodeConfig};
use crate::video::VideoFrame;

/// HTTP-FLV流管理器（v3.1: 修复死锁 — FlvTranscoder 内部已用 Arc<RwLock/Mutex> 同步，
/// 无需外层 Mutex，避免 process_frames() 持锁导致 subscribe() 阻塞）
/// 管理所有活跃的FLV流订阅者
pub struct FlvStreamManager {
    /// 流订阅者 (stream_id -> 订阅者列表)
    subscribers: Arc<RwLock<HashMap<String, Vec<mpsc::Sender<FlvData>>>>>,
    /// 流统计信息
    stats: Arc<RwLock<FlvStreamStats>>,
    /// FLV 转码器（每个流一个实例，内部已同步，无需外层 Mutex）
    transcoders: Arc<RwLock<HashMap<String, Arc<FlvTranscoder>>>>,
    /// 帧输入通道（stream_id → tx，flv_server 向 process_frames() 喂帧）
    frame_txs: Arc<RwLock<HashMap<String, mpsc::Sender<VideoFrame>>>>,
    /// 管线是否已启动（stream_id -> bool）
    pipeline_started: Arc<RwLock<HashMap<String, bool>>>,
    /// 管线输出接收器缓存（stream_id -> rx，供转发器使用）
    output_rxs: Arc<RwLock<HashMap<String, Arc<Mutex<mpsc::Receiver<StreamOutput>>>>>>,
}

/// FLV数据
#[derive(Debug, Clone)]
pub struct FlvData {
    /// FLV标签数据（包含标签头）
    pub tag: Vec<u8>,
    /// 是否为视频关键帧
    pub is_keyframe: bool,
}

/// FLV流统计信息
#[derive(Debug, Clone, Serialize, Default)]
pub struct FlvStreamStats {
    /// 活跃流数量
    pub active_streams: usize,
    /// 总订阅者数量
    pub total_subscribers: usize,
    /// 总发送字节数
    pub total_bytes_sent: u64,
    /// 总帧数
    pub total_frames_sent: u64,
}

impl FlvStreamManager {
    /// 创建新的FLV流管理器
    pub fn new() -> Self {
        Self {
            subscribers: Arc::new(RwLock::new(HashMap::new())),
            stats: Arc::new(RwLock::new(FlvStreamStats::default())),
            transcoders: Arc::new(RwLock::new(HashMap::new())),
            frame_txs: Arc::new(RwLock::new(HashMap::new())),
            pipeline_started: Arc::new(RwLock::new(HashMap::new())),
            output_rxs: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// 获取或创建流的 FlvTranscoder
    async fn get_transcoder(&self, stream_id: &str) -> Arc<FlvTranscoder> {
        let mut transcoders = self.transcoders.write().await;
        transcoders
            .entry(stream_id.to_string())
            .or_insert_with(|| {
                info!("[FLV-v3.1] Created FlvTranscoder for stream {}", stream_id);
                Arc::new(FlvTranscoder::new(TranscodeConfig::default()))
            })
            .clone()
    }

    /// 订阅FLV流（v3.3: 修复初始化竞争 — 确保FLV Header只发送一次）
    /// 返回接收器用于接收FLV数据
    ///
    /// 修复说明：
    /// 1. subscribe() 仅发送 FLV Header + ScriptTag（基础初始化）
    /// 2. AVC SequenceHeader 由 process_frames_impl() 在关键帧时统一发送
    /// 3. 避免 FLV Header 被重复发送导致 flv.js 解析混乱
    pub async fn subscribe(&self, stream_id: &str) -> mpsc::Receiver<FlvData> {
        // 确保管线已启动
        {
            let started = self.pipeline_started.read().await;
            if !started.contains_key(stream_id) {
                drop(started);
                self.start_pipeline(stream_id).await;
            }
        }

        let (tx, rx) = mpsc::channel(512);

        // 仅发送 FLV Header + ScriptTag（基础初始化，不含 AVC SequenceHeader）
        // AVC SequenceHeader 会在第一帧（I帧）到达时由 process_frames_impl 发送
        let transcoder = self.get_transcoder(stream_id).await;
        let basic_init_data = transcoder.build_basic_init_data().await;
        info!(
            "[FLV-v3.3] Built basic init data: {}B for stream {}",
            basic_init_data.len(),
            stream_id
        );

        // 发送基础初始化数据（FLV Header + ScriptTag）
        let _ = tx
            .send(FlvData {
                tag: basic_init_data,
                is_keyframe: true,
            })
            .await;

        // 如果 SPS/PPS 已缓存，立即发送 AVC SequenceHeader 给新订阅者
        let avc_seq_data = transcoder.build_avc_sequence_header_only().await;
        if let Some(avc_data) = avc_seq_data {
            info!(
                "[FLV-v3.3] Sending AVC SequenceHeader to new subscriber for stream {}",
                stream_id
            );
            let _ = tx
                .send(FlvData {
                    tag: avc_data,
                    is_keyframe: true,
                })
                .await;
        } else {
            info!("[FLV-v3.3] AVC SequenceHeader not ready yet, will send on first I-frame for stream {}", stream_id);
        }

        let mut subs = self.subscribers.write().await;
        subs.entry(stream_id.to_string())
            .or_insert_with(Vec::new)
            .push(tx);

        let sub_count = subs.len();
        let total_sub = subs.values().map(|v| v.len()).sum();
        drop(subs);

        {
            let mut stats = self.stats.write().await;
            stats.active_streams = sub_count;
            stats.total_subscribers = total_sub;
        }

        info!(
            "[FLV-v3.3] New subscriber for stream {}, total: {}",
            stream_id, total_sub
        );

        rx
    }

    /// 取消订阅
    pub async fn unsubscribe(&self, stream_id: &str, sender: &mpsc::Sender<FlvData>) {
        let mut subs = self.subscribers.write().await;
        if let Some(subscribers) = subs.get_mut(stream_id) {
            // 使用指针比较来找到要移除的 sender
            subscribers.retain(|tx| !std::ptr::eq(tx as *const _, sender as *const _));

            if subscribers.is_empty() {
                subs.remove(stream_id);
            }
        }

        {
            let mut stats = self.stats.write().await;
            stats.active_streams = subs.len();
            stats.total_subscribers = subs.values().map(|v| v.len()).sum();
        }
    }

    /// 启动 process_frames() 管线（首次推流时调用）
    /// 创建 frame_channel → spawn process_frames() → 输出广播给 subscribers
    async fn start_pipeline(&self, stream_id: &str) {
        let mut started = self.pipeline_started.write().await;
        if started.contains_key(stream_id) {
            return;
        }
        started.insert(stream_id.to_string(), true);
        drop(started);

        crate::utils::log::debug_event(
            "D",
            "FLV pipeline starting",
            serde_json::json!({"stream_id": stream_id}),
        );

        let (frame_tx, frame_rx) = mpsc::channel::<VideoFrame>(256);

        // 存储 frame_tx 供 push_frame() 使用
        self.frame_txs
            .write()
            .await
            .insert(stream_id.to_string(), frame_tx);

        // 准备 pipeline 所需的共享引用
        let transcoder = self.get_transcoder(stream_id).await;
        let subs = self.subscribers.clone();
        let stats = self.stats.clone();
        let sid = stream_id.to_string();

        // Step 0: 启动转码器（v3.2: 无需 lock）
        if let Err(e) = transcoder.start().await {
            warn!(
                "[FLV-v3.2] Transcoder start failed for {}: {}",
                stream_id, e
            );
        }

        // Step 1: 创建输出 channel 并设置到转码器
        let (output_tx, output_rx) = mpsc::channel::<StreamOutput>(100);

        // 用 Arc<Mutex> 包装 receiver, 供转发器使用
        let output_rx_shared = Arc::new(Mutex::new(output_rx));
        self.output_rxs
            .write()
            .await
            .insert(stream_id.to_string(), output_rx_shared.clone());

        // 设置转码器的 output_tx (v3.2: 无需 lock)
        transcoder.set_output_tx(output_tx).await;

        // Step 2: spawn process_frames() 批量管线（v3.2: 无需 lock，直接调用 &self 方法）
        let tc_ref = transcoder.clone();
        tokio::spawn(async move {
            tc_ref.process_frames(frame_rx).await;
        });

        // Step 3: spawn 输出转发器（从 output_rx 读取 → 广播给所有 subscribers）
        // v3.2 fix: 不在持有 subscribers 读锁时 await send()，避免阻塞 subscribe() 的写锁
        let subs = subs;
        let stats = stats;
        let sid_clone = sid.clone();
        let sid_for_log = sid_clone.clone();
        tokio::spawn(async move {
            let mut output_rx_guard = output_rx_shared.lock().await;
            info!(
                "[FLV-v3.2] Output forwarder started for stream {}",
                sid_clone
            );
            let mut frame_count = 0u64;
            while let Some(output) = output_rx_guard.recv().await {
                frame_count += 1;
                let flv = FlvData {
                    tag: output.data.to_vec(),
                    is_keyframe: output.is_key_frame,
                };

                // v3.2 fix: 只在读取订阅者列表时持锁，发送数据时不持锁
                // ★ [阶段三 零开销快出] 订阅者为零：跳过 clone/for-loop/stats write，继续消费队列
                let subscriber_txs: Vec<mpsc::Sender<FlvData>> = {
                    let subs_guard = subs.read().await;
                    subs_guard
                        .get(&sid_clone)
                        .map(|v| v.clone())
                        .unwrap_or_default()
                };
                let subscriber_count = subscriber_txs.len();
                // [阶段三] 无订阅者：不再做 FlvData N×clone / tx.send / stats write
                if subscriber_count == 0 {
                    trace!(
                        "[FLV-v3.6] Forwarder drop frame #{} ({}B, key={}) — zero subscribers for stream {}",
                        frame_count, flv.tag.len(), flv.is_keyframe, sid_clone
                    );
                    continue;
                }
                if frame_count <= 3 || frame_count % 100 == 0 {
                    info!("[FLV-v3.2] Forwarding frame #{} ({}B, key={}) to {} subscribers for stream {}",
                        frame_count, flv.tag.len(), flv.is_keyframe, subscriber_count, sid_clone);
                }
                for tx in &subscriber_txs {
                    if tx.send(flv.clone()).await.is_err() {
                        debug!("[FLV-v3.2] Subscriber channel send failed (closed)");
                    }
                }

                // 更新统计
                let mut s = stats.write().await;
                s.total_frames_sent += 1;
                s.total_bytes_sent += flv.tag.len() as u64;
            }
            info!(
                "[FLV-v3.2] Output forwarder stopped for stream {} (frames forwarded: {})",
                sid_for_log, frame_count
            );
        });

        // v3.4 fix: 标记管线已初始化，避免 process_frames_impl() 首帧处理时重复发送 FLV Header
        // 因为 subscribe() 已经发送了基础初始化数据（FLV Header + ScriptTag）
        transcoder.mark_pipeline_inited().await;

        info!(
            "[FLV-v3.4] Pipeline started for stream {} (marked as inited to avoid duplicate init)",
            stream_id
        );
    }

    /// 推送FLV数据到订阅者（v3.6: 阶段三对齐xiaoyu 无订阅者直接跳过）
    ///
    ///   xiaoyu 基准（stream.rs feed_and_forward）：
    ///     if self.subscribers.is_empty() { continue; }
    ///
    ///   节省成本：无订阅者时跳过 frame.clone() + tx.send(Clone 序列化) +
    ///     process_frames_impl 全量FLV转码（SPS/PPS缓存命中/序列头构建/Tag封装）。
    pub async fn push_frame(&self, stream_id: &str, frame: &VideoFrame) -> Result<(), String> {
        // =====================================================================
        // ★ [阶段三 热路径快出] 无订阅者 → 管线不启动、不clone、不转码、不发送。
        // 只在关键帧上保证“有订阅者时可出画面”，与xiaoyu行为严格一致。
        // =====================================================================
        let has_subscribers = {
            let subs = self.subscribers.read().await;
            subs.get(stream_id).map_or(false, |v| !v.is_empty())
        };
        if !has_subscribers {
            trace!(
                "[FLV-v3.6] SKIP no subscribers stream={} frame_type={:?} len={}",
                stream_id, frame.frame_type, frame.data.len()
            );
            return Ok(());
        }

        // 确保管线已启动
        {
            let started = self.pipeline_started.read().await;
            if !started.contains_key(stream_id) {
                drop(started);
                self.start_pipeline(stream_id).await;
            }
        }

        // 通过 frame_channel 向 process_frames() 管线喂帧
        let frame_txs = self.frame_txs.read().await;
        if let Some(tx) = frame_txs.get(stream_id) {
            tx.send(frame.clone())
                .await
                .map_err(|e| format!("[FLV-v3.6] Failed to send frame to pipeline: {}", e))
        } else {
            Err(format!(
                "[FLV-v3.6] Pipeline not started for stream {}",
                stream_id
            ))
        }
    }

    /// 获取统计信息
    pub async fn get_stats(&self) -> FlvStreamStats {
        self.stats.read().await.clone()
    }
}

impl Default for FlvStreamManager {
    fn default() -> Self {
        Self::new()
    }
}

/// FLV流响应
struct FlvStreamResponse {
    receiver: mpsc::Receiver<FlvData>,
    first_frame_sent: bool,
}

impl Stream for FlvStreamResponse {
    type Item = Result<Bytes, Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match Pin::new(&mut self.receiver).poll_recv(cx) {
            Poll::Ready(Some(flv_data)) => {
                if !self.first_frame_sent {
                    info!(
                        "[FLV-v3.2] Stream poll_next FIRST frame: {}B, is_keyframe={}",
                        flv_data.tag.len(),
                        flv_data.is_keyframe
                    );
                    self.first_frame_sent = true;
                } else {
                    debug!(
                        "[FLV-v3.2] Stream poll_next: {}B, key={}",
                        flv_data.tag.len(),
                        flv_data.is_keyframe
                    );
                }
                Poll::Ready(Some(Ok(Bytes::from(flv_data.tag))))
            },
            Poll::Ready(None) => {
                info!("[FLV-v3.0] Stream poll_next: receiver closed (None)");
                Poll::Ready(None)
            },
            Poll::Pending => {
                // Don't log Pending to avoid spam - just return
                Poll::Pending
            },
        }
    }
}

/// HTTP-FLV播放端点
/// GET /{stream_id}.flv （配置在 /live scope 下，实际路径为 /live/{stream_id}.flv）
///
/// CORS 说明：全局 CORS 中间件已处理跨域，此处不再手动设置 Access-Control-Allow-Origin
/// 之前手动设置 "*" 会与全局白名单模式冲突，导致浏览器在某些情况下拒绝请求
#[utoipa::path(
    get,
    path = "/live/{stream_id}.flv",
    tag = "Streaming",
    params(("stream_id" = String, Path, description = "流ID")),
    responses(
        (status = 200, description = "FLV 视频流"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn play_flv(
    path: web::Path<String>,
    query: web::Query<FlvPlayQuery>,
    flv_manager: web::Data<Arc<FlvStreamManager>>,
) -> Result<HttpResponse, Error> {
    let stream_id = path.into_inner();

    // 流鉴权由 StreamAuthMiddleware 统一处理
    if query.key.is_some() {
        debug!("FLV play request with key for stream {}", stream_id);
    }

    info!("[FLV-v3.3] play_flv request for stream: {}", stream_id);

    // 订阅FLV流（subscribe() 内部发送基础初始化数据）
    let receiver = flv_manager.subscribe(&stream_id).await;
    info!(
        "[FLV-v3.3] subscribe() returned, starting stream response for {}",
        stream_id
    );

    // 创建响应流
    let flv_stream = FlvStreamResponse {
        receiver,
        first_frame_sent: false,
    };

    // 返回FLV流响应（CORS 由全局中间件处理，不再手动设置）
    Ok(HttpResponse::Ok()
        .append_header(("Content-Type", "video/x-flv"))
        .append_header(("Cache-Control", "no-cache"))
        .append_header(("Connection", "keep-alive"))
        .streaming(flv_stream))
}

/// FLV播放查询参数
#[derive(Debug, Deserialize)]
pub struct FlvPlayQuery {
    /// 推流密钥（可选）
    pub key: Option<String>,
}

/// 获取FLV统计信息
/// GET /api/flv/stats
#[utoipa::path(
    get,
    path = "/api/flv/stats",
    tag = "Streaming",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_flv_stats(flv_manager: web::Data<Arc<FlvStreamManager>>) -> HttpResponse {
    let stats = flv_manager.get_stats().await;
    HttpResponse::Ok().json(serde_json::json!({
        "success": true,
        "stats": stats
    }))
}

/// 配置FLV路由
/// [P0修复] 挂载到 /live scope 下，与 video_service.rs 生成的 flv_url=/live/{stream_id}.flv 完全对齐
pub fn configure_flv_routes(cfg: &mut web::ServiceConfig) {
    cfg.service(
        web::scope("/live")
            .route("/{stream_id}.flv", web::get().to(play_flv))
    )
    .route("/api/flv/stats", web::get().to(get_flv_stats));
}

/// 创建FLV流管理器（便捷函数）
pub fn create_flv_manager() -> Arc<FlvStreamManager> {
    Arc::new(FlvStreamManager::new())
}

#[cfg(test)]
mod flv_tests {
    // HTTP-FLV 转码器集成测试已由 transcoders/flv.rs 覆盖
    // build_flv_header / build_script_tag 函数已移除（功能由 FlvTranscoder::process_frame 提供）
}
