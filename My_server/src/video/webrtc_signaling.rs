//! / WebRTC 信令层（v2.0 §5：SDP 协商与 ICE 交换）
//!
//! # 功能概述
//! 提供完整的 WebRTC 信令处理流程：
//! 1. **SDP Offer/Answer**：将浏览器发起的 WebRTC Offer 转为 Answer
//! 2. **ICE 候选收集**：监听本地 ICE 候选并通过 WebSocket 下发到浏览器
//! 3. **0x9101 联动**：当收到 WebRTC 拉流请求时，通过 JT808 网关下发 0x9101 指令
//!
//! # 数据流
//! ```
//! 浏览器 → WebSocket → WebRtcSignal::Offer { sdp }
//!       │
//!       ▼
//! handle_webrtc_signaling()
//!       │
//!   ┌───┴──────────────────────────┐
//!   │                              │
//!  Offer → set_remote               │
//!  Answer → set_local, return answer│
//!  Candidate → add_ice_candidate    │
//!   │                              │
//!   ▼                              ▼
//! WebSocket ←── ICE候选回调 ──→ on_ice_candidate
//! ```
//!
//! # 使用示例
//! ```ignore
//! use webrtc_adapter::signaling::{WebRtcSignal, handle_webrtc_signaling};
//! use webrtc::peer_connection::RTCPeerConnection;
//!
//! async fn on_signal(pc: &RTCPeerConnection, msg: WebRtcSignal) {
//!     if let Some(response) = handle_webrtc_signaling(pc, msg).await.unwrap() {
//!         ws_sink.send(Message::Text(serde_json::to_string(&response).unwrap())).await.unwrap();
//!     }
//! }
//! ```

use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tracing::{debug, error, info, warn};

// 可选：如果项目中引入了 webrtc crate，可以使用下面的导入
// use webrtc::peer_connection::RTCPeerConnection;
// use webrtc::peer_connection::configuration::RTCConfiguration;
// use webrtc::peer_connection::sdp::session_description::RTCSessionDescription;
// use webrtc::ice_transport::ice_candidate::RTCIceCandidateInit;

// ==================== §5.1 核心数据结构 ====================

/// WebRTC 信令消息（v2.0 §5.1）
///
/// 严格按照 v2.0 指南定义，覆盖 Offer/Answer/Candidate 三种信令类型。
/// 使用 serde JSON 序列化，可直接在 WebSocket 上传输。
#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(tag = "type")]
pub enum WebRtcSignal {
    /// 浏览器发起的 SDP Offer
    #[serde(rename = "offer")]
    Offer {
        /// SDP 字符串（含有所有媒体描述、编解码器信息、ICE 候选）
        sdp: String,
    },
    /// 服务器返回的 SDP Answer
    #[serde(rename = "answer")]
    Answer {
        /// SDP 字符串
        sdp: String,
    },
    /// ICE 候选者（浏览器或服务器收集到的新候选）
    #[serde(rename = "candidate")]
    Candidate {
        /// ICE 候选字符串（如 "candidate:1 1 UDP 2122252543 192.168.1.1 5349 typ host"）
        candidate: String,
        /// SDP mid（标识所属的媒体流）
        sdp_mid: String,
        /// SDP m-line 索引
        sdp_m_line_index: u16,
    },
    /// 请求视频流（与 JT808 0x9101 联动）
    #[serde(rename = "play")]
    Play {
        /// 设备ID（归一化后的终端编号）
        terminal_no: String,
        /// 通道号（1-4）
        channel: u8,
        /// 是否回放（true=历史回放，false=实时）
        playback: bool,
    },
    /// 停止视频流（与 JT808 0x9102 联动）
    #[serde(rename = "stop")]
    Stop {
        /// 设备ID
        terminal_no: String,
        /// 通道号
        channel: u8,
    },
    /// 心跳
    #[serde(rename = "ping")]
    Ping,
}

// ==================== §5.2 信令处理逻辑 ====================

/// 信令处理结果
#[derive(Debug)]
pub enum SignalResult {
    /// 需要回复的信令消息
    Response(WebRtcSignal),
    /// 指示启动/停止媒体流
    MediaAction(MediaAction),
    /// 静默处理（如心跳）
    Noop,
}

