//! CarpTMS 实时 WebSocket 追踪
//!
//! 连接后端 /ws 端点，通过主题订阅接收实时位置与报警推送。
//! 需启用 `realtime` feature。

use crate::error::Result;
use crate::types::TrajectoryPoint;
use futures_util::{SinkExt, StreamExt};
use std::sync::Arc;
use tokio::sync::Mutex;
use tokio_tungstenite::tungstenite::Message;

/// 位置回调类型
pub type PositionCallback = Arc<dyn Fn(TrajectoryPoint) + Send + Sync>;

/// 实时追踪客户端
///
/// # 示例
/// ```no_run
/// use carptms_sdk::realtime::RealtimeTracker;
///
/// # async fn run() -> carptms_sdk::Result<()> {
/// let tracker = RealtimeTracker::new("ws://115.231.221.70:8082/ws");
/// tracker.on_position(|pos| {
///     println!("位置更新: {} {} {}", pos.terminal_no, pos.latitude, pos.longitude);
/// });
/// tracker.connect().await?;
/// tracker.subscribe_position("13800138000");
/// # Ok(())
/// # }
/// ```
pub struct RealtimeTracker {
    url: String,
    token: Option<String>,
    writer: Arc<Mutex<Option<tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>>>>,
    position_callbacks: Arc<Mutex<Vec<PositionCallback>>>,
}

impl RealtimeTracker {
    /// 创建追踪器
    pub fn new(url: &str) -> Self {
        Self {
            url: url.to_string(),
            token: None,
            writer: Arc::new(Mutex::new(None)),
            position_callbacks: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// 创建追踪器并预设令牌
    pub fn with_token(url: &str, token: &str) -> Self {
        let mut tracker = Self::new(url);
        tracker.token = Some(token.to_string());
        tracker
    }

    /// 注册位置回调
    pub fn on_position<F>(&self, callback: F)
    where
        F: Fn(TrajectoryPoint) + Send + Sync + 'static,
    {
        self.position_callbacks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(Arc::new(callback));
    }

    /// 连接 WebSocket
    pub async fn connect(&self) -> Result<()> {
        let url = if let Some(token) = &self.token {
            let sep = if self.url.contains('?') { '&' } else { '?' };
            format!("{}{}token={}", self.url, sep, urlencoding(token))
        } else {
            self.url.clone()
        };

        let (ws_stream, _) = tokio_tungstenite::connect_async(url).await?;
        let (write, mut read) = ws_stream.split();

        *self.writer.lock().await = Some(write);

        // 启动接收循环
        let position_callbacks = self.position_callbacks.clone();
        tokio::spawn(async move {
            while let Some(msg) = read.next().await {
                if let Ok(Message::Text(text)) = msg {
                    if let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) {
                        // 解析位置消息
                        if let Some(point) = parse_position(&value) {
                            let cbs = position_callbacks
                                .lock()
                                .await;
                            for cb in cbs.iter() {
                                cb(point.clone());
                            }
                        }
                    }
                }
            }
        });

        Ok(())
    }

    /// 关闭连接
    pub async fn disconnect(&self) -> Result<()> {
        if let Some(mut writer) = self.writer.lock().await.take() {
            writer.close().await.ok();
        }
        Ok(())
    }

    /// 订阅主题
    pub async fn subscribe(&self, topic: &str) -> Result<()> {
        let msg = serde_json::json!({ "msg_type": "subscribe", "topic": topic });
        self.send_text(msg.to_string()).await
    }

    /// 取消订阅
    pub async fn unsubscribe(&self, topic: &str) -> Result<()> {
        let msg = serde_json::json!({ "msg_type": "unsubscribe", "topic": topic });
        self.send_text(msg.to_string()).await
    }

    /// 订阅指定终端的实时位置
    pub async fn subscribe_position(&self, terminal_no: &str) -> Result<()> {
        self.subscribe(&format!("position:{terminal_no}")).await
    }

    async fn send_text(&self, text: String) -> Result<()> {
        if let Some(writer) = self.writer.lock().await.as_mut() {
            writer.send(Message::Text(text)).await?;
        }
        Ok(())
    }
}

/// 从 WebSocket 消息中解析位置点
fn parse_position(value: &serde_json::Value) -> Option<TrajectoryPoint> {
    if let Some(lat) = value.get("latitude").and_then(|v| v.as_f64()) {
        let lon = value.get("longitude").and_then(|v| v.as_f64())?;
        Some(TrajectoryPoint {
            terminal_no: value
                .get("terminal_no")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            latitude: lat,
            longitude: lon,
            altitude: value.get("altitude").and_then(|v| v.as_f64()).map(|x| x as f32),
            speed: value.get("speed").and_then(|v| v.as_f64()).map(|x| x as f32),
            direction: value.get("direction").and_then(|v| v.as_i64()).map(|x| x as i32),
            timestamp: value
                .get("timestamp")
                .or_else(|| value.get("gps_time"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            address: value
                .get("address")
                .and_then(|v| v.as_str())
                .map(String::from),
            is_parking: value
                .get("is_parking")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            parking_duration: value
                .get("parking_duration")
                .and_then(|v| v.as_i64())
                .map(|x| x as i32),
        })
    } else {
        None
    }
}

/// 简易 URL 编码
fn urlencoding(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            _ => out.push_str(&format!("%{:02X}", byte)),
        }
    }
    out
}
