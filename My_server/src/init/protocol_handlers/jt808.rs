//! JT808 GPS 网关协议处理器
//! 从 finalize.rs 拆分 — Phase 1 协议处理器迁移
//!
//! 包含:
//! - JT808 TCP/UDP 统一网关 (端口 8988) — 帧解析 + 消息分发 (v2.0: UnifiedGateway)
//! - JT1078 UDP 共存检测 (8988端口)
//! - 设备注册 + DCM 映射 + 重连调度
//! - 位置数据通过 EventBus → WriteSide 统一持久化 (CQRS)
//!
//! ## v2.0 架构变更
//! - 原 3 个独立线程（socket2 TCP + socket2 UDP + DB writer）
//! - 合并为 UnifiedGateway 统一调度（FramedRead+Jt808Codec 零拷贝 + VideoGatewayMetrics）
//! - 遗留 persist_jt808_location 已退役，位置数据统一走 EventBus → WriteSide 10-Phase 批量写入

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use tokio::sync::Mutex as TokioMutex;
use tracing::{debug, error, info, trace, warn};
// actix 依赖已从会话管理移除 (v2.0 tokio 原生)

use crate::device_connection::DeviceConnectionManager;
use crate::infrastructure::command_retry::CommandRetryEngine;
use crate::protocols::jt808::command::Jt808CommandQueue;
use crate::protocols::jt808::session::{DeviceConnect, DeviceHeartbeat, Jt808SessionManager};
use crate::protocols::jt808::Jt808Version;
use crate::services::reconnection::ReconnectionScheduler;

use crate::domain::iot::validation;
use crate::gateway::tcp_server_fixed::{
    is_jt1078_frame, is_jt808_frame, GatewayConnection, TcpFrameEvent, UdpDatagramEvent,
    UnifiedGateway, UnifiedGatewayConfig,
};
use crate::gateway::websocket_manager::broadcast_to_ws;
use crate::init::finalize::auto_classify_device;

static JT808_SESSION_MANAGER: OnceLock<Arc<Jt808SessionManager>> = OnceLock::new();

pub fn get_jt808_session_manager() -> Option<Arc<Jt808SessionManager>> {
    JT808_SESSION_MANAGER.get().cloned()
}

// ============================================================
// v2.0 每连接上下文 — 替代旧架构中的散落局部变量
// ============================================================

/// 每个 TCP 连接的运行时状态
struct ConnectionCtx {
    terminal_no: Option<String>,
    server_flow_no: u16,
    term_version: Jt808Version,
    cmd_registered: bool,
    is_jt1078: bool, // 当前连接是否已识别为 JT1078 协议
    total_data_bytes: u64,
    // [DEBUG] 帧计数器
    total_frames: u64,
    jt1078_frames: u64,
    rtp_frames: u64,
    jt808_frames: u64,
    unknown_frames: u64,
}

impl ConnectionCtx {
    fn new() -> Self {
        Self {
            terminal_no: None,
            server_flow_no: 0,
            term_version: Jt808Version::V2011,
            cmd_registered: false,
            is_jt1078: false,
            total_data_bytes: 0,
            total_frames: 0,
            jt1078_frames: 0,
            rtp_frames: 0,
            jt808_frames: 0,
            unknown_frames: 0,
        }
    }
}

// ============================================================
// v2.0 统一网关入口 — 替代旧 3 线程架构
// ============================================================

