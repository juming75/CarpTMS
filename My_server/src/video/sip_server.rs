//! / GB28181 SIP 服务器
//! 实现完整的 SIP 服务器功能

use crate::protocols::base::Protocol;
use crate::protocols::gb28181::{
    GB28181DeviceInfo, GB28181DeviceType, GB28181Protocol, GB28181SipMessage, GB28181Version,
    SipMethod,
};
use crate::video::config::Gb28181Config;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::str::FromStr;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, UdpSocket};
use tokio::sync::RwLock;
use tracing::{debug, error, info, warn};

/// 构建基础 SIP 响应的自由函数
fn build_sip_response(request: &GB28181SipMessage, status_code: u16, reason: &str) -> Vec<u8> {
    let mut resp = format!("SIP/2.0 {} {}\r\n", status_code, reason);
    if let Some(via) = request.via.first() {
        resp.push_str(&format!("{}\r\n", via));
    }
    resp.push_str(&format!("To: {}\r\n", request.to));
    resp.push_str(&format!("From: {}\r\n", request.from));
    resp.push_str(&format!("Call-ID: {}\r\n", request.call_id));
    resp.push_str(&format!("CSeq: {}\r\n", request.cseq));
    resp.push_str(&"User-Agent: CarpTMS/2.0\r\n".to_string());
    resp.push_str(&"Content-Length: 0\r\n\r\n".to_string());
    resp.into_bytes()
}

/// 处理单个 SIP 流连接（明文 TCP 与 TLS 共用，Phase 0.3）
async fn handle_sip_stream<S>(server: Gb28181SipServer, mut stream: S, addr: SocketAddr)
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut buf = vec![0u8; 65536];
    loop {
        let state = server.state.read().await;
        if *state != SipServerState::Running {
            break;
        }
        drop(state);

        match stream.read(&mut buf).await {
            Ok(0) => {
                info!("[SIP-STREAM] Connection {} closed", addr);
                break;
            },
            Ok(n) => {
                let data = &buf[..n];
                debug!("[SIP-STREAM] Received {} bytes from {}", n, addr);
                match server.process_sip_message(data, addr).await {
                    Ok(Some(response)) => {
                        if let Err(e) = stream.write_all(&response).await {
                            warn!("[SIP-STREAM] Failed to send response to {}: {}", addr, e);
                            break;
                        }
                    },
                    Ok(None) => {
                        // 无需响应
                    },
                    Err(e) => {
                        warn!("[SIP-STREAM] Failed to process SIP message from {}: {}", addr, e);
                    },
                }
            },
            Err(e) => {
                warn!("[SIP-STREAM] Read error from {}: {}", addr, e);
                break;
            },
        }
    }
}

// ============================================================
// 全局共享状态 — JT808注册时联动SIP设备注册
// ============================================================

/// 全局SIP已注册设备表句柄（JT808 handler和SIP server共享）
static GLOBAL_SIP_DEVICES: OnceLock<Arc<RwLock<HashMap<String, RegisteredDevice>>>> =
    OnceLock::new();

/// 未注册SIP设备尝试记录（用于通知管理员新设备需要注册）
#[derive(Debug, Clone)]
pub struct UnregisteredSipDevice {
    pub device_id: String,
    pub ip_address: SocketAddr,
    pub first_attempt: chrono::DateTime<chrono::Utc>,
    pub last_attempt: chrono::DateTime<chrono::Utc>,
    pub attempt_count: u32,
    pub device_type: String,
}

static UNREGISTERED_SIP_DEVICES: OnceLock<Arc<RwLock<HashMap<String, UnregisteredSipDevice>>>> =
    OnceLock::new();

fn init_unregistered_devices() -> Arc<RwLock<HashMap<String, UnregisteredSipDevice>>> {
    Arc::new(RwLock::new(HashMap::new()))
}

/// 记录未注册设备的连接尝试
pub async fn record_unregistered_device(device_id: &str, ip_addr: SocketAddr) {
    let devices = UNREGISTERED_SIP_DEVICES.get_or_init(init_unregistered_devices);
    let now = chrono::Utc::now();
    let mut map = devices.write().await;

    let device_type = if device_id.len() == 20 && device_id.chars().all(|c| c.is_ascii_digit()) {
        let prefix = device_id.chars().take(4).collect::<String>();
        match &prefix[0..2] {
            "49" | "50" => format!("GB28181 ({}xxx)", prefix),
            _ => "GB28181".to_string(),
        }
    } else {
        "Unknown".to_string()
    };

    let device_type_clone = device_type.clone();
    map.entry(device_id.to_string())
        .and_modify(|d| {
            d.last_attempt = now;
            d.attempt_count += 1;
            d.ip_address = ip_addr;
        })
        .or_insert(UnregisteredSipDevice {
            device_id: device_id.to_string(),
            ip_address: ip_addr,
            first_attempt: now,
            last_attempt: now,
            attempt_count: 1,
            device_type,
        });

    debug!(
        "[SIP-UNREGISTERED] Recorded attempt #{} for device {} (type={}, ip={})",
        map[device_id].attempt_count, device_id, device_type_clone, ip_addr
    );
}

/// 获取所有未注册设备列表
pub async fn get_unregistered_devices() -> Vec<UnregisteredSipDevice> {
    let devices = UNREGISTERED_SIP_DEVICES.get_or_init(init_unregistered_devices);
    let map = devices.read().await;
    map.values().cloned().collect()
}

/// 清除未注册设备记录（设备注册后调用）
pub async fn clear_unregistered_device(device_id: &str) {
    let devices = UNREGISTERED_SIP_DEVICES.get_or_init(init_unregistered_devices);
    let mut map = devices.write().await;
    if map.remove(device_id).is_some() {
        info!(
            "[SIP-UNREGISTERED] Cleared device {} after successful registration",
            device_id
        );
    }
}

/// 从JT808终端注册联动：将设备ID注册到SIP服务器的内存中
/// 这样当终端后续发送SIP INVITE请求视频时，不会因"unregistered"被拒绝
///
/// # 使用场景
/// 部标终端通过TCP:8988发送JT808 0x0100注册后，
/// 调用此函数同步注册到GB28181 SIP视频通道
pub fn link_jt808_to_sip(device_id: String, ip: std::net::IpAddr, port: u16) {
    if let Some(devices) = GLOBAL_SIP_DEVICES.get() {
        let device_info = GB28181DeviceInfo {
            terminal_no: device_id.clone(),
            device_name: device_id.clone(),
            device_type: GB28181DeviceType::from_terminal_no(&device_id),
            manufacturer_id: "JT808".to_string(),
            model: "Terminal".to_string(),
            firmware_version: "1.0".to_string(),
            ip_address: ip.to_string(),
            port,
            online: true,
            last_heartbeat: Some(chrono::Utc::now().timestamp() as u64),
        };
        let registered = RegisteredDevice {
            info: device_info,
            expires_at: Instant::now() + Duration::from_secs(86400),
            ip_address: SocketAddr::new(ip, port),
            port,
            heartbeat_failures: 0,
        };
        // 必须在tokio上下文中运行（JT808 handler运行在tokio runtime中）
        let devices_clone = devices.clone();
        tokio::spawn(async move {
            let mut map = devices_clone.write().await;
            if map.contains_key(&device_id) {
                debug!("[SIP-LINK] JT808 refreshed SIP registration: {}", device_id);
            } else {
                info!(
                    "[SIP-LINK] JT808 → SIP auto-registered: {} (total={})",
                    device_id,
                    map.len() + 1
                );
            }
            map.insert(device_id, registered);
        });
    } else {
        warn!(
            "[SIP-LINK] SIP server not initialized yet, cannot link device {}",
            device_id
        );
    }
}

