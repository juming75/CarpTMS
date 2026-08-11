//! 音频转发管理器
//!
//! 负责音频流的接收、转换和转发
//! [P0修复] 下行链路通过 DeviceConnectionManager.send_to() 复用 TCP 写通道

use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::{mpsc, RwLock};
use tracing::{debug, error, info, warn};

use super::audio_queue::{AudioMessage, AudioQueueManager};

/// 客户端WebSocket连接信息
pub struct ClientConnection {
    pub client_id: String,
    pub terminal_no: String,
    pub writer: mpsc::Sender<AudioMessage>,
    pub channel: u8,
    pub is_active: bool,
}

/// 音频转发管理器
/// 核心功能：
/// 1. 接收客户端音频流，通过 DCM 转发给终端
/// 2. 接收终端音频流，通过 WebSocket 转发给客户端
pub struct AudioForwarder {
    /// 音频队列管理器
    queue_manager: Arc<AudioQueueManager>,
    /// 客户端连接池
    client_connections: Arc<RwLock<HashMap<String, ClientConnection>>>,
    /// 统计信息
    stats: Arc<RwLock<ForwarderStats>>,
}

/// 转发器统计信息
#[derive(Debug, Clone, Default)]
pub struct ForwarderStats {
    /// 从客户端转发到终端的字节数
    pub client_to_terminal_bytes: u64,
    /// 从终端转发到客户端的字节数
    pub terminal_to_client_bytes: u64,
    /// 转发错误次数
    pub forward_errors: u64,
    /// 当前活跃转发会话数
    pub active_sessions: u64,
}

impl AudioForwarder {
    /// 创建新的音频转发器
    pub fn new(queue_manager: Arc<AudioQueueManager>) -> Self {
        Self {
            queue_manager,
            client_connections: Arc::new(RwLock::new(HashMap::new())),
            stats: Arc::new(RwLock::new(ForwarderStats::default())),
        }
    }

    /// 注册终端音频对讲会话
    /// [P0修复] 不再需要外部传入 writer，下行通过 DCM.send_to() 复用 TCP 写通道
    pub async fn register_terminal_intercom(
        &self,
        terminal_no: String,
        client_id: String,
        channel: u8,
    ) -> Result<(), String> {
        // 检查设备是否在线
        if !self.queue_manager.is_device_online(&terminal_no).await {
            return Err(format!("Device {} is not connected", terminal_no));
        }

        // 注册客户端写通道
        let (client_tx, client_rx) = mpsc::channel(128);
        self.queue_manager
            .register_client(&client_id, client_tx.clone())
            .await?;

        // 注册客户端连接
        let connection = ClientConnection {
            client_id: client_id.clone(),
            terminal_no: terminal_no.clone(),
            writer: client_tx,
            channel,
            is_active: true,
        };
        let mut clients = self.client_connections.write().await;
        clients.insert(client_id.clone(), connection);

        // 启动客户端音频转发任务 (终端→客户端)
        self.start_client_audio_forwarding(
            client_id.clone(),
            client_rx,
            terminal_no.clone(),
            channel,
        )
        .await;

        // 开始对讲会话
        self.queue_manager
            .start_intercom_session(&terminal_no, &client_id)
            .await?;

        let mut stats = self.stats.write().await;
        stats.active_sessions += 1;

        info!(
            "[Audio] Intercom session started: device={}, client={}",
            terminal_no, client_id
        );
        Ok(())
    }

    /// 注销终端连接
    pub async fn unregister_terminal(&self, terminal_no: &str) {
        let mut stats = self.stats.write().await;
        stats.active_sessions = stats.active_sessions.saturating_sub(1);
        info!("[Audio] Terminal {} unregistered", terminal_no);
        self.queue_manager.unregister_device(terminal_no).await;
    }

    /// 注册客户端连接（对应C++中的accept客户端连接）
    /// [P0修复] 返回 client_rx，调用方需持有并消费以实现终端→客户端音频推送
    pub async fn register_client(
        &self,
        client_id: String,
        terminal_no: String,
        writer: mpsc::Sender<AudioMessage>,
        channel: u8,
    ) -> Result<mpsc::Receiver<AudioMessage>, String> {
        let connection = ClientConnection {
            client_id: client_id.clone(),
            terminal_no: terminal_no.clone(),
            writer,
            channel,
            is_active: true,
        };

        let (tx, rx) = mpsc::channel(128);
        self.queue_manager.register_client(&client_id, tx).await?;

        // 保存连接
        let mut clients = self.client_connections.write().await;
        clients.insert(client_id.clone(), connection);

        info!(
            "Client {} registered for audio forwarding (device: {}, channel: {})",
            client_id, terminal_no, channel
        );
        Ok(rx)
    }

    /// 注销客户端连接
    pub async fn unregister_client(&self, client_id: &str) {
        let mut clients = self.client_connections.write().await;
        if let Some(conn) = clients.remove(client_id) {
            // 停止对讲会话
            let _ = self
                .queue_manager
                .stop_intercom_session(&conn.terminal_no)
                .await;

            let mut stats = self.stats.write().await;
            stats.active_sessions = stats.active_sessions.saturating_sub(1);
            info!("Client {} unregistered", client_id);
        }
        self.queue_manager.unregister_client(client_id).await;
    }

