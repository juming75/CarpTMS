//! / 消息路由器
// 实现 TCP 到 WebSocket 的消息路由,以及 WebSocket 指令到 TCP 设备的下发

use actix::prelude::*;
use sqlx::PgPool;
use tracing::{debug, error, info, warn};

use super::converter::{JT808ToUnifiedConverter, UnifiedToJT808Converter};
use super::tcp_session::TcpSessionManager;
use super::types::{
    MessageRouterError, MessageType, RouteMessageRequest, TcpDeviceMessage, UnifiedMessage,
    WebSocketCommandMessage,
};
use crate::gateway::websocket_server::UnifiedMessage as WsMessage;
use crate::gateway::websocket_server::{TopicManager, WsSessionRegistry};
use crate::protocols::jt808::JT808Parser;

// 将 UnifiedMessage (Router) 转换为 WsMessage
fn convert_router_to_ws_message(msg: &UnifiedMessage) -> WsMessage {
    WsMessage {
        msg_type: format!("{:?}", msg.msg_type).to_lowercase(),
        msg_id: Some(msg.msg_id.clone()),
        terminal_no: msg.terminal_no.clone(),
        command: msg.command.clone(),
        payload: msg.payload.clone(),
        timestamp: msg.timestamp.timestamp(),
    }
}

/// 消息路由器 Actor
pub struct MessageRouter {
    /// TCP 会话管理器
    tcp_session_manager: Addr<TcpSessionManager>,
    /// WebSocket 会话注册表
    ws_session_registry: Option<std::sync::Arc<WsSessionRegistry>>,
    /// Topic 管理器
    topic_manager: Option<std::sync::Arc<TopicManager>>,
    /// 数据库连接池
    db_pool: Option<PgPool>,
}

impl Clone for MessageRouter {
    fn clone(&self) -> Self {
        Self {
            tcp_session_manager: self.tcp_session_manager.clone(),
            ws_session_registry: self.ws_session_registry.clone(),
            topic_manager: self.topic_manager.clone(),
            db_pool: self.db_pool.clone(),
        }
    }
}

impl MessageRouter {
    pub fn new(tcp_session_manager: Addr<TcpSessionManager>) -> Self {
        Self {
            tcp_session_manager,
            ws_session_registry: None,
            topic_manager: None,
            db_pool: None,
        }
    }

    /// 设置 WebSocket 会话注册表
    pub fn with_ws_registry(mut self, registry: std::sync::Arc<WsSessionRegistry>) -> Self {
        self.ws_session_registry = Some(registry);
        self
    }

    /// 设置 Topic 管理器
    pub fn with_topic_manager(
        mut self,
        manager: std::sync::Arc<crate::gateway::websocket_server::TopicManager>,
    ) -> Self {
        self.topic_manager = Some(manager);
        self
    }

    /// 设置数据库连接池
    pub fn with_db_pool(mut self, pool: PgPool) -> Self {
        self.db_pool = Some(pool);
        self
    }

    /// 处理 TCP 设备数据
    async fn handle_tcp_device_data(
        &self,
        msg: TcpDeviceMessage,
    ) -> Result<(), MessageRouterError> {
        debug!(
            "Processing TCP device data: terminal_no={}, protocol={}, data_len={}",
            msg.terminal_no,
            msg.protocol,
            msg.raw_data.len()
        );

        // 根据协议类型解析数据
        let unified_msg = match msg.protocol.as_str() {
            "JT808" => self.parse_jt808_data(&msg).await?,
            "GB" | "BSJ" | "DB44" => self.parse_legacy_data(&msg).await?,
            _ => {
                return Err(MessageRouterError::ConversionFailed(format!(
                    "Unknown protocol: {}",
                    msg.protocol
                )));
            },
        };

        // 推送到 WebSocket
        if let Some(ref registry) = self.ws_session_registry {
            if let Some(ref topic_manager) = self.topic_manager {
                if let Some(topic) = unified_msg.get_topic() {
                    let registry_clone = registry.clone();
                    let topic_manager_clone = topic_manager.clone();
                    let topic_clone = topic.clone();
                    let ws_msg = convert_router_to_ws_message(&unified_msg);

                    tokio::spawn(async move {
                        registry_clone
                            .broadcast_to_topic(topic_manager_clone, &topic_clone, &ws_msg)
                            .await;
                    });

                    debug!("Published message to topic: {}", topic);
                }
            }
        }

        self.save_to_database(&unified_msg).await;

        Ok(())
    }

