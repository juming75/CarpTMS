//! / Client API 服务器模块
// 负责处理来自客户端(桌面、移动APP)的TCP连接和数据
//
// 支持两种协议模式:
//   - 文本模式 (默认): JSON + 换行分隔，兼容性好
//   - 二进制模式 (v2): [MAGIC:2][VERSION:1][FLAGS:1][LENGTH:4][PAYLOAD:N][CHECKSUM:1]
//     支持压缩、校验和、粘包/半包处理

use actix::prelude::*;
use std::collections::HashMap;
use std::io::Read;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex, RwLock};
use tracing::{debug, error, info, warn};

use crate::infrastructure::message_router::router::MessageRouter;
use crate::infrastructure::message_router::types::TcpDeviceMessage;
use crate::utils::jwt;

/// 协议模式
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientApiProtocolMode {
    /// JSON + 换行（兼容模式）
    Text,
    /// 二进制帧协议（高性能模式，支持压缩和校验）
    Binary,
    /// 自动检测：首条消息前2字节为 MAGIC 则切二进制
    Auto,
}

impl Default for ClientApiProtocolMode {
    fn default() -> Self {
        Self::Auto
    }
}

// ============================================================
// 二进制帧协议常量 — 定义 Client API v2 线协议规范
// 帧格式: [MAGIC:2][VERSION:1][FLAGS:1][LENGTH:4][PAYLOAD:N][CHECKSUM:1]
// ============================================================
/// 帧头魔数 (0xCAFE = "Coffee" → 易于 Wireshark 识别)
pub(crate) const FRAME_MAGIC: u16 = 0xCAFE;
/// 帧头大小: magic(2) + version(1) + flags(1) + length(4) = 8 bytes
pub(crate) const FRAME_HEADER_SIZE: usize = 8;
/// 最大载荷 ~16MB（防 DoS）
pub(crate) const FRAME_MAX_PAYLOAD: usize = 0x00FFFFFF;
/// 协议版本号
pub(crate) const FRAME_VERSION: u8 = 0x01;

/// 解析后的帧（用于二进制协议模式，与 read_frame 配合使用）
struct ParsedFrame {
    payload: Vec<u8>,
}

// 客户端状态 - 使用分离的读写半部
pub struct ClientApiClientState {
    pub client_id: String,
    pub addr: SocketAddr,
    pub token: String,
    pub user_id: Option<String>,
    pub last_activity: Mutex<Instant>,
    pub write_half: Arc<Mutex<tokio::net::tcp::OwnedWriteHalf>>,
    pub buffer: Mutex<Vec<u8>>,
    pub connection_time: Instant,
    pub total_data_received: Mutex<u64>,
    pub total_data_sent: Mutex<u64>,
    pub subscribed_topics: Mutex<Vec<String>>,
    /// 当前连接的协议模式（Auto 模式下首次检测后固定）
    pub protocol_mode: Mutex<ClientApiProtocolMode>,
}

// 客户端API响应
#[derive(serde::Serialize)]
enum ClientApiResponse {
    #[serde(rename = "auth")]
    Auth {
        success: bool,
        user_id: Option<String>,
    },
    #[serde(rename = "subscribe")]
    Subscribe { success: bool, topics: Vec<String> },
    #[serde(rename = "unsubscribe")]
    Unsubscribe { success: bool, topics: Vec<String> },
    #[serde(rename = "publish")]
    Publish { success: bool, topic: String },
    #[serde(rename = "response")]
    Response {
        id: String,
        result: serde_json::Value,
    },
    #[serde(rename = "error")]
    Error { code: u32, message: String },
    #[serde(rename = "heartbeat")]
    Heartbeat { timestamp: u64 },
}

// Client API 服务器
pub struct ClientApiServer {
    addr: SocketAddr,
    listener: Option<TcpListener>,
    clients: Arc<RwLock<HashMap<String, Arc<ClientApiClientState>>>>,
    max_connections: usize,
    message_router: Option<Addr<MessageRouter>>,
    cleanup_interval: Duration,
    client_timeout: Duration,
    heartbeat_interval: Duration,
    /// 服务器默认协议模式（新连接继承此值）
    protocol_mode: ClientApiProtocolMode,
}