    /// 启动终端音频转发任务
    /// [P0修复] 下行链路通过 DeviceConnectionManager.send_to() 复用 TCP 写通道，
    /// 不再维护独立的 terminal_connections map
    /// [P0修复] 音频数据必须封装为 JT1078 帧格式，终端才能识别并处理
    async fn start_terminal_audio_forwarding(
        &self,
        terminal_no: String,
        mut receiver: mpsc::Receiver<AudioMessage>,
    ) {
        let stats = self.stats.clone();
        let tn = terminal_no.clone();

        tokio::spawn(async move {
            let mut seq: u16 = 0;
            while let Some(message) = receiver.recv().await {
                // [P0修复] 封装为 JT1078 音频帧 (20B header + payload)
                let jt1078_frame =
                    Self::build_jt1078_audio_frame(&tn, message.channel, &message.data, seq);
                seq = seq.wrapping_add(1);

                // 通过 DCM 复用终端 TCP 写通道
                match crate::device_connection::DeviceConnectionManager::global()
                    .send_to(&tn, jt1078_frame)
                {
                    Ok(()) => {
                        debug!(
                            "[Audio-Downlink] Forwarded {} bytes (JT1078 frame) to terminal {} via DCM",
                            message.data.len(), tn
                        );
                        let mut s = stats.write().await;
                        s.client_to_terminal_bytes += message.data.len() as u64;
                    },
                    Err(e) => {
                        warn!("[Audio-Downlink] DCM send_to({}) failed: {}", tn, e);
                        let mut s = stats.write().await;
                        s.forward_errors += 1;
                    },
                }
            }
            info!(
                "[Audio-Downlink] Terminal audio forwarding stopped for {}",
                tn
            );
        });
    }

    /// 构建 JT1078 音频帧 (20字节标准头部 + 音频负载)
    ///
    /// JT/T 1078-2016 §5.3.1.1 帧格式:
    /// - Bytes 0-3:  起始标识 0x30316364
    /// - Byte 4:     数据类型 0x03 (音频帧 V=3)
    /// - Byte 5:     逻辑通道号
    /// - Bytes 6-7:  帧属性 (低13位=body length)
    /// - Bytes 8-13: SIM卡号 (6字节 BCD)
    /// - Bytes 14-15: 与上一I帧时间间隔
    /// - Bytes 16-17: 与上一帧时间间隔 (帧序号)
    /// - Bytes 18-19: 保留
    /// - Bytes 20+:  音频负载
    fn build_jt1078_audio_frame(
        terminal_no: &str,
        channel: u8,
        audio_data: &[u8],
        seq: u16,
    ) -> Vec<u8> {
        let body_len = audio_data.len();
        let mut frame = Vec::with_capacity(20 + body_len);

        // 起始标识 "01cd"
        frame.extend_from_slice(&[0x30, 0x31, 0x63, 0x64]);
        // 数据类型: 音频帧 (V=3)
        frame.push(0x03);
        // 逻辑通道号
        frame.push(channel);
        // 帧属性: 低13位 = body length (无分包/加密)
        let frame_property = body_len as u16 & 0x1FFF;
        frame.push((frame_property >> 8) as u8);
        frame.push(frame_property as u8);
        // SIM卡号 (6字节 BCD)
        let sim_bcd = Self::phone_to_bcd_6bytes(terminal_no);
        frame.extend_from_slice(&sim_bcd);
        // 与上一I帧时间间隔 (音频帧填0)
        frame.extend_from_slice(&[0x00, 0x00]);
        // 与上一帧时间间隔 (帧序号)
        frame.extend_from_slice(&seq.to_be_bytes());
        // 保留字段
        frame.extend_from_slice(&[0x00, 0x00]);
        // 音频负载
        frame.extend_from_slice(audio_data);

        frame
    }

    /// 将手机号字符串编码为 6 字节 BCD (JT808-2011 格式)
    fn phone_to_bcd_6bytes(phone: &str) -> [u8; 6] {
        let mut result = [0x00u8; 6];
        let digits: Vec<u8> = phone
            .chars()
            .filter(|c| c.is_ascii_digit())
            .take(12)
            .map(|c| c as u8 - b'0')
            .collect();
        // 右对齐，左侧补零
        let offset = 12usize.saturating_sub(digits.len());
        for (i, &d) in digits.iter().enumerate() {
            let pos = offset + i;
            if pos < 12 {
                let byte_idx = pos / 2;
                if pos % 2 == 0 {
                    result[byte_idx] |= d << 4;
                } else {
                    result[byte_idx] |= d;
                }
            }
        }
        result
    }