    /// 保存消息到数据库
    async fn save_to_database(&self, msg: &UnifiedMessage) {
        let pool = match &self.db_pool {
            Some(p) => p,
            None => {
                warn!("Database pool not set, skipping save");
                return;
            },
        };

        let terminal_no = match &msg.terminal_no {
            Some(id) => id,
            None => {
                debug!("No terminal_no in message, skipping save");
                return;
            },
        };

        if msg.command.as_deref() == Some("location_report") {
            if let (Some(lat), Some(lng)) = (
                msg.payload.get("latitude").and_then(|v| v.as_f64()),
                msg.payload.get("longitude").and_then(|v| v.as_f64()),
            ) {
                let speed = msg
                    .payload
                    .get("speed")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0);
                let direction = msg
                    .payload
                    .get("direction")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0);

                let vid = match self.get_vehicle_id_by_terminal_no(terminal_no, pool).await {
                    Ok(v) => v,
                    Err(e) => {
                        error!("Failed to get vehicle_id for device {}: {}", terminal_no, e);
                        return;
                    },
                };

                if let Some(vid) = vid {
                    match sqlx::query(
                        r#"INSERT INTO vehicle_locations (vehicle_id, latitude, longitude, speed, direction, timestamp)
                           VALUES ($1, $2, $3, $4, $5, NOW())
                           ON CONFLICT (vehicle_id) DO UPDATE SET
                             latitude = EXCLUDED.latitude,
                             longitude = EXCLUDED.longitude,
                             speed = EXCLUDED.speed,
                             direction = EXCLUDED.direction,
                             timestamp = EXCLUDED.timestamp"#
                    )
                    .bind(vid)
                    .bind(lat)
                    .bind(lng)
                    .bind(speed as i32)
                    .bind(direction as i32)
                    .execute(pool)
                    .await
                    {
                        Ok(_) => {
                            debug!("Saved location for vehicle {}", vid);
                            self.update_vehicle_last_gps_time(vid, pool).await;
                        }
                        Err(e) => error!("Failed to save location: {}", e),
                    }
                }
            }
        }
    }

    /// 根据设备ID获取车辆ID
    async fn get_vehicle_id_by_terminal_no(
        &self,
        terminal_no: &str,
        pool: &PgPool,
    ) -> Result<Option<i32>, sqlx::Error> {
        let trimmed = terminal_no.trim();
        // [全链路归一化 v2.0] 参数经 strip_leading_zeros 归一化后等值比较
        let norm_dev = crate::protocols::jt808::version::strip_leading_zeros(trimmed);
        let vid: Option<i32> = sqlx::query_scalar(
            r#"SELECT vehicle_id FROM vehicles WHERE terminal_no = $1 OR license_plate LIKE '%' || $1 || '%'
               UNION
               SELECT vehicle_id FROM vehicle_terminals WHERE terminal_no = $1 OR sim_card_no = $1
               LIMIT 1"#
        )
        .bind(&norm_dev)
        .fetch_optional(pool)
        .await?;
        Ok(vid)
    }

    /// 更新车辆最后GPS时间
    async fn update_vehicle_last_gps_time(&self, vehicle_id: i32, pool: &PgPool) {
        if let Err(e) = sqlx::query(
            "UPDATE vehicles SET last_gps_time = CURRENT_TIMESTAMP WHERE vehicle_id = $1",
        )
        .bind(vehicle_id)
        .execute(pool)
        .await
        {
            error!(
                "Failed to update last_gps_time for vehicle {}: {}",
                vehicle_id, e
            );
        }
    }

    /// 解析 JT808 数据
    async fn parse_jt808_data(
        &self,
        msg: &TcpDeviceMessage,
    ) -> Result<UnifiedMessage, MessageRouterError> {
        // 使用 JT808 解析器解析数据
        match JT808Parser::parse_frame(&msg.raw_data) {
            Ok(frame) => {
                debug!(
                    "JT808 frame parsed: msg_id=0x{:04X}, phone={}",
                    frame.msg_id, frame.phone
                );

                // 根据消息类型转换为统一消息
                match frame.msg_id {
                    0x0200 => {
                        // 位置信息汇报
                        match JT808Parser::parse_body(frame.msg_id, &frame.body) {
                            Ok(location) => JT808ToUnifiedConverter::convert_location_report(
                                frame.phone,
                                &location,
                            )
                            .map_err(MessageRouterError::ConversionFailed),
                            Err(e) => Err(MessageRouterError::ConversionFailed(format!(
                                "Failed to parse 0x0200 body: {:?}",
                                e
                            ))),
                        }
                    },
                    0x1201 => {
                        // 报警上传：解析位置+报警标志位，提取实际报警类型
                        match JT808Parser::parse_body(frame.msg_id, &frame.body) {
                            Ok(location) => {
                                // 根据 alarm_flag 位掩码提取实际报警类型和等级
                                let af = location.alarm_flag;
                                let (alarm_type, alarm_level, desc) = if af & 0x01 != 0 {
                                    ("emergency".to_string(), 3, "紧急SOS报警")
                                } else if af & 0x02 != 0 {
                                    ("overspeed".to_string(), 2, "超速报警")
                                } else if af & 0x04 != 0 {
                                    ("fatigue".to_string(), 2, "疲劳驾驶报警")
                                } else if af & 0x08 != 0 {
                                    ("danger_warning".to_string(), 2, "危险预警")
                                } else if af & 0x10 != 0 {
                                    ("gnss_module_fault".to_string(), 1, "GNSS模块故障")
                                } else if af & 0x20 != 0 {
                                    ("gnss_antenna_fault".to_string(), 1, "GNSS天线故障")
                                } else if af & 0x40 != 0 {
                                    ("gnss_antenna_short".to_string(), 1, "GNSS天线短路")
                                } else if af & 0x80 != 0 {
                                    ("power_undervoltage".to_string(), 1, "电源欠压")
                                } else if af & 0x100 != 0 {
                                    ("power_off".to_string(), 2, "电源断电")
                                } else if af & 0x200 != 0 {
                                    ("lcd_fault".to_string(), 1, "LCD故障")
                                } else if af & 0x400 != 0 {
                                    ("illegal_displacement".to_string(), 2, "非法位移")
                                } else {
                                    ("alarm".to_string(), 1, "设备报警")
                                };

                                JT808ToUnifiedConverter::convert_alarm(
                                    frame.phone,
                                    alarm_type,
                                    alarm_level,
                                    desc.to_string(),
                                )
                                .map_err(MessageRouterError::ConversionFailed)
                            },
                            Err(e) => JT808ToUnifiedConverter::convert_alarm(
                                frame.phone,
                                "alarm".to_string(),
                                1,
                                format!("0x1201 parse error: {:?}", e),
                            )
                            .map_err(MessageRouterError::ConversionFailed),
                        }
                    },
                    0x0704 => {
                        // 数据上传应答 (简化实现)
                        JT808ToUnifiedConverter::convert_sensor_data(
                            frame.phone,
                            "sensor_data".to_string(),
                            serde_json::json!({
                                "data_length": frame.body.len(),
                                "data_hex": hex::encode(&frame.body)
                            }),
                        )
                        .map_err(MessageRouterError::ConversionFailed)
                    },
                    _ => {
                        debug!("Unhandled JT808 message ID: 0x{:04X}", frame.msg_id);
                        Err(MessageRouterError::ConversionFailed(format!(
                            "Unhandled message ID: 0x{:04X}",
                            frame.msg_id
                        )))
                    },
                }
            },
            Err(e) => Err(MessageRouterError::ConversionFailed(format!(
                "Failed to parse JT808 data: {}",
                e
            ))),
        }
    }

    /// 解析旧协议数据 (GB/BSJ/DB44)
    async fn parse_legacy_data(
        &self,
        msg: &TcpDeviceMessage,
    ) -> Result<UnifiedMessage, MessageRouterError> {
        // 简化实现:直接将原始数据转换为统一消息
        warn!(
            "Parsing legacy protocol data ({}), simplified implementation",
            msg.protocol
        );

        let payload = serde_json::json!({
            "protocol": msg.protocol,
            "data_hex": hex::encode(&msg.raw_data),
            "data_length": msg.raw_data.len(),
        });

        Ok(UnifiedMessage::new(
            MessageType::Data,
            crate::infrastructure::message_router::types::MessageSource::Tcp,
            Some(msg.terminal_no.clone()),
            Some("legacy_data".to_string()),
            payload,
        ))
    }

    /// 处理 WebSocket 指令
    async fn handle_websocket_command(
        &self,
        msg: WebSocketCommandMessage,
    ) -> Result<UnifiedMessage, MessageRouterError> {
        debug!(
            "Processing WebSocket command: client_id={}, target_device={}, command={}",
            msg.client_id, msg.target_terminal_no, msg.command
        );

        // 检查目标设备是否在线
        // if !self.tcp_session_manager.is_online(&msg.target_terminal_no).await {
        //     return Err(MessageRouterError::TargetNotFound(format!(
        //         "Device not online: {}",
        //         msg.target_terminal_no
        //     ));
        // }

        // 解析 WebSocket 指令并转换为 JT808 协议帧
        let (msg_id, data) =
            UnifiedToJT808Converter::parse_websocket_command(&msg.command, &msg.params)
                .map_err(MessageRouterError::ConversionFailed)?;

        debug!(
            "Converted WebSocket command to JT808: msg_id=0x{:04X}, data_len={}",
            msg_id,
            data.len()
        );

        // 下发指令到 TCP 设备 (通过会话管理器)
        // 创建发送命令消息
        let send_cmd = super::tcp_session::SendTcpCommand {
            terminal_no: msg.target_terminal_no.clone(),
            command_data: data.clone(),
        };

        // 通过 Actor 发送消息并等待响应
        match self.tcp_session_manager.send(send_cmd).await {
            Ok(Ok((flow_no, Some(addr)))) => {
                debug!(
                    "Command sent to device {} at {} with flow_no {}",
                    msg.target_terminal_no, addr, flow_no
                );
                Ok(UnifiedMessage::command_response(
                    Some(msg.target_terminal_no.clone()),
                    msg.command.clone(),
                    true,
                    format!("Command sent successfully, flow_no: {}", flow_no),
                ))
            },
            Ok(Ok((flow_no, None))) => {
                debug!(
                    "Command queued for device {} with flow_no {} (no active connection)",
                    msg.target_terminal_no, flow_no
                );
                Ok(UnifiedMessage::command_response(
                    Some(msg.target_terminal_no.clone()),
                    msg.command.clone(),
                    true,
                    format!("Command queued, flow_no: {}", flow_no),
                ))
            },
            Ok(Err(e)) => {
                error!(
                    "Failed to send command to device {}: {}",
                    msg.target_terminal_no, e
                );
                Ok(UnifiedMessage::command_response(
                    Some(msg.target_terminal_no.clone()),
                    msg.command.clone(),
                    false,
                    format!("Failed to send command: {}", e),
                ))
            },
            Err(e) => {
                error!(
                    "Actor error when sending command to device {}: {}",
                    msg.target_terminal_no, e
                );
                Ok(UnifiedMessage::command_response(
                    Some(msg.target_terminal_no.clone()),
                    msg.command.clone(),
                    false,
                    format!("Actor error: {}", e),
                ))
            },
        }
    }
}