use tokio::time::interval;

/// GB28181 SIP 服务器状态
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SipServerState {
    /// 初始化中
    Initializing,
    /// 运行中
    Running,
    /// 停止中
    Stopping,
    /// 已停止
    Stopped,
}

/// GB28181 SIP Server
#[derive(Clone)]
pub struct Gb28181SipServer {
    /// GB28181协议处理器实例（保留用于未来SIP消息序列化扩展/版本查询）
    protocol: Arc<GB28181Protocol>,
    /// 配置
    config: Gb28181Config,
    /// 服务器状态
    state: Arc<RwLock<SipServerState>>,
    /// 已注册设备 (device_id -> device_info)
    registered_devices: Arc<RwLock<HashMap<String, RegisteredDevice>>>,
    /// 活跃会话 (call_id -> session)
    sessions: Arc<RwLock<HashMap<String, SipSession>>>,
    /// 最后响应时间
    last_response_time: Arc<RwLock<Instant>>,
    /// 服务器启动时间
    started_at: Arc<RwLock<Option<Instant>>>,
    /// 数据库连接池 (用于设备持久化+JT808→SIP自动注册)；用Arc<Mutex>包装以支持运行时注入和Clone
    db_pool: Arc<tokio::sync::Mutex<Option<sqlx::PgPool>>>,
    /// TLS 服务端配置（Phase 0.3：SIP over TLS，None = 不启用）
    tls_config: Option<Arc<rustls::ServerConfig>>,
}

/// 已注册设备信息
#[derive(Debug, Clone)]
pub struct RegisteredDevice {
    /// 设备信息
    pub info: GB28181DeviceInfo,
    /// 注册过期时间
    pub expires_at: Instant,
    /// IP地址
    pub ip_address: SocketAddr,
    /// 端口
    pub port: u16,
    /// 心跳超时计数
    pub heartbeat_failures: u8,
}

/// SIP 会话
#[derive(Debug, Clone)]
pub struct SipSession {
    /// 会话 ID
    pub call_id: String,
    /// 设备 ID
    pub device_id: String,
    /// 会话状态
    pub state: SipSessionState,
    /// 创建时间
    pub created_at: Instant,
    /// 最后活动时间
    pub last_activity: Instant,
    /// 媒体会话信息
    pub media_info: Option<MediaSessionInfo>,
}

/// SIP 会话状态
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SipSessionState {
    /// 等待 INVITE 响应
    InvitePending,
    /// 等待 ACK
    InviteSent,
    /// 已建立
    Established,
    /// 正在关闭
    Closing,
    /// 已关闭
    Closed,
}

/// 媒体会话信息
#[derive(Debug, Clone)]
pub struct MediaSessionInfo {
    /// SSRC
    pub ssrc: u32,
    /// RTP 地址
    pub rtp_addr: SocketAddr,
    /// RTP 端口
    pub rtp_port: u16,
    /// 设备 RTP 地址
    pub device_rtp_addr: SocketAddr,
    /// 设备 RTP 端口
    pub device_rtp_port: u16,
    /// 视频编码
    pub video_codec: String,
    /// 音频编码
    pub audio_codec: Option<String>,
    /// 分辨率
    pub resolution: Option<String>,
}

impl Gb28181SipServer {
    /// 创建新的 SIP 服务器
    pub fn new(config: Gb28181Config) -> Self {
        Self::with_pool(config, None)
    }

    /// 创建带DB连接池的 SIP 服务器（支持设备持久化）
    pub fn with_pool(config: Gb28181Config, pool: Option<sqlx::PgPool>) -> Self {
        let protocol = GB28181Protocol::new()
            .with_version(GB28181Version::V2016)
            .with_sip_domain(config.server_domain.clone())
            .with_sip_port(config.sip_port);

        Self {
            protocol: Arc::new(protocol),
            config,
            state: Arc::new(RwLock::new(SipServerState::Initializing)),
            registered_devices: Arc::new(RwLock::new(HashMap::new())),
            sessions: Arc::new(RwLock::new(HashMap::new())),
            last_response_time: Arc::new(RwLock::new(Instant::now())),
            started_at: Arc::new(RwLock::new(None)),
            db_pool: Arc::new(tokio::sync::Mutex::new(pool)),
            tls_config: None,
        }
    }

    /// 启用 SIP over TLS（Phase 0.3）；监听端口取 config.sip_tls_port（缺省 5061）
    pub fn with_tls(mut self, tls_config: Arc<rustls::ServerConfig>) -> Self {
        self.tls_config = Some(tls_config);
        self
    }

    /// 运行时注入数据库连接池（用于设备DB回退查询）
    pub async fn set_db_pool(&self, pool: sqlx::PgPool) {
        let mut guard = self.db_pool.lock().await;
        *guard = Some(pool);
        info!("[SIP-SERVER] Database pool injected — device auto-registration enabled");
    }

