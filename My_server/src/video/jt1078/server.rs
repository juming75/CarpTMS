//! JT1078 视频流协议处理器
//! 从 finalize.rs 拆分 — Phase 1 协议处理器迁移
//!
//! ## 端口架构
//! - 9788 (主) + 9789 (备用): JT1078 专用视频端口 (TCP+UDP)
//! - 8988: GPS/BD 定位 + 指令通道；可选接受 JT1078 视频 (由 allow_video_on_8988 控制)
//!
//! 处理车载终端通过 TCP/UDP 协议推送的视频流：
//! - JT1078 视频流: 9788/9789 专用端口 (独立于 GPS 数据)
//! - 8988 视频复用: 向后兼容旧终端，可通过配置关闭以纯化 GPS 路径

use std::sync::Arc;
use tokio::io::AsyncReadExt;
use tracing::{debug, error, info, warn};

use crate::device_connection::DeviceConnectionManager;
use crate::protocols::jt808::version::strip_leading_zeros;
use crate::video::config::VideoConfig;
use crate::video::video_manager::VideoStreamManager;

use crate::gateway::websocket_manager::broadcast_to_ws;

/// JT1078 TCP视频流服务器
/// 处理车载终端通过TCP协议推送的视频流
///
/// P0修复：使用 std::net::TcpListener 创建IPv4 socket
/// socket2 crate 在某些Windows环境下触发 os error 10106（WSAEPROVIDERFAILEDINIT），
/// 使用标准库的 TcpListener 可以绕过此问题。
pub(crate) fn start_jt1078_tcp_server(port: u16) {
    use std::net::SocketAddr;

    info!(
        "Starting JT1078 TCP video stream server on 0.0.0.0:{}...",
        port
    );
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build();
        match rt {
            Ok(runtime) => runtime.block_on(async {
                let stream_manager = VideoStreamManager::global();
                let bind_addr: SocketAddr = format!("0.0.0.0:{}", port)
                    .parse()
                    .expect("valid socket address from port");

                // Use socket2 with SO_REUSEADDR to avoid Windows TIME_WAIT 10048 error
                let std_listener = match crate::utils::socket_helper::bind_tcp_listener(bind_addr) {
                    Ok(l) => l,
                    Err(e) => {
                        error!("JT1078-TCP: Failed to bind {}: {:?}", bind_addr, e);
                        return;
                    },
                };

                let listener = match crate::utils::socket_helper::std_to_tokio_tcp(std_listener) {
                    Ok(l) => l,
                    Err(e) => {
                        error!("JT1078-TCP: from_std failed: {:?}", e);
                        return;
                    },
                };

                info!("✅ JT1078 TCP server bound on {}", bind_addr);
                crate::routes::port_status::mark_port_bound(port);

                loop {
                    match listener.accept().await {
                        Ok((socket, addr)) => {
                            info!("[JT1078-TCP] New connection from {}", addr);

                            let stream_manager_clone = Arc::clone(&stream_manager);
                            tokio::spawn(async move {
                                if let Err(e) = handle_jt1078_tcp_connection(
                                    socket,
                                    addr,
                                    stream_manager_clone,
                                    port,
                                )
                                .await
                                {
                                    warn!("[JT1078-TCP] Connection error from {}: {:?}", addr, e);
                                }
                            });
                        },
                        Err(e) => {
                            warn!("[JT1078-TCP] Accept error: {}", e);
                        },
                    }
                }
            }),
            Err(e) => error!("Failed to build tokio runtime for JT1078-TCP: {:?}", e),
        }
    });
}