impl Actor for MessageRouter {
    type Context = Context<Self>;

    fn started(&mut self, _ctx: &mut Self::Context) {
        info!("Message router started");
    }
}

impl Handler<TcpDeviceMessage> for MessageRouter {
    type Result = ResponseActFuture<Self, ()>;

    fn handle(&mut self, msg: TcpDeviceMessage, _ctx: &mut Self::Context) -> Self::Result {
        let router = self.clone();

        let future = async move {
            match router.handle_tcp_device_data(msg).await {
                Ok(_) => {},
                Err(e) => {
                    tracing::error!("Failed to handle TCP device data: {:?}", e);
                },
            }
        };

        Box::pin(actix::fut::wrap_future(future))
    }
}

impl Handler<WebSocketCommandMessage> for MessageRouter {
    type Result = ResponseActFuture<Self, ()>;

    fn handle(&mut self, msg: WebSocketCommandMessage, _ctx: &mut Self::Context) -> Self::Result {
        let router = self.clone();

        let future = async move {
            match router.handle_websocket_command(msg).await {
                Ok(_) => {},
                Err(e) => {
                    tracing::error!("Failed to handle WebSocket command: {:?}", e);
                },
            }
        };

        Box::pin(actix::fut::wrap_future(future))
    }
}

impl Handler<RouteMessageRequest> for MessageRouter {
    type Result = ResponseActFuture<Self, Result<(), MessageRouterError>>;