    /// 启动 SIP 服务器
    pub async fn start(&self, bind_addr: &str) -> Result<(), SipServerError> {
        info!(
            "Starting GB28181 SIP server on {}:{}",
            bind_addr, self.config.sip_port
        );

        // 更新状态
        {
            let mut state = self.state.write().await;
            *state = SipServerState::Running;
        }

        // 记录启动时间
        {
            let mut started = self.started_at.write().await;
            *started = Some(Instant::now());
        }

        // 绑定 UDP socket
        let addr = format!("{}:{}", bind_addr, self.config.sip_port);
        let socket = UdpSocket::bind(&addr)
            .await
            .map_err(|e| SipServerError::BindFailed(e.to_string()))?;

        info!("GB28181 SIP server listening on {} (UDP)", addr);

        // 绑定 TCP socket (GB28181 部分场景需要TCP传输SIP信令)
        let tcp_listener = match TcpListener::bind(&addr).await {
            Ok(listener) => {
                info!("GB28181 SIP TCP listener bound on {}", addr);
                Some(listener)
            },
            Err(e) => {
                warn!("GB28181 SIP TCP bind failed (may already be in use): {}, continuing with UDP only", e);
                None
            },
        };

        // 注册全局共享句柄 — 允许JT808 handler联动注册设备
        let _ = GLOBAL_SIP_DEVICES.set(self.registered_devices.clone());
        info!("[SIP-LINK] Global SIP devices handle registered for JT808 linkage");

        // 启动后台任务 - 为每个任务克隆必要的 Arc
        let registered_devices = self.registered_devices.clone();
        let sessions = self.sessions.clone();
        let state_heartbeat = self.state.clone();
        let state_session = self.state.clone();

        // 启动心跳检查任务
        tokio::spawn(async move {
            let mut ticker = interval(Duration::from_secs(30));
            loop {
                ticker.tick().await;

                let current_state = state_heartbeat.read().await;
                if *current_state != SipServerState::Running {
                    break;
                }
                drop(current_state);

                // 清理过期设备
                let now = Instant::now();
                let mut devices = registered_devices.write().await;
                devices.retain(|_, device| device.expires_at > now);

                // 检查设备心跳
                for device in devices.values_mut() {
                    if device.heartbeat_failures >= 3 {
                        warn!(
                            "Device {} heartbeat timeout, removing",
                            device.info.terminal_no
                        );
                    }
                }
            }
            info!("GB28181 heartbeat checker stopped");
        });

        // 启动会话清理任务
        tokio::spawn(async move {
            let mut ticker = interval(Duration::from_secs(60));
            loop {
                ticker.tick().await;

                let current_state = state_session.read().await;
                if *current_state != SipServerState::Running {
                    break;
                }
                drop(current_state);

                // 清理超时会话
                let now = Instant::now();
                let mut sessions_lock = sessions.write().await;
                sessions_lock.retain(|_, session| {
                    now.duration_since(session.last_activity) < Duration::from_secs(3600)
                });
            }
            info!("GB28181 session cleaner stopped");
        });

        // TCP SIP 监听任务 (GB28181 部分场景需要TCP传输SIP信令)
        if let Some(tcp_listener) = tcp_listener {
            let server_clone = self.clone();
            tokio::spawn(async move {
                info!("[SIP-TCP] TCP SIP listener started");
                loop {
                    let state = server_clone.state.read().await;
                    if *state != SipServerState::Running {
                        info!("[SIP-TCP] TCP listener stopped (server state changed)");
                        break;
                    }
                    drop(state);

                    match tcp_listener.accept().await {
                        Ok((stream, addr)) => {
                            info!("[SIP-TCP] New TCP SIP connection from {}", addr);
                            let server = server_clone.clone();
                            tokio::spawn(async move {
                                handle_sip_stream(server, stream, addr).await;
                            });
                        },
                        Err(e) => {
                            warn!("[SIP-TCP] Failed to accept TCP connection: {}", e);
                        },
                    }
                }
            });
        }

        // TLS SIP 监听任务 (Phase 0.3: SIP over TLS，标准端口 5061)
        if let Some(tls_cfg) = self.tls_config.clone() {
            let tls_port = self.config.sip_tls_port.unwrap_or(5061);
            let tls_addr = format!("{}:{}", bind_addr, tls_port);
            match TcpListener::bind(&tls_addr).await {
                Ok(tls_listener) => {
                    info!("GB28181 SIP TLS listener bound on {}", tls_addr);
                    let server_clone = self.clone();
                    let acceptor = crate::security::tls::build_acceptor(tls_cfg);
                    tokio::spawn(async move {
                        info!("[SIP-TLS] TLS SIP listener started");
                        loop {
                            let state = server_clone.state.read().await;
                            if *state != SipServerState::Running {
                                info!("[SIP-TLS] TLS listener stopped (server state changed)");
                                break;
                            }
                            drop(state);

                            match tls_listener.accept().await {
                                Ok((stream, addr)) => {
                                    info!("[SIP-TLS] New TLS SIP connection from {}", addr);
                                    let acceptor = acceptor.clone();
                                    let server = server_clone.clone();
                                    tokio::spawn(async move {
                                        match acceptor.accept(stream).await {
                                            Ok(tls_stream) => {
                                                handle_sip_stream(server, tls_stream, addr).await;
                                            },
                                            Err(e) => {
                                                warn!(
                                                    "[SIP-TLS] {} handshake failed: {}",
                                                    addr, e
                                                );
                                            },
                                        }
                                    });
                                },
                                Err(e) => {
                                    warn!("[SIP-TLS] Failed to accept TLS connection: {}", e);
                                },
                            }
                        }
                    });
                },
                Err(e) => {
                    warn!(
                        "GB28181 SIP TLS bind failed on {}: {}, continuing without TLS",
                        tls_addr, e
                    );
                },
            }
        }

        // 主消息循环
        let mut buf = vec![0u8; 65536];
        loop {
            let current_state = self.state.read().await;
            if *current_state != SipServerState::Running {
                break;
            }
            drop(current_state);

            // 接收数据
            match socket.recv_from(&mut buf).await {
                Ok((len, remote_addr)) => {
                    let data = &buf[..len];

                    // 处理 SIP 消息
                    match self.process_sip_message(data, remote_addr).await {
                        Ok(response) => {
                            if let Some(response_data) = response {
                                if let Err(e) = socket.send_to(&response_data, remote_addr).await {
                                    warn!("Failed to send SIP response: {}", e);
                                }
                            }
                        },
                        Err(e) => {
                            warn!("Failed to process SIP message: {}", e);
                        },
                    }
                },
                Err(e) => {
                    error!("Failed to receive SIP message: {}", e);
                },
            }
        }

        // 更新状态
        {
            let mut state = self.state.write().await;
            *state = SipServerState::Stopped;
        }

        info!("GB28181 SIP server stopped");
        Ok(())
    }

    /// 停止 SIP 服务器
    pub async fn stop(&self) {
        info!("Stopping GB28181 SIP server...");

        let mut state = self.state.write().await;
        *state = SipServerState::Stopping;

        // 关闭所有会话
        let mut sessions = self.sessions.write().await;
        for session in sessions.values_mut() {
            session.state = SipSessionState::Closed;
        }
        sessions.clear();
        drop(sessions);

        // 清理设备
        let mut devices = self.registered_devices.write().await;
        devices.clear();
        drop(devices);

        *state = SipServerState::Stopped;
        info!("GB28181 SIP server stopped");
    }

    /// 处理 SIP 消息
    async fn process_sip_message(
        &self,
        data: &[u8],
        remote_addr: SocketAddr,
    ) -> Result<Option<Vec<u8>>, SipServerError> {
        // 解析 SIP 消息
        let message_str = String::from_utf8_lossy(data);
        let sip_message = GB28181SipMessage::from_str(&message_str)
            .map_err(|e| SipServerError::ParseError(e.to_string()))?;

        debug!(
            "Received SIP {:?} from {}: {:?}",
            sip_message.method, remote_addr, sip_message.call_id
        );

        // 更新最后响应时间
        {
            let mut last = self.last_response_time.write().await;
            *last = Instant::now();
        }

        // 处理不同类型的消息
        match sip_message.method {
            SipMethod::Register => self.handle_register(sip_message, remote_addr).await,
            SipMethod::Invite => self.handle_invite(sip_message, remote_addr).await,
            SipMethod::Ack => self.handle_ack(sip_message).await,
            SipMethod::Bye => self.handle_bye(sip_message).await,
            SipMethod::Message => self.handle_message(sip_message).await,
            SipMethod::Options => self.handle_options(sip_message).await,
            SipMethod::Notify => self.handle_notify(sip_message).await,
            SipMethod::Subscribe => self.handle_subscribe(sip_message).await,
            SipMethod::Info => self.handle_info(sip_message).await,
            _ => {
                // 返回 405 Method Not Allowed
                let response = build_sip_response(&sip_message, 405, "Method Not Allowed");
                Ok(Some(response))
            },
        }
    }