impl ClientApiServer {
    pub fn new(addr: SocketAddr, max_connections: usize) -> Self {
        Self {
            addr,
            listener: None,
            clients: Arc::new(RwLock::new(HashMap::new())),
            max_connections,
            message_router: None,
            cleanup_interval: Duration::from_secs(60),
            client_timeout: Duration::from_secs(300),
            heartbeat_interval: Duration::from_secs(30),
            protocol_mode: ClientApiProtocolMode::Auto,
        }
    }

    /// 设置协议模式
    pub fn with_protocol_mode(mut self, mode: ClientApiProtocolMode) -> Self {
        self.protocol_mode = mode;
        info!("[ClientAPI] Protocol mode set to {:?}", mode);
        self
    }

    // 设置消息路由器
    pub fn with_message_router(mut self, message_router: Addr<MessageRouter>) -> Self {
        self.message_router = Some(message_router);
        self
    }

    // 启动Client API服务器
    pub async fn start(&mut self) -> Result<(), std::io::Error> {
        info!("Starting Client API server on {}", self.addr);

        let listener = TcpListener::bind(self.addr).await?;
        self.listener = Some(listener);

        info!("Client API server started successfully on {}", self.addr);
        Ok(())
    }

    // 运行Client API服务器
    pub async fn run(&self) {
        let listener = match self.listener.as_ref() {
            Some(l) => l,
            None => {
                error!("Client API server not started");
                return;
            },
        };
        let clients = self.clients.clone();
        let max_connections = self.max_connections;
        let message_router = self.message_router.clone();
        let cleanup_interval = self.cleanup_interval;
        let client_timeout = self.client_timeout;
        let heartbeat_interval = self.heartbeat_interval;

        // 启动连接清理任务
        tokio::spawn({
            let clients = clients.clone();
            async move {
                loop {
                    tokio::time::sleep(cleanup_interval).await;
                    Self::cleanup_stale_connections(clients.clone(), client_timeout).await;
                }
            }
        });

        // 主监听循环
        loop {
            match listener.accept().await {
                Ok((stream, addr)) => {
                    info!("New Client API connection from {}", addr);

                    // 检查连接数是否超过上限
                    let current_connections = clients.read().await.len();
                    if current_connections >= max_connections {
                        error!(
                            "Maximum Client API connections reached, rejecting connection from {}",
                            addr
                        );
                        // 发送拒绝连接消息并关闭连接
                        let mut stream_clone = stream;
                        if let Err(e) = stream_clone.shutdown().await {
                            error!(
                                "Failed to shutdown Client API connection from {}: {}",
                                addr, e
                            );
                        }
                        continue;
                    }

                    // 处理新连接
                    let message_router_clone = message_router.clone();
                    let clients_clone = clients.clone();
                    let heartbeat_interval_clone = heartbeat_interval;
                    let protocol_mode_clone = self.protocol_mode;

                    tokio::spawn(async move {
                        if let Err(e) = Self::handle_connection(
                            stream,
                            addr,
                            clients_clone,
                            message_router_clone,
                            heartbeat_interval_clone,
                            protocol_mode_clone,
                        )
                        .await
                        {
                            error!(
                                "Failed to handle Client API connection from {}: {}",
                                addr, e
                            );
                        }
                    });
                },
                Err(e) => {
                    error!("Client API accept error: {}", e);
                    // 短暂休眠后继续尝试
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    continue;
                },
            }
        }
    }