/// 处理单个JT1078 TCP连接
pub(crate) async fn handle_jt1078_tcp_connection(
    mut socket: tokio::net::TcpStream,
    addr: std::net::SocketAddr,
    stream_manager: Arc<VideoStreamManager>,
    port: u16,
) -> Result<(), std::io::Error> {
    use tokio::io::AsyncWriteExt;
    let mut buf = vec![0u8; 65536];
    let mut frame_buffer = Vec::new();
    let mut read_count: u64 = 0;
    let read_timeout = std::time::Duration::from_secs(300); // 5分钟无数据则关闭

    loop {
        let n = match tokio::time::timeout(read_timeout, socket.read(&mut buf)).await {
            Ok(Ok(n)) => n,
            Ok(Err(e)) => {
                warn!("[JT1078-TCP] {} read error: {:?}", addr, e);
                let _ = socket.shutdown().await;
                return Err(e);
            },
            Err(_elapsed) => {
                warn!(
                    "[JT1078-TCP] {} read timeout ({}s), closing connection",
                    addr,
                    read_timeout.as_secs()
                );
                let _ = socket.shutdown().await;
                return Ok(());
            },
        };
        if n == 0 {
            info!(
                "[JT1078-TCP] Connection closed by {} (total reads={}, buffer={}B)",
                addr,
                read_count,
                frame_buffer.len()
            );
            // 显式关闭写半部，防止 CLOSE_WAIT
            let _ = socket.shutdown().await;
            return Ok(());
        }
        read_count += 1;

        // 📝 调试日志：记录每次收到的原始数据前32字节
        let preview_len = std::cmp::min(n, 32);
        let hex_preview: String = buf[..preview_len]
            .iter()
            .map(|b| format!("{:02X}", b))
            .collect::<Vec<_>>()
            .join(" ");
        debug!(
            "[JT1078-TCP] {} read #{}: {} bytes (first {}: {})",
            addr, read_count, n, preview_len, hex_preview
        );

        frame_buffer.extend_from_slice(&buf[..n]);

        // 📝 调试日志：记录缓冲区状态
        let buf_preview_len = std::cmp::min(frame_buffer.len(), 32);
        let buf_hex: String = frame_buffer[..buf_preview_len]
            .iter()
            .map(|b| format!("{:02X}", b))
            .collect::<Vec<_>>()
            .join(" ");
        debug!(
            "[JT1078-TCP] {} buffer now {}B (head: {})",
            addr,
            frame_buffer.len(),
            buf_hex
        );

        // 处理缓冲区中的帧
        let mut processed_any = false;
        loop {
            if frame_buffer.is_empty() {
                break;
            }

            // 检查是否为 JT1078 帧起始标识符 "01cd" (0x30 0x31 0x63 0x64)
            let is_jt1078_start = frame_buffer.len() >= 4
                && frame_buffer[0] == 0x30
                && frame_buffer[1] == 0x31
                && frame_buffer[2] == 0x63
                && frame_buffer[3] == 0x64;

            if !is_jt1078_start {
                // 非 JT1078 起始符：扫描下一个 0x30 或直接丢弃
                // 📝 警告日志：记录被丢弃的非 JT1078 数据
                let first_byte = frame_buffer[0];
                warn!(
                    "[JT1078-TCP] {} non-JT1078 byte 0x{:02X} at buffer head, dropping (buffer={}B)",
                    addr, first_byte, frame_buffer.len()
                );

                // 查找下一个 0x30 字节作为潜在起始
                if let Some(pos) = frame_buffer.iter().position(|&b| b == 0x30) {
                    if pos > 0 {
                        warn!(
                            "[JT1078-TCP] {} skipping {} bytes to next 0x30 candidate",
                            addr, pos
                        );
                        frame_buffer.drain(..pos);
                    } else {
                        // 第一个就是 0x30，但前4字节不是 01cd，丢弃 1 字节
                        frame_buffer.remove(0);
                    }
                } else {
                    // 没有 0x30，清空整个缓冲区
                    warn!(
                        "[JT1078-TCP] {} no 0x30 in buffer, clearing {}B",
                        addr,
                        frame_buffer.len()
                    );
                    frame_buffer.clear();
                    break;
                }
                continue;
            }

            // 已确认是 JT1078 帧起始
            // 使用启发式特征识别动态判断帧头格式（20B/18B/17B）
            if frame_buffer.len() < 17 {
                // 数据不足以解析最小帧头(17B)，等待更多
                info!(
                    "[JT1078-TCP] {} partial header: {}B/17B, waiting more",
                    addr,
                    frame_buffer.len()
                );
                break;
            }

            // 统一帧头解析入口：国标 30B/26B/18B 严格解析优先，
            // 国标无法解析时才回退到指定厂商的变体启发式（20B/18B/17B）
            let wire = match crate::protocols::jt1078::parse_wire_header(&frame_buffer) {
                Some(w) => w,
                None => {
                    warn!(
                        "[JT1078-TCP] {} 无法解析帧头 (buffer={}B)，丢弃4字节重试",
                        addr,
                        frame_buffer.len()
                    );
                    frame_buffer.drain(..4);
                    continue;
                },
            };

            let header_length = wire.header_length;
            let body_length = wire.body_length;
            let total_length = header_length + body_length;
            let is_fragmented = wire.is_start || wire.is_end;
            let variant_name = match wire.variant {
                crate::protocols::jt1078::Jt1078HeaderVariant::Standard => "STD",
                crate::protocols::jt1078::Jt1078HeaderVariant::Vendor => "VENDOR",
            };

            info!(
                "[JT1078-TCP] {} variant={} body_len={} total={} frag={} hdr_len={}",
                addr, variant_name, body_length, total_length, is_fragmented, header_length
            );

            // 🔍 诊断：body_len=0 但缓冲区有大量数据 → 可能帧格式不对
            if body_length == 0 && frame_buffer.len() > 100 {
                warn!(
                    "[JT1078-TCP] {} ⚠️ DIAGNOSTIC: body_len=0 但 buffer={}B，疑似帧格式不匹配！",
                    addr,
                    frame_buffer.len()
                );
                // 打印前64字节hex dump帮助诊断
                let dump_len = std::cmp::min(frame_buffer.len(), 64);
                let hex_dump: String = frame_buffer[..dump_len]
                    .iter()
                    .enumerate()
                    .map(|(i, b)| {
                        format!("{:02X}{}", b, if (i + 1) % 16 == 0 { "\n" } else { " " })
                    })
                    .collect();
                warn!(
                    "[JT1078-TCP] {} 📊 前{}字节 hex dump:\n{}",
                    addr, dump_len, hex_dump
                );
                // 尝试多种偏移量找合理的body_len
                for offset in [6, 7, 8, 10, 12, 14, 16, 20, 24, 28, 30].iter() {
                    if frame_buffer.len() >= offset + 2 {
                        let val =
                            u16::from_be_bytes([frame_buffer[*offset], frame_buffer[*offset + 1]]);
                        let body_len_candidate = (val & 0x1FFF) as usize;
                        if body_len_candidate > 0 && body_len_candidate < 10000 {
                            warn!(
                                "[JT1078-TCP] {} 🔍 候选: offset={} val=0x{:04X} body_len_candidate={} (合理范围)",
                                addr, offset, val, body_len_candidate
                            );
                        }
                    }
                }
            }

            // 安全性：超大帧丢弃
            if total_length > 5 * 1024 * 1024 {
                warn!(
                    "[JT1078-TCP] {} frame too large: {} bytes, dropping header",
                    addr, total_length
                );
                frame_buffer.drain(..4);
                continue;
            }

            // 🔍 关键修复：当body_len=0但缓冲区有大量数据时，跳过当前帧头寻找下一个有效帧
            // 这处理终端使用非标准帧头格式或帧属性位置偏移的情况
            if body_length == 0 && frame_buffer.len() > 100 {
                warn!(
                    "[JT1078-TCP] {} 🚨 body_len=0 但 buffer={}B，跳过当前帧头(4B)寻找下一帧",
                    addr,
                    frame_buffer.len()
                );
                frame_buffer.drain(..4);
                continue;
            }

            if frame_buffer.len() < total_length {
                // 数据不完整，等待更多
                info!(
                    "[JT1078-TCP] {} partial frame: {}B/{}B, waiting more",
                    addr,
                    frame_buffer.len(),
                    total_length
                );
                break;
            }

            // 完整帧提取
            let frame_data = frame_buffer[..total_length].to_vec();
            frame_buffer.drain(..total_length);
            processed_any = true;

            // 📝 调试日志：记录完整帧信息
            let frame_head_hex: String = frame_data[..std::cmp::min(frame_data.len(), 24)]
                .iter()
                .map(|b| format!("{:02X}", b))
                .collect::<Vec<_>>()
                .join(" ");
            info!(
                "[JT1078-TCP] {} ✓ extracted frame: {}B (body={}) head={}",
                addr,
                frame_data.len(),
                body_length,
                frame_head_hex
            );

            // 设备ID解析（使用统一的多层匹配策略）
            let raw_terminal_no = match resolve_jt1078_terminal_no(&frame_data, addr) {
                Some(no) => no,
                None => {
                    warn!("[JT1078-TCP] {} ❌ 无法解析设备ID，跳过帧", addr);
                    continue;
                },
            };

            info!(
                "[JT1078-TCP] {} resolved terminal_no={}",
                addr, raw_terminal_no
            );

            match stream_manager
                .handle_jt1078_frame(&frame_data, &raw_terminal_no)
                .await
            {
                Ok(()) => {
                    info!(
                        "[JT1078-TCP] {} ✓ handle_jt1078_frame success ({}B)",
                        addr,
                        frame_data.len()
                    );

                    // [IoT-CQRS] 发布视频帧事件
                    if let Some(bus) = crate::domain::iot::bootstrap::try_event_bus() {
                        let source = if port == 9788 {
                            crate::domain::iot::events::FrameSource::Tcp9788
                        } else {
                            crate::domain::iot::events::FrameSource::Tcp9789
                        };
                        bus.publish(
                            crate::domain::iot::events::IotDomainEvent::VideoFrameReceived {
                                phone: raw_terminal_no.clone(),
                                channel: wire.logic_channel,
                                frame_size: frame_data.len(),
                                source,
                            },
                        );
                    }
                },
                Err(e) => warn!("[JT1078-TCP] {} handle error: {:?}", addr, e),
            }

            let channel_id = wire.logic_channel;
            let terminal_no_str = raw_terminal_no.clone();
            let ws_payload = serde_json::json!({
                "terminal_no": raw_terminal_no,
                "channel_id": channel_id,
                "frame_size": frame_data.len(),
                "protocol": "JT1078",
                "port": port,
                "transport": "TCP"
            });
            broadcast_to_ws("video_frame", &terminal_no_str, ws_payload).await;
        }

        if processed_any {
            info!(
                "[JT1078-TCP] {} processed frames this read, buffer remaining={}B",
                addr,
                frame_buffer.len()
            );
        }
    }
}