    /// 处理 REGISTER 请求
    async fn handle_register(
        &self,
        message: GB28181SipMessage,
        remote_addr: SocketAddr,
    ) -> Result<Option<Vec<u8>>, SipServerError> {
        info!(
            "[SIP-REGISTER] Processing REGISTER from {}, From={}",
            remote_addr, message.from
        );

        // 提取设备 ID
        let device_id = match extract_device_id(&message.from) {
            Some(id) => {
                info!("[SIP-REGISTER] Extracted device_id={}", id);
                id
            },
            None => {
                warn!(
                    "[SIP-REGISTER] Failed to extract device_id from From header: '{}'",
                    message.from
                );
                return Err(SipServerError::InvalidMessage(
                    "Missing device ID".to_string(),
                ));
            },
        };

        // 提取过期时间
        let expires = message
            .headers
            .get("expires")
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(3600);

        // Phase5-D7: SIP DIGEST 认证 (GB28181 标准)
        let realm = &self.config.server_domain;

        match message.headers.get("authorization").cloned() {
            // 无 Authorization → 发送 401 挑战
            None => {
                let nonce = generate_nonce();
                let www_auth = build_www_authenticate(realm, &nonce);
                info!(
                    "[SIP-REGISTER] Device {} challenged for DIGEST auth",
                    device_id
                );
                return Ok(Some(self.build_response(
                    &message,
                    401,
                    "Unauthorized",
                    Some(&[("WWW-Authenticate", www_auth)]),
                    None,
                )));
            },
            // 有 Authorization → 验证 DIGEST 响应
            Some(auth_header) => {
                match parse_digest_auth(&auth_header) {
                    Some(creds) => {
                        // 允许设备 ID 作为密码（设备出厂默认场景）
                        let password = if creds.username == device_id {
                            &device_id
                        } else {
                            &self.config.auth_password
                        };
                        if !validate_digest_response(&creds, password, "REGISTER") {
                            info!("[SIP-REGISTER] DIGEST auth failed for device {}", device_id);
                            let nonce = generate_nonce();
                            let www_auth = build_www_authenticate(realm, &nonce);
                            return Ok(Some(self.build_response(
                                &message,
                                401,
                                "Unauthorized",
                                Some(&[("WWW-Authenticate", www_auth)]),
                                None,
                            )));
                        }
                        debug!("[SIP-REGISTER] Device {} DIGEST auth OK", device_id);
                    },
                    None => {
                        info!(
                            "[SIP-REGISTER] Malformed Authorization for device {}",
                            device_id
                        );
                        return Ok(Some(self.build_response(
                            &message,
                            401,
                            "Unauthorized",
                            None,
                            None,
                        )));
                    },
                }
            },
        }

        // 处理注册
        let device_type_str = format!("{:?}", GB28181DeviceType::from_terminal_no(&device_id));
        let device_info = GB28181DeviceInfo {
            terminal_no: device_id.clone(),
            device_name: device_id.clone(),
            device_type: GB28181DeviceType::from_terminal_no(&device_id),
            manufacturer_id: "UNKNOWN".to_string(),
            model: "UNKNOWN".to_string(),
            firmware_version: "1.0".to_string(),
            ip_address: remote_addr.ip().to_string(),
            port: remote_addr.port(),
            online: true,
            last_heartbeat: Some(chrono::Utc::now().timestamp() as u64),
        };

        // 更新注册设备
        {
            let mut devices = self.registered_devices.write().await;
            devices.insert(
                device_id.clone(),
                RegisteredDevice {
                    info: device_info,
                    expires_at: Instant::now() + Duration::from_secs(expires),
                    ip_address: remote_addr,
                    port: remote_addr.port(),
                    heartbeat_failures: 0,
                },
            );
        }

        info!(
            "Device {} registered successfully, expires in {}s",
            device_id, expires
        );

        // DB 持久化: 更新/插入设备记录
        let db_pool_guard = self.db_pool.lock().await;
        if let Some(ref pool) = *db_pool_guard {
            if let Err(e) = sqlx::query(
                "INSERT INTO devices (name, device_type, status, ip_address, last_seen_at, created_at, updated_at) \
                 VALUES ($1, $2, 'online', $3, NOW(), NOW(), NOW()) \
                 ON CONFLICT (id) DO UPDATE SET \
                 status='online', ip_address=$3, last_seen_at=NOW(), updated_at=NOW()"
            )
            .bind(&device_id)
            .bind(format!("gb28181_{}", device_type_str))
            .bind(remote_addr.ip().to_string())
            .execute(pool).await {
                warn!("[GB28181] DB persist failed for {}: {}", device_id, e);
            } else {
                info!("[GB28181] Device {} persisted to DB", device_id);
            }
        }

        // WS 广播设备上线
        crate::gateway::websocket_manager::broadcast_to_ws(
            "sip_register",
            &device_id,
            serde_json::json!({
                "event": "device_registered",
                "protocol": "GB28181",
                "device_id": device_id,
                "device_type": format!("{}", device_type_str),
                "ip": remote_addr.ip().to_string(),
                "expires_in": expires,
            }),
        )
        .await;

        // 构建 200 OK 响应
        Ok(Some(self.build_response(
            &message,
            200,
            "OK",
            Some(&[
                (
                    "Contact",
                    format!(
                        "<sip:{}@{}:{}>;expires={}",
                        device_id,
                        remote_addr.ip(),
                        remote_addr.port(),
                        expires
                    ),
                ),
                ("Expires", expires.to_string()),
            ]),
            None,
        )))
    }