/// 启动 JT808 GPS 网关 (端口 8988)
/// v2.0: 使用 UnifiedGateway 统一调度 (FramedRead+Jt808Codec + SO_REUSEADDR UDP)
///
/// Phase4-B2: 返回 `Arc<Jt808SessionManager>` 供 ServiceContainer 使用
/// Phase6-B1: `cmd_queue` 由启动流程显式创建并注入（无全局单例）
pub(crate) fn start_jt808_gateway(cmd_queue: Arc<Jt808CommandQueue>) -> Arc<Jt808SessionManager> {
    // [本地测试] 端口支持环境变量 JT808_PORT（默认 8988），与 UnifiedGatewayConfig::default 保持一致
    let jt808_port: u16 = std::env::var("JT808_PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(8988);
    info!(
        "[UnifiedGW] Starting JT808 GPS gateway on 0.0.0.0:{} (v2.0 unified architecture)...",
        jt808_port
    );

    // 0. 启动指令超时重试引擎后台轮询 + 注册重发回调
    let retry_engine = CommandRetryEngine::global();
    let re1 = retry_engine.clone();
    let _polling_handle = re1.start_polling_task(); // 内部已 spawn，不重复包裹
                                                    // 注册重发回调：通过 DeviceConnectionManager 命令通道重发指令
    let re2 = retry_engine.clone();
    tokio::spawn(async move {
        re2.set_resend_callback(Arc::new(|terminal_no: &str, data: &[u8]| {
            let dcm = crate::device_connection::DeviceConnectionManager::global();
            if let Err(e) = dcm.send_to(terminal_no, data.to_vec()) {
                warn!("[CMD-RETRY] Resend failed for {}: {}", terminal_no, e);
            } else {
                info!(
                    "[CMD-RETRY] Resend OK for {}: {} bytes",
                    terminal_no,
                    data.len()
                );
            }
        }))
        .await;
        info!("[CMD-RETRY] Resend callback registered to DeviceConnectionManager");
    });
    info!("[UnifiedGW] Command retry engine polling started");

    // 1. 会话管理器 (v2.0: tokio 原生, 无 actix)
    let session_manager = Arc::new(Jt808SessionManager::new());
    session_manager.start_cleanup_task();
    let _ = JT808_SESSION_MANAGER.set(session_manager.clone());
    info!("[UnifiedGW] Session manager started");

    // [IoT-CQRS] 遗留 mpsc + persist_jt808_location 已退役 — 位置数据统一走 EventBus → WriteSide

    // 2. 统一网关 — 单一线程驱动 TCP+UDP (FramedRead+Jt808Codec + mpsc)
    // Phase6-B3: 消除嵌套 tokio runtime，直接使用当前运行时 spawn
    let sm_addr = session_manager.clone();
    let gw_cmd_queue = cmd_queue;
    tokio::spawn(async move {
        let config = UnifiedGatewayConfig::default(); // 0.0.0.0:8988

        // Retry logic for Winsock initialization failures (error 10106)
        let mut last_err = None;
        let (mut tcp_rx, mut udp_rx) = loop {
            let gateway = UnifiedGateway::new(config.clone());
            match gateway.spawn().await {
                Ok(channels) => break channels,
                Err(e) => {
                    let attempt = last_err.as_ref().map_or(1, |(n, _)| n + 1);
                    warn!("[UnifiedGW] spawn attempt {}/20 failed: {:?}", attempt, e);
                    last_err = Some((attempt, e));
                    if attempt >= 20 {
                        error!("[UnifiedGW] Failed to spawn after 20 attempts, giving up");
                        return;
                    }
                    // Exponential backoff: 1s, 2s, 4s, 8s... max 30s
                    let delay = std::cmp::min(2u64.pow(attempt as u32 - 1), 30);
                    tokio::time::sleep(std::time::Duration::from_secs(delay)).await;
                },
            }
        };

        crate::routes::port_status::mark_port_bound(jt808_port);
        info!(
            "[UnifiedGW] JT808 GPS gateway fully initialized on 0.0.0.0:{} (zero-copy + metrics)",
            jt808_port
        );

        // 每连接上下文（key = SocketAddr）
        let connections: Arc<TokioMutex<HashMap<std::net::SocketAddr, ConnectionCtx>>> =
            Arc::new(TokioMutex::new(HashMap::new()));

        loop {
            tokio::select! {
                // ── TCP 帧（已通过 Jt808Codec 解码的完整帧）──
                Some(tcp_event) = tcp_rx.recv() => {
                    crate::routes::port_status::record_packet_rx(jt808_port);
                    process_tcp_frame_event(
                        tcp_event, &sm_addr, &connections, &gw_cmd_queue,
                    ).await;
                }
                // ── UDP 数据报 ──
                Some(udp_event) = udp_rx.recv() => {
                    process_udp_datagram_event(udp_event, &gw_cmd_queue).await;
                }
                else => {
                    warn!("[UnifiedGW] All channels closed, gateway exiting");
                    break;
                }
            }
        }
    });

    // Phase4-B2: 返回 session manager 供 ServiceContainer 使用
    session_manager
}

// ============================================================
// v2.0 TCP 帧处理 — 替代旧架构中的 per-connection spawn 内联循环
// ============================================================

/// 检查 8988 端口是否允许接受 JT1078 视频帧
///
/// 由 `JT1078_ALLOW_VIDEO_ON_8988` 环境变量控制：
/// - true（默认）: 8988 端口同时处理 GPS 定位 + JT1078 视频（向后兼容）
/// - false: 8988 纯 GPS 模式，视频帧被拒绝，终端应将视频推流到 9788 专用端口
///
/// **生产推荐**: 设置 `JT1078_ALLOW_VIDEO_ON_8988=false`，将视频流分离到 9788，
/// 避免大视频帧阻塞 8988 上的 GPS 数据接收。
fn is_jt1078_video_allowed_on_8988() -> bool {
    static ALLOWED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ALLOWED.get_or_init(|| {
        std::env::var("JT1078_ALLOW_VIDEO_ON_8988")
            .map(|v| v.parse::<bool>().unwrap_or(true))
            .unwrap_or(true)
    })
}

async fn process_tcp_frame_event(
    event: TcpFrameEvent,
    sm: &Arc<Jt808SessionManager>,
    connections: &Arc<TokioMutex<HashMap<std::net::SocketAddr, ConnectionCtx>>>,
    cmd_queue: &Jt808CommandQueue,
) {
    let frame = &event.frame;
    let conn = &event.conn;
    let addr = conn.addr;

    // [DEBUG] 详细打印每帧数据，帮助诊断终端发送的格式
    let hex_preview: Vec<String> = frame
        .iter()
        .take(20)
        .map(|b| format!("{:02X}", b))
        .collect();
    debug!(
        "[UnifiedGW-TCP] {} decoded frame: {} bytes (first 20: {})",
        addr,
        frame.len(),
        hex_preview.join(" ")
    );

    // 获取或创建连接上下文
    let mut guard = connections.lock().await;
    let ctx = guard.entry(addr).or_insert_with(ConnectionCtx::new);

    ctx.total_data_bytes += frame.len() as u64;

    // 协议检测：JT1078 帧头 0x30316364
    // [8988统一网关] 同一TCP连接可能交替传输JT808心跳(0x7E)和JT1078视频帧(0x30316364)
    // 必须对每一帧做实时帧头检测，不能依赖连接级别的sticky标志
    let is_currently_jt1078 = frame.len() >= 4 && is_jt1078_frame(frame);

    // RTP包检测：版本号=2 (bit7-6=10), CSRC计数<=15 (bit5-0)
    // RTP包第一个字节: 0x80-0xEF (版本号2, CSRC计数0-15)
    let is_rtp = frame.len() >= 12 && (frame[0] & 0xC0) == 0x80 && (frame[0] & 0x3F) <= 31;

    // 统计各种类型的帧数量
    ctx.total_frames += 1;
    if is_currently_jt1078 {
        ctx.jt1078_frames += 1;
    } else if is_rtp {
        ctx.rtp_frames += 1;
    } else if frame.starts_with(&[0x7E]) {
        ctx.jt808_frames += 1;
    } else {
        ctx.unknown_frames += 1;
        // [DEBUG] 打印未知帧的详细信息
        warn!("[UnifiedGW-TCP] {} Unknown frame type: first4=0x{:08X}, terminal_no={:?}, frames: total={} jt1078={} rtp={} jt808={} unknown={}",
            addr,
            if frame.len() >= 4 { u32::from_be_bytes([frame[0], frame[1], frame[2], frame[3]]) } else { 0 },
            ctx.terminal_no,
            ctx.total_frames, ctx.jt1078_frames, ctx.rtp_frames, ctx.jt808_frames, ctx.unknown_frames);
    }

    if !ctx.is_jt1078 && is_currently_jt1078 {
        ctx.is_jt1078 = true;
        info!(
            "[UnifiedGW-TCP] {} Detected JT1078 protocol on connection",
            addr
        );
    }

    if is_currently_jt1078 {
        // [8988端口保护] 检查是否允许视频帧复用8988端口
        // 当 JT1078_ALLOW_VIDEO_ON_8988=false 时，8988拒绝所有视频帧
        // 终端应将视频流推送到9788专用端口
        if !is_jt1078_video_allowed_on_8988() {
            warn!(
                "[UnifiedGW-TCP] {} JT1078 video frame REJECTED on 8988 (allow_video_on_8988=false). \
                 Terminal should push video to dedicated port 9788",
                addr
            );
            return;
        }

        // JT1078 视频帧 → VideoStreamManager
        crate::utils::log::debug_event(
            "C",
            "JT1078 TCP frame received",
            serde_json::json!({
                "addr": addr.to_string(),
                "frame_len": frame.len(),
                "first4": format!("0x{:08X}", u32::from_be_bytes([frame[0], frame[1], frame[2], frame[3]])),
                "has_terminal_no": ctx.terminal_no.is_some(),
            }),
        );

        // [关键修复] JT1078 帧的设备ID优先取帧头SIM（每帧自带、权威来源）。
        // 此前优先取 ctx.terminal_no，但视频连接上 cmd_registered 恒为 false，
        // 失步时 H.264 载荷被误切为 JT808 帧并触发"任意消息自动注册"，
        // 垃圾手机号会覆盖 ctx.terminal_no，导致视频帧路由到错误流名(如 495407254_ch1)。
        let frame_sim_id = if frame.len() >= 14 {
            let sim = crate::protocols::jt1078::bcd_to_string(&frame[8..14]);
            let stripped = if sim.chars().all(|c| c.is_ascii_digit()) && !sim.is_empty() {
                crate::protocols::jt808::version::strip_leading_zeros(&sim)
            } else {
                String::new()
            };
            // SIM 合理性：去零后 >=10 位（真实手机号 11 位），拦截短帧头错位/垃圾数据
            if stripped.len() >= 10 {
                Some(stripped)
            } else {
                None
            }
        } else {
            None
        };

        let jt1078_terminal_no = if let Some(sim_id) = frame_sim_id {
            if ctx.terminal_no.as_deref() != Some(sim_id.as_str()) {
                info!(
                    "[JT1078-TCP] {} terminal_no from frame SIM: {} (ctx was {:?})",
                    addr, sim_id, ctx.terminal_no
                );
            }
            sim_id
        } else if let Some(ref did) = ctx.terminal_no {
            if did.chars().all(|c| c.is_ascii_digit()) {
                crate::protocols::jt808::version::strip_leading_zeros(did)
            } else {
                did.clone()
            }
        } else {
            warn!(
                "[JT1078-TCP] {} No valid SIM in frame and no ctx terminal_no, using unknown",
                addr
            );
            "unknown".to_string()
        };

        // [P0 音频对讲] JT1078 音频帧分流: data_type 低4位 = 0x03 (V=3 音频帧)
        // JT/T 1078-2016: 字节4低4位为数据类型, 0x03=音频帧, 转发到 AudioQueueManager
        let is_audio_frame = frame.len() >= 6 && (frame[4] & 0x0F) == 0x03;
        if is_audio_frame {
            let channel_id = frame[5];
            let audio_payload = if frame.len() > 16 {
                frame[16..].to_vec()
            } else {
                vec![]
            };
            let aqm = crate::protocols::jt1078_audio::audio_queue::AudioQueueManager::global();
            // 查找活跃对讲会话，将终端音频转发给 WebSocket 客户端
            if let Some((_tn, client_id)) = aqm.get_intercom_session(&jt1078_terminal_no).await {
                if let Err(e) = aqm
                    .write_terminal_audio_to_queue(
                        audio_payload.clone(),
                        jt1078_terminal_no.clone(),
                        client_id.clone(),
                        channel_id,
                    )
                    .await
                {
                    warn!(
                        "[JT1078-Audio] {} route audio frame to client {} failed: {}",
                        addr, client_id, e
                    );
                } else {
                    info!(
                        "[JT1078-Audio] {} ✓ audio frame ({}B) ch={} → client {}",
                        addr,
                        audio_payload.len(),
                        channel_id,
                        client_id
                    );
                }
            } else {
                debug!(
                    "[JT1078-Audio] {} audio frame ({}B) ch={} but no active intercom for {}",
                    addr,
                    frame.len(),
                    channel_id,
                    jt1078_terminal_no
                );
            }
            // 音频帧不走视频管线，直接 return
            return;
        }

        let stream_manager = crate::video::video_manager::VideoStreamManager::global();
        match stream_manager
            .handle_jt1078_frame(frame, &jt1078_terminal_no)
            .await
        {
            Ok(()) => {
                // ★ [阶段一日志纪律] info → trace：每包 1 条的 OK 确认属于常规成功流，
                // 对齐 video 层的 120 帧 summary 纪律，避免入口层 info 风暴（单包 2 INFO 的 1/2）。
                trace!("[JT1078-TCP] {} handle_jt1078_frame OK", addr);

                // [IoT-CQRS] 发布视频帧事件
                let jt1078_channel = if frame.len() > 5 { frame[5] } else { 0 };
                if let Some(bus) = crate::domain::iot::bootstrap::try_event_bus() {
                    bus.publish(
                        crate::domain::iot::events::IotDomainEvent::VideoFrameReceived {
                            phone: jt1078_terminal_no.clone(),
                            channel: jt1078_channel,
                            frame_size: frame.len(),
                            source: crate::domain::iot::events::FrameSource::Tcp8988,
                        },
                    );
                }

                crate::utils::log::debug_event(
                    "C",
                    "JT1078 TCP frame dispatched",
                    serde_json::json!({
                        "addr": addr.to_string(),
                        "terminal_no": jt1078_terminal_no,
                        "frame_len": frame.len(),
                        "result": "ok",
                    }),
                );
            },
            Err(e) => {
                warn!("[JT1078-TCP] {} handle_jt1078_frame error: {:?}", addr, e);
                crate::utils::log::debug_event(
                    "C",
                    "JT1078 TCP frame dispatch failed",
                    serde_json::json!({
                        "addr": addr.to_string(),
                        "terminal_no": jt1078_terminal_no,
                        "frame_len": frame.len(),
                        "error": e.to_string(),
                    }),
                );
            },
        }

        // 首次 JT1078 帧：注册 IP/地址/会话映射，但不注册命令通道
        // 独立 JT1078 视频连接只接收视频帧，不应覆盖 JT808 GPS 主连接的命令通道
        if ctx.terminal_no.is_none() {
            ctx.terminal_no = Some(jt1078_terminal_no.clone());
            DeviceConnectionManager::global()
                .register_ip(&addr.ip().to_string(), &jt1078_terminal_no);

            // [IoT-CQRS] 发布终端连接事件
            if let Some(bus) = crate::domain::iot::bootstrap::try_event_bus() {
                bus.publish(
                    crate::domain::iot::events::IotDomainEvent::TerminalConnected {
                        phone: jt1078_terminal_no.clone(),
                        addr,
                        version: crate::protocols::jt808::version::Jt808Version::V2019,
                        port: 8988,
                    },
                );
            }

            let _ = sm
                .device_connect(&DeviceConnect {
                    terminal_no: jt1078_terminal_no.clone(),
                    phone: jt1078_terminal_no.clone(),
                })
                .await;
            DeviceConnectionManager::global().update_address(&jt1078_terminal_no, addr);
            ReconnectionScheduler::global()
                .notify_connect(&jt1078_terminal_no)
                .await;
            let classify_id = jt1078_terminal_no.clone();
            tokio::spawn(async move {
                auto_classify_device(&classify_id).await;
            });

            // JT1078 视频连接不注册命令通道，避免与 JT808 主连接冲突
            // ctx.cmd_registered 保持 false
        }

        let channel_id = if frame.len() >= 6 { frame[5] & 0x1F } else { 0 };
        let ws_payload = serde_json::json!({
            "terminal_no": jt1078_terminal_no.clone(),
            "channel_id": channel_id,
            "frame_size": frame.len(),
            "protocol": "JT1078"
        });
        broadcast_to_ws(
            "video_frame",
            ctx.terminal_no.as_ref().unwrap_or(&"unknown".to_string()),
            ws_payload,
        )
        .await;
    } else if is_rtp {
        // RTP视频帧 → VideoStreamManager
        info!(
            "[UnifiedGW-TCP] {} RTP frame received: {} bytes, version={}, pt={}, seq={}",
            addr,
            frame.len(),
            (frame[0] >> 6) & 0x03,
            frame[1] & 0x7F,
            u16::from_be_bytes([frame[2], frame[3]])
        );

        // 使用连接上下文的设备ID（来自JT808注册）
        let rtp_terminal_no = if let Some(ref did) = ctx.terminal_no {
            did.clone()
        } else {
            warn!(
                "[UnifiedGW-TCP] {} RTP frame without terminal_no, using IP-based ID",
                addr
            );
            format!("ip_{}", addr.ip())
        };

        let stream_manager = crate::video::video_manager::VideoStreamManager::global();
        match stream_manager
            .handle_jt1078_frame(frame, &rtp_terminal_no)
            .await
        {
            Ok(()) => {
                info!("[UnifiedGW-TCP] {} RTP frame handled OK", addr);
            },
            Err(e) => {
                warn!("[UnifiedGW-TCP] {} RTP frame handle error: {:?}", addr, e);
            },
        }

        let ws_payload = serde_json::json!({
            "terminal_no": rtp_terminal_no,
            "channel_id": 1,
            "frame_size": frame.len(),
            "protocol": "RTP"
        });
        broadcast_to_ws("video_frame", &rtp_terminal_no, ws_payload).await;
    } else {
        // JT808 GPS/指令帧 → handle_jt808_frame_v2
        handle_jt808_frame_v2(
            frame,
            conn,
            addr,
            &mut ctx.server_flow_no,
            &mut ctx.term_version,
            sm,
            &mut ctx.terminal_no,
            &mut ctx.cmd_registered,
            cmd_queue,
        )
        .await;
    }
}

// ============================================================
// v2.0 UDP 数据报处理 — 持续 JT1078 视频流路由
// ============================================================

async fn process_udp_datagram_event(event: UdpDatagramEvent, cmd_queue: &Jt808CommandQueue) {
    let data = &event.data;
    let addr = event.src_addr;

    // [诊断日志] UDP 数据报接收 — info 级别确保生产环境可见
    info!(
        "[UnifiedGW-UDP] Received {} bytes from {} (first4: {:02X}{:02X}{:02X}{:02X})",
        data.len(),
        addr,
        if data.len() > 0 { data[0] } else { 0 },
        if data.len() > 1 { data[1] } else { 0 },
        if data.len() > 2 { data[2] } else { 0 },
        if data.len() > 3 { data[3] } else { 0 },
    );

    if is_jt1078_frame(data) {
        info!("[UnifiedGW-UDP] {} → JT1078 frame detected, routing to video pipeline", addr);
        process_jt1078_udp_frame(data, addr).await;
    } else if is_jt808_frame(data) {
        info!("[UnifiedGW-UDP] {} → JT808 frame detected, routing to GPS pipeline", addr);
        process_jt808_udp_frame(data, addr, cmd_queue).await;
    } else {
        // [诊断日志] 未识别帧 — 记录源IP和帧头，便于排查终端推流异常
        if data.len() >= 4 {
            warn!(
                "[UnifiedGW-UDP] {} Unknown frame format (NOT JT1078/JT808): 0x{:02X}{:02X}{:02X}{:02X} len={}",
                addr, data[0], data[1], data[2], data[3], data.len()
            );
        } else {
            warn!(
                "[UnifiedGW-UDP] {} Frame too short ({} bytes, need >=4 for protocol detection)",
                addr, data.len()
            );
        }
    }
}

async fn process_jt1078_udp_frame(data: &[u8], addr: std::net::SocketAddr) {
    // [门控一致性] 与 TCP 路径对齐：JT1078_ALLOW_VIDEO_ON_8988=false 时
    // UDP 视频帧同样拒绝，避免出现"TCP 拒绝但 UDP 放行"的策略漏洞
    if !is_jt1078_video_allowed_on_8988() {
        warn!(
            "[UnifiedGW-UDP] {} JT1078 video frame REJECTED on 8988 (allow_video_on_8988=false). \
             Terminal should push video to dedicated port 9788",
            addr
        );
        return;
    }

    info!("[JT1078-UDP] Valid JT1078 frame detected (start flag: 0x30316364)");

    // 帧头 hex dump
    if data.len() >= 4 {
        let header_hex: String = data[..std::cmp::min(20, data.len())]
            .iter()
            .map(|b| format!("{:02X}", b))
            .collect::<Vec<_>>()
            .join(" ");
        info!(
            "[JT1078-UDP] Frame header ({} bytes): {}",
            std::cmp::min(20, data.len()),
            header_hex
        );
    }

    // 优先从帧头SIM卡号提取设备ID
    let frame_sim = if data.len() >= 14 {
        let sim_bytes = &data[8..14];
        let sim = crate::protocols::jt1078::bcd_to_string(sim_bytes);
        info!("[JT1078-UDP] Frame SIM card number (BCD): {}", sim);
        Some(sim)
    } else {
        None
    };

    let source_ip = addr.ip().to_string();
    let dcm = DeviceConnectionManager::global();

    let terminal_no = if let Some(ref sim) = frame_sim {
        if sim.chars().all(|c| c.is_ascii_digit()) && !sim.is_empty() {
            let normalized = crate::protocols::jt808::version::strip_leading_zeros(sim);
            info!(
                "[JT1078-UDP] Using frame SIM as terminal_no: {} -> {}",
                sim, normalized
            );
            normalized
        } else {
            warn!(
                "[JT1078-UDP] Invalid SIM in frame: '{}', falling back to DCM",
                sim
            );
            let raw_terminal_no = dcm
                .get_phone_by_ip(&source_ip)
                .unwrap_or_else(|| format!("udp_{}", addr));
            if raw_terminal_no.chars().all(|c| c.is_ascii_digit()) {
                crate::protocols::jt808::version::strip_leading_zeros(&raw_terminal_no)
            } else {
                raw_terminal_no
            }
        }
    } else {
        warn!("[JT1078-UDP] Frame too short for SIM extraction, falling back to DCM");
        let raw_terminal_no = dcm
            .get_phone_by_ip(&source_ip)
            .unwrap_or_else(|| format!("udp_{}", addr));
        if raw_terminal_no.chars().all(|c| c.is_ascii_digit()) {
            crate::protocols::jt808::version::strip_leading_zeros(&raw_terminal_no)
        } else {
            raw_terminal_no
        }
    };

    info!("[JT1078-UDP] Final terminal_no: {}", terminal_no);

    let frame_data = data.to_vec();
    let dev_id = terminal_no.clone();
    let reassembler = crate::video::udp_reassembly::UdpReassembly::global();
    let reassembled = if data.len() >= 14 {
        // [国标合规] 统一帧头解析：JT/T 1078-2016 国标 30B 优先，厂商变体回退
        // 国标分包标记在字节15低4位（0001=首包 0010=尾包），通道在字节14
        let (stream_key, is_start, is_end) =
            match crate::protocols::jt1078::parse_wire_header(data) {
                Some(w) => (w.stream_key(), w.is_start, w.is_end),
                None => {
                    // 解析失败时的兼容回退（历史布局）
                    let channel = data[5];
                    let sim_bytes = &data[8..14];
                    let sim = crate::protocols::jt1078::bcd_to_string(sim_bytes);
                    (
                        format!("{}_{}", sim, channel),
                        data.len() >= 8 && (data[7] >> 4) & 0x01 == 1,
                        data.len() >= 8 && (data[7] >> 3) & 0x01 == 1,
                    )
                },
            };
        info!(
            "[JT1078-UDP] stream_key={}, is_start={}, is_end={}",
            stream_key, is_start, is_end
        );
        reassembler
            .process_datagram(&stream_key, data, is_start, is_end, 0)
            .await
    } else {
        None
    };

    if let Some(reassembled_frame) = reassembled {
        let dev_id_clone = dev_id.clone();
        info!(
            "[JT1078-UDP] Frame reassembled, processing {} bytes",
            reassembled_frame.len()
        );
        tokio::spawn(async move {
            let manager = crate::video::video_manager::VideoStreamManager::global();
            if let Err(e) = manager
                .handle_jt1078_frame(&reassembled_frame, &dev_id_clone)
                .await
            {
                warn!(
                    "Failed to handle reassembled JT1078 frame from {}: {}",
                    dev_id_clone, e
                );
            } else {
                info!(
                    "[JT1078-UDP] Reassembled frame processed successfully for device {}",
                    dev_id_clone
                );

                // [IoT-CQRS] 发布 UDP 视频帧事件
                let udp_channel = if reassembled_frame.len() > 5 {
                    reassembled_frame[5]
                } else {
                    0
                };
                if let Some(bus) = crate::domain::iot::bootstrap::try_event_bus() {
                    bus.publish(
                        crate::domain::iot::events::IotDomainEvent::VideoFrameReceived {
                            phone: dev_id_clone.clone(),
                            channel: udp_channel,
                            frame_size: reassembled_frame.len(),
                            source: crate::domain::iot::events::FrameSource::Udp8988,
                        },
                    );
                }
            }
        });
    } else {
        info!(
            "[JT1078-UDP] No reassembly needed, processing single frame {} bytes",
            frame_data.len()
        );
        tokio::spawn(async move {
            let manager = crate::video::video_manager::VideoStreamManager::global();
            if let Err(e) = manager.handle_jt1078_frame(&frame_data, &dev_id).await {
                warn!("Failed to handle JT1078 frame from {}: {}", dev_id, e);
            } else {
                info!(
                    "[JT1078-UDP] Single frame processed successfully for device {}",
                    dev_id
                );

                // [IoT-CQRS] 发布 UDP 视频帧事件
                let udp_channel = if frame_data.len() > 5 {
                    frame_data[5]
                } else {
                    0
                };
                if let Some(bus) = crate::domain::iot::bootstrap::try_event_bus() {
                    bus.publish(
                        crate::domain::iot::events::IotDomainEvent::VideoFrameReceived {
                            phone: dev_id.clone(),
                            channel: udp_channel,
                            frame_size: frame_data.len(),
                            source: crate::domain::iot::events::FrameSource::Udp8988,
                        },
                    );
                }
            }
        });
    }
}

async fn process_jt808_udp_frame(
    data: &[u8],
    addr: std::net::SocketAddr,
    cmd_queue: &Jt808CommandQueue,
) {
    info!("[JT808-UDP] Valid JT808 frame detected (start flag: 0x7E)");
    info!(
        "[JT808-UDP] Frame header ({} bytes): {:02x?}",
        std::cmp::min(20, data.len()),
        &data[..std::cmp::min(20, data.len())]
    );

    match crate::protocols::jt808::JT808Parser::parse_frame(data) {
        Ok(frame) => {
            info!(
                "[JT808-UDP] {} msg_id=0x{:04X} phone={} body_len={}",
                addr,
                frame.msg_id,
                frame.phone,
                frame.body.len()
            );

            let normalized_phone =
                match crate::protocols::jt808::normalize_terminal_no(&frame.phone, frame.version) {
                    Ok(np) => np,
                    Err(e) => {
                        warn!(
                            "[JT808-UDP] {} 终端编号归一化失败(phone='{}', err={})，使用原始值",
                            addr, frame.phone, e
                        );
                        frame.phone.clone()
                    },
                };

            // [安全] 输入校验：手机号格式校验
            if let Err(e) = validation::validate_phone(&normalized_phone) {
                warn!(
                    "[JT808-UDP] {} 手机号校验失败(phone='{}', err={})，丢弃帧",
                    addr, normalized_phone, e
                );
                return;
            }

            DeviceConnectionManager::global().update_address(&normalized_phone, addr);
            DeviceConnectionManager::global()
                .register_ip(&addr.ip().to_string(), &normalized_phone);

            let ver_code = match frame.version {
                crate::protocols::jt808::version::Jt808Version::V2011 => 0u8,
                crate::protocols::jt808::version::Jt808Version::V2013 => 1u8,
                crate::protocols::jt808::version::Jt808Version::V2019 => 2u8,
            };
            DeviceConnectionManager::global().register_version(&normalized_phone, ver_code);

            // [P0 修复] UDP路径也要注册DCM sender通道，使is_connected()返回true
            // 同时创建UDP命令发送任务，使0x9101等指令能通过UDP下发到设备
            let mut udp_rx = DeviceConnectionManager::global().register(&normalized_phone);
            let udp_addr = addr;
            let udp_phone = normalized_phone.clone();
            tokio::spawn(async move {
                while let Some(cmd_data) = udp_rx.recv().await {
                    info!(
                        "[JT808-UDP] Sending {} bytes to {} (phone={}) via UDP",
                        cmd_data.len(),
                        udp_addr,
                        udp_phone
                    );
                    if let Err(e) = send_udp_response(udp_addr, &cmd_data).await {
                        warn!(
                            "[JT808-UDP] Failed to send command to {} (phone={}): {}",
                            udp_addr, udp_phone, e
                        );
                        break;
                    }
                }
                info!(
                    "[JT808-UDP] Command channel closed for {} (phone={})",
                    udp_addr, udp_phone
                );
            });

            handle_jt808_message(&normalized_phone, &frame, addr, cmd_queue).await;
        },
        Err(e) => {
            warn!("[JT808-UDP] {} Parse error: {}", addr, e);
        },
    }
}

async fn handle_jt808_message(
    normalized_phone: &str,
    frame: &crate::protocols::jt808::JT808Frame,
    addr: std::net::SocketAddr,
    cmd_queue: &Jt808CommandQueue,
) {
    match frame.msg_id {
        0x0100 => {
            info!(
                "[JT808-UDP] {} 0x0100 phone={} version={:?}",
                addr, frame.phone, frame.version
            );

            let stripped = crate::protocols::jt808::version::strip_leading_zeros(normalized_phone);
            let auth_code = format!("{:0>12}", stripped);
            info!(
                "[JT808-UDP-AUTH] {} 0x0100 鉴权码生成: auth_code='{}'",
                addr, auth_code
            );

            let ack_body = crate::protocols::jt808::Jt808CommandBuilder::build_terminal_ack(
                frame.flow_no,
                frame.msg_id,
                0,
            );
            let response = crate::protocols::jt808::encode_jt808_response_frame(
                &frame.phone_bcd,
                frame.flow_no,
                0x8001,
                &ack_body,
                frame.version,
            );

            if let Ok(resp_data) = response {
                info!(
                    "[JT808-UDP] {} Sending 0x8001 response: {} bytes",
                    addr,
                    resp_data.len()
                );
                if let Err(e) = send_udp_response(addr, &resp_data).await {
                    warn!("[JT808-UDP] {} Failed to send response: {}", addr, e);
                }
            }
        },
        0x0102 => {
            info!("[JT808-UDP] {} 0x0102 phone={}", addr, frame.phone);

            let received_auth =
                crate::protocols::jt808::JT808Parser::parse_0x0102_auth(&frame.body);
            let expected_auth_base =
                crate::protocols::jt808::version::strip_leading_zeros(&normalized_phone);

            let auth_result = crate::protocols::jt808::version::compare_auth_codes(
                &received_auth,
                &expected_auth_base,
                frame.version,
            );

            match &auth_result {
                crate::protocols::jt808::version::AuthResult::Success(reason) => {
                    info!("[JT808-UDP] {} 0x0102鉴权成功（{}）", addr, reason);
                    // [FIX] UDP路径鉴权成功后也更新认证状态
                    if let Some(sm) = get_jt808_session_manager() {
                        let _ = sm
                            .set_auth_status(
                                normalized_phone,
                                crate::protocols::jt808::session::AuthStatus::Authenticated,
                            )
                            .await;
                    }
                },
                crate::protocols::jt808::version::AuthResult::Failed {
                    received,
                    received_digits,
                    expected_base,
                    expected_12digit,
                    expected_20digit,
                } => {
                    warn!("[JT808-UDP] {} 0x0102鉴权失败! received='{}'({}B), digits='{}', expected_base='{}', expected_12digit='{}', expected_20digit='{:?}'",
                        addr, received, received.len(), received_digits, expected_base, expected_12digit, expected_20digit);
                    if let Some(sm) = get_jt808_session_manager() {
                        let _ = sm
                            .set_auth_status(
                                normalized_phone,
                                crate::protocols::jt808::session::AuthStatus::Failed,
                            )
                            .await;
                    }
                },
            }

            let auth_code = auth_result.to_auth_code();
            let ack_body = crate::protocols::jt808::Jt808CommandBuilder::build_terminal_ack(
                frame.flow_no,
                frame.msg_id,
                auth_code,
            );
            let response = crate::protocols::jt808::encode_jt808_response_frame(
                &frame.phone_bcd,
                frame.flow_no,
                0x8001,
                &ack_body,
                frame.version,
            );

            if let Ok(resp_data) = response {
                info!(
                    "[JT808-UDP] {} Sending 0x8001 response: {} bytes",
                    addr,
                    resp_data.len()
                );
                if let Err(e) = send_udp_response(addr, &resp_data).await {
                    warn!("[JT808-UDP] {} Failed to send response: {}", addr, e);
                }
            }

            if auth_result.is_success() {
                if let Some(sm) = get_jt808_session_manager() {
                    let _ = sm
                        .device_connect(&DeviceConnect {
                            terminal_no: normalized_phone.to_string(),
                            phone: normalized_phone.to_string(),
                        })
                        .await;
                }
            }
        },
        0x0200 => {
            info!("[JT808-UDP] {} 0x0200 GPS position", addr);
            match crate::protocols::jt808::JT808Parser::parse_body(frame.msg_id, &frame.body) {
                Ok(location) => {
                    info!(
                        "[JT808-UDP] {} Parsed location OK: lat={:.6}, lon={:.6}, speed={:.1}",
                        addr, location.latitude, location.longitude, location.speed
                    );
                    // [安全] 位置数据校验：坐标范围 + 速度范围
                    if let Err(e) =
                        validation::validate_coordinates(location.latitude, location.longitude)
                    {
                        warn!("[JT808-UDP] {} 坐标校验失败: {}，丢弃位置", addr, e);
                    } else if let Err(e) = validation::validate_speed(location.speed) {
                        warn!("[JT808-UDP] {} 速度校验失败: {}，丢弃位置", addr, e);
                    } else {
                        // [IoT-CQRS] UDP 位置数据统一走 EventBus → WriteSide
                        if let Some(bus) = crate::domain::iot::bootstrap::try_event_bus() {
                            bus.publish(
                                crate::domain::iot::events::IotDomainEvent::LocationReceived {
                                    phone: normalized_phone.to_string(),
                                    location: crate::domain::iot::models::GpsLocation {
                                        latitude: location.latitude,
                                        longitude: location.longitude,
                                        speed: location.speed,
                                        direction: location.direction,
                                        altitude: location.altitude,
                                        alarm_flag: location.alarm_flag,
                                        status: location.status,
                                        timestamp: location.timestamp,
                                    },
                                },
                            );
                        }
                    }
                },
                Err(e) => warn!("[JT808-UDP] {} parse_body FAILED: {:?}", addr, e),
            }
        },
        0x0001 => {
            info!("[JT808-UDP] {} 0x0001 Universal ACK", addr);
        },
        0x0191 => {
            info!("[JT808-UDP] {} 0x0191 AV transmission result", addr);
            let (resp_flow_no, resp_msg_id, result) = if frame.body.len() >= 5 {
                let flow = u16::from_be_bytes([frame.body[0], frame.body[1]]);
                let msg = u16::from_be_bytes([frame.body[2], frame.body[3]]);
                let res = frame.body[4];
                (flow, msg, res)
            } else {
                warn!(
                    "[JT1078-ACK-UDP] {} 0x0191 body too short ({}B), using defaults",
                    addr,
                    frame.body.len()
                );
                (0u16, 0u16, 1u8)
            };
            let result_desc = match result {
                0 => "成功",
                1 => "失败",
                2 => "消息有误",
                3 => "不支持",
                _ => "未知",
            };
            info!(
                "[JT1078-ACK-UDP] {} <<< 实时音视频传输应答: flow_no={} 被应答msg=0x{:04X} result={}({})",
                addr, resp_flow_no, resp_msg_id, result, result_desc
            );
            // [关键修复] ACK 匹配使用去掉前导零的 terminal_no，与 register_pending 保持一致
            let ack_terminal_no =
                crate::protocols::jt808::version::strip_leading_zeros(&normalized_phone);
            let retry_engine = CommandRetryEngine::global();
            retry_engine
                .ack_command(&ack_terminal_no, resp_msg_id, resp_flow_no, result)
                .await;
            let cmd_id = crate::protocols::jt808::command::Jt808CommandId::PlayVideo;
            let ack_status = if result == 0 {
                crate::protocols::jt808::command::CommandStatus::Acknowledged
            } else {
                crate::protocols::jt808::command::CommandStatus::Failed
            };
            cmd_queue
                .update_command_status(&ack_terminal_no, cmd_id, ack_status, None)
                .await;
            // [IoT-CQRS] 指令已被终端确认 (UDP 0x0191 AV应答)
            if let Some(bus) = crate::domain::iot::bootstrap::try_event_bus() {
                bus.publish(
                    crate::domain::iot::events::IotDomainEvent::CommandAcknowledged {
                        phone: normalized_phone.to_string(),
                        cmd_id: resp_msg_id,
                        flow_no: resp_flow_no,
                        result,
                    },
                );
            }
            let ack_payload = serde_json::json!({
                "terminal_no": normalized_phone,
                "resp_flow_no": resp_flow_no,
                "resp_msg_id": format!("0x{:04X}", resp_msg_id),
                "result": result,
                "result_desc": result_desc,
                "protocol": "JT1078",
                "timestamp": chrono::Utc::now().to_rfc3339(),
            });
            broadcast_to_ws("jt1078_ack", &normalized_phone, ack_payload).await;
        },
        _ => {
            info!(
                "[JT808-UDP] {} Unsupported msg_id=0x{:04X}",
                addr, frame.msg_id
            );
        },
    }
}

async fn send_udp_response(addr: std::net::SocketAddr, data: &[u8]) -> Result<(), std::io::Error> {
    use tokio::net::UdpSocket;
    let socket = UdpSocket::bind("0.0.0.0:0").await?;
    socket.send_to(data, addr).await?;
    Ok(())
}

/// 处理单个 JT808 帧
/// v2.0: stream → GatewayConnection（通过 conn.send() 发送响应，替代 stream.write_all）
pub(crate) async fn handle_jt808_frame_v2(
    frame_bytes: &[u8],
    conn: &Arc<GatewayConnection>,
    addr: std::net::SocketAddr,
    server_flow_no: &mut u16,
    term_version: &mut Jt808Version,
    session_manager: &Arc<Jt808SessionManager>,
    terminal_no: &mut Option<String>,
    cmd_registered: &mut bool,
    cmd_queue: &Jt808CommandQueue,
) {
    use crate::protocols::jt808::{
        encode_jt808_frame, parse_frame_with_version, JT808Parser, Jt808CommandBuilder,
    };

    debug!(
        "[JT808-DEBUG] {} Received raw frame: {} bytes, hex={:02x?}",
        addr,
        frame_bytes.len(),
        frame_bytes
    );

    // [版本感知解析] 如果终端版本已确立（非默认V2011或已有terminal_no），使用强制版本解析
    // 避免 bit14=0 的V2013设备被误判为V2011
    let parse_result = if terminal_no.is_some() && *term_version != Jt808Version::V2011 {
        debug!(
            "[JT808-VERSION] {} Using forced version {:?} for parse",
            addr, term_version
        );
        parse_frame_with_version(frame_bytes, *term_version)
    } else {
        JT808Parser::parse_frame(frame_bytes)
    };

    match parse_result {
        Ok(mut frame) => {
            *term_version = frame.version;

            // [国密] 加密帧解密：属性 bit10=1 时按终端查询 KMS → 环境变量密钥 → SM4-ECB 解密
            // 解密失败直接丢弃（校验和已验证，失败基本是密钥不匹配或非国密厂商密文）
            if frame.is_encrypted {
                let cipher_len = frame.body.len();
                let kms = crate::security::global_kms();
                match crate::protocols::jt808::decrypt_frame(&mut frame, kms.as_ref()).await {
                    Ok(()) => info!(
                        "[JT808-SM4] {} encrypted frame decrypted: msg_id=0x{:04X}, phone={}, body {}->{} bytes",
                        addr, frame.msg_id, frame.phone, cipher_len, frame.body.len()
                    ),
                    Err(e) => {
                        warn!(
                            "[JT808-SM4] {} encrypted frame decrypt failed(phone='{}', err={}), dropping frame",
                            addr, frame.phone, e
                        );
                        return;
                    },
                }
            }

            info!(
                "[JT808-DEBUG] {} parse_frame() SUCCESS! version={:?}",
                addr, frame.version
            );

            *server_flow_no = server_flow_no.wrapping_add(1);
            let flow_no = *server_flow_no;
            info!(
                "[JT808] {} msg_id=0x{:04X} phone={} body_len={}",
                addr,
                frame.msg_id,
                frame.phone,
                frame.body.len()
            );

            let normalized_phone =
                match crate::protocols::jt808::normalize_terminal_no(&frame.phone, frame.version) {
                    Ok(np) => np,
                    Err(e) => {
                        warn!(
                            "[JT808] {} 终端编号归一化失败(phone='{}', err={})，使用原始值",
                            addr, frame.phone, e
                        );
                        frame.phone.clone()
                    },
                };
            // [安全] 输入校验：手机号格式校验（防止非法数据进入系统）
            if let Err(e) = validation::validate_phone(&normalized_phone) {
                warn!(
                    "[JT808] {} 手机号校验失败(phone='{}', err={})，丢弃帧",
                    addr, normalized_phone, e
                );
                return;
            }

            let proto_phone =
                crate::protocols::jt808::to_protocol_terminal_no(&normalized_phone, frame.version);

            // [关键修复] 自动注册加白名单 + 手机号合理性校验。
            // 视频连接(cmd_registered 恒 false)失步时，H.264 载荷可能被误切为
            // JT808 帧（随机 msg_id/手机号），此前"任意消息自动注册"会把垃圾
            // 手机号写入 ctx.terminal_no 并污染 DCM，视频流名随之错乱。
            // 扩大白名单：增加0x0001(通用应答)、0x0201(批量位置汇报)、0x0800(媒体事件)、0x1201(驾驶员身份)
            // [P0修复] auto_register 门槛: 降低到 6 位（兼容物联网卡号/短SIM）
            // 并额外用"是否全数字 + 至少5位"作为后备兜底，防止合理终端被误拒
            let stripped_len =
                crate::protocols::jt808::version::strip_leading_zeros(&normalized_phone).len();
            let auto_register_plausible = matches!(
                frame.msg_id,
                0x0001
                    | 0x0002
                    | 0x0100
                    | 0x0102
                    | 0x0200
                    | 0x0201
                    | 0x0704
                    | 0x0800
                    | 0x0900
                    | 0x1201
            ) && stripped_len >= 6;

            // 对白名单消息类型触发 DCM 注册
            if !*cmd_registered && auto_register_plausible {
                *terminal_no = Some(normalized_phone.clone());
                DeviceConnectionManager::global().update_address(&normalized_phone, addr);
                DeviceConnectionManager::global()
                    .register_ip(&addr.ip().to_string(), &normalized_phone);
                let ver_code = match frame.version {
                    crate::protocols::jt808::version::Jt808Version::V2011 => 0u8,
                    crate::protocols::jt808::version::Jt808Version::V2013 => 1u8,
                    crate::protocols::jt808::version::Jt808Version::V2019 => 2u8,
                };
                DeviceConnectionManager::global().register_version(&normalized_phone, ver_code);
                let mut cmd_rx = DeviceConnectionManager::global().register(&normalized_phone);
                let conn_cmd = conn.clone();
                let did = normalized_phone.clone();
                tokio::spawn(async move {
                    while let Some(cmd_data) = cmd_rx.recv().await {
                        info!(
                            "[DEV-CONN] Writing {} bytes command to device {}",
                            cmd_data.len(),
                            did
                        );
                        if conn_cmd.send(&cmd_data).await.is_err() {
                            warn!(
                                "[DEV-CONN] Failed to write command to {}: connection lost",
                                did
                            );
                            break;
                        }
                    }
                    info!("[DEV-CONN] Command writer for {} exiting", did);
                });
                *cmd_registered = true;
                let classify_did = normalized_phone.clone();
                tokio::spawn(async move {
                    auto_classify_device(&classify_did).await;
                });
                // [IoT-CQRS] 设备自动注册 → 通过事件总线更新 online_status (消除直接 SQL 双写)
                if let Some(bus) = crate::domain::iot::bootstrap::try_event_bus() {
                    bus.publish(
                        crate::domain::iot::events::IotDomainEvent::TerminalConnected {
                            phone: normalized_phone.clone(),
                            addr,
                            version: frame.version,
                            port: 8988,
                        },
                    );
                }
                info!(
                    "[JT808] {} Device registered to DCM: {} (whitelisted msg auto-register)",
                    addr, normalized_phone
                );
            }

            let response = match frame.msg_id {
                0x0100 => {
                    info!(
                        "[JT808] {} 0x0100 phone={} version={:?}",
                        addr, frame.phone, frame.version
                    );
                    if let Ok(ip) = addr.ip().to_string().parse::<std::net::IpAddr>() {
                        crate::video::sip_server::link_jt808_to_sip(
                            normalized_phone.clone(),
                            ip,
                            0,
                        );
                    }

                    // 【FIX】鉴权码按协议版本标准格式下发（先遵守协议，再做兼容）
                    // V2011/V2013: 补零到12位（6字节BCD），V2019: 补零到20位（10字节BCD）
                    // 关键经验：0x0102验证时会尝试多种格式（去零→12位补零→20位补零）
                    // 确保兼容行业中部分终端厂商无论版本都接受12位鉴权码的情况
                    //
                    // 【测试策略】先使用12位鉴权码（已验证可行），确保终端正常连接
                    // 待终端能正常接收0x9101指令后，再单独测试20位鉴权码兼容性
                    let stripped =
                        crate::protocols::jt808::version::strip_leading_zeros(&normalized_phone);
                    let auth_code = format!("{:0>12}", stripped);
                    info!("[JT808-AUTH-GEN] {} 0x0100 鉴权码生成: auth_code='{}'(len={}) normalized_phone='{}'(len={}) version={:?}",
                        addr, auth_code, auth_code.len(), normalized_phone, normalized_phone.len(), frame.version);

                    *terminal_no = Some(normalized_phone.clone());
                    let _ = session_manager
                        .device_connect(&DeviceConnect {
                            terminal_no: normalized_phone.clone(),
                            phone: normalized_phone.clone(),
                        })
                        .await;

                    DeviceConnectionManager::global().update_address(&normalized_phone, addr);
                    DeviceConnectionManager::global()
                        .register_ip(&addr.ip().to_string(), &normalized_phone);
                    ReconnectionScheduler::global()
                        .notify_connect(&normalized_phone)
                        .await;

                    // [IoT-CQRS] 0x0100注册 → 通过事件总线更新 online_status (消除直接 SQL 双写)
                    if let Some(bus) = crate::domain::iot::bootstrap::try_event_bus() {
                        bus.publish(
                            crate::domain::iot::events::IotDomainEvent::TerminalConnected {
                                phone: normalized_phone.clone(),
                                addr,
                                version: frame.version,
                                port: 8988,
                            },
                        );
                    }

                    // 注册hex_id映射和SIM映射
                    let (hex_id, sim_card_no): (Option<String>, Option<String>) = {
                        use crate::database::read_write_pool::get_read_write_pool;
                        let pool = get_read_write_pool().read_pool();
                        // [P0修复] 同时用 stripped 和 raw 列匹配，双保险
                        let result = sqlx::query_as::<_, (Option<String>, Option<String>)>(
                            r#"SELECT terminal_no, sim_card_no FROM vehicles 
                               WHERE terminal_no_stripped = $1 OR sim_card_no_stripped = $1
                               UNION ALL
                               SELECT t.terminal_no, t.sim_card_no FROM vehicle_terminals t
                               WHERE t.terminal_no_stripped = $1 OR t.sim_card_no_stripped = $1
                               UNION ALL
                               SELECT terminal_no, sim_card_no FROM vehicles 
                               WHERE terminal_no = $1 OR sim_card_no = $1
                               UNION ALL
                               SELECT t.terminal_no, t.sim_card_no FROM vehicle_terminals t
                               WHERE t.terminal_no = $1 OR t.sim_card_no = $1
                               LIMIT 1"#,
                        )
                        .bind(&normalized_phone)
                        .fetch_optional(pool)
                        .await;
                        match result {
                            Ok(Some((hex, sim))) => (hex, sim),
                            _ => (None, None),
                        }
                    };
                    if let Some(hex) = hex_id {
                        DeviceConnectionManager::global().register_hex_id(&hex, &normalized_phone);
                    }
                    if let Some(sim) = sim_card_no {
                        if !sim.is_empty() {
                            DeviceConnectionManager::global().register_sim(&sim, &normalized_phone);
                        }
                    }

                    // 查询DB配置的协议版本
                    let configured_version: Option<Jt808Version> = {
                        use crate::database::read_write_pool::get_read_write_pool;
                        let pool = get_read_write_pool().read_pool();
                        // [P0修复] 同时用 stripped 和 raw 列匹配
                        let proto_version_str: Option<String> = sqlx::query_scalar(
                            r#"SELECT protocol_version FROM vehicles
                               WHERE terminal_no_stripped = $1 OR sim_card_no_stripped = $1
                               OR terminal_no = $1 OR sim_card_no = $1
                               OR license_plate LIKE '%' || $1 || '%'
                               UNION ALL
                               SELECT v.protocol_version FROM vehicle_terminals t
                               JOIN vehicles v ON t.vehicle_id = v.vehicle_id
                               WHERE t.terminal_no_stripped = $1 OR t.sim_card_no_stripped = $1
                               OR t.terminal_no = $1 OR t.sim_card_no = $1
                               LIMIT 1"#,
                        )
                        .bind(&normalized_phone)
                        .fetch_optional(pool)
                        .await
                        .ok()
                        .flatten();
                        if let Some(pv) = proto_version_str {
                            if let Some(v) =
                                crate::protocols::jt808::parse_protocol_version_str(&pv)
                            {
                                info!(
                                    "[JT808] {} Protocol version from DB: {} -> {:?}",
                                    addr, pv, v
                                );
                                Some(v)
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    };

                    let effective_version = configured_version.unwrap_or(frame.version);

                    // 【ALERT】协议版本不匹配检测
                    // 终端发送的版本与数据库配置不一致时，使用终端版本回复但发出报警
                    let version_mismatch =
                        configured_version.is_some() && configured_version != Some(frame.version);
                    if version_mismatch {
                        warn!(
                            "[JT808-ALERT] {} 协议版本不匹配! 终端发送={:?}, 数据库配置={:?}",
                            addr, frame.version, effective_version
                        );
                        warn!("[JT808-ALERT] {} 平台将使用终端实际版本({:?})回复，但建议调整数据库配置与终端保持一致", 
                            addr, frame.version);
                        warn!(
                            "[JT808-ALERT] {} 设备ID={}, 请检查车辆协议版本设置",
                            addr, normalized_phone
                        );
                        // [IoT-CQRS] 协议版本不匹配事件
                        if let Some(bus) = crate::domain::iot::bootstrap::try_event_bus() {
                            bus.publish(crate::domain::iot::events::IotDomainEvent::ProtocolVersionMismatch {
                                phone: normalized_phone.clone(),
                                terminal_version: frame.version,
                                configured_version: effective_version,
                            });
                        }
                    } else if configured_version.is_some() {
                        info!(
                            "[JT808] {} Protocol version matched: configured={:?}, frame={:?}",
                            addr, effective_version, frame.version
                        );
                    }

                    let ack_body =
                        Jt808CommandBuilder::build_register_ack(frame.flow_no, 0, &auth_code);

                    // 【FIX】用终端实际发送的协议版本(frame.version)来回复
                    // 确保终端能正确解析应答，避免版本不匹配导致连接断开
                    let reply_version = frame.version;
                    info!(
                        "[JT808] {} 使用终端版本({:?})回复 (配置={:?}, 版本匹配={})",
                        addr, reply_version, effective_version, !version_mismatch
                    );

                    let register_resp = crate::protocols::jt808::encode_jt808_response_frame(
                        &frame.phone_bcd,
                        frame.flow_no,
                        0x8100,
                        &ack_body,
                        reply_version,
                    );

                    *term_version = effective_version;

                    // 【DEBUG】0x8100注册应答报文详细日志
                    if let Ok(ref resp_data) = register_resp {
                        let hex_dump: String = resp_data
                            .iter()
                            .map(|b| format!("{:02X}", b))
                            .collect::<Vec<_>>()
                            .join(" ");
                        info!(
                            "[JT808-0x8100-DUMP] {} >>> 注册应答 ({}B): {}",
                            addr,
                            resp_data.len(),
                            hex_dump
                        );
                        let phone_bcd_str: String = frame
                            .phone_bcd
                            .iter()
                            .map(|b| format!("{:02X}", b))
                            .collect();
                        let proto_phone = crate::protocols::jt808::to_protocol_terminal_no(
                            &normalized_phone,
                            effective_version,
                        );
                        let proto_phone_str: String = proto_phone
                            .as_bytes()
                            .iter()
                            .map(|b| format!("{:02X}", b))
                            .collect();
                        info!("[JT808-0x8100-PARAMS] phone_bcd={} normalized_phone={} proto_phone={} version={:?} auth_code='{}' flow_no={}", 
                            phone_bcd_str, normalized_phone, proto_phone_str,
                            effective_version, auth_code, frame.flow_no);
                    }

                    register_resp
                },
                0x0102 => {
                    // 【FIX】解析鉴权码并验证
                    let received_auth =
                        crate::protocols::jt808::JT808Parser::parse_0x0102_auth(&frame.body);
                    info!(
                        "[JT808-AUTH] {} 0x0102 received auth_code='{}' (len={})",
                        addr,
                        received_auth,
                        received_auth.len()
                    );

                    let expected_auth_base =
                        crate::protocols::jt808::version::strip_leading_zeros(&normalized_phone);
                    info!("[JT808-AUTH] {} 期望鉴权码基础值(去零格式): '{}' (来自normalized_phone='{}', version={:?})", 
                        addr, expected_auth_base, normalized_phone, frame.version);

                    let auth_result = crate::protocols::jt808::version::compare_auth_codes(
                        &received_auth,
                        &expected_auth_base,
                        frame.version,
                    );

                    match &auth_result {
                        crate::protocols::jt808::version::AuthResult::Success(reason) => {
                            info!("[JT808-AUTH] {} 鉴权成功（{}）", addr, reason);
                            // [FIX] 鉴权成功后更新会话认证状态
                            let _ = session_manager
                                .set_auth_status(
                                    &normalized_phone,
                                    crate::protocols::jt808::session::AuthStatus::Authenticated,
                                )
                                .await;
                            // [IoT-CQRS] 鉴权成功 → 通过事件总线注册设备 (消除直接 SQL 双写)
                            if let Some(bus) = crate::domain::iot::bootstrap::try_event_bus() {
                                bus.publish(crate::domain::iot::events::IotDomainEvent::TerminalAuthenticated {
                                    phone: normalized_phone.clone(),
                                    method: crate::domain::iot::events::AuthMethod::AuthCode,
                                    version: *term_version,
                                });
                            }
                            
                            // [P0新增] 鉴权成功后异步查询视频通道数
                            // 下发 0x9205 查询资源列表指令，获取终端实际支持的通道数
                            let phone_for_query = normalized_phone.clone();
                            tokio::spawn(async move {
                                crate::video::jt1078::commands::query_resources_online(&phone_for_query).await;
                            });
                        },
                        crate::protocols::jt808::version::AuthResult::Failed {
                            received,
                            received_digits,
                            expected_base,
                            expected_12digit,
                            expected_20digit,
                        } => {
                            warn!("[JT808-AUTH] {} 鉴权失败! received='{}'({}B), digits='{}', expected_base='{}', expected_12digit='{}', expected_20digit='{:?}'",
                                addr, received, received.len(), received_digits, expected_base, expected_12digit, expected_20digit);
                            let _ = session_manager
                                .set_auth_status(
                                    &normalized_phone,
                                    crate::protocols::jt808::session::AuthStatus::Failed,
                                )
                                .await;
                        },
                    }

                    let auth_result_code = auth_result.to_auth_code();

                    let _ = session_manager
                        .device_heartbeat(&DeviceHeartbeat {
                            terminal_no: normalized_phone.clone(),
                            timestamp: chrono::Utc::now(),
                        })
                        .await;

                    // 【ALERT】0x0102鉴权时检测协议版本不匹配
                    if *term_version != frame.version {
                        warn!("[JT808-ALERT] {} 0x0102鉴权时检测到协议版本不匹配! 终端发送={:?}, 会话记录={:?}", 
                            addr, frame.version, *term_version);
                        warn!(
                            "[JT808-ALERT] {} 设备ID={}, 使用终端版本({:?})回复",
                            addr, normalized_phone, frame.version
                        );
                    }

                    let ack_body = Jt808CommandBuilder::build_terminal_ack(
                        frame.flow_no,
                        frame.msg_id,
                        auth_result_code,
                    );
                    // 【FIX】使用 frame.version 而非 *term_version，确保应答帧与终端帧格式一致
                    // term_version 可能被 0x0100 处理中的 effective_version 覆盖
                    let ack_response = crate::protocols::jt808::encode_jt808_response_frame(
                        &frame.phone_bcd,
                        frame.flow_no,
                        0x8001,
                        &ack_body,
                        frame.version,
                    );
                    ack_response
                },
                0x0001 => {
                    // 【P0修复】终端通用应答消费链贯通
                    // 0x0001 body格式: [应答流水号(2)][应答ID(2)][结果(1)]
                    // 终端收到平台指令后回复此消息，告知执行结果
                    let (resp_flow_no, resp_msg_id, result) = if frame.body.len() >= 5 {
                        let flow = u16::from_be_bytes([frame.body[0], frame.body[1]]);
                        let msg = u16::from_be_bytes([frame.body[2], frame.body[3]]);
                        let res = frame.body[4];
                        (flow, msg, res)
                    } else {
                        warn!(
                            "[JT808-ACK] {} 0x0001 body too short ({}B), using defaults",
                            addr,
                            frame.body.len()
                        );
                        (0u16, 0u16, 1u8) // 默认失败
                    };

                    let result_desc = match result {
                        0 => "成功/确认",
                        1 => "失败",
                        2 => "消息有误",
                        3 => "不支持",
                        _ => "未知",
                    };

                    info!(
                        "[JT808-ACK] {} <<< 终端通用应答: flow_no={} 被应答msg=0x{:04X} result={}({})",
                        addr, resp_flow_no, resp_msg_id, result, result_desc
                    );

                    // [关键修复] ACK 匹配使用去掉前导零的 terminal_no，与 register_pending 保持一致
                    let ack_terminal_no =
                        crate::protocols::jt808::version::strip_leading_zeros(&normalized_phone);

                    if resp_msg_id == 0x9101 {
                        crate::utils::log::debug_event(
                            "A",
                            "0x9101 ACK received",
                            serde_json::json!({
                                "addr": addr.to_string(),
                                "terminal_no": ack_terminal_no,
                                "resp_flow_no": resp_flow_no,
                                "resp_msg_id": format!("0x{:04X}", resp_msg_id),
                                "result": result,
                                "result_desc": result_desc,
                            }),
                        );
                    }

                    // 1. 更新指令超时重试引擎（取消待确认的指令）
                    let retry_engine = CommandRetryEngine::global();
                    retry_engine
                        .ack_command(&ack_terminal_no, resp_msg_id, resp_flow_no, result)
                        .await;

                    // 2. 更新 JT808 指令队列（依赖注入 — 确保与指令下发共享同一队列）
                    let cmd_id = match resp_msg_id {
                        0x8300 => crate::protocols::jt808::command::Jt808CommandId::SendText,
                        0x8801 => crate::protocols::jt808::command::Jt808CommandId::TakePhoto,
                        0x8201 => crate::protocols::jt808::command::Jt808CommandId::QueryLocation,
                        0x8103 => crate::protocols::jt808::command::Jt808CommandId::SetParams,
                        0x8104 => crate::protocols::jt808::command::Jt808CommandId::QueryParams,
                        0x8105 => crate::protocols::jt808::command::Jt808CommandId::TerminalControl,
                        _ => crate::protocols::jt808::command::Jt808CommandId::TerminalAck,
                    };
                    let ack_status = if result == 0 {
                        crate::protocols::jt808::command::CommandStatus::Acknowledged
                    } else {
                        crate::protocols::jt808::command::CommandStatus::Failed
                    };
                    cmd_queue
                        .update_command_status(&normalized_phone, cmd_id, ack_status, None)
                        .await;

                    // [IoT-CQRS] 指令已被终端确认 (0x0001 通用应答)
                    if let Some(bus) = crate::domain::iot::bootstrap::try_event_bus() {
                        bus.publish(
                            crate::domain::iot::events::IotDomainEvent::CommandAcknowledged {
                                phone: normalized_phone.clone(),
                                cmd_id: resp_msg_id,
                                flow_no: resp_flow_no,
                                result,
                            },
                        );
                    }

                    // 3. WebSocket 推送通用应答结果给前端
                    let ack_payload = serde_json::json!({
                        "terminal_no": normalized_phone,
                        "resp_flow_no": resp_flow_no,
                        "resp_msg_id": format!("0x{:04X}", resp_msg_id),
                        "result": result,
                        "result_desc": result_desc,
                        "protocol": "JT808",
                        "timestamp": chrono::Utc::now().to_rfc3339(),
                    });
                    broadcast_to_ws("jt808_ack", &normalized_phone, ack_payload).await;

                    // 4. 回复 0x8001 平台通用应答（确认收到终端的 0x0001）
                    let ack_body =
                        Jt808CommandBuilder::build_terminal_ack(frame.flow_no, frame.msg_id, 0);
                    crate::protocols::jt808::encode_jt808_response_frame(
                        &frame.phone_bcd,
                        frame.flow_no,
                        0x8001,
                        &ack_body,
                        frame.version,
                    )
                },
                0x0104 => {
                    // 查询终端参数应答: [应答流水号(2)][参数个数n(1)] + n*[参数ID(4)][参数长度(1)][参数值]
                    info!(
                        "[JT808-PARAMS] {} <<< 0x0104 参数应答: phone={} body_len={} hex={:02X?}",
                        addr,
                        frame.phone,
                        frame.body.len(),
                        frame.body
                    );
                    if frame.body.len() >= 3 {
                        let resp_flow = u16::from_be_bytes([frame.body[0], frame.body[1]]);
                        let count = frame.body[2];
                        info!(
                            "[JT808-PARAMS] {} 应答流水号={} 参数个数={}",
                            addr, resp_flow, count
                        );
                        let mut idx = 3usize;
                        for i in 0..count {
                            if idx + 5 > frame.body.len() {
                                warn!(
                                    "[JT808-PARAMS] {} 参数#{} 数据截断 idx={} body_len={}",
                                    addr,
                                    i,
                                    idx,
                                    frame.body.len()
                                );
                                break;
                            }
                            let param_id = u32::from_be_bytes([
                                frame.body[idx],
                                frame.body[idx + 1],
                                frame.body[idx + 2],
                                frame.body[idx + 3],
                            ]);
                            let param_len = frame.body[idx + 4] as usize;
                            idx += 5;
                            if idx + param_len > frame.body.len() {
                                warn!(
                                    "[JT808-PARAMS] {} 参数0x{:04X} 值截断: 声明{}B 剩余{}B",
                                    addr,
                                    param_id,
                                    param_len,
                                    frame.body.len() - idx
                                );
                                break;
                            }
                            let val = &frame.body[idx..idx + param_len];
                            // 视频相关参数额外解读
                            let decoded = match param_id {
                                0x0075 if param_len >= 10 => format!("实时视频:编码模式={} 分辨率={} 关键帧间隔={} 帧率={} 码率={} | 存储视频:编码模式={} 分辨率={} 关键帧间隔={} 帧率={} 码率={} | OSD=0x{:04X} 音频={}",
                                    val[0], val[1], val[2], val[3], u32::from_be_bytes([val[4],val[5],val[6],val[7]]),
                                    val[8], val[9], if param_len>10 {val[10]} else {0}, if param_len>11 {val[11]} else {0},
                                    if param_len>=16 { u32::from_be_bytes([val[12],val[13],val[14],val[15]]) } else {0},
                                    if param_len>=18 { u16::from_be_bytes([val[16],val[17]]) } else {0}, if param_len>18 {val[18]} else {0}),
                                0x0076 if param_len >= 1 => format!("音视频通道总数={} 原始={:02X?}", val[0], val),
                                0x0077 => format!("单独视频通道参数 原始={:02X?}", val),
                                _ => String::new(),
                            };
                            info!(
                                "[JT808-PARAMS] {} 参数[{}] id=0x{:04X} len={} val={:02X?} {}",
                                addr, i, param_id, param_len, val, decoded
                            );
                            idx += param_len;
                        }
                    }
                    let ack_body =
                        Jt808CommandBuilder::build_terminal_ack(frame.flow_no, frame.msg_id, 0);
                    crate::protocols::jt808::encode_jt808_response_frame(
                        &frame.phone_bcd,
                        frame.flow_no,
                        0x8001,
                        &ack_body,
                        frame.version,
                    )
                },
                0x0002 => {
                    // 心跳：0x0002 无鉴权码，直接回复 0x8001
                    let _ = session_manager
                        .device_heartbeat(&DeviceHeartbeat {
                            terminal_no: normalized_phone.clone(),
                            timestamp: chrono::Utc::now(),
                        })
                        .await;
                    // [IoT-CQRS] 心跳事件
                    if let Some(bus) = crate::domain::iot::bootstrap::try_event_bus() {
                        bus.publish(
                            crate::domain::iot::events::IotDomainEvent::TerminalHeartbeat {
                                phone: normalized_phone.clone(),
                                timestamp: chrono::Utc::now(),
                            },
                        );
                    }
                    let ack_body =
                        Jt808CommandBuilder::build_terminal_ack(frame.flow_no, frame.msg_id, 0);
                    crate::protocols::jt808::encode_jt808_response_frame(
                        &frame.phone_bcd,
                        frame.flow_no,
                        0x8001,
                        &ack_body,
                        frame.version,
                    )
                },
                0x0704 => {
                    trace!(
                        "[0x0704-TRACE] {} >>> 进入批量位置上报处理: phone={} body_len={} flow_no={} version={:?}",
                        addr, normalized_phone, frame.body.len(), frame.flow_no, frame.version
                    );
                    trace!(
                        "[0x0704-TRACE] {} body hex (前20字节): {:02X?}",
                        addr,
                        &frame.body[..std::cmp::min(20, frame.body.len())]
                    );
                    match crate::protocols::jt808::JT808Parser::parse_0x0704_batch_with_version(
                        &frame.body,
                        frame.version,
                    ) {
                        Ok(reports) => {
                            info!(
                                "[JT808] {} 0x0704 parsed {} location items",
                                addr,
                                reports.len()
                            );
                            trace!(
                                "[0x0704-TRACE] {} ✅ 批量解析完成: items={} 首条=lat{:.6} lon{:.6} 末条=lat{:.6} lon{:.6}",
                                addr, reports.len(),
                                reports.first().map(|r| r.latitude).unwrap_or(0.0),
                                reports.first().map(|r| r.longitude).unwrap_or(0.0),
                                reports.last().map(|r| r.latitude).unwrap_or(0.0),
                                reports.last().map(|r| r.longitude).unwrap_or(0.0)
                            );
                            for (idx, location) in reports.iter().enumerate() {
                                trace!(
                                    "[0x0704-TRACE] {} item[{}] lat={:.6} lon={:.6} speed={:.1} dir={:.1} alarm=0x{:08X} ts={}",
                                    addr, idx, location.latitude, location.longitude, location.speed,
                                    location.direction, location.alarm_flag, location.timestamp
                                );
                                // [IoT-CQRS] 0x0704 批量位置统一走 EventBus → BatchLocationReceived
                            }
                            info!(
                                "[0x0704-DB] {} ✅ 批量上报 {} 条全部派发到DB写入队列",
                                addr,
                                reports.len()
                            );
                            // [IoT-CQRS] 批量位置事件
                            if let Some(bus) = crate::domain::iot::bootstrap::try_event_bus() {
                                let locations: Vec<crate::domain::iot::models::GpsLocation> =
                                    reports
                                        .iter()
                                        .map(|r| crate::domain::iot::models::GpsLocation {
                                            latitude: r.latitude,
                                            longitude: r.longitude,
                                            speed: r.speed,
                                            direction: r.direction,
                                            altitude: r.altitude,
                                            alarm_flag: r.alarm_flag,
                                            status: r.status,
                                            timestamp: r.timestamp,
                                        })
                                        .collect();
                                bus.publish(crate::domain::iot::events::IotDomainEvent::BatchLocationReceived {
                                    phone: normalized_phone.clone(),
                                    locations,
                                });
                            }
                        },
                        Err(e) => {
                            warn!("[JT808] {} 0x0704 parse FAILED: {:?}", addr, e);
                            trace!(
                                "[0x0704-TRACE] {} ❌ 批量解析全部失败: err={:?} body_len={}",
                                addr,
                                e,
                                frame.body.len()
                            );
                        },
                    }
                    let ack_body =
                        Jt808CommandBuilder::build_terminal_ack(frame.flow_no, frame.msg_id, 0);
                    crate::protocols::jt808::encode_jt808_response_frame(
                        &frame.phone_bcd,
                        frame.flow_no,
                        0x8001,
                        &ack_body,
                        frame.version,
                    )
                },
                0x0200 | 0x0201 | 0x1201 => {
                    let msg_id_name = match frame.msg_id {
                        0x0200 => "位置信息汇报",
                        0x0201 => "批量位置汇报",
                        0x1201 => "驾驶员身份上报",
                        _ => "未知",
                    };
                    trace!(
                        "[0x0200-TRACE] {} >>> 进入 {} (0x{:04X}) 处理: phone={} body_len={} flow_no={} version={:?}",
                        addr, msg_id_name, frame.msg_id, normalized_phone, frame.body.len(), frame.flow_no, frame.version
                    );
                    trace!(
                        "[0x0200-TRACE] {} body hex (前28字节): {:02X?}",
                        addr,
                        &frame.body[..std::cmp::min(28, frame.body.len())]
                    );
                    match crate::protocols::jt808::JT808Parser::parse_body(
                        frame.msg_id,
                        &frame.body,
                    ) {
                        Ok(location) => {
                            trace!(
                                "[0x0200-TRACE] {} ✅ parse_body 成功: lat={:.6} lon={:.6} speed={:.1} dir={:.1} alt={:.1} alarm=0x{:08X} status=0x{:08X} ts={}",
                                addr, location.latitude, location.longitude, location.speed,
                                location.direction, location.altitude, location.alarm_flag, location.status, location.timestamp
                            );
                            info!(
                                "[JT808] {} Parsed location OK: lat={:.6}, lon={:.6}, speed={:.1}",
                                addr, location.latitude, location.longitude, location.speed
                            );
                            // [安全] 位置数据校验：坐标范围 + 速度范围
                            if let Err(e) = validation::validate_coordinates(
                                location.latitude,
                                location.longitude,
                            ) {
                                warn!("[JT808] {} 坐标校验失败: {}，丢弃位置", addr, e);
                            } else if let Err(e) = validation::validate_speed(location.speed) {
                                warn!("[JT808] {} 速度校验失败: {}，丢弃位置", addr, e);
                            } else {
                                // [IoT-CQRS] 单条位置事件统一走 EventBus → WriteSide
                                if let Some(bus) = crate::domain::iot::bootstrap::try_event_bus() {
                                    bus.publish(crate::domain::iot::events::IotDomainEvent::LocationReceived {
                                        phone: normalized_phone.clone(),
                                        location: crate::domain::iot::models::GpsLocation {
                                            latitude: location.latitude,
                                            longitude: location.longitude,
                                            speed: location.speed,
                                            direction: location.direction,
                                            altitude: location.altitude,
                                            alarm_flag: location.alarm_flag,
                                            status: location.status,
                                            timestamp: location.timestamp,
                                        },
                                    });
                                }
                            }
                        },
                        Err(e) => {
                            warn!(
                                "[JT808] {} parse_body FAILED for 0x{:04X}: {:?}",
                                addr, frame.msg_id, e
                            );
                            trace!(
                                "[0x0200-TRACE] {} ❌ parse_body 失败: err={:?} body_len={}",
                                addr,
                                e,
                                frame.body.len()
                            );
                        },
                    }
                    let ack_body =
                        Jt808CommandBuilder::build_terminal_ack(frame.flow_no, frame.msg_id, 0);
                    trace!(
                        "[0x0200-TRACE] {} 构建 0x8001 通用应答: ack_flow_no={} ack_msg_id=0x{:04X} result=0",
                        addr, frame.flow_no, frame.msg_id
                    );
                    encode_jt808_frame(&proto_phone, flow_no, 0x8001, &ack_body, frame.version)
                },
                0x0191 => {
                    let (resp_flow_no, resp_msg_id, result) = if frame.body.len() >= 5 {
                        let flow = u16::from_be_bytes([frame.body[0], frame.body[1]]);
                        let msg = u16::from_be_bytes([frame.body[2], frame.body[3]]);
                        let res = frame.body[4];
                        (flow, msg, res)
                    } else {
                        warn!(
                            "[JT1078-ACK] {} 0x0191 body too short ({}B), using defaults",
                            addr,
                            frame.body.len()
                        );
                        (0u16, 0u16, 1u8)
                    };
                    let result_desc = match result {
                        0 => "成功",
                        1 => "失败",
                        2 => "消息有误",
                        3 => "不支持",
                        _ => "未知",
                    };
                    info!(
                        "[JT1078-ACK] {} <<< 实时音视频传输应答: flow_no={} 被应答msg=0x{:04X} result={}({})",
                        addr, resp_flow_no, resp_msg_id, result, result_desc
                    );
                    // [关键修复] ACK 匹配使用去掉前导零的 terminal_no，与 register_pending 保持一致
                    let ack_terminal_no =
                        crate::protocols::jt808::version::strip_leading_zeros(&normalized_phone);
                    let retry_engine = CommandRetryEngine::global();
                    retry_engine
                        .ack_command(&ack_terminal_no, resp_msg_id, resp_flow_no, result)
                        .await;
                    let cmd_id = crate::protocols::jt808::command::Jt808CommandId::PlayVideo;
                    let ack_status = if result == 0 {
                        crate::protocols::jt808::command::CommandStatus::Acknowledged
                    } else {
                        crate::protocols::jt808::command::CommandStatus::Failed
                    };
                    cmd_queue
                        .update_command_status(&normalized_phone, cmd_id, ack_status, None)
                        .await;
                    let ack_payload = serde_json::json!({
                        "terminal_no": normalized_phone,
                        "resp_flow_no": resp_flow_no,
                        "resp_msg_id": format!("0x{:04X}", resp_msg_id),
                        "result": result,
                        "result_desc": result_desc,
                        "protocol": "JT1078",
                        "timestamp": chrono::Utc::now().to_rfc3339(),
                    });
                    broadcast_to_ws("jt1078_ack", &normalized_phone, ack_payload).await;
                    if result != 0 {
                        warn!("[JT1078-ACK] {} 终端拒绝视频推流! result={}({}), 请检查: ①终端是否支持JT1078 ②摄像头是否连接 ③0x9101参数是否正确",
                            addr, result, result_desc);
                    }
                    let ack_body =
                        Jt808CommandBuilder::build_terminal_ack(frame.flow_no, frame.msg_id, 0);
                    crate::protocols::jt808::encode_jt808_response_frame(
                        &frame.phone_bcd,
                        frame.flow_no,
                        0x8001,
                        &ack_body,
                        frame.version,
                    )
                },
                // === [P0修复] 补齐缺失的5个消息ID业务处理 ===
                0x0301 => {
                    // 事件报告: 解析事件ID和内容，推送WebSocket
                    info!(
                        "[JT808] {} 0x0301 事件报告: phone={} body_len={}",
                        addr,
                        frame.phone,
                        frame.body.len()
                    );
                    match crate::protocols::jt808::JT808Parser::parse_0x0301(&frame.body) {
                        Ok(event) => {
                            info!(
                                "[JT808] {} 0x0301 event_id={} content_len={}",
                                addr,
                                event.event_id,
                                event.event_content.len()
                            );
                            let ws_payload = serde_json::json!({
                                "terminal_no": normalized_phone,
                                "msg_id": "0x0301",
                                "msg_name": "事件报告",
                                "event_id": event.event_id,
                                "event_content_len": event.event_content.len(),
                                "timestamp": chrono::Utc::now().to_rfc3339(),
                            });
                            broadcast_to_ws("jt808_event", &normalized_phone, ws_payload).await;
                        },
                        Err(e) => warn!("[JT808] {} 0x0301 parse failed: {:?}", addr, e),
                    }
                    let ack_body =
                        Jt808CommandBuilder::build_terminal_ack(frame.flow_no, frame.msg_id, 0);
                    encode_jt808_frame(&proto_phone, flow_no, 0x8001, &ack_body, frame.version)
                },
                0x0302 => {
                    // 提问应答: 解析问题ID和答案，推送WebSocket
                    info!(
                        "[JT808] {} 0x0302 提问应答: phone={} body_len={}",
                        addr,
                        frame.phone,
                        frame.body.len()
                    );
                    match crate::protocols::jt808::JT808Parser::parse_0x0302(&frame.body) {
                        Ok(qa) => {
                            info!(
                                "[JT808] {} 0x0302 question_id={} answer_len={}",
                                addr,
                                qa.question_id,
                                qa.answer.len()
                            );
                            let ws_payload = serde_json::json!({
                                "terminal_no": normalized_phone,
                                "msg_id": "0x0302",
                                "msg_name": "提问应答",
                                "question_id": qa.question_id,
                                "answer_len": qa.answer.len(),
                                "timestamp": chrono::Utc::now().to_rfc3339(),
                            });
                            broadcast_to_ws("jt808_qa", &normalized_phone, ws_payload).await;
                        },
                        Err(e) => warn!("[JT808] {} 0x0302 parse failed: {:?}", addr, e),
                    }
                    let ack_body =
                        Jt808CommandBuilder::build_terminal_ack(frame.flow_no, frame.msg_id, 0);
                    encode_jt808_frame(&proto_phone, flow_no, 0x8001, &ack_body, frame.version)
                },
                0x0303 => {
                    // 信息点菜单: 终端上报菜单信息，记录日志并推送
                    info!(
                        "[JT808] {} 0x0303 信息点菜单: phone={} body_len={}",
                        addr,
                        frame.phone,
                        frame.body.len()
                    );
                    let ws_payload = serde_json::json!({
                        "terminal_no": normalized_phone,
                        "msg_id": "0x0303",
                        "msg_name": "信息点菜单",
                        "body_len": frame.body.len(),
                        "timestamp": chrono::Utc::now().to_rfc3339(),
                    });
                    broadcast_to_ws("jt808_menu", &normalized_phone, ws_payload).await;
                    let ack_body =
                        Jt808CommandBuilder::build_terminal_ack(frame.flow_no, frame.msg_id, 0);
                    encode_jt808_frame(&proto_phone, flow_no, 0x8001, &ack_body, frame.version)
                },
                0x0800 => {
                    // 多媒体事件: 解析多媒体事件信息，推送WebSocket
                    info!(
                        "[JT808] {} 0x0800 多媒体事件: phone={} body_len={}",
                        addr,
                        frame.phone,
                        frame.body.len()
                    );
                    match crate::protocols::jt808::JT808Parser::parse_media_event(&frame.body) {
                        Ok(media) => {
                            info!(
                                "[JT808] {} 0x0800 media_id={} type={} format={} channel={}",
                                addr,
                                media.media_id,
                                media.media_type,
                                media.format,
                                media.channel_id
                            );
                            let ws_payload = serde_json::json!({
                                "terminal_no": normalized_phone,
                                "msg_id": "0x0800",
                                "msg_name": "多媒体事件",
                                "media_id": media.media_id,
                                "media_type": media.media_type,
                                "format": media.format,
                                "event_id": media.event_id,
                                "channel_id": media.channel_id,
                                "timestamp": chrono::Utc::now().to_rfc3339(),
                            });
                            broadcast_to_ws("jt808_media", &normalized_phone, ws_payload).await;
                        },
                        Err(e) => warn!("[JT808] {} 0x0800 parse failed: {:?}", addr, e),
                    }
                    let ack_body =
                        Jt808CommandBuilder::build_terminal_ack(frame.flow_no, frame.msg_id, 0);
                    encode_jt808_frame(&proto_phone, flow_no, 0x8001, &ack_body, frame.version)
                },
                0x0900 => {
                    // 终端注销: 记录日志，更新在线状态，推送WebSocket
                    info!("[JT808] {} 0x0900 终端注销: phone={}", addr, frame.phone);
                    match crate::protocols::jt808::JT808Parser::parse_0x0900(&frame.body) {
                        Ok(dereg) => {
                            info!(
                                "[JT808] {} 0x0900 deregister_type={}",
                                addr, dereg.deregister_type
                            );
                        },
                        Err(e) => warn!("[JT808] {} 0x0900 parse failed: {:?}", addr, e),
                    }
                    // [IoT-CQRS] 终端注销 → 通过事件总线更新 online_status (消除直接 SQL 双写)
                    if let Some(bus) = crate::domain::iot::bootstrap::try_event_bus() {
                        bus.publish(
                            crate::domain::iot::events::IotDomainEvent::TerminalDisconnected {
                                phone: normalized_phone.clone(),
                                addr,
                                reason:
                                    crate::domain::iot::events::DisconnectReason::DeviceDeregister,
                            },
                        );
                    }
                    let ws_payload = serde_json::json!({
                        "terminal_no": normalized_phone,
                        "msg_id": "0x0900",
                        "msg_name": "终端注销",
                        "timestamp": chrono::Utc::now().to_rfc3339(),
                    });
                    broadcast_to_ws("jt808_deregister", &normalized_phone, ws_payload).await;
                    let ack_body =
                        Jt808CommandBuilder::build_terminal_ack(frame.flow_no, frame.msg_id, 0);
                    encode_jt808_frame(&proto_phone, flow_no, 0x8001, &ack_body, frame.version)
                },
                // === [JT1078] 0x1205 查询资源列表应答 ===
                // JT/T 1078-2016 §5.6.3: 终端回复资源列表，解析通道数并写入数据库
                0x1205 => {
                    info!(
                        "[JT1078] {} 0x1205 查询资源列表应答: phone={} body_len={}",
                        addr, frame.phone, frame.body.len()
                    );

                    // 0x1205 应答体结构:
                    // 应答标志(1) + 资源总数(2) + 资源项列表
                    // 每个资源项: 通道ID(1) + 资源类型(1) + 码流类型(1) + 存储器类型(1) + 文件大小(4) + 开始时间(6) + 结束时间(6) = 14字节
                    if frame.body.len() >= 3 {
                        let result_flag = frame.body[0];
                        let total_resources = u16::from_be_bytes([frame.body[1], frame.body[2]]);

                        info!(
                            "[JT1078] {} 0x1205 应答标志={} 资源总数={}",
                            addr, result_flag, total_resources
                        );

                        if result_flag == 0 && total_resources > 0 {
                            // 解析资源项，提取唯一通道号
                            let mut channels: std::collections::HashSet<u8> = std::collections::HashSet::new();
                            let mut offset = 3usize;
                            const ITEM_SIZE: usize = 14; // 每个资源项14字节

                            while offset + ITEM_SIZE <= frame.body.len() {
                                let channel_id = frame.body[offset];
                                channels.insert(channel_id);
                                offset += ITEM_SIZE;
                            }

                            let channel_count = channels.len() as i32;
                            let channel_list: Vec<String> = channels.iter().map(|c| c.to_string()).collect();
                            let enabled_channels = channel_list.join(",");

                            info!(
                                "[JT1078] {} 0x1205 解析到 {} 个通道: {:?}",
                                addr, channel_count, channels
                            );

                            // 写入数据库: vehicles.video_channel_count + vehicles.enabled_channels
                            let phone_for_db = normalized_phone.clone();
                            tokio::spawn(async move {
                                use crate::database::read_write_pool::get_read_write_pool;
                                let pool = get_read_write_pool().write_pool();
                                match sqlx::query(
                                    r#"UPDATE vehicles SET
                                       video_channel_count = $1,
                                       enabled_channels = $2,
                                       update_time = NOW()
                                       WHERE terminal_no = $3
                                       OR terminal_no_stripped = $3"#,
                                )
                                .bind(channel_count)
                                .bind(&enabled_channels)
                                .bind(&phone_for_db)
                                .execute(pool)
                                .await
                                {
                                    Ok(rows) => {
                                        if rows.rows_affected() > 0 {
                                            info!(
                                                "[JT1078] 终端 {} 通道数已写入数据库: count={}, channels={}",
                                                phone_for_db, channel_count, enabled_channels
                                            );
                                        } else {
                                            // 尝试通过 vehicle_terminals 表查找
                                            match sqlx::query(
                                                r#"UPDATE vehicles SET
                                                   video_channel_count = $1,
                                                   enabled_channels = $2,
                                                   update_time = NOW()
                                                   WHERE vehicle_id IN (
                                                       SELECT vehicle_id FROM vehicle_terminals
                                                       WHERE terminal_no = $3 OR terminal_no_stripped = $3
                                                   )"#,
                                            )
                                            .bind(channel_count)
                                            .bind(&enabled_channels)
                                            .bind(&phone_for_db)
                                            .execute(pool)
                                            .await
                                            {
                                                Ok(rows2) => {
                                                    info!(
                                                        "[JT1078] 终端 {} 通道数已写入数据库(通过vehicle_terminals): count={}, affected={}",
                                                        phone_for_db, channel_count, rows2.rows_affected()
                                                    );
                                                },
                                                Err(e) => {
                                                    warn!(
                                                        "[JT1078] 终端 {} 通道数写入数据库失败(通过vehicle_terminals): {}",
                                                        phone_for_db, e
                                                    );
                                                },
                                            }
                                        }
                                    },
                                    Err(e) => {
                                        warn!(
                                            "[JT1078] 终端 {} 通道数写入数据库失败: {}",
                                            phone_for_db, e
                                        );
                                    },
                                }
                            });
                        } else if result_flag != 0 {
                            warn!(
                                "[JT1078] {} 0x1205 查询资源列表失败: result_flag={}",
                                addr, result_flag
                            );
                        } else {
                            info!("[JT1078] {} 0x1205 资源总数为0，终端可能无录像资源", addr);
                        }
                    } else {
                        warn!(
                            "[JT1078] {} 0x1205 应答体过短: {}B",
                            addr,
                            frame.body.len()
                        );
                    }

                    // 推送 WebSocket 通知
                    let ws_payload = serde_json::json!({
                        "terminal_no": normalized_phone,
                        "msg_id": "0x1205",
                        "msg_name": "查询资源列表应答",
                        "body_len": frame.body.len(),
                        "timestamp": chrono::Utc::now().to_rfc3339(),
                    });
                    broadcast_to_ws("jt1078_resource_list", &normalized_phone, ws_payload).await;

                    let ack_body =
                        Jt808CommandBuilder::build_terminal_ack(frame.flow_no, frame.msg_id, 0);
                    encode_jt808_frame(&proto_phone, flow_no, 0x8001, &ack_body, frame.version)
                },
                // 其他消息类型：统一 ACK
                _ => {
                    debug!(
                        "[JT808] {} unhandled msg_id=0x{:04X} (body={}B), ACK only",
                        addr,
                        frame.msg_id,
                        frame.body.len()
                    );
                    let ack_body =
                        Jt808CommandBuilder::build_terminal_ack(frame.flow_no, frame.msg_id, 0);
                    encode_jt808_frame(&proto_phone, flow_no, 0x8001, &ack_body, frame.version)
                },
            };

            // 【FIX】响应编码失败不再静默吞掉，输出ERROR日志帮助诊断
            match response {
                Ok(resp_data) => match conn.send(&resp_data).await {
                    Ok(()) => info!(
                        "[JT808] {} <<< Response sent OK: {} bytes",
                        addr,
                        resp_data.len()
                    ),
                    Err(e) => warn!("[JT808] {} !!! Failed to send response: {:?}", addr, e),
                },
                Err(e) => {
                    error!("[JT808] {} !!! Response ENCODE FAILED: {:?} (msg_id=0x{:04X}, version={:?}, phone_bcd_len={})",
                        addr, e, frame.msg_id, frame.version, frame.phone_bcd.len());
                },
            }
        },
        Err(e) => {
            warn!("[JT808-DEBUG] {} parse_frame() FAILED: {:?}", addr, e);
            warn!(
                "[JT808-DEBUG] {} Frame length={}, first 20 bytes={:02x?}",
                addr,
                frame_bytes.len(),
                &frame_bytes[..std::cmp::min(20, frame_bytes.len())]
            );
        },
    }
}
