//! JT1078 TCP 推流接入模块 (原 distributors.rs Section 4)
//! 接收终端设备的 TCP 推流连接，解析 JT1078 协议帧并分发

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, RwLock};
use tracing::{debug, error, info, warn};

use crate::protocols::jt1078::{VideoDataType, parse_wire_header};
use crate::video::h264_nalu::{parse_h264_nalu_units, FuAReassembler};
use crate::video::{detect_codec_from_bitstream, CodecDetectConfidence, VideoCodec, VideoFrame, VideoFrameType};

/// 帧订阅者类型别名 - 简化复杂类型
type FrameSubscribers = HashMap<String, Vec<mpsc::Sender<VideoFrame>>>;

/// TCP推流客户端信息
pub struct TcpStreamClient {
    /// 设备SIM卡号
    pub sim_number: String,
    /// 通道号
    pub channel_id: u8,
    /// 连接地址
    pub addr: SocketAddr,
    /// 连接时间
    pub connected_at: Instant,
    /// 最后活跃时间
    pub last_active: Instant,
    /// 数据发送器（用于转发视频帧）
    pub frame_sender: Option<mpsc::Sender<VideoFrame>>,
    /// FU-A 分片重组器（每个连接独立维护，用于将 RTP 分片重组为完整 H.264 帧）
    pub fu_a_reassembler: FuAReassembler,
    /// JT1078 subpackage 分包缓冲区（用于拼接多包组成的完整视频帧）
    pub subpackage_buf: Vec<u8>,
}

/// TCP推流服务器配置
#[derive(Debug, Clone)]
pub struct TcpStreamServerConfig {
    /// 监听端口
    pub listen_port: u16,
    /// 最大连接数
    pub max_connections: usize,
    /// 接收缓冲区大小
    pub buffer_size: usize,
    /// 会话超时时间（秒）
    pub session_timeout: u64,
    /// 心跳间隔（秒）
    pub heartbeat_interval: u64,
}

impl Default for TcpStreamServerConfig {
    fn default() -> Self {
        Self {
            listen_port: 1078,
            max_connections: 1000,
            buffer_size: 65536,
            session_timeout: 300,
            heartbeat_interval: 60,
        }
    }
}

/// TCP推流服务器
/// 负责接收终端设备的TCP推流连接
/// 解析JT1078协议帧并转发给订阅者
pub struct TcpStreamServer {
    /// 客户端列表 (SIM:channel -> 客户端信息)
    clients: Arc<RwLock<HashMap<String, TcpStreamClient>>>,
    /// 配置
    config: TcpStreamServerConfig,
    /// 帧订阅者 (stream_id -> 订阅者列表)
    frame_subscribers: Arc<RwLock<FrameSubscribers>>,
    /// 统计信息
    stats: Arc<RwLock<TcpStreamStats>>,
    /// P0 修复: accept 循环 shutdown 信号
    shutdown: Arc<AtomicBool>,
}

/// TCP推流统计信息
#[derive(Debug, Clone, Default)]
pub struct TcpStreamStats {
    /// 当前连接数
    pub current_connections: usize,
    /// 总接收字节数
    pub total_bytes_received: u64,
    /// 总接收帧数
    pub total_frames_received: u64,
    /// 总分发帧数
    pub total_frames_distributed: u64,
    /// 错误帧数
    pub error_frames: u64,
}

impl TcpStreamServer {
    /// 创建新的TCP推流服务器
    pub fn new(config: TcpStreamServerConfig) -> Self {
        Self {
            clients: Arc::new(RwLock::new(HashMap::new())),
            config,
            frame_subscribers: Arc::new(RwLock::new(HashMap::new())),
            stats: Arc::new(RwLock::new(TcpStreamStats::default())),
            shutdown: Arc::new(AtomicBool::new(false)),
        }
    }

    /// 获取 shutdown 信号（外部可通过此信号优雅关闭 accept 循环）
    pub fn shutdown_signal(&self) -> Arc<AtomicBool> {
        self.shutdown.clone()
    }

    /// 发送 shutdown 信号
    pub fn signal_shutdown(&self) {
        self.shutdown.store(true, Ordering::SeqCst);
    }