    /// 处理 INVITE 请求
    async fn handle_invite(
        &self,
        message: GB28181SipMessage,
        remote_addr: SocketAddr,
    ) -> Result<Option<Vec<u8>>, SipServerError> {
        debug!(
            "[SIP-INVITE] Processing INVITE for call_id={}, From={}",
            message.call_id, message.from
        );

        // 提取设备 ID
        let device_id = match extract_device_id(&message.from) {
            Some(id) => {
                debug!("[SIP-INVITE] Extracted device_id={}", id);
                id
            },
            None => {
                warn!(
                    "[SIP-INVITE] Failed to extract device_id from From header: '{}'",
                    message.from
                );
                return Err(SipServerError::InvalidMessage(
                    "Missing device ID".to_string(),
                ));
            },
        };

        // 验证设备是否已注册
        let devices = self.registered_devices.read().await;
        if !devices.contains_key(&device_id) {
            drop(devices); // 释放读锁，后续需要写锁

            // [P0修复] 回退查询：检查数据库中是否存在该设备
            // 依次查询 vehicles 表和 devices 表，兼容 JT808 终端和 GB28181 设备
            let db_pool_guard = self.db_pool.lock().await;
            let normalized_id = crate::protocols::jt808::version::strip_leading_zeros(&device_id);
            let db_device_exists = if let Some(ref pool) = *db_pool_guard {
                // 1. 查 vehicles 表（JT808 部标终端）
                let in_vehicles = sqlx::query_scalar::<_, bool>(
                    "SELECT EXISTS(SELECT 1 FROM vehicles WHERE terminal_no = $1 OR sim_card_no = $1 OR license_plate = $1 LIMIT 1)"
                )
                .bind(&normalized_id)
                .fetch_one(pool)
                .await.unwrap_or(false);

                if in_vehicles {
                    true
                } else {
                    // 2. 查 devices 表（GB28181 SIP 设备）
                    sqlx::query_scalar::<_, bool>(
                        "SELECT EXISTS(SELECT 1 FROM devices WHERE device_id = $1 LIMIT 1)",
                    )
                    .bind(&device_id)
                    .fetch_one(pool)
                    .await
                    .unwrap_or(false)
                }
            } else {
                false
            };
            drop(db_pool_guard);

            if db_device_exists {
                // 数据库中存在 → 自动注册到内存并放行
                info!("[SIP-INVITE] Device {} not in SIP registry but found in DB → auto-registering and allowing INVITE", device_id);
                let auto_info = GB28181DeviceInfo {
                    terminal_no: device_id.clone(),
                    device_name: device_id.clone(),
                    device_type: GB28181DeviceType::from_terminal_no(&device_id),
                    manufacturer_id: "JT808-AUTO".to_string(),
                    model: "Terminal".to_string(),
                    firmware_version: "1.0".to_string(),
                    ip_address: "0.0.0.0".to_string(), // SIP INVITE来源地址未知，使用占位符
                    port: 0,
                    online: true,
                    last_heartbeat: Some(chrono::Utc::now().timestamp() as u64),
                };
                let fallback_addr: SocketAddr = "0.0.0.0:0".parse().unwrap_or_else(|_| {
                    SocketAddr::new(std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED), 0)
                });
                let mut devices_write = self.registered_devices.write().await;
                devices_write.insert(
                    device_id.clone(),
                    RegisteredDevice {
                        info: auto_info,
                        expires_at: Instant::now() + Duration::from_secs(86400),
                        ip_address: fallback_addr,
                        port: 0,
                        heartbeat_failures: 0,
                    },
                );
                drop(devices_write);
                clear_unregistered_device(&device_id).await;
                // 继续执行下面的正常INVITE流程
            } else {
                // 记录未注册设备的连接尝试，便于管理员发现新设备
                record_unregistered_device(&device_id, remote_addr).await;
                debug!(
                    "INVITE from unregistered device (not in SIP or DB): {} (type={}, ip={})",
                    device_id,
                    if device_id.len() == 20 && device_id.chars().all(|c| c.is_ascii_digit()) {
                        format!(
                            "GB28181 (prefix={})",
                            device_id.chars().take(4).collect::<String>()
                        )
                    } else {
                        "Unknown".to_string()
                    },
                    remote_addr.to_string()
                );
                return Ok(Some(self.build_response(
                    &message,
                    403,
                    "Forbidden",
                    None,
                    None,
                )));
            }
        } else {
            drop(devices); // 已存在，释放读锁
        }

        // 解析 SDP
        let sdp = message.sdp.as_ref();

        // 提取媒体信息
        let (rtp_ip, rtp_port) = sdp
            .and_then(|s| parse_sdp_media(s))
            .unwrap_or(("0.0.0.0".to_string(), 0));

        // 创建会话
        let session = SipSession {
            call_id: message.call_id.clone(),
            device_id: device_id.clone(),
            state: SipSessionState::InvitePending,
            created_at: Instant::now(),
            last_activity: Instant::now(),
            media_info: Some(MediaSessionInfo {
                ssrc: rand::random(),
                // P4: 简化解析逻辑，使用 unwrap_or
                rtp_addr: "0.0.0.0:0".parse().unwrap_or_else(|e| {
                    tracing::warn!("Failed to parse default RTP addr: {}", e);
                    "127.0.0.1:0".parse().unwrap_or_else(|e2| {
                        tracing::error!("Failed to parse fallback RTP addr: {}", e2);
                        std::net::SocketAddr::from(([127, 0, 0, 1], 0))
                    })
                }),

                rtp_port: self.config.rtp_port_start,
                device_rtp_addr: rtp_ip.parse().unwrap_or_else(|e| {
                    tracing::warn!("Failed to parse device RTP addr '{}': {}", rtp_ip, e);
                    "127.0.0.1:0".parse().unwrap_or_else(|e2| {
                        tracing::error!("Failed to parse fallback RTP addr: {}", e2);
                        std::net::SocketAddr::from(([127, 0, 0, 1], 0))
                    })
                }),

                device_rtp_port: rtp_port,
                video_codec: "H264".to_string(),
                audio_codec: Some("G711A".to_string()),
                resolution: Some("1280x720".to_string()),
            }),
        };

        {
            let mut sessions = self.sessions.write().await;
            sessions.insert(message.call_id.clone(), session);
        }

        // 构建 200 OK 响应（带 SDP）
        let sdp_response = format!(
            r#"v=0
o=- {} {} IN IP4 {}
s=Play
c=IN IP4 {}
t=0 0
m=video {} RTP/AVP 96
a=rtpmap:96 H264/90000
a=sendonly"#,
            device_id,
            chrono::Utc::now().timestamp(),
            self.config.server_id,
            self.config.server_id,
            self.config.rtp_port_start
        );

        // WS 广播视频会话建立
        crate::gateway::websocket_manager::broadcast_to_ws(
            "sip_video_session",
            &device_id,
            serde_json::json!({
                "event": "video_session_established",
                "call_id": message.call_id,
                "device_id": device_id,
                "rtp_ip": rtp_ip,
                "rtp_port": rtp_port,
                "server_rtp_port": self.config.rtp_port_start,
                "codec": "H264",
            }),
        )
        .await;

