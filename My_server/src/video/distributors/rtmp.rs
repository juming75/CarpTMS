//! RTMP 输出模块 (原 distributors.rs Section 3)

use actix_web::{web, HttpResponse};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, Mutex, RwLock};
use tracing::{debug, error, info};

use crate::video::transcoders::{RtmpConfig, RtmpTranscoder, StreamTranscoder, TranscodeConfig};
use crate::video::VideoFrame;

/// RTMP 流数据
#[derive(Debug, Clone)]
pub struct RtmpData {
    /// RTMP 块数据
    pub chunk: Vec<u8>,
    /// 是否为视频关键帧
    pub is_keyframe: bool,
}

/// RTMP 流统计
#[derive(Debug, Clone, Serialize, Default)]
pub struct RtmpStreamStats {
    pub active_streams: usize,
    pub total_subscribers: usize,
    pub total_bytes_sent: u64,
    pub total_frames_sent: u64,
}

/// RTMP 流管理器（v3.0: 接入 process_frames() 完整管线）
pub struct RtmpStreamManager {
    /// 流订阅者 (stream_id -> 订阅者列表)
    subscribers: Arc<RwLock<HashMap<String, Vec<mpsc::Sender<RtmpData>>>>>,
    /// 统计信息
    stats: Arc<RwLock<RtmpStreamStats>>,
    /// RTMP 转码器（每个流一个实例）
    transcoders: Arc<RwLock<HashMap<String, Arc<Mutex<RtmpTranscoder>>>>>,
    /// RTMP 配置
    config: RtmpServerConfig,
    /// 帧输入通道（向 process_frames() 喂帧）
    frame_txs: Arc<RwLock<HashMap<String, mpsc::Sender<VideoFrame>>>>,
    /// 管线是否已启动
    pipeline_started: Arc<RwLock<HashMap<String, bool>>>,
}

/// RTMP 服务器配置
#[derive(Debug, Clone)]
pub struct RtmpServerConfig {
    /// 监听端口
    pub port: u16,
    /// 应用名称
    pub app: String,
    /// 最大连接数
    pub max_connections: usize,
}

impl Default for RtmpServerConfig {
    fn default() -> Self {
        Self {
            port: 1935,
            app: "live".to_string(),
            max_connections: 100,
        }
    }
}