    /// 启动TCP推流服务器
    pub async fn start(&self) -> Result<(), String> {
        let port = self.config.listen_port;
        info!("Starting JT1078 TCP stream server on port {}", port);

        let listener = TcpListener::bind(format!("0.0.0.0:{}", port))
            .await
            .map_err(|e| format!("Failed to bind TCP stream server: {}", e))?;

        info!("JT1078 TCP stream server started on port {}", port);

        let clients = self.clients.clone();
        let subscribers = self.frame_subscribers.clone();
        let stats = self.stats.clone();
        let max_connections = self.config.max_connections;
        let buffer_size = self.config.buffer_size;
        let shutdown = self.shutdown.clone();

        tokio::spawn(async move {
            loop {
                // P0 修复: 使用 select! 支持 shutdown 优雅退出
                tokio::select! {
                    accept_result = listener.accept() => {
                        match accept_result {
                            Ok((stream, addr)) => {
                                info!("New TCP stream connection from {}", addr);

                                // 检查连接数
                                let current_count = clients.read().await.len();
                                if current_count >= max_connections {
                                    warn!("Max TCP connections reached, rejecting {}", addr);
                                    let mut stream = stream;
                                    let _ = stream.shutdown().await;
                                    continue;
                                }

                                // 处理连接
                                let clients_clone = clients.clone();
                                let subscribers_clone = subscribers.clone();
                                let stats_clone = stats.clone();

                                tokio::spawn(async move {
                                    if let Err(e) = Self::handle_client(
                                        stream,
                                        addr,
                                        clients_clone,
                                        subscribers_clone,
                                        stats_clone,
                                        buffer_size,
                                    )
                                    .await
                                    {
                                        error!("TCP stream client error: {}", e);
                                    }
                                });
                            }
                            Err(e) => {
                                error!("TCP stream accept error: {}", e);
                                tokio::time::sleep(Duration::from_secs(1)).await;
                            }
                        }
                    }
                    _ = async {
                        // P0 修复: 定时检查 shutdown 信号（TcpListener::accept 不可取消）
                        while !shutdown.load(Ordering::Relaxed) {
                            tokio::time::sleep(Duration::from_millis(500)).await;
                        }
                    } => {
                        info!("TCP stream server shutdown signal received");
                        break;
                    }
                }
            }
        });

        Ok(())
    }