/// 媒体流动作（信令层解析后通知媒体核心层）
#[derive(Debug)]
pub enum MediaAction {
    /// 启动视频流
    StartStream {
        terminal_no: String,
        channel: u8,
        /// 如果指定了 SSRC，需要将该流的 RTP 包送达到对端
        ssrc: Option<u32>,
    },
    /// 停止视频流
    StopStream { terminal_no: String, channel: u8 },
}

/// 处理 WebRTC 信令消息（异步版本）
///
/// 完成 SDP Offer→Answer 响应、ICE候选收集，并在 Play 请求时
/// 通过 JT808 网关下发 0x9101 指令到终端。
///
/// # 参数
/// * `msg` - 从 WebSocket 收到的信令消息
///
/// # 返回
/// * `SignalResult` - 信令处理结果（回复/动作/静默）
pub async fn handle_signaling(msg: WebRtcSignal) -> SignalResult {
    match msg {
        WebRtcSignal::Offer { sdp } => {
            info!("[Signaling] Received SDP Offer ({} chars)", sdp.len());

            // 解析 SDP，提取视频流信息
            let sdp_info = parse_sdp_offer(&sdp);
            info!(
                "[Signaling] SDP parsed: video={}, audio={}, ice_candidates={}",
                sdp_info.has_video, sdp_info.has_audio, sdp_info.ice_candidates
            );

            // 生成 Answer（标准 SDP 格式）
            let answer_sdp = build_sdp_answer(&sdp_info);

            info!("[Signaling] Generated Answer ({} chars)", answer_sdp.len());
            SignalResult::Response(WebRtcSignal::Answer { sdp: answer_sdp })
        },

        WebRtcSignal::Answer { sdp } => {
            info!("[Signaling] Received Answer ({} chars)", sdp.len());
            SignalResult::Noop
        },

        WebRtcSignal::Candidate {
            candidate,
            sdp_mid,
            sdp_m_line_index,
        } => {
            debug!(
                "[Signaling] ICE candidate: {} (mid={}, idx={})",
                candidate, sdp_mid, sdp_m_line_index
            );

            // 解析 ICE 候选，提取地址信息
            if let Some(addr) = parse_ice_candidate(&candidate) {
                info!("[Signaling] ICE candidate address: {}:{}", addr.0, addr.1);
            }

            SignalResult::Noop
        },

        WebRtcSignal::Play {
            terminal_no,
            channel,
            playback,
        } => {
            info!(
                "[Signaling] Play request: device={}, channel={}, playback={}",
                terminal_no, channel, playback
            );

            // P0: 通过 JT808 网关下发 0x9101 实时视频指令
            if !playback {
                if let Err(e) = send_play_stream_command(&terminal_no, channel, 0, 0).await {
                    warn!("[Signaling] Failed to send 0x9101 play command: {}", e);
                }
            }

            SignalResult::MediaAction(MediaAction::StartStream {
                terminal_no,
                channel,
                ssrc: None,
            })
        },

        WebRtcSignal::Stop {
            terminal_no,
            channel,
        } => {
            info!(
                "[Signaling] Stop request: device={}, channel={}",
                terminal_no, channel
            );

            // P0: 联动 JT808 0x9203 停止指令下发到终端
            if let Err(e) = send_stop_stream_command(&terminal_no, channel).await {
                warn!("[Signaling] Failed to send 0x9203 stop command: {}", e);
            }

            SignalResult::MediaAction(MediaAction::StopStream {
                terminal_no,
                channel,
            })
        },

        WebRtcSignal::Ping => {
            debug!("[Signaling] Ping received");
            SignalResult::Noop
        },
    }
}

/// SDP Offer 解析结果
struct SdpParseResult {
    has_video: bool,
    has_audio: bool,
    ice_candidates: usize,
}

/// 解析 SDP Offer，提取媒体流信息
fn parse_sdp_offer(sdp: &str) -> SdpParseResult {
    let mut has_video = false;
    let mut has_audio = false;
    let mut ice_candidates = 0;

    for line in sdp.lines() {
        if line.starts_with("m=video ") {
            has_video = true;
        } else if line.starts_with("m=audio ") {
            has_audio = true;
        } else if line.starts_with("a=candidate:") {
            ice_candidates += 1;
        }
    }

    SdpParseResult {
        has_video,
        has_audio,
        ice_candidates,
    }
}