/// 从JT1078帧中解析设备ID — 多层匹配策略确保视频流正确关联到设备
///
/// 解析策略（优先级从高到低）：
/// 1. DCM IP映射（最高优先级，JT808注册时建立的IP→phone映射）
/// 2. DCM SIM映射（终端注册时建立的SIM→phone映射，支持UDP视频流独立到达）
/// 3. 帧头SIM卡号（直接从JT1078帧头提取，作为最后的后备）
///
/// 交叉验证：若帧头SIM卡号与DCM映射不一致，优先使用DCM映射，记录警告日志
pub(crate) fn resolve_jt1078_terminal_no(buf: &[u8], addr: std::net::SocketAddr) -> Option<String> {
    let ip_str = addr.ip().to_string();
    let dcm = DeviceConnectionManager::global();

    let is_jt1078 =
        buf.len() >= 4 && buf[0] == 0x30 && buf[1] == 0x31 && buf[2] == 0x63 && buf[3] == 0x64;

    let sim_card_no = if is_jt1078 && buf.len() >= 14 {
        let sim = crate::protocols::jt1078::bcd_to_string(&buf[8..14]);
        if sim.chars().all(|c| c.is_ascii_digit()) && !sim.is_empty() {
            Some(sim)
        } else {
            None
        }
    } else {
        None
    };

    let dcm_phone_by_ip = dcm.get_phone_by_ip(&ip_str);

    let dcm_phone_by_sim = if let Some(ref sim) = sim_card_no {
        // 尝试完整SIM匹配，再尝试去前导零后的SIM匹配
        dcm.get_phone_by_sim(sim).or_else(|| {
            let stripped = strip_leading_zeros(sim);
            if stripped != *sim {
                dcm.get_phone_by_sim(&stripped)
            } else {
                None
            }
        })
    } else {
        None
    };

    if let Some(dcm_ip) = dcm_phone_by_ip {
        let dcm_stripped = strip_leading_zeros(&dcm_ip);
        if let Some(ref sim) = sim_card_no {
            let sim_stripped = strip_leading_zeros(sim);
            if sim_stripped != dcm_stripped {
                warn!(
                    "[JT1078-DEV] SIM卡号({})与DCM IP映射手机号({})不一致，优先使用DCM IP映射",
                    sim, dcm_ip
                );
            }
        }
        return Some(dcm_stripped);
    }

    if let Some(dcm_sim) = dcm_phone_by_sim {
        let dcm_stripped = strip_leading_zeros(&dcm_sim);
        info!(
            "[JT1078-DEV] 通过SIM映射找到设备ID: SIM({}) → phone({})",
            sim_card_no
                .as_ref()
                .map(|s| s.as_str())
                .unwrap_or("unknown"),
            dcm_sim
        );
        return Some(dcm_stripped);
    }

    // 尝试SIM前缀匹配（处理17B格式帧SIM卡号不完整的情况）
    if let Some(ref sim) = sim_card_no {
        if let Some(prefix_match) = dcm.get_phone_by_sim_prefix(sim) {
            let dcm_stripped = strip_leading_zeros(&prefix_match);
            info!(
                "[JT1078-DEV] ✅ SIM前缀匹配成功: SIM({}) → phone({})",
                sim, prefix_match
            );
            return Some(dcm_stripped);
        }
    }

    if let Some(ref sim) = sim_card_no {
        let sim_stripped = strip_leading_zeros(sim);
        info!(
            "[JT1078-DEV] 使用帧头SIM卡号作为设备ID: {} (IP={})",
            sim_stripped, ip_str
        );
        return Some(sim_stripped);
    }

    warn!("[JT1078-DEV] 无法解析设备ID，IP={}，JT1078帧丢弃", ip_str);
    None
}

