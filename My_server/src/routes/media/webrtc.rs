//! / WebRTC 信令路由 — 浏览器 ↔ 服务器 SDP/ICE 协商通道
//!
//! 提供 `/ws/webrtc` WebSocket 端点，处理：
//! - SDP Offer/Answer 交换
//! - ICE 候选收集与下发
//! - Play/Stop 流媒体控制（联动 JT808 0x9101/0x9203）
//!
//! Phase 1 (P0) 激活 — 接入主流程

use actix::{Actor, AsyncContext, Handler, Message, StreamHandler};
use actix_web::{web, HttpRequest, HttpResponse};
use actix_web_actors::ws;
use tracing::{error, info, warn};

use crate::video::webrtc_signaling::{handle_signaling, SignalResult, WebRtcSignal};

#[derive(Message)]
#[rtype(result = "()")]
struct WsTextMessage(String);

/// WebRTC 信令 WebSocket 会话
struct WebrtcSignalingSession;

impl Actor for WebrtcSignalingSession {
    type Context = ws::WebsocketContext<Self>;
}

impl Handler<WsTextMessage> for WebrtcSignalingSession {
    type Result = ();

    fn handle(&mut self, msg: WsTextMessage, ctx: &mut Self::Context) {
        ctx.text(msg.0);
    }
}

impl StreamHandler<Result<ws::Message, ws::ProtocolError>> for WebrtcSignalingSession {
    fn handle(&mut self, msg: Result<ws::Message, ws::ProtocolError>, ctx: &mut Self::Context) {
        match msg {
            Ok(ws::Message::Text(text)) => {
                let text_str = text.to_string();
                match serde_json::from_str::<WebRtcSignal>(&text_str) {
                    Ok(signal) => {
                        info!(
                            "[WebRTC-Signaling] Received signal: {}",
                            std::any::type_name_of_val(&signal)
                        );

                        // 异步处理信令（JT808指令下发需要异步操作）
                        let ctx_addr = ctx.address();
                        tokio::spawn(async move {
                            let result = handle_signaling(signal).await;
                            match result {
                                SignalResult::Response(response) => {
                                    if let Ok(json) = serde_json::to_string(&response) {
                                        let _ = ctx_addr.do_send(WsTextMessage(json));
                                    }
                                },
                                SignalResult::MediaAction(action) => {
                                    info!("[WebRTC-Signaling] MediaAction: {:?}", action);
                                    if let Ok(json) = serde_json::to_string(&serde_json::json!({
                                        "type": "media_action",
                                        "action": format!("{:?}", action),
                                    })) {
                                        let _ = ctx_addr.do_send(WsTextMessage(json));
                                    }
                                },
                                SignalResult::Noop => {},
                            }
                        });
                    },
                    Err(e) => {
                        warn!("[WebRTC-Signaling] Invalid JSON: {}", e);
                        ctx.text(
                            serde_json::json!({"error": format!("Invalid signal: {}", e)})
                                .to_string(),
                        );
                    },
                }
            },
            Ok(ws::Message::Ping(msg)) => ctx.pong(&msg),
            Ok(ws::Message::Close(reason)) => {
                info!("[WebRTC-Signaling] Client disconnected: {:?}", reason);
                ctx.close(reason);
            },
            Ok(ws::Message::Binary(_)) => {
                warn!("[WebRTC-Signaling] Binary messages not supported");
            },
            Err(e) => {
                error!("[WebRTC-Signaling] Protocol error: {}", e);
            },
            _ => {},
        }
    }
}

/// WebSocket 升级入口（无需认证 — ICE 协商完成后 Pin 码在 Offer 中验证）
#[utoipa::path(
    get,
    path = "/ws/webrtc",
    tag = "WebRTC",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn webrtc_signaling_ws(
    req: HttpRequest,
    stream: web::Payload,
) -> Result<HttpResponse, actix_web::Error> {
    ws::start(WebrtcSignalingSession, &req, stream)
}

/// 配置 WebRTC 信令路由
pub fn configure_webrtc_signaling_routes(cfg: &mut web::ServiceConfig) {
    cfg.route("/ws/webrtc", web::get().to(webrtc_signaling_ws));
}