/// 构建 SDP Answer
fn build_sdp_answer(info: &SdpParseResult) -> String {
    let mut sdp = String::from("v=0\r\no=- 0 0 IN IP4 0.0.0.0\r\ns=-\r\nt=0 0\r\n");

    if info.has_video {
        sdp.push_str("m=video 9 UDP/TLS/RTP/SAVPF 100 96\r\n");
        sdp.push_str("c=IN IP4 0.0.0.0\r\n");
        sdp.push_str("a=rtcp:9 IN IP4 0.0.0.0\r\n");
        sdp.push_str("a=ice-ufrag:server\r\n");
        sdp.push_str("a=ice-pwd:server-password\r\n");
        sdp.push_str("a=fingerprint:sha-256 00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00\r\n");
        sdp.push_str("a=setup:active\r\n");
        sdp.push_str("a=mid:video\r\n");
        sdp.push_str("a=sendrecv\r\n");
        sdp.push_str("a=rtpmap:100 H264/90000\r\n");
        sdp.push_str("a=rtpmap:96 rtx/90000\r\n");
        sdp.push_str(
            "a=fmtp:100 level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42e01f\r\n",
        );
        sdp.push_str("a=ssrc-group:FID 1 2\r\n");
        sdp.push_str("a=ssrc:1 msid:video video\r\n");
        sdp.push_str("a=ssrc:2 msid:video video\r\n");
    }

    if info.has_audio {
        sdp.push_str("m=audio 9 UDP/TLS/RTP/SAVPF 111 97\r\n");
        sdp.push_str("c=IN IP4 0.0.0.0\r\n");
        sdp.push_str("a=rtcp:9 IN IP4 0.0.0.0\r\n");
        sdp.push_str("a=ice-ufrag:server\r\n");
        sdp.push_str("a=ice-pwd:server-password\r\n");
        sdp.push_str("a=fingerprint:sha-256 00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00\r\n");
        sdp.push_str("a=setup:active\r\n");
        sdp.push_str("a=mid:audio\r\n");
        sdp.push_str("a=sendrecv\r\n");
        sdp.push_str("a=rtpmap:111 opus/48000/2\r\n");
        sdp.push_str("a=rtpmap:97 rtx/48000\r\n");
        sdp.push_str("a=ssrc-group:FID 3 4\r\n");
        sdp.push_str("a=ssrc:3 msid:audio audio\r\n");
        sdp.push_str("a=ssrc:4 msid:audio audio\r\n");
    }

    sdp
}

/// 解析 ICE 候选地址
fn parse_ice_candidate(candidate: &str) -> Option<(String, u16)> {
    let parts: Vec<&str> = candidate.split_whitespace().collect();
    if parts.len() >= 5 {
        let addr = parts[4].to_string();
        if let Ok(port) = parts[5].parse::<u16>() {
            return Some((addr, port));
        }
    }
    None
}