    // 处理单个Client API连接
    async fn handle_connection(
        stream: TcpStream,
        addr: SocketAddr,
        clients: Arc<RwLock<HashMap<String, Arc<ClientApiClientState>>>>,
        message_router: Option<Addr<MessageRouter>>,
        heartbeat_interval: Duration,
        protocol_mode: ClientApiProtocolMode,
    ) -> Result<(), std::io::Error> {
        // 分离读写半部
        let (mut read_half, write_half) = stream.into_split();

        // 生成客户端ID
        let client_id = format!("client_{}_{}", addr, chrono::Utc::now().timestamp_millis());

        // 创建客户端状态
        let client_state = Arc::new(ClientApiClientState {
            client_id: client_id.clone(),
            addr,
            token: String::new(),
            user_id: None,
            last_activity: Mutex::new(Instant::now()),
            write_half: Arc::new(Mutex::new(write_half)),
            buffer: Mutex::new(Vec::with_capacity(4096)),
            connection_time: Instant::now(),
            total_data_received: Mutex::new(0),
            total_data_sent: Mutex::new(0),
            subscribed_topics: Mutex::new(Vec::new()),
            protocol_mode: Mutex::new(protocol_mode),
        });

        // 添加客户端到列表
        {
            let mut clients_write = clients.write().await;
            clients_write.insert(client_id.clone(), client_state.clone());
        }

        // WS 广播: 客户端连接事件
        crate::gateway::websocket_manager::broadcast_to_ws(
            "client_api_connect",
            &client_id,
            serde_json::json!({
                "event": "connected",
                "client_id": client_id,
                "addr": addr.to_string(),
                "timestamp": chrono::Utc::now().to_rfc3339(),
            }),
        )
        .await;

        // 启动心跳任务
        let client_state_clone = client_state.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(heartbeat_interval).await;

                let mut write_half_lock = client_state_clone.write_half.lock().await;
                let response = ClientApiResponse::Heartbeat {
                    timestamp: chrono::Utc::now().timestamp_millis() as u64,
                };

                let response_json = serde_json::to_string(&response).unwrap_or_else(|e| {
                    error!("Failed to serialize heartbeat response: {}", e);
                    "{}".to_string()
                });
                if let Err(e) = write_half_lock
                    .write_all(format!("{}\n", response_json).as_bytes())
                    .await
                {
                    error!(
                        "Failed to send heartbeat to client {}: {}",
                        client_state_clone.client_id, e
                    );
                    break;
                }
            }
        });

        // 读取数据循环（支持文本 + 二进制双模式）
        let mut read_buf = [0u8; 4096];
        let mut buffer = Vec::with_capacity(4096);

        // 首次读取时检测协议模式（Auto 模式下）
        let mut protocol_detected = false;

        loop {
            let n = match read_half.read(&mut read_buf).await {
                Ok(n) => n,
                Err(e) => {
                    error!("Client API read error from client {}: {}", client_id, e);
                    break;
                },
            };

            if n == 0 {
                break;
            }

            buffer.extend_from_slice(&read_buf[..n]);
            debug!(
                "Client API received {} bytes from client {}: {:?}",
                n,
                client_id,
                &read_buf[..n]
            );

            // 更新客户端状态
            {
                let clients_read = clients.read().await;
                if let Some(client) = clients_read.get(&client_id) {
                    *client.last_activity.lock().await = Instant::now();
                    let mut buffer_lock = client.buffer.lock().await;
                    buffer_lock.extend_from_slice(&read_buf[..n]);
                    *client.total_data_received.lock().await += n as u64;
                }
            }

            // Auto 模式：首次收到足够字节后检测协议
            if !protocol_detected {
                let current_mode = *client_state.protocol_mode.lock().await;
                if current_mode == ClientApiProtocolMode::Auto && buffer.len() >= 2 {
                    // 检测前 2 字节是否为 MAGIC (0xCAFE)
                    let magic = u16::from_be_bytes([buffer[0], buffer[1]]);
                    if magic == FRAME_MAGIC {
                        info!(
                            "[ClientAPI] Client {} detected BINARY protocol (MAGIC=0x{:04X})",
                            client_id, magic
                        );
                        *client_state.protocol_mode.lock().await = ClientApiProtocolMode::Binary;
                        debug!(
                            "[ClientAPI] Switching client {} to binary frame mode",
                            client_id
                        );
                    } else {
                        *client_state.protocol_mode.lock().await = ClientApiProtocolMode::Text;
                        debug!("[ClientAPI] Client {} using TEXT protocol", client_id);
                    }
                    protocol_detected = true;
                }
            }

            // 根据协议模式处理完整消息
            let current_mode = *client_state.protocol_mode.lock().await;
            match current_mode {
                ClientApiProtocolMode::Binary => {
                    // 二进制帧模式：使用 read_frame 解析
                    while let Some(frame) = Self::read_frame(&mut buffer) {
                        // 二进制载荷 → JSON Value
                        match serde_json::from_slice::<serde_json::Value>(&frame.payload) {
                            Ok(json) => {
                                Self::process_message(
                                    &client_id,
                                    &json,
                                    &clients,
                                    message_router.clone(),
                                )
                                .await;
                            },
                            Err(e) => {
                                error!("[ClientAPI] Binary frame JSON parse error: {}", e);
                                let response = ClientApiResponse::Error {
                                    code: 400,
                                    message: format!("Invalid binary payload JSON: {}", e),
                                };
                                Self::send_response_binary(&client_id, &clients, response).await;
                            },
                        }
                    }
                },
                _ => {
                    // 文本模式：按换行符分割（原有逻辑）
                    while let Some(message_str) = Self::read_message(&mut buffer) {
                        match serde_json::from_str::<serde_json::Value>(&message_str) {
                            Ok(json) => {
                                Self::process_message(
                                    &client_id,
                                    &json,
                                    &clients,
                                    message_router.clone(),
                                )
                                .await;
                            },
                            Err(e) => {
                                error!("Failed to parse Client API message: {}", e);
                                let response = ClientApiResponse::Error {
                                    code: 400,
                                    message: format!("Invalid JSON: {}", e),
                                };
                                Self::send_response(&client_id, &clients, response).await;
                            },
                        }
                    }
                },
            }
        }

        // 清理客户端资源
        {
            let mut clients_write = clients.write().await;
            clients_write.remove(&client_id);
        }

        // WS 广播: 客户端断开事件
        crate::gateway::websocket_manager::broadcast_to_ws(
            "client_api_disconnect",
            &client_id,
            serde_json::json!({
                "event": "disconnected",
                "client_id": client_id,
                "addr": addr.to_string(),
                "timestamp": chrono::Utc::now().to_rfc3339(),
            }),
        )
        .await;

        info!("Client API client {} disconnected from {}", client_id, addr);
        Ok(())
    }

    // 读取完整的消息(以换行符分隔) — 兼容纯文本模式
    fn read_message(buffer: &mut Vec<u8>) -> Option<String> {
        if let Some(newline_pos) = buffer.iter().position(|&b| b == b'\n') {
            let message = String::from_utf8_lossy(&buffer[..newline_pos]).to_string();
            buffer.drain(0..=newline_pos);
            Some(message)
        } else {
            None
        }
    }

    /// 二进制帧协议解析 — 支持粘包/半包 + magic/length/checksum 校验
    /// 帧格式: [MAGIC:2][VERSION:1][FLAGS:1][LENGTH:4][PAYLOAD:N][CHECKSUM:1]
    /// 已激活：Auto 模式下自动检测 MAGIC 切换到二进制模式
    fn read_frame(buffer: &mut Vec<u8>) -> Option<ParsedFrame> {
        // 至少需要帧头
        if buffer.len() < FRAME_HEADER_SIZE {
            return None;
        }

        // 检查魔数
        let magic = u16::from_be_bytes([buffer[0], buffer[1]]);
        if magic != FRAME_MAGIC {
            // 非二进制帧数据，跳过第一个字节继续尝试
            debug!("Invalid frame magic: {:04X}, skipping byte", magic);
            buffer.drain(0..1);
            return None;
        }

        let _version = buffer[2];
        let flags = buffer[3];
        let payload_len = u32::from_be_bytes([buffer[4], buffer[5], buffer[6], buffer[7]]) as usize;

        // 安全检查：载荷长度
        if payload_len > FRAME_MAX_PAYLOAD {
            error!(
                "Frame payload too large: {} bytes (max {})",
                payload_len, FRAME_MAX_PAYLOAD
            );
            buffer.drain(0..FRAME_HEADER_SIZE);
            return None;
        }

        let total_frame_size = FRAME_HEADER_SIZE + payload_len + 1; // +1 for checksum

        // 等待完整帧（处理半包）
        if buffer.len() < total_frame_size {
            return None;
        }

        // 提取载荷
        let payload_start = FRAME_HEADER_SIZE;
        let payload_end = payload_start + payload_len;
        let payload = buffer[payload_start..payload_end].to_vec();

        // 校验 checksum (XOR of all payload bytes)
        let received_checksum = buffer[payload_end];
        let calculated_checksum: u8 = payload.iter().fold(0u8, |acc, &b| acc ^ b);

        // 提取标志位
        let is_compressed = (flags & 0x01) != 0;

        // 移除已处理的帧
        buffer.drain(0..total_frame_size);

        // 验证校验和
        if received_checksum != calculated_checksum {
            error!(
                "Frame checksum mismatch: expected {:02X}, got {:02X}",
                calculated_checksum, received_checksum
            );
            return None;
        }

        // 解压缩（如果需要）
        let final_payload = if is_compressed {
            Self::decompress_payload(&payload).unwrap_or(payload)
        } else {
            payload
        };

        Some(ParsedFrame {
            payload: final_payload,
        })
    }

    /// 解压缩（使用 flate2 zlib 解码，已接入）
    fn decompress_payload(data: &[u8]) -> Option<Vec<u8>> {
        if data.is_empty() {
            return None;
        }
        // 使用 flate2 的 zlib 解码器
        match flate2::read::ZlibDecoder::new(data)
            .bytes()
            .collect::<Result<Vec<_>, _>>()
        {
            Ok(decompressed) => Some(decompressed),
            Err(e) => {
                warn!("[ClientAPI] Decompression failed: {}", e);
                // 降级：返回原始数据
                Some(data.to_vec())
            },
        }
    }

    /// 构建二进制帧用于发送（已激活：Binary 模式下 send_response_binary 使用）
    fn build_frame(payload: &[u8], compress: bool) -> Vec<u8> {
        let effective_payload = if compress {
            // [Future] 接入 gzip/brotli 压缩
            payload.to_vec()
        } else {
            payload.to_vec()
        };

        let flags = if compress { 0x01u8 } else { 0x00u8 };
        let payload_len = effective_payload.len() as u32;
        let checksum: u8 = effective_payload.iter().fold(0u8, |acc, &b| acc ^ b);

        let mut frame = Vec::with_capacity(FRAME_HEADER_SIZE + effective_payload.len() + 1);
        frame.extend_from_slice(&FRAME_MAGIC.to_be_bytes()); // magic
        frame.push(FRAME_VERSION); // version
        frame.push(flags); // flags
        frame.extend_from_slice(&payload_len.to_be_bytes()); // length
        frame.extend_from_slice(&effective_payload); // payload
        frame.push(checksum); // checksum

        frame
    }

    // 处理客户端消息
    async fn process_message(
        client_id: &str,
        json: &serde_json::Value,
        clients: &Arc<RwLock<HashMap<String, Arc<ClientApiClientState>>>>,
        message_router: Option<Addr<MessageRouter>>,
    ) {
        let clients_read = clients.read().await;
        let client = match clients_read.get(client_id) {
            Some(client) => client,
            None => {
                error!("Client {} not found", client_id);
                return;
            },
        };

        if let Some(message_type) = json.get("type").and_then(|v| v.as_str()) {
            match message_type {
                "auth" => {
                    if let Some(token) = json.get("token").and_then(|v| v.as_str()) {
                        let result = jwt::verify_token(token);
                        match result {
                            Ok(claims) => {
                                let user_id = claims.sub;

                                // 更新客户端状态
                                let mut clients_write = clients.write().await;
                                if let Some(client) = clients_write.get_mut(client_id) {
                                    if let Some(c) = Arc::get_mut(client) {
                                        c.token = token.to_string();
                                        c.user_id = Some(user_id.clone());
                                    } else {
                                        tracing::warn!(
                                            "Could not get exclusive access to client Arc for {}",
                                            client_id
                                        );
                                    }
                                }

                                // 发送认证成功响应
                                let response = ClientApiResponse::Auth {
                                    success: true,
                                    user_id: Some(user_id),
                                };
                                Self::send_response(client_id, clients, response).await;
                            },
                            Err(_e) => {
                                // 发送认证失败响应
                                let response = ClientApiResponse::Auth {
                                    success: false,
                                    user_id: None,
                                };
                                Self::send_response(client_id, clients, response).await;
                            },
                        }
                    }
                },

                "subscribe" => {
                    if let Some(topics) = json.get("topics").and_then(|v| v.as_array()) {
                        let topics: Vec<String> = topics
                            .iter()
                            .filter_map(|v| v.as_str())
                            .map(|s| s.to_string())
                            .collect();

                        // 更新订阅主题
                        let mut subscribed_topics = client.subscribed_topics.lock().await;
                        subscribed_topics.extend(topics.clone());

                        // 发送订阅成功响应
                        let response = ClientApiResponse::Subscribe {
                            success: true,
                            topics,
                        };
                        Self::send_response(client_id, clients, response).await;
                    }
                },

                "unsubscribe" => {
                    if let Some(topics) = json.get("topics").and_then(|v| v.as_array()) {
                        let topics: Vec<String> = topics
                            .iter()
                            .filter_map(|v| v.as_str())
                            .map(|s| s.to_string())
                            .collect();

                        // 移除订阅主题
                        let mut subscribed_topics = client.subscribed_topics.lock().await;
                        for topic in &topics {
                            subscribed_topics.retain(|t| t != topic);
                        }

                        // 发送取消订阅成功响应
                        let response = ClientApiResponse::Unsubscribe {
                            success: true,
                            topics,
                        };
                        Self::send_response(client_id, clients, response).await;
                    }
                },

                "publish" => {
                    if let (Some(topic), Some(data)) =
                        (json.get("topic").and_then(|v| v.as_str()), json.get("data"))
                    {
                        // 发送消息到消息路由器
                        if let Some(router) = message_router {
                            // 创建统一消息
                            let unified_msg = crate::infrastructure::message_router::types::UnifiedMessage::new(
                                crate::infrastructure::message_router::types::MessageType::Data,
                                crate::infrastructure::message_router::types::MessageSource::Tcp,
                                Some(client_id.to_string()),
                                Some("client_publish".to_string()),
                                data.clone(),
                            );

                            router.do_send(TcpDeviceMessage {
                                terminal_no: client_id.to_string(),
                                protocol: "client_api".to_string(),
                                raw_data: topic.as_bytes().to_vec(),
                                unified_msg: Some(unified_msg),
                                received_at: chrono::Utc::now(),
                            });
                        }

                        // WS 广播: 客户端发布消息事件
                        crate::gateway::websocket_manager::broadcast_to_ws(
                            "client_api_publish",
                            client_id,
                            serde_json::json!({
                                "event": "published",
                                "client_id": client_id,
                                "topic": topic,
                                "data": data,
                                "timestamp": chrono::Utc::now().to_rfc3339(),
                            }),
                        )
                        .await;

                        // 发送发布成功响应
                        let response = ClientApiResponse::Publish {
                            success: true,
                            topic: topic.to_string(),
                        };
                        Self::send_response(client_id, clients, response).await;
                    }
                },

                "request" => {
                    if let (Some(id), Some(method), Some(_params)) = (
                        json.get("id").and_then(|v| v.as_str()),
                        json.get("method").and_then(|v| v.as_str()),
                        json.get("params"),
                    ) {
                        // 处理请求(这里是示例实现)
                        let result = match method {
                            "get_vehicles" => {
                                serde_json::json!({
                                    "vehicles": []
                                })
                            },
                            "get_users" => {
                                serde_json::json!({
                                    "users": []
                                })
                            },
                            _ => {
                                serde_json::json!({
                                    "error": "Method not found"
                                })
                            },
                        };

                        // 发送响应
                        let response = ClientApiResponse::Response {
                            id: id.to_string(),
                            result,
                        };
                        Self::send_response(client_id, clients, response).await;
                    }
                },

                "heartbeat" => {
                    // 发送心跳响应
                    let response = ClientApiResponse::Heartbeat {
                        timestamp: chrono::Utc::now().timestamp_millis() as u64,
                    };
                    Self::send_response(client_id, clients, response).await;
                },

                _ => {
                    // 发送错误响应
                    let response = ClientApiResponse::Error {
                        code: 400,
                        message: "Invalid message type".to_string(),
                    };
                    Self::send_response(client_id, clients, response).await;
                },
            }
        } else {
            // 发送错误响应
            let response = ClientApiResponse::Error {
                code: 400,
                message: "Missing message type".to_string(),
            };
            Self::send_response(client_id, clients, response).await;
        }
    }

    // 发送响应到客户端（文本模式：JSON + 换行）
    async fn send_response(
        client_id: &str,
        clients: &Arc<RwLock<HashMap<String, Arc<ClientApiClientState>>>>,
        response: ClientApiResponse,
    ) {
        let clients_read = clients.read().await;
        if let Some(client) = clients_read.get(client_id) {
            // 检查当前连接是否为 Binary 模式，如果是则走二进制发送
            if *client.protocol_mode.lock().await == ClientApiProtocolMode::Binary {
                drop(clients_read); // 释放读锁
                Self::send_response_binary(client_id, clients, response).await;
                return;
            }

            let response_json = serde_json::to_string(&response).unwrap_or_else(|e| {
                error!("Failed to serialize response: {}", e);
                "{}".to_string()
            });

            let mut write_half_lock = client.write_half.lock().await;
            if let Err(e) = write_half_lock
                .write_all(format!("{}\n", response_json).as_bytes())
                .await
            {
                error!("Failed to send response to client {}: {}", client_id, e);
            }
        }
    }

    /// 发送二进制帧响应（Binary 模式专用）
    async fn send_response_binary(
        client_id: &str,
        clients: &Arc<RwLock<HashMap<String, Arc<ClientApiClientState>>>>,
        response: ClientApiResponse,
    ) {
        let clients_read = clients.read().await;
        if let Some(client) = clients_read.get(client_id) {
            let payload = serde_json::to_vec(&response).unwrap_or_default();
            let frame = Self::build_frame(&payload, false); // 响应不压缩（小包）

            let mut write_half_lock = client.write_half.lock().await;
            if let Err(e) = write_half_lock.write_all(&frame).await {
                error!(
                    "[ClientAPI] Failed to send binary response to {}: {}",
                    client_id, e
                );
            } else {
                debug!(
                    "[ClientAPI] Sent binary frame to {} ({} bytes)",
                    client_id,
                    frame.len()
                );
            }
        }
    }

    // 清理过期连接
    async fn cleanup_stale_connections(
        clients: Arc<RwLock<HashMap<String, Arc<ClientApiClientState>>>>,
        timeout: Duration,
    ) {
        let now = Instant::now();
        let mut stale_client_ids = Vec::new();

        // 找出所有过期的连接
        {
            let clients_read = clients.read().await;
            for (client_id, client) in clients_read.iter() {
                if now.duration_since(*client.last_activity.lock().await) > timeout {
                    stale_client_ids.push(client_id.clone());
                }
            }
        }

        // 清理过期连接
        if !stale_client_ids.is_empty() {
            let mut clients_write = clients.write().await;
            for client_id in stale_client_ids {
                if let Some(client) = clients_write.remove(&client_id) {
                    info!(
                        "Cleaning up stale Client API connection for client {}",
                        client_id
                    );

                    // 关闭写入半部
                    let mut write_half_lock = client.write_half.lock().await;
                    if let Err(e) = write_half_lock.shutdown().await {
                        error!(
                            "Failed to shutdown stale Client API connection for client {}: {}",
                            client_id, e
                        );
                    }
                }
            }
        }
    }

    // 发送数据到指定客户端
    pub async fn send_data(&self, client_id: &str, data: &[u8]) -> Result<(), std::io::Error> {
        let clients_read = self.clients.read().await;
        if let Some(client) = clients_read.get(client_id) {
            // 获取客户端写入半部并发送数据
            let mut write_half_lock = client.write_half.lock().await;
            write_half_lock.write_all(data).await?;

            // 更新发送统计
            debug!(
                "Client API sent {} bytes to client {}",
                data.len(),
                client_id
            );
            Ok(())
        } else {
            error!("Client {} not found in Client API clients", client_id);
            Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "Client not found",
            ))
        }
    }

    // 发布消息到订阅的客户端
    pub async fn publish_message(&self, topic: &str, data: &serde_json::Value) {
        let clients_read = self.clients.read().await;

        for (client_id, client) in clients_read.iter() {
            let subscribed_topics = client.subscribed_topics.lock().await;
            if subscribed_topics.contains(&topic.to_string()) {
                let message = serde_json::json!({
                    "type": "message",
                    "topic": topic,
                    "data": data,
                    "timestamp": chrono::Utc::now().to_rfc3339(),
                });

                let message_str = message.to_string();
                let mut write_half_lock = client.write_half.lock().await;
                if let Err(e) = write_half_lock
                    .write_all(format!("{}\n", message_str).as_bytes())
                    .await
                {
                    error!("Failed to publish message to client {}: {}", client_id, e);
                }
            }
        }
    }
}