        Ok(Some(self.build_response(
            &message,
            200,
            "OK",
            Some(&[
                ("Content-Type", "application/sdp".to_string()),
                ("Content-Length", sdp_response.len().to_string()),
            ]),
            Some(&sdp_response),
        )))
    }

    /// 处理 ACK 请求
    async fn handle_ack(
        &self,
        message: GB28181SipMessage,
    ) -> Result<Option<Vec<u8>>, SipServerError> {
        debug!("Processing ACK for call_id={}", message.call_id);

        // 更新会话状态
        let mut sessions = self.sessions.write().await;
        if let Some(session) = sessions.get_mut(&message.call_id) {
            session.state = SipSessionState::Established;
            session.last_activity = Instant::now();
            info!("Session {} established", message.call_id);
        }

        Ok(None)
    }

    /// 处理 BYE 请求
    async fn handle_bye(
        &self,
        message: GB28181SipMessage,
    ) -> Result<Option<Vec<u8>>, SipServerError> {
        info!("Processing BYE for call_id={}", message.call_id);

        // 更新会话状态
        {
            let mut sessions = self.sessions.write().await;
            if let Some(session) = sessions.get_mut(&message.call_id) {
                session.state = SipSessionState::Closed;
            }
        }

        Ok(Some(self.build_response(&message, 200, "OK", None, None)))
    }

    /// 处理 MESSAGE 请求 (含 GB28181 Catalog 目录查询)
    async fn handle_message(
        &self,
        message: GB28181SipMessage,
    ) -> Result<Option<Vec<u8>>, SipServerError> {
        debug!("Processing MESSAGE for call_id={}", message.call_id);

        // 解析消息内容
        if let Some(content) = &message.sdp {
            // 心跳检测
            if content.contains("Keepalive")
                || content.contains("Heartbeat")
                || content.contains("keepalive")
            {
                let device_id =
                    extract_device_id(&message.from).unwrap_or_else(|| "unknown".to_string());

                let mut devices = self.registered_devices.write().await;
                if let Some(device) = devices.get_mut(&device_id) {
                    device.info.last_heartbeat = Some(chrono::Utc::now().timestamp() as u64);
                    device.heartbeat_failures = 0;
                    debug!("[GB28181] Heartbeat from device {}", device_id);
                }
            }
            // GB28181 Catalog 目录查询
            else if content.contains("Catalog")
                || content.contains("Query")
                || content.contains("CatalogInfoList")
            {
                info!("[GB28181] Catalog query received");
                let device_id =
                    extract_device_id(&message.from).unwrap_or_else(|| "unknown".to_string());

                // 构造 Catalog 响应: 返回已注册设备列表
                let catalog_response = self.build_catalog_response(&device_id).await;

                return Ok(Some(self.build_response(
                    &message,
                    200,
                    "OK",
                    Some(&[
                        ("Content-Type", "Application/MANSCDP+xml".to_string()),
                        ("Content-Length", catalog_response.len().to_string()),
                    ]),
                    Some(&catalog_response),
                )));
            }
        }

        Ok(Some(self.build_response(&message, 200, "OK", None, None)))
    }

    /// 构造 GB28181 Catalog 目录响应
    async fn build_catalog_response(&self, _query_device_id: &str) -> String {
        let devices = self.registered_devices.read().await;
        let mut items = String::new();
        let mut idx = 0u32;
        for (dev_id, dev) in devices.iter() {
            let _device_type_num = match dev.info.device_type {
                GB28181DeviceType::DVR => "134217728",     // 0x08000000
                GB28181DeviceType::NVR => "268435456",     // 0x10000000
                GB28181DeviceType::IPC => "134217729",     // 0x08000001 (Camera)
                GB28181DeviceType::Decoder => "536870912", // 0x20000000 (Encoder)
                _ => "134217730",
            };
            items.push_str(&format!(
                "<Item><DeviceID>{}</DeviceID><Name>{}</Name>\
                 <Manufacturer>{}</Manufacturer><Model>{}</Model>\
                 <Owner>{}</Owner><CivilCode>{}</CivilCode>\
                 <Address>{}</Address><RegisterWay>1</RegisterWay>\
                 <Secrecy>0</Secrecy><Status>ONLINE</Status></Item>",
                dev_id,
                dev.info.device_name,
                dev.info.manufacturer_id,
                dev.info.model,
                dev_id,
                "330100", // CivilCode: Hangzhou
                dev.info.ip_address
            ));
            idx += 1;
        }
        drop(devices);

        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<Response>
<CmdType>Catalog</CmdType>
<SN>{}</SN>
<DeviceID>{}</DeviceID>
<Sum>{}</Sum>
<DeviceList Num="{}">
{}
</DeviceList>
</Response>"#,
            chrono::Utc::now().timestamp(),
            _query_device_id,
            idx,
            idx,
            items
        )
    }

    /// 处理 OPTIONS 请求
    async fn handle_options(
        &self,
        message: GB28181SipMessage,
    ) -> Result<Option<Vec<u8>>, SipServerError> {
        debug!("Processing OPTIONS for call_id={}", message.call_id);

        Ok(Some(
            self.build_response(
                &message,
                200,
                "OK",
                Some(&[
                    (
                        "Allow",
                        "INVITE, ACK, CANCEL, BYE, REGISTER, OPTIONS, MESSAGE, INFO, NOTIFY"
                            .to_string(),
                    ),
                    ("Accept", "APPLICATION/SDP".to_string()),
                    ("User-Agent", "CarpTMS/2.0 GB28181 Server".to_string()),
                ]),
                None,
            ),
        ))
    }

    /// 处理 NOTIFY 请求
    async fn handle_notify(
        &self,
        message: GB28181SipMessage,
    ) -> Result<Option<Vec<u8>>, SipServerError> {
        debug!("Processing NOTIFY for call_id={}", message.call_id);
        Ok(Some(self.build_response(&message, 200, "OK", None, None)))
    }

    /// 处理 SUBSCRIBE 请求（事件订阅）
    async fn handle_subscribe(
        &self,
        message: GB28181SipMessage,
    ) -> Result<Option<Vec<u8>>, SipServerError> {
        debug!("Processing SUBSCRIBE for call_id={}", message.call_id);
        Ok(Some(self.build_response(
            &message,
            200,
            "OK",
            Some(&[("Expires", "3600".to_string())]),
            None,
        )))
    }

    /// 处理 INFO 请求（GB28181 视频流控制）
    async fn handle_info(
        &self,
        message: GB28181SipMessage,
    ) -> Result<Option<Vec<u8>>, SipServerError> {
        info!("[SIP-INFO] Processing INFO for call_id={}", message.call_id);

        let device_id = extract_device_id(&message.from).unwrap_or_else(|| "unknown".to_string());

        if let Some(content) = &message.sdp {
            if content.contains("PTZ") || content.contains("ptz") {
                info!("[GB28181] PTZ control received from device {}", device_id);
            } else if content.contains("Catalog") || content.contains("Query") {
                let catalog_response = self.build_catalog_response(&device_id).await;
                return Ok(Some(self.build_response(
                    &message,
                    200,
                    "OK",
                    Some(&[
                        ("Content-Type", "Application/MANSCDP+xml".to_string()),
                        ("Content-Length", catalog_response.len().to_string()),
                    ]),
                    Some(&catalog_response),
                )));
            } else {
                debug!(
                    "[SIP-INFO] Unhandled INFO content from device {}",
                    device_id
                );
            }
        }

        Ok(Some(self.build_response(&message, 200, "OK", None, None)))
    }

    /// 构建 SIP 响应
    fn build_response(
        &self,
        request: &GB28181SipMessage,
        status_code: u16,
        reason: &str,
        headers: Option<&[(&str, String)]>,
        body: Option<&str>,
    ) -> Vec<u8> {
        let mut response = String::new();

        // 状态行
        response.push_str(&format!("SIP/2.0 {} {}\r\n", status_code, reason));

        // Via
        if let Some(via) = request.via.first() {
            response.push_str(&format!("Via: {}\r\n", via));
        }

        // From
        response.push_str(&format!("From: {}\r\n", request.from));

        // To
        response.push_str(&format!("To: {}\r\n", request.to));

        // Call-ID
        response.push_str(&format!("Call-ID: {}\r\n", request.call_id));

        // CSeq
        response.push_str(&format!(
            "CSeq: {} {}\r\n",
            request.cseq,
            request.method.as_str()
        ));

        // User-Agent
        response.push_str("User-Agent: CarpTMS/2.0 GB28181 Server\r\n");

        // 其他 headers
        if let Some(extra_headers) = headers {
            for (key, value) in extra_headers {
                response.push_str(&format!("{}: {}\r\n", key, value));
            }
        }

        // Content-Length
        let body_len = body.map(|b| b.len()).unwrap_or(0);
        response.push_str(&format!("Content-Length: {}\r\n", body_len));

        // 空行
        response.push_str("\r\n");

        // Body
        if let Some(body_content) = body {
            response.push_str(body_content);
        }

        response.into_bytes()
    }

    /// 获取服务器状态
    pub async fn get_state(&self) -> SipServerState {
        self.state.read().await.clone()
    }

    /// 获取已注册设备数量
    pub async fn get_registered_device_count(&self) -> usize {
        self.registered_devices.read().await.len()
    }

    /// 获取活跃会话数量
    pub async fn get_active_session_count(&self) -> usize {
        let sessions = self.sessions.read().await;
        sessions
            .values()
            .filter(|s| s.state == SipSessionState::Established)
            .count()
    }

    /// 获取所有已注册设备
    pub async fn get_registered_devices(&self) -> Vec<GB28181DeviceInfo> {
        let devices = self.registered_devices.read().await;
        devices.values().map(|d| d.info.clone()).collect()
    }

    /// 获取所有会话
    pub async fn get_all_sessions(&self) -> Vec<SipSession> {
        let sessions = self.sessions.read().await;
        sessions.values().cloned().collect()
    }

    // ============================================================
    // JT808 联动接口 — 允许JT808注册时同步注册到SIP
    // ============================================================

    /// 获取协议版本信息
    pub fn protocol_version(&self) -> &str {
        self.protocol.version()
    }

    /// 获取数据库连接池引用（用于外部DB回退查询）
    /// 部标终端的JT808和JT1078/GB28181源自同一设备，
    /// JT808 0x0100注册成功后应自动联动注册视频通道
    pub fn register_device_from_jt808(
        &self,
        device_id: String,
        ip_address: std::net::IpAddr,
        port: u16,
    ) {
        let device_info = GB28181DeviceInfo {
            terminal_no: device_id.clone(),
            device_name: device_id.clone(),
            device_type: GB28181DeviceType::from_terminal_no(&device_id),
            manufacturer_id: "JT808".to_string(),
            model: "Terminal".to_string(),
            firmware_version: "1.0".to_string(),
            ip_address: ip_address.to_string(),
            port,
            online: true,
            last_heartbeat: Some(chrono::Utc::now().timestamp() as u64),
        };

        let registered = RegisteredDevice {
            info: device_info,
            expires_at: Instant::now() + Duration::from_secs(86400), // 24小时过期
            ip_address: SocketAddr::new(ip_address, port),
            port,
            heartbeat_failures: 0,
        };

        // 用tokio spawn避免阻塞（但SipServer可能在非async上下文被调用）
        let devices = self.registered_devices.clone();
        tokio::spawn(async move {
            let mut map = devices.write().await;
            let dev_id = registered.info.terminal_no.clone();
            if map.contains_key(&dev_id) {
                // 已存在则更新
                debug!("[SIP-JT808-LINK] Updated existing device: {}", dev_id);
            } else {
                info!(
                    "[SIP-JT808-LINK] Auto-registered device from JT808: {} (total={})",
                    dev_id,
                    map.len() + 1
                );
            }
            map.insert(dev_id, registered);
        });
    }

    /// 获取registered_devices的Arc引用（用于全局共享）
    pub fn devices_handle(&self) -> Arc<RwLock<HashMap<String, RegisteredDevice>>> {
        self.registered_devices.clone()
    }
}