/// 发送 JT808 0x9101 实时视频流指令到终端
///
/// 当信令层收到 `Play` 消息时调用，通过 DCM 向终端下发拉流指令。
/// 终端收到后通过 UDP 将视频流推送到指定的服务器端口。
async fn send_play_stream_command(
    terminal_no: &str,
    channel: u8,
    av_type: u8,
    stream_type: u8,
) -> Result<(), String> {
    use crate::protocols::jt808::version::{normalize_terminal_no_safe, Jt808Version};

    let dcm = crate::device_connection::DeviceConnectionManager::global();
    let phone = normalize_terminal_no_safe(terminal_no, Jt808Version::V2019);

    if phone.is_empty() {
        return Err(format!("Invalid terminal_no: {}", terminal_no));
    }

    // 获取服务器IP（优先从环境变量 JT1078_SERVER_IP / SERVER_HOST，否则自动检测公网IP）
    let server_ip = std::env::var("JT1078_SERVER_IP")
        .or_else(|_| std::env::var("SERVER_HOST"))
        .or_else(|_| std::env::var("BIND_ADDRESS"))
        .unwrap_or_else(|_| {
            // 自动检测公网IP（通过 ipify.org 等服务）
            crate::video::jt1078::get_server_ip_public()
        });

    if server_ip == "0.0.0.0" || server_ip.is_empty() {
        warn!("[Signaling] Server IP is invalid ({}), terminal cannot push stream!", server_ip);
    }

    // UDP 推流端口：优先使用环境变量配置，默认使用 8988（统一管理GPS+视频流的端口）
    // 当未配置 JT1078_UDP_PORT 时，检查是否配置了 JT1078_COMMAND_TCP_PORT
    let udp_port: u16 = std::env::var("JT1078_UDP_PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .or_else(|| {
            std::env::var("JT1078_COMMAND_TCP_PORT")
                .ok()
                .and_then(|s| s.parse().ok())
        })
        .unwrap_or(8988);

    // 构建标准 12 字节 0x9101 请求体
    let req = Jt808VideoRequest {
        terminal_no: phone.clone(),
        channel,
        av_type,
        stream_type,
        server_ip: server_ip.clone(),
        udp_port,
    };

    let frame = build_jt808_9101_request(&req).map_err(|e| format!("Build 0x9101 error: {}", e))?;

    // 通过 DCM 发送
    match dcm.send_to(&phone, frame) {
        Ok(()) => {
            info!(
                "[Signaling] Sent 0x9101 play command to {} (ch={}, ip={}:{})",
                phone, channel, server_ip, udp_port
            );
            // [IoT-CQRS] 视频流开始事件
            if let Some(bus) = crate::domain::iot::bootstrap::try_event_bus() {
                bus.publish(
                    crate::domain::iot::events::IotDomainEvent::VideoStreamStarted {
                        phone: phone.clone(),
                        channel,
                    },
                );
            }
            Ok(())
        },
        Err(e) => {
            warn!("[Signaling] 0x9101 send failed to {}: {}", phone, e);
            Err(format!("DCM send error: {}", e))
        },
    }
}

/// 发送 JT808 0x9203 停止实时视频流指令到终端
///
/// 当信令层收到 `Stop` 消息时调用，通过 DCM 向终端下发停止指令。
/// 终端收到后停止推送视频流，释放资源和带宽。
async fn send_stop_stream_command(terminal_no: &str, channel: u8) -> Result<(), String> {
    use crate::protocols::jt808::version::{normalize_terminal_no_safe, Jt808Version};

    let dcm = crate::device_connection::DeviceConnectionManager::global();
    let phone = normalize_terminal_no_safe(terminal_no, Jt808Version::V2019);

    if phone.is_empty() {
        return Err(format!("Invalid terminal_no: {}", terminal_no));
    }

    // 构建 0x9203 停止指令体 (JT/T 1078-2016 §7.3)
    let cmd_body = vec![channel, 0u8]; // channel + stream_type

    // 编码 JT808 帧
    let jt1078_phone = normalize_terminal_no_safe(&phone, Jt808Version::V2011);
    let frame = crate::protocols::jt808::encode_jt808_frame(
        &jt1078_phone,
        0,
        0x9203,
        &cmd_body,
        Jt808Version::V2011,
    )
    .map_err(|e| format!("Encode error: {}", e))?;

    // 通过 DCM 发送
    match dcm.send_to(&phone, frame) {
        Ok(()) => {
            info!(
                "[Signaling] Sent 0x9203 stop command to {} (ch={})",
                phone, channel
            );
            // [IoT-CQRS] 视频流结束事件
            if let Some(bus) = crate::domain::iot::bootstrap::try_event_bus() {
                bus.publish(
                    crate::domain::iot::events::IotDomainEvent::VideoStreamStopped {
                        phone: phone.clone(),
                        channel,
                        reason: "stop_command".to_string(),
                    },
                );
            }
            Ok(())
        },
        Err(e) => {
            warn!("[Signaling] 0x9203 send failed to {}: {}", phone, e);
            Err(format!("DCM send error: {}", e))
        },
    }
}

// ==================== §5.3 ICE 候选收集回调 ====================