    /// 处理客户端连接
    async fn handle_client(
        mut stream: TcpStream,
        addr: SocketAddr,
        clients: Arc<RwLock<HashMap<String, TcpStreamClient>>>,
        subscribers: Arc<RwLock<HashMap<String, Vec<mpsc::Sender<VideoFrame>>>>>,
        stats: Arc<RwLock<TcpStreamStats>>,
        buffer_size: usize,
    ) -> Result<(), String> {
        let mut buffer = vec![0u8; buffer_size];
        // 记录本连接注册过的所有 client_key (format: "{sim}:{channel}")，
        // 用于断连时统一清理 clients map + DB status 为 inactive。
        // 旧代码硬编码清理 channel=1，导致其他通道永远残留活跃状态 → 平台"通道6伪活跃"。
        let mut registered_keys: HashSet<String> = HashSet::new();
        // 同时记录每个 key 对应的 (device_id, channel)，便于更新 DB
        let mut registered_devices: Vec<(String, u8)> = Vec::new();
        // 🔥 每个 TCP 连接维护独立的 FU-A 重组器（用于将 RTP 分片重组为完整 H.264 帧）
        let mut fu_a_reassembler = FuAReassembler::new();
        // [P0修复] JT1078 subpackage 分包缓冲区（用于拼接多包组成的完整视频帧）
        let mut subpackage_buf: Vec<u8> = Vec::new();

        loop {
            match stream.read(&mut buffer).await {
                Ok(0) => {
                    // 连接关闭
                    info!("TCP stream client disconnected: {}", addr);
                    break;
                },
                Ok(n) => {
                    let data = &buffer[..n];

                    // 更新统计
                    {
                        let mut stats = stats.write().await;
                        stats.total_bytes_received += n as u64;
                    }

                    // 🔥 解析JT1078帧（传入 FU-A 重组器 + subpackage分包缓冲区）
                    // [P0修复] 添加 subpackage_buf 参数，支持 JT1078 分包处理
                    if let Some((sim, channel, frame)) =
                        Self::parse_jt1078_frame(data, &mut fu_a_reassembler, &mut subpackage_buf)
                    {
                        // 🔧 P0修复：统一 stream_id 格式为 {phone}_ch{channel}，与 list_streams API 保持一致
                        let stream_id = format!("{}_ch{}", sim, channel);

                        // 注册客户端（首次）
                        let client_key = format!("{}:{}", sim, channel);
                        if !clients.read().await.contains_key(&client_key) {
                            let client = TcpStreamClient {
                                sim_number: sim.clone(),
                                channel_id: channel,
                                addr,
                                connected_at: Instant::now(),
                                last_active: Instant::now(),
                                frame_sender: None,
                                fu_a_reassembler: FuAReassembler::new(),
                                subpackage_buf: Vec::new(),
                            };
                            clients.write().await.insert(client_key.clone(), client);
                            registered_keys.insert(client_key.clone());
                            registered_devices.push((sim.clone(), channel));

                            {
                                let mut stats = stats.write().await;
                                stats.current_connections = clients.read().await.len();
                            }

                            info!(
                                "TCP stream client registered: sim={}, channel={}, total={}",
                                sim,
                                channel,
                                clients.read().await.len()
                            );

                            // 🔧 P0修复：自动注册到 video_streams 表
                            let stream_id_clone = stream_id.clone();
                            let terminal_no_clone = sim.clone();
                            let channel_clone = channel;
                            tokio::spawn(async move {
                                let rw_pool = crate::database::get_read_write_pool();
                                let pool = rw_pool.get_pool(false);
                                let result = match pool.as_postgres() {
                                    Some(pg_pool) => {
                                        sqlx::query(
                                            "INSERT INTO video_streams (stream_id, device_id, channel, status, created_at, updated_at) 
                                             VALUES ($1, $2, $3, 'active', NOW(), NOW())
                                             ON CONFLICT (device_id, channel) DO UPDATE SET status = 'active', updated_at = NOW()"
                                        )
                                        .bind(&stream_id_clone)
                                        .bind(&terminal_no_clone)
                                        .bind(channel_clone as i32)
                                        .execute(pg_pool.as_ref())
                                        .await
                                    }
                                    None => {
                                        error!("[VIDEO-DB] Only PostgreSQL is supported for video_streams");
                                        return;
                                    }
                                };

                                match result {
                                    Ok(_) => info!("[VIDEO-DB] Auto-registered stream to video_streams: stream_id={}, device={}, channel={}", stream_id_clone, terminal_no_clone, channel_clone),
                                    Err(e) => error!("[VIDEO-DB] Failed to auto-register stream: stream_id={}, error={}", stream_id_clone, e),
                                }
                            });
                        }

                        // 更新最后活跃时间
                        if let Some(client) = clients.write().await.get_mut(&client_key) {
                            client.last_active = Instant::now();
                        }

                        // 分发视频帧给订阅者
                        Self::distribute_frame(&subscribers, &stream_id, frame).await;
                    } else {
                        // FU-A 分片重组中或解析失败，不视为错误
                        tracing::debug!("JT1078 frame parsing returned None (may be FU-A fragment reassembly in progress) from TCP client {}", addr);
                    }
                },
                Err(e) => {
                    error!("TCP stream read error from {}: {}", addr, e);
                    break;
                },
            }
        }

        // 清理客户端：遍历本连接注册过的所有 (sim, channel)，统一清理内存 + DB
        if !registered_keys.is_empty() {
            // 1) 从 clients map 中移除本连接注册的所有条目
            {
                let mut clients_write = clients.write().await;
                for key in &registered_keys {
                    clients_write.remove(key);
                }
            }
            {
                let mut stats_write = stats.write().await;
                stats_write.current_connections = clients.read().await.len();
            }

            // 2) 同步更新 video_streams DB: 对应 device_id + channel → status='inactive'
            //    避免用户关闭设备端通道后，平台仍显示"活跃通道"的陈旧数据假象。
            if !registered_devices.is_empty() {
                let devices = registered_devices.clone();
                tokio::spawn(async move {
                    let rw_pool = crate::database::get_read_write_pool();
                    let pool = rw_pool.get_pool(false);
                    if let Some(pg_pool) = pool.as_postgres() {
                        for (device_id, channel) in &devices {
                            match sqlx::query(
                                "UPDATE video_streams SET status = 'inactive', updated_at = NOW() \
                                 WHERE device_id = $1 AND channel = $2 AND status = 'active'"
                            )
                            .bind(device_id)
                            .bind(*channel as i32)
                            .execute(pg_pool.as_ref())
                            .await
                            {
                                Ok(r) if r.rows_affected() > 0 => info!(
                                    "[VIDEO-DB] TCP disconnect → marked stream inactive: device={}, channel={}",
                                    device_id, channel
                                ),
                                Ok(_) => debug!(
                                    "[VIDEO-DB] TCP disconnect → stream already inactive or not exist: device={}, channel={}",
                                    device_id, channel
                                ),
                                Err(e) => error!(
                                    "[VIDEO-DB] TCP disconnect → failed marking inactive: device={}, channel={}, err={}",
                                    device_id, channel, e
                                ),
                            }
                        }
                    } else {
                        error!("[VIDEO-DB] Only PostgreSQL is supported for video_streams cleanup");
                    }
                });
            }
        }

        Ok(())
    }