/// 检查 8988 端口是否允许接受视频帧（与 jt808.rs 一致）
fn is_jt1078_video_allowed_on_gps_port() -> bool {
    static ALLOWED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ALLOWED.get_or_init(|| {
        std::env::var("JT1078_ALLOW_VIDEO_ON_8988")
            .map(|v| v.parse::<bool>().unwrap_or(true))
            .unwrap_or(true)
    })
}

/// JT1078 视频流服务器 (端口 9788/9789 TCP + UDP)
/// JT/T 1078 协议的视频流接收与转发服务，接收车载终端视频数据
/// 8988端口由jt808.rs统一处理TCP协议分流（JT808/JT1078自动识别）
/// 9788/9789端口为JT1078专用端口（TCP+UDP双协议支持）
pub(crate) fn start_jt1078_video_server() {
    let video_config = VideoConfig::from_env();
    let config = video_config.jt1078;

    // === [P0 醒目提示] JT1078 视频服务启动状态 ===
    if !config.enabled {
        tracing::warn!("╔══════════════════════════════════════════════════════════════╗");
        tracing::warn!("║ ⚠️  JT1078 独立视频服务已禁用（JT1078_ENABLED=false）           ║");
        tracing::warn!("║ 视频流只能走 8988 TCP 复用路径（终端必须支持 TCP 复用）         ║");
        tracing::warn!("║ 启用方法: 编辑 .env 设置 JT1078_ENABLED=true 并重启服务        ║");
        tracing::warn!("╚══════════════════════════════════════════════════════════════╝");
        return;
    }

    let main_port = config.listen_port; // 9788端口（终端 TCP/UDP 推流目标）
    tracing::info!("╔══════════════════════════════════════════════════════════════╗");
    tracing::info!("║ 🎥 JT1078 独立视频服务启动中                                   ║");
    tracing::info!(
        "║ 主端口: {} (TCP+UDP) | 备用: 9789 (TCP)                     ║",
        main_port
    );
    tracing::info!(
        "║ 0x9101 报文: SERVER_HOST={:?}                                 ║",
        std::env::var("SERVER_HOST").unwrap_or_else(|_| "未设置".to_string())
    );
    tracing::info!(
        "║ 传输策略: {:?}                                              ║",
        std::env::var("JT1078_TRANSPORT_STRATEGY").unwrap_or_else(|_| "auto_fallback".to_string())
    );
    tracing::info!(
        "║ 8988视频复用: {}                                              ║",
        if is_jt1078_video_allowed_on_gps_port() {
            "允许 (兼容旧终端)"
        } else {
            "拒绝 (GPS专用)"
        }
    );
    tracing::info!("╚══════════════════════════════════════════════════════════════╝");

    // 启动 TCP 监听
    start_jt1078_tcp_server(main_port);
    start_jt1078_tcp_server(9789);

    tracing::info!(
        "✅ [JT1078] TCP 监听已就绪: 0.0.0.0:{} (华宝终端推流目标)",
        main_port
    );
    crate::routes::port_status::mark_port_bound(main_port);
    crate::routes::port_status::mark_port_bound(9789);

    let start_udp_server = move |port: u16, port_name: String| {
        std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build();
            match rt {
                Ok(runtime) => runtime.block_on(async {
                    let stream_manager = VideoStreamManager::global();
                    let buffer_size = 65543; // JT1078 max 65535 + 8B UDP header

                    let bind_addr: std::net::SocketAddr = format!("0.0.0.0:{}", port).parse().expect("valid socket address from port");
                    let std_socket = match crate::utils::socket_helper::bind_udp_socket(bind_addr) {
                        Ok(s) => s,
                        Err(e) => {
                            error!("JT1078-{}: bind() failed: {:?}", port, e);
                            return;
                        }
                    };
                    match crate::utils::socket_helper::std_to_tokio_udp(std_socket) {
                        Ok(socket) => {
                            crate::routes::port_status::mark_port_bound(port);
                            info!("JT1078 UDP bound on 0.0.0.0:{} [{}]", port, port_name);

                            let mut buf = vec![0u8; buffer_size];
                            loop {
                                match socket.recv_from(&mut buf).await {
                                    Ok((len, addr)) => {
                                        info!("[JT1078-{}] {} received {} bytes (first: 0x{:02X}{:02X}{:02X}{:02X})", port, addr, len,
                                            if len > 0 { buf[0] } else { 0 },
                                            if len > 1 { buf[1] } else { 0 },
                                            if len > 2 { buf[2] } else { 0 },
                                            if len > 3 { buf[3] } else { 0 });
                                        crate::routes::port_status::record_packet_rx(port);

                                        let raw_terminal_no = match resolve_jt1078_terminal_no(&buf[..len], addr) {
                                            Some(id) => id,
                                            None => continue,
                                        };

                                        let stream_id_device = if raw_terminal_no.chars().all(|c| c.is_ascii_digit()) {
                                            strip_leading_zeros(&raw_terminal_no)
                                        } else {
                                            raw_terminal_no
                                        };

                                        let reassembler = crate::video::udp_reassembly::UdpReassembly::global();
                                        let reassembled = if buf.len() >= 14 {
                                            // [国标合规] 统一帧头解析：国标 30B 优先，厂商变体回退
                                            let (stream_key, is_start, is_end) =
                                                match crate::protocols::jt1078::parse_wire_header(&buf[..len]) {
                                                    Some(w) => (w.stream_key(), w.is_start, w.is_end),
                                                    None => {
                                                        let channel = buf[5];
                                                        let sim_bytes = &buf[8..14];
                                                        let sim = crate::protocols::jt1078::bcd_to_string(sim_bytes);
                                                        (
                                                            format!("{}_{}", sim, channel),
                                                            buf.len() >= 8 && (buf[7] >> 4) & 0x01 == 1,
                                                            buf.len() >= 8 && (buf[7] >> 3) & 0x01 == 1,
                                                        )
                                                    },
                                                };
                                            reassembler.process_datagram(&stream_key, &buf[..len], is_start, is_end, 0).await
                                        } else {
                                            None
                                        };

                                        if let Some(frame) = reassembled {
                                            match stream_manager.handle_jt1078_frame(&frame, &stream_id_device).await {
                                                Ok(()) => {}
                                                Err(e) => warn!("[JT1078-{}] {} handle error (reassembled): {:?}", port, addr, e),
                                            }
                                        } else {
                                            match stream_manager.handle_jt1078_frame(&buf[..len], &stream_id_device).await {
                                                Ok(()) => {}
                                                Err(e) => warn!("[JT1078-{}] {} handle error: {:?}", port, addr, e),
                                            }
                                        }

                                        let channel_id = if len >= 6 { buf[5] } else { 0 };
                                        let ws_payload = serde_json::json!({
                                            "terminal_no": stream_id_device,
                                            "channel_id": channel_id,
                                            "frame_size": len,
                                            "protocol": "JT1078",
                                            "port": port
                                        });
                                        broadcast_to_ws("video_frame", &stream_id_device, ws_payload).await;
                                    }
                                    Err(e) => {
                                        warn!("[JT1078-{}] recv error: {}", port, e);
                                    }
                                }
                            }
                        }
                        Err(e) => error!("Failed to bind JT1078 UDP port {}: {:?}", port, e),
                    }
                }),
                Err(e) => error!("Failed to build tokio runtime for JT1078-{}: {:?}", port, e),
            }
        });
    };

    // ✅ 8988端口由JT808网关(jt808.rs)统一管理:
    //    - TCP 8988: 协议自动分流(JT808 0x7E / JT1078 0x30316364)
    //    - UDP 8988: JT1078视频帧接收
    //    不再在此处重复绑定UDP 8988,避免数据混乱
    info!(
        "Starting JT1078 video stream server on 0.0.0.0:{} (UDP) — 8988 UDP由JT808网关统一处理",
        main_port
    );
    start_udp_server(main_port, "main port".to_string());
}