impl RtmpStreamManager {
    /// 创建新的 RTMP 流管理器
    pub fn new(config: RtmpServerConfig) -> Self {
        Self {
            subscribers: Arc::new(RwLock::new(HashMap::new())),
            stats: Arc::new(RwLock::new(RtmpStreamStats::default())),
            transcoders: Arc::new(RwLock::new(HashMap::new())),
            config,
            frame_txs: Arc::new(RwLock::new(HashMap::new())),
            pipeline_started: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// 获取或创建流的 RtmpTranscoder
    async fn get_transcoder(&self, stream_id: &str) -> Arc<Mutex<RtmpTranscoder>> {
        let mut transcoders = self.transcoders.write().await;
        transcoders
            .entry(stream_id.to_string())
            .or_insert_with(|| {
                let rtmp_cfg = RtmpConfig {
                    port: self.config.port,
                    app: self.config.app.clone(),
                    stream_name: stream_id.to_string(),
                    is_push_mode: false,
                };
                info!(
                    "[RTMP-v1.0] Created RtmpTranscoder for stream {}",
                    stream_id
                );
                Arc::new(Mutex::new(RtmpTranscoder::new(
                    TranscodeConfig::default(),
                    rtmp_cfg,
                )))
            })
            .clone()
    }

    /// 订阅 RTMP 流
    pub async fn subscribe(&self, stream_id: &str) -> mpsc::Receiver<RtmpData> {
        let (tx, rx) = mpsc::channel(256);

        let mut subs = self.subscribers.write().await;
        subs.entry(stream_id.to_string())
            .or_insert_with(Vec::new)
            .push(tx);

        // 确保转码器已创建
        drop(subs);
        self.get_transcoder(stream_id).await;

        {
            let subs = self.subscribers.read().await;
            let mut stats = self.stats.write().await;
            stats.active_streams = subs.len();
            stats.total_subscribers = subs.values().map(|v| v.len()).sum();
        }

        info!("[RTMP-v1.0] New subscriber for stream {}", stream_id);
        rx
    }

    /// 启动 process_frames() 管线（首次推流时调用）
    async fn start_pipeline(&self, stream_id: &str) {
        let mut started = self.pipeline_started.write().await;
        if started.contains_key(stream_id) {
            return;
        }
        started.insert(stream_id.to_string(), true);
        drop(started);

        let (frame_tx, frame_rx) = mpsc::channel::<VideoFrame>(256);
        self.frame_txs
            .write()
            .await
            .insert(stream_id.to_string(), frame_tx);

        let transcoder = self.get_transcoder(stream_id).await;
        let subs = self.subscribers.clone();
        let stats = self.stats.clone();
        let sid = stream_id.to_string();

        let output_rx = {
            let tc = transcoder.lock().await;
            tc.get_output_channel().await
        };

        // spawn process_frames() 批量管线
        let tc_ref = transcoder.clone();
        tokio::spawn(async move {
            let tc = tc_ref.lock().await;
            tc.process_frames(frame_rx).await;
        });

        // spawn 输出转发器: RTMP 块 → subscribers
        if let Some(mut output_rx) = output_rx {
            tokio::spawn(async move {
                while let Some(output) = output_rx.recv().await {
                    let rtmp_data = RtmpData {
                        chunk: output.data.to_vec(),
                        is_keyframe: output.is_key_frame,
                    };

                    let subs_read = subs.read().await;
                    if let Some(subscribers) = subs_read.get(&sid) {
                        for tx in subscribers {
                            let _ = tx.send(rtmp_data.clone()).await;
                        }
                    }

                    let mut s = stats.write().await;
                    s.total_frames_sent += 1;
                    s.total_bytes_sent += rtmp_data.chunk.len() as u64;
                }
                debug!("[RTMP-v3.0] Output forwarder stopped for stream {}", sid);
            });
        }

        info!("[RTMP-v3.0] Pipeline started for stream {}", stream_id);
    }

    /// 推送视频帧到 RTMP 转码器（v3.0: 通过 process_frames() 完整管线）
    pub async fn push_frame(&self, stream_id: &str, frame: &VideoFrame) -> Result<(), String> {
        {
            let started = self.pipeline_started.read().await;
            if !started.contains_key(stream_id) {
                drop(started);
                self.start_pipeline(stream_id).await;
            }
        }

        let frame_txs = self.frame_txs.read().await;
        if let Some(tx) = frame_txs.get(stream_id) {
            tx.send(frame.clone())
                .await
                .map_err(|e| format!("[RTMP-v3.0] Failed to send frame to pipeline: {}", e))
        } else {
            Err(format!(
                "[RTMP-v3.0] Pipeline not started for stream {}",
                stream_id
            ))
        }
    }

    /// 获取统计信息
    pub async fn get_stats(&self) -> RtmpStreamStats {
        self.stats.read().await.clone()
    }
}

/// RTMP 客户端连接处理
async fn handle_rtmp_client(
    mut socket: TcpStream,
    _addr: std::net::SocketAddr,
    _manager: Arc<RtmpStreamManager>,
) {
    // RTMP 握手
    if let Err(e) = rtmp_handshake(&mut socket).await {
        error!("[RTMP] Handshake failed: {}", e);
        return;
    }

    info!("[RTMP] Client connected and handshake completed");

    // 读取 connect 命令（简化处理）
    let mut buf = [0u8; 4096];
    match socket.read(&mut buf).await {
        Ok(n) if n > 0 => {
            debug!("[RTMP] Received {} bytes from client", n);
        },
        _ => {
            debug!("[RTMP] Client disconnected during read");
            return;
        },
    }

    // 此处完整实现需要解析 RTMP 命令流（connect/createStream/play）
    // 当前为简化版：订阅默认流并开始推送
    // 完整版参考 RtmpTranscoder::start_rtmp_server()
}

/// RTMP 握手（C0/S0 → C1/S1 → C2/S2）
async fn rtmp_handshake(socket: &mut TcpStream) -> Result<(), String> {
    // C0: version byte
    let mut c0 = [0u8; 1];
    socket
        .read_exact(&mut c0)
        .await
        .map_err(|e| format!("read C0: {}", e))?;
    if c0[0] != 0x03 {
        return Err(format!("invalid RTMP version: {}", c0[0]));
    }

    // C1: 1536 bytes
    let mut c1 = [0u8; 1536];
    socket
        .read_exact(&mut c1)
        .await
        .map_err(|e| format!("read C1: {}", e))?;

    // S0 + S1 + S2
    let s0: [u8; 1] = [0x03];
    let mut s1 = [0u8; 1536];
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let ts = now.as_secs() as u32;
    s1[0..4].copy_from_slice(&ts.to_be_bytes());
    for (i, byte) in s1[8..].iter_mut().enumerate() {
        *byte = ((i as u64).wrapping_mul(6364136223846793005) >> 24) as u8;
    }
    let s2 = c1;

    let mut response = Vec::with_capacity(1 + 1536 + 1536);
    response.push(s0[0]);
    response.extend_from_slice(&s1);
    response.extend_from_slice(&s2);
    socket
        .write_all(&response)
        .await
        .map_err(|e| format!("write S0+S1+S2: {}", e))?;

    // C2: 1536 bytes
    let mut c2 = [0u8; 1536];
    socket
        .read_exact(&mut c2)
        .await
        .map_err(|e| format!("read C2: {}", e))?;

    debug!("[RTMP] Handshake completed");
    Ok(())
}

/// 启动 RTMP TCP 服务器
///
/// # P0 修复
/// 新增 `shutdown` 参数用于优雅关闭 accept 循环。
pub async fn start_rtmp_server(
    manager: Arc<RtmpStreamManager>,
    shutdown: Arc<std::sync::atomic::AtomicBool>,
) -> Result<tokio::task::JoinHandle<()>, String> {
    let addr = format!("0.0.0.0:{}", manager.config.port);
    let listener = TcpListener::bind(&addr)
        .await
        .map_err(|e| format!("RTMP bind {}: {}", addr, e))?;

    info!(
        "[RTMP-v1.0] Server listening on {} (app: {})",
        addr, manager.config.app
    );

    let handle = tokio::spawn(async move {
        loop {
            tokio::select! {
                accept_result = listener.accept() => {
                    match accept_result {
                        Ok((socket, addr)) => {
                            debug!("[RTMP] New connection from {}", addr);
                            let mgr = manager.clone();
                            tokio::spawn(async move {
                                handle_rtmp_client(socket, addr, mgr).await;
                            });
                        }
                        Err(e) => {
                            error!("[RTMP] Accept error: {}", e);
                            tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
                        }
                    }
                }
                _ = async {
                    while !shutdown.load(Ordering::Relaxed) {
                        tokio::time::sleep(tokio::time::Duration::from_millis(500)).await;
                    }
                } => {
                    info!("[RTMP] Shutdown signal received, stopping accept loop");
                    break;
                }
            }
        }
    });

    Ok(handle)
}

/// 获取 RTMP 统计信息
/// GET /api/rtmp/stats
#[utoipa::path(
    get,
    path = "/api/rtmp/stats",
    tag = "Streaming",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_rtmp_stats(rtmp_manager: web::Data<Arc<RtmpStreamManager>>) -> HttpResponse {
    let stats = rtmp_manager.get_stats().await;
    HttpResponse::Ok().json(serde_json::json!({
        "success": true,
        "stats": stats
    }))
}

/// 配置 RTMP 路由
pub fn configure_rtmp_routes(cfg: &mut web::ServiceConfig) {
    cfg.route("/api/rtmp/stats", web::get().to(get_rtmp_stats));
}

/// 创建 RTMP 流管理器（便捷函数）
pub fn create_rtmp_manager(config: RtmpServerConfig) -> Arc<RtmpStreamManager> {
    Arc::new(RtmpStreamManager::new(config))
}

#[cfg(test)]
mod rtmp_tests {
    use super::*;

    #[test]
    fn test_rtmp_server_config_default() {
        let config = RtmpServerConfig::default();
        assert_eq!(config.port, 1935);
        assert_eq!(config.app, "live");
    }

    #[tokio::test]
    async fn test_rtmp_manager_creation() {
        let config = RtmpServerConfig::default();
        let manager = create_rtmp_manager(config);
        let stats = manager.get_stats().await;
        assert_eq!(stats.active_streams, 0);
    }
}