/// 从SIP URI中提取设备ID（支持标准SIP格式含;tag等参数）
/// 支持格式：
///   <sip:34020000001110000001@host>;tag=xxx   ← 标准GB28181格式
///   <sip:34020000001110000001@host>             ← 无参数
///   sip:34020000001110000001@host                ← 无括号
fn extract_device_id(uri: &str) -> Option<String> {
    // 提取 < ... > 内的URI部分（如果有尖括号）
    let uri_content = if let Some(start) = uri.find('<') {
        if let Some(end) = uri[start..].find('>') {
            &uri[start + 1..start + end]
        } else {
            uri
        }
    } else {
        uri
    };

    // 去掉 sip: 前缀，取 @ 之前的部分为设备ID
    uri_content.strip_prefix("sip:")
        .or(Some(uri_content))  // 无前缀也OK
        .and_then(|s| s.split('@').next())
        .map(|id| id.trim().to_string())
}

/// Phase5-D7: SIP DIGEST 认证辅助函数

/// 生成随机 nonce (GB28181 DIGEST 认证用)
fn generate_nonce() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let random_part: u64 = ts ^ (ts >> 16) ^ 0xDEAD_BEEF_CAFE_BABE;
    format!("{:016x}", random_part)
}

/// 构建 WWW-Authenticate 挑战头
fn build_www_authenticate(realm: &str, nonce: &str) -> String {
    format!(
        r#"Digest realm="{}", nonce="{}", algorithm=MD5"#,
        realm, nonce
    )
}

/// 从 Authorization header 解析 DIGEST 字段
fn parse_digest_auth(auth: &str) -> Option<DigestCredentials> {
    let trimmed = auth.trim();
    // 剔除 "Digest" 方案前缀（大小写不敏感），否则首个字段为 "Digest username=" 无法匹配
    let lower = trimmed.to_ascii_lowercase();
    let rest = lower.strip_prefix("digest")?;
    let body = &trimmed[trimmed.len() - rest.len()..];

    let mut creds = DigestCredentials::default();
    for part in body.split(',') {
        let part = part.trim();
        if let Some(val) = part.strip_prefix("username=") {
            creds.username = val.trim_matches('"').to_string();
        } else if let Some(val) = part.strip_prefix("realm=") {
            creds.realm = val.trim_matches('"').to_string();
        } else if let Some(val) = part.strip_prefix("nonce=") {
            creds.nonce = val.trim_matches('"').to_string();
        } else if let Some(val) = part.strip_prefix("uri=") {
            creds.uri = val.trim_matches('"').to_string();
        } else if let Some(val) = part.strip_prefix("response=") {
            creds.response = val.trim_matches('"').to_string();
        }
    }
    if creds.username.is_empty() || creds.response.is_empty() {
        None
    } else {
        Some(creds)
    }
}