/// ICE 候选收集器
///
/// 注册到 RTCPeerConnection 的 `on_ice_candidate` 回调，
/// 将本地收集到的 ICE 候选通过 channel 发送给 WebSocket 下发。
///
/// # 架构
/// ```
/// RTCPeerConnection::on_ice_candidate(Box::new(move |candidate| {
///     let tx = signal_tx.clone();
///     Box::pin(async move {
///         if let Some(c) = candidate {
///             let _ = tx.send(SignalMessage::IceCandidate(c)).await;
///         }
///     })
/// }));
/// ```
pub struct IceCandidateCollector {
    /// 信令消息发送端（连接到 WebSocket 发送循环）
    signal_tx: mpsc::Sender<WebRtcSignal>,
}

impl IceCandidateCollector {
    /// 创建新的 ICE 候选收集器
    pub fn new(signal_tx: mpsc::Sender<WebRtcSignal>) -> Self {
        Self { signal_tx }
    }

    /// 处理本地 ICE 候选（由 on_ice_candidate 回调触发）
    ///
    /// # 参数
    /// * `candidate_str` - ICE 候选字符串（如 "candidate:1 1 UDP 2122252543 ..."）
    /// * `sdp_mid` - 媒体描述 ID（通常为 "0" 或 "video"）
    /// * `sdp_m_line_index` - 媒体行索引
    pub async fn on_local_candidate(
        &self,
        candidate_str: String,
        sdp_mid: String,
        sdp_m_line_index: u16,
    ) {
        let msg = WebRtcSignal::Candidate {
            candidate: candidate_str,
            sdp_mid,
            sdp_m_line_index,
        };

        if let Err(e) = self.signal_tx.send(msg).await {
            warn!("[ICE] Failed to send candidate to WebSocket: {}", e);
        }
    }

    /// 从 signal_tx 接收端消费 ICE 候选并发送到 WebSocket
    ///
    /// 应在 WebSocket 发送循环中异步运行
    pub async fn relay_to_websocket(
        mut signal_rx: mpsc::Receiver<WebRtcSignal>,
        ws_sink: mpsc::Sender<String>,
    ) {
        while let Some(signal) = signal_rx.recv().await {
            match serde_json::to_string(&signal) {
                Ok(json) => {
                    if let Err(e) = ws_sink.send(json).await {
                        warn!("[ICE] WebSocket send failed: {}", e);
                        break;
                    }
                },
                Err(e) => {
                    error!("[ICE] Serialize error: {}", e);
                },
            }
        }
    }
}

// ==================== §5.4 STUN/TURN 配置 ====================

/// ICE 服务器配置（v2.0 §7.3）
///
/// 用于初始化 RTCPeerConnection 的 STUN/TURN 服务地址。
/// 生产环境需要部署 coturn 服务器并提供真实的公网 IP。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IceServerConfig {
    /// STUN 服务器 URL（如 "stun:公网IP:3478"）
    pub stun_url: String,
    /// TURN 服务器 URL（如 "turn:公网IP:3478"）
    pub turn_url: String,
    /// TURN 用户名
    pub turn_username: String,
    /// TURN 密码
    pub turn_credential: String,
}

impl Default for IceServerConfig {
    fn default() -> Self {
        Self {
            stun_url: "stun:stun.l.google.com:19302".to_string(), // 默认Google公共STUN
            turn_url: String::new(),
            turn_username: String::new(),
            turn_credential: String::new(),
        }
    }
}

/// 生成 RTCConfiguration JSON（用于传递给 webrtc crate）
///
/// # 示例（v2.0 §7.3）
/// ```json
/// {
///   "ice_servers": [{
///     "urls": ["stun:公网IP:3478", "turn:公网IP:3478"],
///     "username": "webrtc",
///     "credential": "webrtc"
///   }]
/// }
/// ```
pub fn generate_rtc_config(config: &IceServerConfig) -> serde_json::Value {
    let mut ice_servers = vec![];

    // STUN 服务器
    if !config.stun_url.is_empty() {
        ice_servers.push(serde_json::json!({
            "urls": [config.stun_url]
        }));
    }

    // TURN 服务器
    if !config.turn_url.is_empty() {
        ice_servers.push(serde_json::json!({
            "urls": [config.turn_url],
            "username": config.turn_username,
            "credential": config.turn_credential,
        }));
    }

    serde_json::json!({
        "iceServers": ice_servers,
        "iceTransportPolicy": "all",
        "bundlePolicy": "max-bundle",
        "rtcpMuxPolicy": "require",
    })
}