    /// 启动客户端音频转发任务
    /// 从终端接收音频并转发给客户端
    async fn start_client_audio_forwarding(
        &self,
        client_id: String,
        mut receiver: mpsc::Receiver<AudioMessage>,
        _terminal_no: String,
        _channel: u8,
    ) {
        let client_connections = self.client_connections.clone();
        let stats = self.stats.clone();

        tokio::spawn(async move {
            while let Some(message) = receiver.recv().await {
                // 查找客户端连接
                let clients = client_connections.read().await;
                if let Some(client) = clients.get(&client_id) {
                    if !client.is_active {
                        warn!("Client {} is not active, dropping audio frame", client_id);
                        continue;
                    }

                    // 转发音频数据给客户端
                    if let Err(e) = client.writer.try_send(message.clone()) {
                        match e {
                            mpsc::error::TrySendError::Full(_) => {
                                warn!("Client {} channel full, dropping audio frame", client_id);
                            },
                            mpsc::error::TrySendError::Closed(_) => {
                                error!(
                                    "Failed to send audio to client {}: channel closed",
                                    client_id
                                );
                            },
                        }
                        let mut stats = stats.write().await;
                        stats.forward_errors += 1;
                    } else {
                        debug!(
                            "Forwarded {} bytes terminal audio to client {}",
                            message.data.len(),
                            client_id
                        );

                        let mut stats = stats.write().await;
                        stats.terminal_to_client_bytes += message.data.len() as u64;
                    }
                } else {
                    warn!("Client {} not found, dropping audio frame", client_id);
                    let mut stats = stats.write().await;
                    stats.forward_errors += 1;
                }
            }

            info!("Client audio forwarding task stopped for {}", client_id);
        });
    }

    /// 处理客户端音频数据
    /// 对应C++中的writeAudioQueue函数
    /// 接收客户端推送的音频，写入消息队列等待转发到终端
    pub async fn handle_client_audio(
        &self,
        client_id: &str,
        audio_data: Vec<u8>,
    ) -> Result<(), String> {
        let clients = self.client_connections.read().await;
        if let Some(client) = clients.get(client_id) {
            self.queue_manager
                .write_audio_to_queue(
                    audio_data,
                    client.terminal_no.clone(),
                    client_id.to_string(),
                    client.channel,
                )
                .await
        } else {
            Err(format!("Client {} not found", client_id))
        }
    }

    /// 处理终端音频数据
    /// 接收终端上传的音频，写入消息队列等待转发给客户端
    pub async fn handle_terminal_audio(
        &self,
        terminal_no: &str,
        audio_data: Vec<u8>,
        channel: u8,
    ) -> Result<(), String> {
        // 查找对讲会话中的客户端
        if let Some((_, client_id)) = self.queue_manager.get_intercom_session(terminal_no).await {
            self.queue_manager
                .write_terminal_audio_to_queue(
                    audio_data,
                    terminal_no.to_string(),
                    client_id,
                    channel,
                )
                .await
        } else {
            Err(format!(
                "No active intercom session for device {}",
                terminal_no
            ))
        }
    }

    /// 开始对讲会话
    /// [P0修复] 注册设备音频队列、启动下行转发、并在 AudioQueueManager 中注册对讲会话
    /// 使 8988 handler 的 get_intercom_session() 能找到活跃会话
    pub async fn start_intercom_session(
        &self,
        terminal_no: &str,
        client_id: &str,
    ) -> Result<(), String> {
        // 注册设备音频队列 (终端←客户端 下行)
        let (dev_tx, dev_rx) = mpsc::channel(256);
        self.queue_manager
            .register_device(terminal_no, dev_tx)
            .await?;

        // 启动下行转发 (客户端音频 → JT1078帧 → DCM → 终端TCP)
        self.start_terminal_audio_forwarding(terminal_no.to_string(), dev_rx)
            .await;

        // [P0关键] 在 AudioQueueManager 中注册对讲会话
        // 使 8988 handler 的 get_intercom_session(terminal_no) 能返回 (terminal_no, client_id)
        self.queue_manager
            .start_intercom_session(terminal_no, client_id)
            .await?;

        let mut stats = self.stats.write().await;
        stats.active_sessions += 1;

        info!(
            "[Audio] Intercom session fully established: device={}, client={}",
            terminal_no, client_id
        );
        Ok(())
    }

    /// 停止对讲会话
    /// [P0修复] 同时清理 AudioQueueManager 中的对讲会话和设备注册
    pub async fn stop_intercom_session(&self, terminal_no: &str) -> Result<(), String> {
        self.queue_manager
            .stop_intercom_session(terminal_no)
            .await?;
        // 清理设备音频队列（停止下行转发 tokio::spawn 任务）
        self.queue_manager.unregister_device(terminal_no).await;

        let mut stats = self.stats.write().await;
        stats.active_sessions = stats.active_sessions.saturating_sub(1);

        info!("Intercom session stopped for device {}", terminal_no);
        Ok(())
    }

    /// 获取统计信息
    pub async fn get_stats(&self) -> ForwarderStats {
        self.stats.read().await.clone()
    }

    /// 检查设备是否有活跃对讲会话
    pub async fn has_active_intercom(&self, terminal_no: &str) -> bool {
        self.queue_manager
            .get_intercom_session(terminal_no)
            .await
            .is_some()
    }
}