    /// JT1078 subpackage 分包处理已内联实现（与 xiaoyu 对齐）
    /// ATOMIC=0: 完整帧，无需分包
    /// FIRST=1: 首包，清空缓冲区
    /// MIDDLE=3: 中间包，追加到缓冲区
    /// LAST=2: 尾包，追加后返回完整帧

    /// 解析JT1078帧（修复：JT1078 subpackage分包 + FU-A分片重组）
    /// 关键修复：添加JT1078 subpackage分包处理，与xiaoyu对齐
    /// 分包流程：首包→中间包→尾包，拼接完整RTP payload后再进入NALU处理
    fn parse_jt1078_frame(
        data: &[u8],
        reassembler: &mut FuAReassembler,
        subpackage_buf: &mut Vec<u8>,
    ) -> Option<(String, u8, VideoFrame)> {
        // [P0修复] 使用统一帧头解析器（支持国标30B/26B/18B + 厂商20B/17B变体）
        let wire = parse_wire_header(data)?;

        // 获取帧头长度和payload（帧头长度由解析器确定，不再硬编码20字节）
        let header_len = wire.header_length;
        if data.len() < header_len {
            return None;
        }
        let body = &data[header_len..];

        // [P0修复] JT1078 subpackage 分包处理（与xiaoyu对齐）
        // 只有完整帧（尾包到达）才进入后续NALU处理
        let rtp_payload = match (wire.is_start, wire.is_end) {
            (true, true) => {
                // 首+尾同包（单帧完整），直接使用body
                body.to_vec()
            }
            (true, false) => {
                // FIRST: 首包，清空旧缓冲区并缓存
                subpackage_buf.clear();
                subpackage_buf.extend_from_slice(body);
                debug!(
                    "[TCP-JT1078] SUBPACKAGE FIRST: sim={}, ch={}, body={}B",
                    wire.sim_card_no, wire.logic_channel, body.len()
                );
                return None;
            }
            (false, false) => {
                // 无分包标记：可能是 ATOMIC（完整帧）或 MIDDLE（中间包）
                // 判断依据：如果有活跃缓冲区，则视为 MIDDLE；否则视为 ATOMIC
                if !subpackage_buf.is_empty() {
                    // MIDDLE: 中间包，追加到缓冲区
                    subpackage_buf.extend_from_slice(body);
                    debug!(
                        "[TCP-JT1078] SUBPACKAGE MIDDLE: sim={}, ch={}, body={}B, accumulated={}B",
                        wire.sim_card_no, wire.logic_channel, body.len(), subpackage_buf.len()
                    );
                    return None;
                } else {
                    // ATOMIC: 无分包标记且无活跃缓冲区，直接使用body
                    body.to_vec()
                }
            }
            (false, true) => {
                // LAST: 尾包，追加后返回完整帧
                subpackage_buf.extend_from_slice(body);
                let complete = std::mem::take(subpackage_buf);
                debug!(
                    "[TCP-JT1078] SUBPACKAGE LAST: sim={}, ch={}, complete={}B",
                    wire.sim_card_no, wire.logic_channel, complete.len()
                );
                complete
            }
        };

        // 数据类型
        let data_type = VideoDataType::from(wire.data_type);

        // [H.265检测 v2.0] 真实码流证据优先策略
        let mut detected_codec = VideoCodec::H264;
        let vendor_hint_h265 = (wire.data_type & 0x10) != 0;
        let payload = &rtp_payload;

        // 第一步：真实码流双向检测（决定性）
        let (stream_codec, stream_confidence) = detect_codec_from_bitstream(payload)
            .unwrap_or((VideoCodec::H264, CodecDetectConfidence::None));

        match stream_confidence {
            CodecDetectConfidence::Strong => {
                detected_codec = stream_codec;
                debug!(
                    "[TCP-JT1078] Codec STRONG evidence: {:?} (vendor_bit4 hint={} OVERRULED), sim={}",
                    stream_codec,
                    vendor_hint_h265,
                    wire.sim_card_no
                );
            },
            CodecDetectConfidence::Weak => {
                detected_codec = stream_codec;
                debug!(
                    "[TCP-JT1078] Codec WEAK evidence: {:?} (vendor_bit4 hint={}, stream preferred), sim={}",
                    stream_codec,
                    vendor_hint_h265,
                    wire.sim_card_no
                );
            },
            CodecDetectConfidence::None => {
                if vendor_hint_h265 {
                    detected_codec = VideoCodec::H265;
                }
                debug!(
                    "[TCP-JT1078] Codec NO stream evidence, fallback to vendor_bit4={:?} (default H264), sim={}",
                    detected_codec,
                    wire.sim_card_no
                );
            },
        }

        let channel_id = wire.logic_channel;
        let sim = wire.sim_card_no.clone();

        // 使用帧序号或固定值作为时间戳近似值
        let timestamp = wire.sequence as u64;

        // 🔥 关键修复：FU-A分片重组（在完整RTP payload上操作）
        let nalus = parse_h264_nalu_units(payload);

        // 检查是否为FU-A分片
        if nalus.len() == 1 && nalus[0].nalu_type.is_fragment() {
            if let Some(complete_nalu) = reassembler.process_fu_a(&nalus[0]) {
                let frame_type = match data_type {
                    VideoDataType::IFrame => VideoFrameType::IFrame,
                    VideoDataType::PFrame => VideoFrameType::PFrame,
                    VideoDataType::BFrame => VideoFrameType::BFrame,
                    VideoDataType::AudioFrame => VideoFrameType::AudioFrame,
                    _ => VideoFrameType::PFrame,
                };

                debug!(
                    "[TCP-JT1078] FU-A重组完成: sim={}, ch={}, type={:?}, size={} bytes",
                    sim, channel_id, frame_type, complete_nalu.len()
                );

                return Some((
                    sim,
                    channel_id,
                    VideoFrame {
                        frame_type,
                        timestamp,
                        data: bytes::Bytes::from(complete_nalu),
                        sequence: wire.sequence as u32,
                        codec: detected_codec,
                    },
                ));
            } else {
                debug!(
                    "[TCP-JT1078] FU-A分片重组中: sim={}, ch={}, 等待更多分片",
                    sim, channel_id
                );
                return None;
            }
        }

        // 非FU-A分片：直接返回完整帧
        let frame_type = match data_type {
            VideoDataType::IFrame => VideoFrameType::IFrame,
            VideoDataType::PFrame => VideoFrameType::PFrame,
            VideoDataType::BFrame => VideoFrameType::BFrame,
            VideoDataType::AudioFrame => VideoFrameType::AudioFrame,
            _ => VideoFrameType::PFrame,
        };

        debug!(
            "[TCP-JT1078] 完整帧: sim={}, ch={}, type={:?}, size={} bytes, nalus={}",
            sim, channel_id, frame_type, payload.len(), nalus.len()
        );

        Some((
            sim,
            channel_id,
            VideoFrame {
                frame_type,
                timestamp,
                data: bytes::Bytes::from(payload.to_vec()),
                sequence: wire.sequence as u32,
                codec: detected_codec,
            },
        ))
    }