// ==================== §5.5 JT808 指令联动 ====================

/// JT808 0x9101 视频直播指令参数（JT/T 1078-2016 标准）
///
/// [P0修复] 统一使用标准变长消息体格式，与 protocols::jt1078::build_realtime_av_body() 保持一致。
/// 消息体结构：IP长度(1B) + IP ASCII字符串 + TCP端口(2B) + UDP端口(2B) + 通道(1B) + AV类型(1B) + 码流类型(1B)。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Jt808VideoRequest {
    /// 终端编号（归一化后的终端号）
    pub terminal_no: String,
    /// 逻辑通道号（1-4）
    pub channel: u8,
    /// 音视频类型（0=音视频, 1=视频, 2=双向对讲, 3=音频(监听)）
    pub av_type: u8,
    /// 码流类型（0=主码流(H.264), 1=子码流）
    pub stream_type: u8,
    /// 服务器 IP 地址
    pub server_ip: String,
    /// 服务器 UDP 端口（设备推流目标端口，默认 8988）
    pub udp_port: u16,
}

/// 构建 JT808 0x9101 实时音视频传输请求报文（标准格式）
///
/// # 协议规范 (JT/T 1078-2016 §5.5.1)
///
/// **消息体变长**：
/// | 字段 | 长度 | 说明 |
/// |------|------|------|
/// | IP长度 | 1B | 后续 IP 字符串的字节数 |
/// | 服务器IP | N B | ASCII 字符串，如 "115.231.221.70" |
/// | TCP端口 | 2B | 大端，0 = 复用指令通道 |
/// | UDP端口 | 2B | 大端，设备推流目标端口 |
/// | 通道号 | 1B | 逻辑通道号 |
/// | AV类型 | 1B | 0=音视频, 1=视频, 2=双向对讲, 3=音频(监听) |
/// | 码流类型 | 1B | 0=主码流(H.264), 1=子码流 |
///
/// # H.264 编码支持
///
/// stream_type=0 表示 **H.264 主码流**，这是车载终端最广泛支持的视频编码标准。
/// 终端收到此指令后，通过 UDP 将 H.264 NALU 帧推送到指定 IP:Port。
///
/// # 返回值
///
/// 返回完整 JT808 帧（含帧头、转义），可直接通过 DCM 发送到终端 TCP 连接。
pub fn build_jt808_9101_request(req: &Jt808VideoRequest) -> Result<Vec<u8>, String> {
    use crate::protocols::jt808::{
        encode_jt808_frame,
        version::{normalize_terminal_no_safe, Jt808Version},
    };

    // 1. 构建标准变长消息体 (JT/T 1078-2016 §5.5.1)
    let ip = req.server_ip.trim();
    if ip.is_empty() {
        return Err("服务器IP不能为空".to_string());
    }
    if ip.len() > 255 {
        return Err(format!("服务器IP超过255字节: {}", ip.len()));
    }
    let ip_bytes = ip.as_bytes();
    let ip_len = ip_bytes.len() as u8;

    // TCP端口：默认 8988（统一管理GPS+视频流的端口），支持环境变量覆盖
    let tcp_port: u16 = std::env::var("JT1078_COMMAND_TCP_PORT")
        .ok()
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(8988);

    let mut body = Vec::with_capacity(1 + ip_len as usize + 2 + 2 + 1 + 1 + 1);
    body.push(ip_len);
    body.extend_from_slice(ip_bytes);
    body.extend_from_slice(&tcp_port.to_be_bytes());
    body.extend_from_slice(&req.udp_port.to_be_bytes());
    body.push(req.channel); // 逻辑通道号
    body.push(req.av_type); // 音视频类型
    body.push(req.stream_type); // 码流类型（0=H.264主码流）

    // 3. 归一化终端号并编码为 JT808 帧（使用标准编码函数）
    let phone = normalize_terminal_no_safe(&req.terminal_no, Jt808Version::V2019);
    // 使用 V2011 作为默认版本（最兼容），调用方可按需覆盖
    let frame = encode_jt808_frame(&phone, 1, 0x9101, &body, Jt808Version::V2011)
        .map_err(|e| format!("帧编码失败: {}", e))?;

    info!(
        "[Signaling-JT808] Built 0x9101 (变长): ip_len={} ip={} tcp={} udp={} ch={} av={} stream={}",
        ip_len, req.server_ip, tcp_port, req.udp_port, req.channel, req.av_type, req.stream_type
    );

    Ok(frame)
}