impl Actor for ClientApiServer {
    type Context = Context<Self>;

    // 启动时运行Client API服务器
    fn started(&mut self, _ctx: &mut Self::Context) {
        info!("Client API server actor started");

        // 直接在当前actor中启动Client API服务器
        let addr = self.addr;
        let clients = self.clients.clone();
        let max_connections = self.max_connections;
        let message_router = self.message_router.clone();
        let cleanup_interval = self.cleanup_interval;
        let client_timeout = self.client_timeout;
        let heartbeat_interval = self.heartbeat_interval;
        let protocol_mode = self.protocol_mode;

        tokio::spawn(async move {
            // 启动TCP监听器
            let listener = match TcpListener::bind(addr).await {
                Ok(listener) => {
                    info!("Client API server started successfully on {}", addr);
                    listener
                },
                Err(e) => {
                    error!("Failed to bind Client API server on {}: {}", addr, e);
                    return;
                },
            };

            // 启动连接清理任务
            tokio::spawn({
                let clients = clients.clone();
                async move {
                    loop {
                        tokio::time::sleep(cleanup_interval).await;
                        ClientApiServer::cleanup_stale_connections(clients.clone(), client_timeout)
                            .await;
                    }
                }
            });

            // 主监听循环
            loop {
                match listener.accept().await {
                    Ok((stream, addr)) => {
                        info!("New Client API connection from {}", addr);

                        // 检查连接数是否超过上限
                        let current_connections = clients.read().await.len();
                        if current_connections >= max_connections {
                            error!(
                                "Maximum Client API connections reached, rejecting connection from {}",
                                addr
                            );
                            // 发送拒绝连接消息并关闭连接
                            let mut stream_clone = stream;
                            if let Err(e) = stream_clone.shutdown().await {
                                error!(
                                    "Failed to shutdown Client API connection from {}: {}",
                                    addr, e
                                );
                            }
                            continue;
                        }

                        // 处理新连接
                        let message_router_clone = message_router.clone();
                        let clients_clone = clients.clone();
                        let heartbeat_interval_clone = heartbeat_interval;
                        let protocol_mode_clone = protocol_mode;

                        tokio::spawn(async move {
                            if let Err(e) = ClientApiServer::handle_connection(
                                stream,
                                addr,
                                clients_clone,
                                message_router_clone,
                                heartbeat_interval_clone,
                                protocol_mode_clone,
                            )
                            .await
                            {
                                error!(
                                    "Failed to handle Client API connection from {}: {}",
                                    addr, e
                                );
                            }
                        });
                    },
                    Err(e) => {
                        error!("Client API accept error: {}", e);
                        // 短暂休眠后继续尝试
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        continue;
                    },
                }
            }
        });
    }
}