    /// 分发视频帧给订阅者
    async fn distribute_frame(
        subscribers: &Arc<RwLock<FrameSubscribers>>,
        stream_id: &str,
        frame: VideoFrame,
    ) {
        let subs = subscribers.read().await;
        if let Some(subscriber_list) = subs.get(stream_id) {
            for subscriber in subscriber_list {
                if let Err(e) = subscriber.try_send(frame.clone()) {
                    match e {
                        mpsc::error::TrySendError::Full(_) => {
                            warn!(
                                "Subscriber for stream {} channel full, dropping frame",
                                stream_id
                            );
                        },
                        mpsc::error::TrySendError::Closed(_) => {
                            debug!("Subscriber for stream {} disconnected", stream_id);
                        },
                    }
                }
            }

            {
                // 统计更新在调用方处理
            }
        }
    }

    /// 订阅视频流
    pub async fn subscribe_stream(&self, stream_id: &str) -> mpsc::Receiver<VideoFrame> {
        let (tx, rx) = mpsc::channel(512);
        let mut subs = self.frame_subscribers.write().await;
        subs.entry(stream_id.to_string())
            .or_insert_with(Vec::new)
            .push(tx);
        rx
    }

    /// 获取统计信息
    pub async fn get_stats(&self) -> TcpStreamStats {
        self.stats.read().await.clone()
    }