    fn handle(&mut self, msg: RouteMessageRequest, _ctx: &mut Self::Context) -> Self::Result {
        let ws_session_registry = self.ws_session_registry.clone();
        let topic_manager = self.topic_manager.clone();

        let future = async move {
            if let (Some(registry), Some(topic_mgr)) = (ws_session_registry, topic_manager) {
                let topic = msg.target_topic.unwrap_or_else(|| {
                    msg.message
                        .terminal_no
                        .as_ref()
                        .map(|id| format!("device:{}", id))
                        .unwrap_or_else(|| "broadcast".to_string())
                });
                let ws_msg = convert_router_to_ws_message(&msg.message);
                registry
                    .broadcast_to_topic(topic_mgr, &topic, &ws_msg)
                    .await;
                debug!("Routed message to topic: {}", topic);
            } else {
                warn!("Cannot route message: WebSocket session registry or topic manager not configured");
            }
            Ok(())
        };

        Box::pin(actix::fut::wrap_future(future))
    }
}

// Note: MessageRouterTrait implementation removed due to Actix Actor lifetime compatibility issues.
// Direct method calls are used instead.

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_message_router_creation() {
        // actix 0.13 的 Actor::start() 内部使用 spawn_local 创建 Actor 上下文，
        // 必须在 tokio LocalSet 内调用，否则会栈溢出崩溃
        let manager_addr = tokio::task::LocalSet::new()
            .run_until(async move { TcpSessionManager::default().start() })
            .await;
        let router = MessageRouter::new(manager_addr);

        assert!(router.ws_session_registry.is_none());
        assert!(router.topic_manager.is_none());
    }
}
