//! / 连接处理器
use crate::truck_scale::config::TruckScaleConfig;
use crate::truck_scale::db::TruckScaleDb;
use crate::truck_scale::protocol::builder::ProtocolBuilder;
use crate::truck_scale::protocol::parser::{ParsedMessage, ProtocolParser};
use anyhow::Result;
use sqlx::PgPool;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// 连接处理器
pub struct ConnectionHandler {
    stream: TcpStream,
    addr: SocketAddr,
    _config: Arc<TruckScaleConfig>,
    _db: TruckScaleDb,
}

impl ConnectionHandler {
    /// 创建新的连接处理器
    pub fn new(
        stream: TcpStream,
        addr: SocketAddr,
        config: Arc<TruckScaleConfig>,
        pool: Arc<PgPool>,
    ) -> Self {
        Self {
            stream,
            addr,
            _config: config,
            _db: TruckScaleDb::new(pool),
        }
    }

    /// 处理连接
    pub async fn handle(mut self) -> Result<()> {
        let device_id = format!("truck_scale_{}", self.addr);
        tracing::info!(
            "New Truck Scale connection from {} ({})",
            self.addr,
            device_id
        );

        // WS 广播: 地磅设备连接事件
        crate::gateway::websocket_manager::broadcast_to_ws(
            "truck_scale_connect",
            &device_id,
            serde_json::json!({
                "event": "connected",
                "device_id": device_id,
                "addr": self.addr.to_string(),
                "timestamp": chrono::Utc::now().to_rfc3339(),
            }),
        )
        .await;

        let mut buffer = vec![0u8; 8192];
        let parser = ProtocolParser::new();
        let builder = ProtocolBuilder::new();

        loop {
            // 读取数据
            let n = match self.stream.read(&mut buffer).await {
                Ok(0) => {
                    tracing::info!("Connection closed by client: {}", self.addr);
                    break;
                },
                Ok(n) => n,
                Err(e) => {
                    tracing::error!("Read error from {}: {}", self.addr, e);
                    break;
                },
            };

            // 解析协议
            let data = &buffer[..n];
            match parser.parse(data) {
                Ok(message) => {
                    tracing::debug!("Received message from {}: {:?}", self.addr, message);

                    // 根据消息类型提取设备ID和称重数据进行WS广播
                    let protocol_name = match &message {
                        ParsedMessage::Bsj(_) => "BSJ",
                        ParsedMessage::Yw(_) => "YW",
                        ParsedMessage::Gbt32960(_) => "GBT32960",
                        ParsedMessage::Db44(_) => "DB44",
                        ParsedMessage::CarManager(_) => "CarManager",
                        ParsedMessage::Unknown(_) => "Unknown",
                    };

                    // WS 广播: 称重数据上报
                    crate::gateway::websocket_manager::broadcast_to_ws(
                        "truck_scale_weighing",
                        &device_id,
                        serde_json::json!({
                            "event": "weighing_data",
                            "protocol": protocol_name,
                            "device_id": device_id.clone(),
                            "data_len": n,
                            "timestamp": chrono::Utc::now().to_rfc3339(),
                        }),
                    )
                    .await;

                    // 处理消息
                    // 这里可以使用 self.db 来执行数据库操作

                    // 构建响应
                    let response = builder.build_response(&message)?;

                    // 发送响应
                    if let Err(e) = self.stream.write_all(&response).await {
                        tracing::error!("Write error to {}: {}", self.addr, e);
                        break;
                    }

                    // WS 广播: 过磅完成通知（响应发送成功后）
                    crate::gateway::websocket_manager::broadcast_to_ws(
                        "truck_scale_complete",
                        &device_id,
                        serde_json::json!({
                            "event": "weighing_complete",
                            "device_id": device_id.clone(),
                            "response_size": response.len(),
                            "timestamp": chrono::Utc::now().to_rfc3339(),
                        }),
                    )
                    .await;
                },
                Err(e) => {
                    tracing::warn!("Parse error from {}: {}", self.addr, e);
                    let error_response = format!("ERROR: {}\r\n", e);
                    if let Err(write_err) = self.stream.write_all(error_response.as_bytes()).await {
                        tracing::error!(
                            "Failed to send error response to {}: {}",
                            self.addr,
                            write_err
                        );
                        break;
                    }
                },
            }
        }

        // WS 广播: 地磅设备断开连接
        crate::gateway::websocket_manager::broadcast_to_ws(
            "truck_scale_disconnect",
            &device_id,
            serde_json::json!({
                "event": "disconnected",
                "device_id": device_id,
                "addr": self.addr.to_string(),
                "timestamp": chrono::Utc::now().to_rfc3339(),
            }),
        )
        .await;

        tracing::info!("Closing connection: {}", self.addr);
        Ok(())
    }
}