    /// 获取当前连接数
    pub async fn get_connection_count(&self) -> usize {
        self.clients.read().await.len()
    }

    /// 清理超时连接
    pub async fn cleanup_timeout_connections(&self) {
        let now = Instant::now();
        let timeout = Duration::from_secs(self.config.session_timeout);
        let mut removed = 0;

        let mut clients = self.clients.write().await;
        clients.retain(|key, client| {
            if now.duration_since(client.last_active) > timeout {
                info!("Cleaning up timeout TCP client: {}", key);
                removed += 1;
                false
            } else {
                true
            }
        });

        if removed > 0 {
            {
                let mut stats = self.stats.write().await;
                stats.current_connections = clients.len();
            }
            info!("Cleaned up {} timeout TCP connections", removed);
        }
    }
}

/// 配置TCP推流服务器路由（统计信息查询）
pub fn configure_tcp_stream_routes(cfg: &mut actix_web::web::ServiceConfig) {
    cfg.route(
        "/api/tcp-stream/stats",
        actix_web::web::get().to(get_tcp_stream_stats),
    );
}

/// 获取TCP推流统计信息
async fn get_tcp_stream_stats(
    server: actix_web::web::Data<Arc<TcpStreamServer>>,
) -> actix_web::HttpResponse {
    let stats = server.get_stats().await;
    actix_web::HttpResponse::Ok().json(serde_json::json!({
        "success": true,
        "stats": {
            "current_connections": stats.current_connections,
            "total_bytes_received": stats.total_bytes_received,
            "total_frames_received": stats.total_frames_received,
            "total_frames_distributed": stats.total_frames_distributed,
            "error_frames": stats.error_frames,
        }
    }))
}

/// 创建TCP推流服务器（便捷函数）
pub fn create_tcp_stream_server(config: TcpStreamServerConfig) -> Arc<TcpStreamServer> {
    Arc::new(TcpStreamServer::new(config))
}

#[cfg(test)]
mod tcp_stream_tests {
    use super::*;

    #[test]
    fn test_config_default() {
        let config = TcpStreamServerConfig::default();
        assert_eq!(config.listen_port, 1078);
        assert_eq!(config.max_connections, 1000);
    }
}