// 发送Client API数据消息
#[derive(Message)]
#[rtype(result = "Result<(), std::io::Error>")]
pub struct SendClientApiData {
    pub client_id: String,
    pub data: Vec<u8>,
}

// 发布Client API消息
#[derive(Message)]
#[rtype(result = "()")]
pub struct PublishClientApiMessage {
    pub topic: String,
    pub data: serde_json::Value,
}

// 发送Client API数据消息处理
impl Handler<SendClientApiData> for ClientApiServer {
    type Result = ResponseFuture<Result<(), std::io::Error>>;

    fn handle(&mut self, msg: SendClientApiData, _ctx: &mut Self::Context) -> Self::Result {
        let client_id = msg.client_id;
        let data = msg.data;
        let clients = self.clients.clone();

        Box::pin(async move {
            let clients_read = clients.read().await;
            if let Some(client) = clients_read.get(&client_id) {
                // 获取客户端写入半部并发送数据
                let mut write_half_lock = client.write_half.lock().await;
                write_half_lock.write_all(&data).await?;
                debug!(
                    "Client API sent {} bytes to client {}: {:?}",
                    data.len(),
                    client_id,
                    data
                );
                Ok(())
            } else {
                error!("Client {} not found in Client API clients", client_id);
                Err(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "Client not found",
                ))
            }
        })
    }
}

// 发布Client API消息处理
impl Handler<PublishClientApiMessage> for ClientApiServer {
    type Result = ResponseFuture<()>;

    fn handle(&mut self, msg: PublishClientApiMessage, _ctx: &mut Self::Context) -> Self::Result {
        let topic = msg.topic;
        let data = msg.data;
        let clients = self.clients.clone();

        Box::pin(async move {
            let clients_read = clients.read().await;

            for (client_id, client) in clients_read.iter() {
                let subscribed_topics = client.subscribed_topics.lock().await;
                if subscribed_topics.contains(&topic) {
                    let message = serde_json::json!({
                        "type": "message",
                        "topic": topic,
                        "data": data,
                        "timestamp": chrono::Utc::now().to_rfc3339(),
                    });

                    let message_str = message.to_string();
                    let mut write_half_lock = client.write_half.lock().await;
                    if let Err(e) = write_half_lock
                        .write_all(format!("{}\n", message_str).as_bytes())
                        .await
                    {
                        error!("Failed to publish message to client {}: {}", client_id, e);
                    }
                }
            }
        })
    }
}