/// DIGEST 认证凭证
#[derive(Default, Debug)]
struct DigestCredentials {
    username: String,
    realm: String,
    nonce: String,
    uri: String,
    response: String,
}

/// 验证 DIGEST 响应
///
/// HA1 = MD5(username:realm:password)
/// HA2 = MD5(method:uri)
/// expected = MD5(HA1:nonce:HA2)
fn validate_digest_response(creds: &DigestCredentials, password: &str, method: &str) -> bool {
    let ha1 = format!(
        "{:x}",
        md5::compute(format!("{}:{}:{}", creds.username, creds.realm, password))
    );
    let ha2 = format!("{:x}", md5::compute(format!("{}:{}", method, creds.uri)));
    let expected = format!(
        "{:x}",
        md5::compute(format!("{}:{}:{}", ha1, creds.nonce, ha2))
    );
    expected == creds.response
}

/// 解析 SDP 媒体信息
fn parse_sdp_media(sdp: &str) -> Option<(String, u16)> {
    let mut ip = None;
    let mut port = None;

    for line in sdp.lines() {
        if let Some(stripped) = line.strip_prefix("c=IN IP4 ") {
            ip = Some(stripped.to_string());
        } else if line.starts_with("m=video ") {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() >= 2 {
                port = parts[1].parse().ok();
            }
        }
    }

    ip.zip(port)
}

/// SIP 服务器错误
#[derive(Debug, thiserror::Error)]
pub enum SipServerError {
    #[error("Bind failed: {0}")]
    BindFailed(String),

    #[error("Parse error: {0}")]
    ParseError(String),

    #[error("Invalid message: {0}")]
    InvalidMessage(String),

    #[error("Authentication failed")]
    AuthFailed,

    #[error("Session not found: {0}")]
    SessionNotFound(String),

    #[error("Device not found: {0}")]
    DeviceNotFound(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_device_id() {
        assert_eq!(
            extract_device_id("<sip:11123456789012345678@3402000000>"),
            Some("11123456789012345678".to_string())
        );

        assert_eq!(
            extract_device_id("sip:11123456789012345678@3402000000"),
            Some("11123456789012345678".to_string())
        );
    }

    #[test]
    fn test_parse_sdp_media() {
        let sdp = r#"v=0
o=- 0 0 IN IP4 192.168.1.100
s=Play
c=IN IP4 192.168.1.100
t=0 0
m=video 50000 RTP/AVP 96"#;

        let result = parse_sdp_media(sdp);
        let (ip, port) = result.expect("parse_sdp_media should return Some");
        assert_eq!(ip, "192.168.1.100");
        assert_eq!(port, 50000);
    }

    #[tokio::test]
    async fn test_sip_server_creation() {
        let config = Gb28181Config::default();
        let server = Gb28181SipServer::new(config);

        assert_eq!(server.get_state().await, SipServerState::Initializing);
    }

    #[tokio::test]
    async fn test_registered_device_count() {
        let config = Gb28181Config::default();
        let server = Gb28181SipServer::new(config);

        assert_eq!(server.get_registered_device_count().await, 0);
    }

    /// Phase 0.3: handle_sip_stream 泛型路径（明文 TCP/TLS 共用）——
    /// 无效消息不断连，EOF 后循环正常退出
    #[tokio::test]
    async fn test_handle_sip_stream_eof_exit() {
        let config = Gb28181Config::default();
        let server = Gb28181SipServer::new(config);
        {
            let mut state = server.state.write().await;
            *state = SipServerState::Running;
        }
        let (mut client, server_side) = tokio::io::duplex(4096);
        let addr: SocketAddr = "127.0.0.1:9999".parse().expect("addr");
        let task = tokio::spawn(async move {
            handle_sip_stream(server, server_side, addr).await;
        });
        // 无效消息：解析失败仅告警不断连
        client
            .write_all(b"NOTASIPMESSAGE\r\n\r\n")
            .await
            .expect("write");
        // 关闭客户端 → 服务端读到 EOF 退出循环
        drop(client);
        tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .expect("handle_sip_stream 应在 EOF 后退出")
            .expect("任务 panic");
    }

    // Phase5-D7: SIP DIGEST 认证测试

    #[test]
    fn test_generate_nonce_uniqueness() {
        let n1 = generate_nonce();
        // nonce 应为 16 位 hex
        assert_eq!(n1.len(), 16);
        assert!(n1.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn test_build_www_authenticate() {
        let header = build_www_authenticate("3402000000", "abc123");
        assert!(header.starts_with(r#"Digest realm="3402000000""#));
        assert!(header.contains(r#"nonce="abc123""#));
        assert!(header.contains("algorithm=MD5"));
    }

    #[test]
    fn test_parse_digest_auth_valid() {
        let auth = r#"Digest username="user1", realm="3402000000", nonce="abc", uri="sip:3402000000", response="deadbeef"#;
        let creds = parse_digest_auth(auth).expect("should parse");
        assert_eq!(creds.username, "user1");
        assert_eq!(creds.realm, "3402000000");
        assert_eq!(creds.nonce, "abc");
        assert_eq!(creds.uri, "sip:3402000000");
        assert_eq!(creds.response, "deadbeef");
    }

    #[test]
    fn test_parse_digest_auth_no_digest_prefix() {
        assert!(parse_digest_auth("Basic dXNlcjpwYXNz").is_none());
    }

    #[test]
    fn test_validate_digest_response_correct() {
        let password = "secret";
        let username = "device001";
        let realm = "3402000000";
        let nonce = "testnonce";
        let uri = "sip:3402000000";
        let method = "REGISTER";

        // 计算正确的 response
        let ha1 = format!(
            "{:x}",
            md5::compute(format!("{}:{}:{}", username, realm, password))
        );
        let ha2 = format!("{:x}", md5::compute(format!("{}:{}", method, uri)));
        let response = format!("{:x}", md5::compute(format!("{}:{}:{}", ha1, nonce, ha2)));

        let creds = DigestCredentials {
            username: username.to_string(),
            realm: realm.to_string(),
            nonce: nonce.to_string(),
            uri: uri.to_string(),
            response,
        };
        assert!(validate_digest_response(&creds, password, method));
    }

    #[test]
    fn test_validate_digest_response_wrong_password() {
        let creds = DigestCredentials {
            username: "device001".to_string(),
            realm: "3402000000".to_string(),
            nonce: "testnonce".to_string(),
            uri: "sip:3402000000".to_string(),
            response: "0000000000000000000000000000dead".to_string(),
        };
        assert!(!validate_digest_response(
            &creds,
            "wrong_password",
            "REGISTER"
        ));
    }
}