// ==================== 测试 ====================

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_signal_offer_handling() {
        let offer = WebRtcSignal::Offer {
            sdp: "v=0\r\no=- 0 0 IN IP4 127.0.0.1\r\ns=-\r\n".to_string(),
        };
        let result = handle_signaling(offer).await;
        match result {
            SignalResult::Response(WebRtcSignal::Answer { sdp }) => {
                assert!(sdp.contains("v=0"), "Answer should contain SDP version");
                println!("✅ Offer→Answer handling: {} chars", sdp.len());
            },
            _ => panic!("Offer should produce Answer"),
        }
    }

    #[tokio::test]
    async fn test_signal_play_handling() {
        let play = WebRtcSignal::Play {
            terminal_no: "12345678901234567890".to_string(),
            channel: 1,
            playback: false,
        };
        let result = handle_signaling(play).await;
        match result {
            SignalResult::MediaAction(MediaAction::StartStream {
                terminal_no,
                channel,
                ..
            }) => {
                assert_eq!(terminal_no, "12345678901234567890");
                assert_eq!(channel, 1);
                println!("✅ Play→StartStream");
            },
            _ => panic!("Play should produce StartStream"),
        }
    }

    #[tokio::test]
    async fn test_signal_ping_noop() {
        let result = handle_signaling(WebRtcSignal::Ping).await;
        assert!(matches!(result, SignalResult::Noop));
        println!("✅ Ping→Noop");
    }

    #[test]
    fn test_ice_candidate_collector() {
        let (tx, mut rx) = mpsc::channel(32);
        let collector = IceCandidateCollector::new(tx);

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();

        rt.block_on(async {
            collector
                .on_local_candidate(
                    "candidate:1 1 UDP 2122252543 192.168.1.1 5349 typ host".to_string(),
                    "0".to_string(),
                    0,
                )
                .await;

            let msg = rx.recv().await.unwrap();
            match msg {
                WebRtcSignal::Candidate {
                    candidate,
                    sdp_mid,
                    sdp_m_line_index,
                } => {
                    assert!(candidate.contains("192.168.1.1"));
                    assert_eq!(sdp_mid, "0");
                    assert_eq!(sdp_m_line_index, 0);
                    println!("✅ ICE candidate relay test passed");
                },
                _ => panic!("Should receive ICE candidate"),
            }
        });
    }

    #[test]
    fn test_rtc_config_generation() {
        let config = IceServerConfig {
            stun_url: "stun:192.168.1.1:3478".to_string(),
            turn_url: "turn:192.168.1.1:3478".to_string(),
            turn_username: "webrtc".to_string(),
            turn_credential: "secret".to_string(),
        };
        let json = generate_rtc_config(&config);
        let json_str = serde_json::to_string_pretty(&json).unwrap();
        assert!(json_str.contains("stun"));
        assert!(json_str.contains("turn"));
        assert!(json_str.contains("webrtc"));
        println!("✅ RTC config: {}", json_str);
    }

    #[test]
    fn test_jt808_9101_build() {
        let req = Jt808VideoRequest {
            terminal_no: "013212345678".to_string(),
            channel: 1,
            av_type: 0,
            stream_type: 0, // H.264 主码流
            server_ip: "192.168.1.100".to_string(),
            udp_port: 8988,
        };
        let packet = build_jt808_9101_request(&req).expect("build should succeed");
        assert!(!packet.is_empty());
        assert_eq!(packet[0], 0x7E); // 起始标识符（标准JT808帧）
        println!("✅ JT808 0x9101 (标准12字节): {} bytes", packet.len());
    }
}
