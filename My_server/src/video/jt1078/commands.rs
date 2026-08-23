//! JT1078 命令交互 API
//! 提供音视频请求、拍照、资源查询等命令下发端点
//!
//! 命令通过 JT808 协议封装后，经 8988 端口的 TCP 连接下发到终端。

use actix_web::{web, HttpResponse};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::sync::atomic::{AtomicU16, Ordering};

use crate::device_connection::DeviceConnectionManager;
use crate::protocols::jt1078::{
    build_realtime_av_body, fallback_registry, FallbackStatus, RealtimeAvFormat, TransportStrategy,
};
use crate::protocols::jt808::{encode_jt808_frame, Jt808Version};

/// 全局流水号计数器
static FLOW_NO_COUNTER: AtomicU16 = AtomicU16::new(1);

fn next_flow_no() -> u16 {
    FLOW_NO_COUNTER.fetch_add(1, Ordering::Relaxed)
}

/// 获取服务器IP地址（优先使用 SERVER_HOST 环境变量）
/// 如果没有设置环境变量，尝试获取服务器的公网IP
fn get_server_ip() -> String {
    get_server_ip_public()
}

/// 🚨 启动时校验 SERVER_HOST 是否已正确配置
/// 在应用初始化时调用，如果未配置则输出明确警告
pub fn check_server_host_on_startup() {
    let has_server_host = std::env::var("SERVER_HOST").ok().filter(|v| !v.is_empty());
    let has_bind_addr = std::env::var("BIND_ADDRESS").ok().filter(|v| !v.is_empty());

    match (&has_server_host, &has_bind_addr) {
        (Some(ip), _) => {
            tracing::info!("✅ [SERVER_HOST] 已配置服务器IP: SERVER_HOST={}", ip);
            tracing::info!(
                "✅ [VIDEO-PUSH] 终端将向 {} 推送JT1078视频流（0x9101指令中使用此IP）",
                ip
            );
        },
        (None, Some(bind)) => {
            tracing::warn!("⚠️  [SERVER_HOST] 未配置 SERVER_HOST 环境变量！");
            tracing::warn!(
                "⚠️  [SERVER_HOST] 当前使用 BIND_ADDRESS={} 作为视频推流IP",
                bind
            );
            tracing::warn!("⚠️  [SERVER_HOST] 如果 BIND_ADDRESS 不是公网IP，终端将无法推流！");
            tracing::warn!("⚠️  [SERVER_HOST] 建议手动设置: nssm set CarpTMS AppEnvironmentExtra SERVER_HOST=<公网IP>");
        },
        (None, None) => {
            tracing::warn!("╔══════════════════════════════════════════════════════════════╗");
            tracing::warn!("║ ⚠️  SERVER_HOST 和 BIND_ADDRESS 均未配置！                     ║");
            tracing::warn!("║ 0x9101指令将使用公网IP检测服务自动获取IP                      ║");
            tracing::warn!("║ 如果服务器在NAT后面，获取的可能不是正确的公网IP               ║");
            tracing::warn!("║ 建议手动设置:                                                  ║");
            tracing::warn!("║   nssm set CarpTMS AppEnvironmentExtra SERVER_HOST=<公网IP>   ║");
            tracing::warn!("║ 然后重启服务: nssm restart CarpTMS                           ║");
            tracing::warn!("╚══════════════════════════════════════════════════════════════╝");
        },
    }
}

/// [对齐标杆 xiaoyu --media-ip] 校验 IP 是否适合作为 0x9101 下发的推流目标：
/// - 拒绝 0.0.0.0 / ::（未绑定通配地址）
/// - 拒绝 127.* / ::1（环回地址：终端设备无法推流到服务器的 127.0.0.1）
/// - 拒绝空字符串
fn is_valid_media_ip(ip: &str) -> bool {
    if ip.is_empty() || ip == "0.0.0.0" || ip == "::" || ip == "::1" {
        return false;
    }
    // IPv4 环回 127.0.0.0/8
    if ip.starts_with("127.") {
        return false;
    }
    true
}

/// 公开的获取服务器IP函数，供其他模块调用
///
/// 优先顺序（与 xiaoyu --media-ip 一致，在局域网环境下确保设备能推流到本机）：
/// 1. SERVER_HOST / BIND_ADDRESS 环境变量（若为有效非 0.0.0.0 / 非 127.* 环回 IP）
/// 2. 自动检测本机局域网 IP（非环回、非 0.0.0.0、非公网的 IPv4，优先 192.168/10.x/172.16-31）
/// 3. 公网 IP 服务（ipify 等）—— 仅当局域网检测失败时才走此路径
/// 4. 回退到自动检测的 LAN IP，否则 0.0.0.0
pub fn get_server_ip_public() -> String {
    // 1. 优先使用环境变量（必须是有效 IP，不是 0.0.0.0，不能是 127.* 环回）
    if let Ok(ip) = std::env::var("SERVER_HOST") {
        if is_valid_media_ip(&ip) {
            tracing::info!("[JT1078] server_ip = {} (from SERVER_HOST env)", ip);
            return ip;
        } else if !ip.is_empty() {
            tracing::warn!(
                "[JT1078] SERVER_HOST={} 无效（环回/通配地址，终端无法推流），已忽略",
                ip
            );
        }
    }
    if let Ok(ip) = std::env::var("BIND_ADDRESS") {
        if is_valid_media_ip(&ip) {
            tracing::info!("[JT1078] server_ip = {} (from BIND_ADDRESS env)", ip);
            return ip;
        } else if !ip.is_empty() {
            tracing::warn!(
                "[JT1078] BIND_ADDRESS={} 无效（环回/通配地址，终端无法推流），已忽略",
                ip
            );
        }
    }

    // 2. 自动检测本机局域网 IP（与 xiaoyu --media-ip 等价，确保设备能推流到本机）
    if let Some(lan_ip) = detect_local_lan_ip() {
        tracing::info!(
            "[JT1078] server_ip = {} (auto-detected LAN IP, 局域网模式)",
            lan_ip
        );
        return lan_ip;
    }

    // 3. 尝试获取服务器公网IP（通过外部服务）—— 仅当局域网检测失败时
    let public_ip_services = [
        "https://api.ipify.org",
        "https://ifconfig.me/ip",
        "https://icanhazip.com",
    ];

    for service_url in &public_ip_services {
        if let Ok(ip) = get_public_ip_simple(service_url) {
            tracing::info!(
                "[JT1078] 自动获取到服务器公网IP: {} (from {})",
                ip,
                service_url
            );
            return ip;
        }
    }

    // 4. 最后回退
    let fallback_ip = std::env::var("SERVER_HOST").unwrap_or_else(|_| "0.0.0.0".to_string());
    tracing::warn!(
        "[JT1078] 无法获取服务器IP，使用 fallback={}",
        fallback_ip
    );
    fallback_ip
}

/// 自动检测本机局域网 IPv4 地址
///
/// 遍历所有网络接口，返回第一个满足以下条件的 IPv4：
/// - 非环回（不是 127.x）
/// - 非 0.0.0.0
/// - 非链路本地（不是 169.254.x）
/// - 优先返回私有地址段（192.168.x / 10.x / 172.16-31.x）
///
/// 在 Windows 上通过 `ipconfig` 命令实现；在 Linux 上通过 `ip addr` 实现。
fn detect_local_lan_ip() -> Option<String> {
    use std::process::Command;

    let output = if cfg!(windows) {
        Command::new("ipconfig").output().ok()
    } else {
        Command::new("ip").args(&["addr"]).output().ok()
    };

    let output = output?;
    let text = String::from_utf8_lossy(&output.stdout);

    // 收集所有候选 IPv4 地址
    let mut candidates: Vec<String> = Vec::new();
    let mut private_candidates: Vec<String> = Vec::new();

    // 简单正则匹配 IPv4（避免引入 regex crate 依赖）
    // 匹配模式：xxx.xxx.xxx.xxx（其中每段 0-255）
    for word in text.split_whitespace() {
        if is_valid_ipv4(word) {
            let ip = word;
            // 排除环回、链路本地、0.0.0.0
            if ip.starts_with("127.")
                || ip.starts_with("169.254.")
                || ip == "0.0.0.0"
                || ip == "255.255.255.255"
            {
                continue;
            }
            // 优先收集私有地址段
            if ip.starts_with("192.168.")
                || ip.starts_with("10.")
                || is_172_private(ip)
            {
                private_candidates.push(ip.to_string());
            }
            candidates.push(ip.to_string());
        }
    }

    // [对齐标杆 xiaoyu] 优先返回 192.168.*（真实局域网，用户标杆场景：192.168.71.44）
    //   避免 WSL/Hyper-V/VPN 的 172.* / 10.* 虚拟网卡抢占，导致 0x9101 下发错误 IP。
    //   优先级：192.168.x > 172.16-31.x > 10.x
    if !private_candidates.is_empty() {
        if let Some(ip) = private_candidates.iter().find(|ip| ip.starts_with("192.168.")) {
            return Some(ip.clone());
        }
        if let Some(ip) = private_candidates.iter().find(|ip| is_172_private(ip)) {
            return Some(ip.clone());
        }
        return Some(private_candidates[0].clone());
    }
    // 否则返回其他候选（公网 IP）
    candidates.first().cloned()
}

/// 简单的 IPv4 格式校验
fn is_valid_ipv4(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    if parts.len() != 4 {
        return false;
    }
    parts.iter().all(|p| p.parse::<u8>().is_ok())
}

/// 检查 172.16.0.0/12 私有地址段（172.16.x - 172.31.x）
fn is_172_private(ip: &str) -> bool {
    if !ip.starts_with("172.") {
        return false;
    }
    let parts: Vec<&str> = ip.split('.').collect();
    if parts.len() < 2 {
        return false;
    }
    if let Ok(second) = parts[1].parse::<u8>() {
        (16..=31).contains(&second)
    } else {
        false
    }
}

/// 简单的HTTP GET获取公网IP（同步版本）
fn get_public_ip_simple(url: &str) -> Result<String, Box<dyn std::error::Error>> {
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::time::Duration;

    // 解析URL获取host和path
    let url_parsed = url
        .trim_start_matches("https://")
        .trim_start_matches("http://");
    let (host, path) = if let Some(idx) = url_parsed.find('/') {
        (&url_parsed[..idx], &url_parsed[idx..])
    } else {
        (url_parsed, "/")
    };

    // 建立TCP连接（超时3秒）
    let mut stream = TcpStream::connect(format!("{}:80", host))?;
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;

    // 发送HTTP GET请求
    let request = format!(
        "GET {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: CarpTMS/1.0\r\nConnection: close\r\n\r\n",
        path, host
    );
    stream.write_all(request.as_bytes())?;

    // 读取响应
    let mut response = String::new();
    stream.read_to_string(&mut response)?;

    // 提取IP地址（响应体中，跳过HTTP头）
    if let Some(body_start) = response.find("\r\n\r\n") {
        let body = response[body_start + 4..].trim();
        // 简单的IP格式验证
        if body.chars().all(|c| c.is_ascii_digit() || c == '.') && body.matches('.').count() == 3 {
            return Ok(body.to_string());
        }
    }

    Err("无法解析IP地址".into())
}

/// 实时音视频请求参数
#[derive(Debug, Deserialize)]
pub struct RealtimeAVRequest {
    pub terminal_no: String,
    pub channel: u8,     // 逻辑通道号 1-8
    pub av_type: u8,     // 0=音视频 1=视频 2=双向对讲 3=音频(监听) (JT/T 1078-2016)
    pub stream_type: u8, // 0=主码流 1=子码流
    pub server_ip: Option<String>,
    pub server_port: Option<u16>,
    /// 帧类型（0=全部, 1=I帧, 2=非I帧），默认 0
    /// 仅当环境变量 JT1078_9101_FORMAT 启用增强模式时生效
    #[serde(default)]
    pub frame_type: Option<u8>,
    /// 推流传输策略（tcp_only/udp_only/both/auto_fallback），默认 auto_fallback
    #[serde(default)]
    pub transport_strategy: Option<String>,
}

/// 摄像头拍摄参数
#[derive(Debug, Deserialize)]
pub struct CameraCaptureRequest {
    pub terminal_no: String,
    pub channel: u8,
    pub count: Option<u8>,     // 拍摄张数（默认1）
    pub interval: Option<u16>, // 拍摄间隔（秒）
    pub quality: Option<u8>,   // 1-10
}

/// 资源查询参数
#[derive(Debug, Deserialize)]
pub struct ResourceQueryRequest {
    pub terminal_no: String,
    pub channel: Option<u8>, // 逻辑通道号 1-8，默认1
    pub resource_type: Option<u8>,
}

/// 流控制参数
#[derive(Debug, Deserialize)]
pub struct StreamControlRequest {
    pub terminal_no: String,
    pub channel: u8,
    pub command: String,    // 'start' | 'pause' | 'stop' | 'speed' | 'switch'
    pub value: Option<f64>, // 倍速值或目标通道号
}

/// 0x9201 远程录像回放请求参数（JT/T 1078-2016 §5.6）
#[derive(Debug, Deserialize)]
pub struct ReplayAVRequest {
    pub terminal_no: String,
    pub channel: u8,
    /// 服务器 IP 地址
    pub server_ip: Option<String>,
    /// TCP 端口号
    pub tcp_port: Option<u16>,
    /// UDP 端口号
    pub udp_port: Option<u16>,
    /// 音视频类型: 0=音视频 1=视频 2=双向对讲 3=音频(监听)
    pub media_type: Option<u8>,
    /// 码流类型: 0=主码流 1=子码流
    pub stream_type: Option<u8>,
    /// 存储器类型: 0=主存储器 1=灾备存储器
    pub storage_type: Option<u8>,
    /// 回放方式: 0=正常 1=快进 2=快退 3=关键帧播放 4=单帧上传 5=拖动
    pub mode: Option<u8>,
    /// 快进/快退倍数（mode=1或2时有效）: 1,2,4,8
    pub factor: Option<u8>,
    /// 开始时间 BCD 格式 "YYMMDDHHmmss"，如 "260714120000"
    pub start_time: Option<String>,
    /// 结束时间 BCD 格式 "YYMMDDHHmmss"，如 "260714130000"
    pub end_time: Option<String>,
}

/// 0x9206 录像文件上传指令参数（JT/T 1078-2016 §5.7）
#[derive(Debug, Deserialize)]
pub struct FileUploadRequest {
    pub terminal_no: String,
    pub channel: u8,
    /// 录像开始时间 BCD 格式 "YYMMDDHHmmss"，如 "260714120000"
    pub start_time: Option<String>,
    /// 录像结束时间 BCD 格式 "YYMMDDHHmmss"，如 "260714130000"
    pub end_time: Option<String>,
    /// 报警标志位，默认 0（全部）
    pub alarm_flag: Option<u32>,
    /// 资源类型: 0=全部 1=视频 2=音频 3=音视频
    pub resource_type: Option<u8>,
    /// 码流类型: 0=全部 1=主码流 2=子码流
    pub stream_type: Option<u8>,
    /// 存储类型: 0=全部 1=主存储器 2=灾备存储器
    pub storage_type: Option<u8>,
    /// 上传方式: 0=FTP 1=FTP+FTP 2=FTP+HTTP 3=FTP+RTSP 4=FTP+RTP 5=FTP+RTCP
    pub upload_mode: Option<u8>,
    /// FTP 服务器地址
    pub ftp_server_ip: Option<String>,
    /// FTP 服务器端口
    pub ftp_server_port: Option<u16>,
    /// FTP 用户名
    pub ftp_username: Option<String>,
    /// FTP 密码
    pub ftp_password: Option<String>,
    /// FTP 文件上传路径
    pub ftp_file_path: Option<String>,
}

/// 0x9208 报警附件上传指令参数（T/GDRTA 等地方标准）
#[derive(Debug, Deserialize)]
pub struct AlarmAttachmentUploadRequest {
    pub terminal_no: String,
    pub channel: u8,
    /// 报警类型: 0=全部 1=疲劳驾驶 2=接打电话 3=抽烟 4=分神驾驶
    pub alarm_type: Option<u8>,
    /// 报警时间 BCD 格式 "YYMMDDHHmmss"
    pub alarm_time: Option<String>,
    /// 附件类型: 0=图片 1=视频 2=音频
    pub attachment_type: Option<u8>,
    /// 上传方式: 0=FTP 1=HTTP
    pub upload_mode: Option<u8>,
    /// 服务器地址
    pub server_ip: Option<String>,
    /// 服务器端口
    pub server_port: Option<u16>,
}

/// 通用命令响应
#[derive(Debug, Serialize)]
pub struct CommandResponse {
    pub success: bool,
    pub message: String,
    pub command_id: Option<String>,
}

/// 0x9301-0x9306 云台控制请求参数
///
/// JT/T 1078-2016 §5.8 云台控制命令
/// - 0x9301: 方向控制 (0=上, 1=下, 2=左, 3=右, 4=左上, 5=右上, 6=左下, 7=右下)
/// - 0x9302: 方向停止
/// - 0x9303: 变倍控制 (0=1x, 1=2x, 2=4x, 3=8x)
/// - 0x9304: 光圈控制
/// - 0x9305: 聚焦控制
/// - 0x9306: 预置位调用
#[derive(Debug, Deserialize)]
pub struct PtzControlRequest {
    pub terminal_no: String,
    pub channel: u8,
    /// 控制类型: "direction" | "direction_stop" | "zoom" | "iris" | "focus" | "preset"
    pub command: String,
    /// 方向值 (0-7, 用于 direction / direction_stop)
    pub direction: Option<u8>,
    /// 速度 (0-10, 用于 direction)
    pub speed: Option<u8>,
    /// 变倍值 (0-3, 用于 zoom)
    pub zoom: Option<u8>,
    /// 光圈值 (用于 iris)
    pub iris: Option<u8>,
    /// 聚焦值 (用于 focus)
    pub focus: Option<u8>,
    /// 预置位编号 (1-255, 用于 preset)
    pub preset_id: Option<u16>,
}

// ============== 辅助函数 ==============

/// 从 terminal_no 查询终端手机号（用于命令下发）
async fn get_phone_by_terminal_no(pool: &PgPool, terminal_no: &str) -> Option<String> {
    // [P0 防御] 如果 terminal_no 本身就是非数字脏数据（如车牌号），直接拒绝
    if !terminal_no.is_empty() && !terminal_no.chars().all(|c| c.is_ascii_digit()) {
        tracing::warn!(
            "[JT1078-CMD] get_phone_by_terminal_no 收到非数字terminal_no='{}'，跳过查询",
            terminal_no
        );
        return None;
    }

    // [问题A修复] 终端号归一化：设备上报的终端号可能带前导0（如 078044090363，12位BCD），
    // 也可能不带0（如 78044090363）。统一用 strip_leading_zeros 归一化，避免整数溢出误判。
    //
    // 注意：terminal_no 参数在调用方语义是「终端号」，但也可能被误传为 vehicle_id。
    // 这里先归一化去0，再尝试两种查询路径（vehicle_id 主终端 / terminal_no 精确+去0）。
    let raw = terminal_no.trim();
    let stripped = crate::protocols::jt808::version::strip_leading_zeros(raw);

    // 尝试从主终端查询 sim_card_no
    // P0修复：terminal_no是字符串，先尝试解析为i32再绑定，避免$1::integer与字符串绑定导致sqlx类型不匹配
    // [问题A] 不再把"解析失败"当成错误打warn日志——终端号通常超i32范围（如078044090363），
    // 这属于正常情况，静默走 terminal_no 查询路径即可，避免误导日志。
    let vid = raw.parse::<i32>().ok();
    let phone: Option<String> = match vid {
        Some(vid_i32) => sqlx::query_scalar(
            "SELECT vt.sim_card_no FROM vehicle_terminals vt 
             JOIN vehicles v ON vt.vehicle_id = v.vehicle_id 
             WHERE v.vehicle_id = $1 AND vt.is_primary = true LIMIT 1",
        )
        .bind(vid_i32)
        .fetch_optional(pool)
        .await
        .map_err(|e| {
            tracing::warn!(
                "[JT1078-CMD] vehicle_id={} 主终端查询失败: {}",
                raw,
                e
            );
            e
        })
        .ok()
        .flatten(),
        None => None,
    };

    // [P1 校验] 过滤非数字脏数据
    if let Some(ref p) = phone {
        if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) {
            tracing::info!(
                "[JT1078-CMD] vehicle_id={} 找到主终端 sim_card_no='{}'",
                terminal_no,
                p
            );
            return Some(p.clone());
        }
        tracing::warn!(
            "[JT1078-CMD] vehicle_terminals.sim_card_no 为空或非数字('{}')",
            p
        );
    }

    // 尝试从 vehicle_terminals 表查询
    // [全链路归一化 v2.0] 参数经 strip_leading_zeros 归一化后等值比较
    // 生成列 terminal_no_stripped = ltrim(terminal_no,'0')，用 stripped 等值匹配
    // 可同时命中 DB 中带0(078044090363)和不带0(78044090363)两种存储格式
    let phone: Option<String> = sqlx::query_scalar(
        "SELECT terminal_no FROM vehicle_terminals 
         WHERE terminal_no_stripped = $1 LIMIT 1",
    )
    .bind(&stripped)
    .fetch_optional(pool)
    .await
    .map_err(|e| {
        tracing::warn!("[JT1078-CMD] terminal_no 查询失败: {}", e);
        e
    })
    .ok()
    .flatten();
    if let Some(ref p) = phone {
        if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) {
            tracing::info!("[JT1078-CMD] 通过terminal_no找到 sim_card_no='{}'", p);
            return Some(p.clone());
        }
    }

    // 尝试从 vehicles 表查询 — terminal_no 可能存了脏数据（如车牌号）
    // [全链路归一化 v2.0] 参数经 strip_leading_zeros 归一化后等值比较
    let phone: Option<String> = match vid {
        Some(vid_i32) => sqlx::query_scalar(
            "SELECT terminal_no FROM vehicles WHERE terminal_no = $1 OR vehicle_id = $2",
        )
        .bind(stripped)
        .bind(vid_i32)
        .fetch_optional(pool)
        .await
        .map_err(|e| {
            tracing::warn!("[JT1078-CMD] vehicles 查询失败: {}", e);
            e
        })
        .ok()
        .flatten(),
        None => None,
    };
    if let Some(ref p) = phone {
        if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) {
            tracing::info!(
                "[JT1078-CMD] 通过vehicles.terminal_no找到 sim_card_no='{}'",
                p
            );
            return Some(p.clone());
        } else {
            tracing::warn!(
                "[JT1078-CMD] vehicles.terminal_no='{}' 包含非数字字符，这是脏数据！",
                p
            );
        }
    }

    if DeviceConnectionManager::global().is_connected(terminal_no) {
        return Some(terminal_no.to_string());
    }

    tracing::warn!(
        "[JT1078-CMD] 无法找到 terminal_no={} 对应的终端手机号",
        terminal_no
    );
    None
}

/// 判断是否为 JT1078 相关指令
/// JT/T 1078-2016 指令集：0x9101/0x9102(实时音视频)、0x9201-0x9207(历史回放/文件上传)、0x9301-0x9306(云台)
fn is_jt1078_command(msg_id: u16) -> bool {
    matches!(
        msg_id,
        0x9101
            | 0x9102
            | 0x9201
            | 0x9202
            | 0x9205
            | 0x9206
            | 0x9207
            | 0x1205
            | 0x1210
            | 0x9301
            | 0x9302
            | 0x9303
            | 0x9304
            | 0x9305
            | 0x9306
    )
}

/// 构建 JT808 帧并发送到设备（异步版本，支持数据库查询）
/// [P0 关键修复] JT1078-2016 的指令遵循 JT808-2011 帧结构（§4.1），
/// 消息头中终端手机号为 6字节BCD（12位），但 DCM 查找仍用 V2019（20位）
async fn send_jt808_command(
    pool: &PgPool,
    terminal_no: &str,
    msg_id: u16,
    body: &[u8],
    cmd_name: &str,
) -> Result<String, String> {
    let phone = match get_phone_by_terminal_no(pool, terminal_no).await {
        Some(p) => p,
        None => {
            tracing::warn!("[JT1078-CMD] 无法找到 terminal_no={} 对应的终端手机号，使用 terminal_no 作为 phone", terminal_no);
            terminal_no.to_string()
        },
    };

    // 查询数据库中的协议版本（用于非 JT1078 指令）
    let db_version = sqlx::query_scalar::<_, String>(
        "SELECT COALESCE(protocol_version, 'JT808-2011') FROM vehicle_terminals \
         WHERE vehicle_id = $1::integer AND is_primary = true LIMIT 1",
    )
    .bind(terminal_no)
    .fetch_optional(pool)
    .await
    .ok()
    .flatten()
    .map(|v| match v.as_str() {
        "JT808-2019" => Jt808Version::V2019,
        "JT808-2013" => Jt808Version::V2013,
        _ => Jt808Version::V2011,
    })
    .unwrap_or_else(|| {
        // 尝试从 DCM 获取终端实际协商版本，确保兼容性
        let dcm = crate::device_connection::DeviceConnectionManager::global();
        dcm.resolve_device_version(&phone, None)
    });

    let dcm = crate::device_connection::DeviceConnectionManager::global();
    let dcm_key = crate::protocols::jt808::version::strip_leading_zeros(&phone);
    let dcm_version = dcm.resolve_device_version(&dcm_key, Some(db_version));

    let send_key =
        if !dcm_key.is_empty() && DeviceConnectionManager::global().is_connected(&dcm_key) {
            dcm_key
        } else {
            phone.clone()
        };

    // [P0 关键修复] 0x9101 实时音视频请求根据终端版本决定尝试顺序：
    // - V2019终端：先尝试V2019(20位手机号)，失败再尝试V2011(12位手机号)
    // - V2011/V2013终端或版本未知：先尝试V2011(12位手机号)，失败再尝试V2019(20位手机号)
    // 使用不同流水号避免终端忽略重复指令
    let versions_to_try: Vec<Jt808Version> = if msg_id == 0x9101 {
        match dcm_version {
            Jt808Version::V2019 => vec![Jt808Version::V2019, Jt808Version::V2011],
            _ => vec![Jt808Version::V2011, Jt808Version::V2019],
        }
    } else {
        vec![dcm_version]
    };

    let base_flow_no = next_flow_no();
    let is_jt1078 = is_jt1078_command(msg_id);

    for (idx, encode_version) in versions_to_try.iter().enumerate() {
        let flow_no = base_flow_no.wrapping_add(idx as u16);
        let encode_phone =
            crate::protocols::jt808::version::normalize_terminal_no_safe(&phone, *encode_version);

        let frame = match encode_jt808_frame(&encode_phone, flow_no, msg_id, body, *encode_version)
        {
            Ok(f) => f,
            Err(e) => {
                tracing::warn!(
                    "[JT1078-CMD] 编码 {} 帧失败(version={:?}): {:?}",
                    cmd_name,
                    encode_version,
                    e
                );
                continue;
            },
        };

        tracing::info!(
            "[JT1078-CMD] 发送 {} 指令(尝试{}): device={} phone={} encode_phone={} version={:?} is_jt1078={} dcm_key={} msg_id=0x{:04X} flow_no={} frame_len={}",
            cmd_name, idx + 1, terminal_no, phone, encode_phone, encode_version, is_jt1078, send_key, msg_id, flow_no, frame.len()
        );

        let frame_data = frame.clone();
        match DeviceConnectionManager::global().send_to(&send_key, frame) {
            Ok(()) => {
                let retry_engine =
                    crate::infrastructure::command_retry::CommandRetryEngine::global();
                retry_engine
                    .register_pending(&send_key, msg_id, flow_no, frame_data)
                    .await;
                tracing::info!(
                    "[JT1078-CMD] 指令已注册到重试引擎: device={} msg_id=0x{:04X} flow_no={}",
                    send_key,
                    msg_id,
                    flow_no
                );
                return Ok(format!("{}_{}_{}", cmd_name, terminal_no, flow_no));
            },
            Err(e) => {
                tracing::warn!(
                    "[JT1078-CMD] 发送失败(尝试{} version={:?}): {}",
                    idx + 1,
                    encode_version,
                    e
                );
                if idx < versions_to_try.len() - 1 {
                    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                }
            },
        }
    }

    Err(format!("{} 指令所有格式发送失败", cmd_name))
}

// 使用公共函数，已移至 protocols::jt1078::build_realtime_av_body

/// 构建 JT808 0x8801 摄像头立即拍摄请求体
fn build_camera_capture_body(channel: u8, interval: u16, _count: u8, quality: u8) -> Vec<u8> {
    let mut body = Vec::with_capacity(12);
    body.push(channel); // 通道 ID
    body.extend_from_slice(&0xFFFFu16.to_be_bytes()); // 拍摄命令
    body.extend_from_slice(&interval.to_be_bytes()); // 拍摄间隔
    body.push(0x00); // 保存标志: 0=实时上传
    body.push(0x02); // 分辨率: 0x02=720p
    body.push(quality); // 质量
    body.push(128); // 亮度
    body.push(64); // 对比度
    body.push(64); // 饱和度
    body.push(128); // 色度
    body
}

/// 构建 JT1078 0x9205 查询资源列表请求体
fn build_query_resource_body(channel: u8, resource_type: u8) -> Vec<u8> {
    let mut body = Vec::with_capacity(14);
    body.push(channel); // 通道 ID
                        // 开始时间: 2000-01-01 00:00:00 (BCD)
    body.extend_from_slice(&[0x00, 0x01, 0x01, 0x00, 0x00, 0x00]);
    // 结束时间: 2099-12-31 23:59:59 (BCD)
    body.extend_from_slice(&[0x99, 0x12, 0x31, 0x23, 0x59, 0x59]);
    body.push(0x00); // 报警标志: 全部
    body.push(resource_type); // 资源类型
    body.extend_from_slice(&0u16.to_be_bytes()); // 码流类型: 全部
    body.push(0x00); // 存储类型: 全部
    body
}

/// 构建 JT1078 0x9203 停止实时音视频传输请求体
fn build_stop_av_body(channel: u8, stream_type: u8) -> Vec<u8> {
    let mut body = Vec::with_capacity(2);
    body.push(channel); // 通道 ID
    body.push(stream_type); // 码流类型
    body
}

/// 构建 JT1078 0x9201 远程录像回放请求体
/// JT/T 1078-2016 §5.6 远程录像回放请求
/// 消息体：通道号(1) + 音视频类型(1) + 码流类型(1) + 存储器类型(1) + 回放方式(1) + 快进倍数(1) + 开始时间(6) + 结束时间(6) + IP长度(1) + IP(4) + TCP端口(2) + UDP端口(2)
fn build_replay_av_body(
    channel: u8,
    media_type: u8,
    stream_type: u8,
    storage_type: u8,
    mode: u8,
    factor: u8,
    start_time: &[u8; 6],
    end_time: &[u8; 6],
    server_ip: &str,
    tcp_port: u16,
    udp_port: u16,
) -> Vec<u8> {
    let ip_addr: std::net::Ipv4Addr = server_ip.parse().unwrap_or_else(|_| {
        tracing::warn!(
            "[JT1078-CMD] 无法解析服务器IP '{}' 为IPv4，回退到127.0.0.1",
            server_ip
        );
        std::net::Ipv4Addr::new(127, 0, 0, 1)
    });

    let mut body = Vec::with_capacity(30);
    body.push(channel);
    body.push(media_type);
    body.push(stream_type);
    body.push(storage_type);
    body.push(mode);
    body.push(factor);
    body.extend_from_slice(start_time);
    body.extend_from_slice(end_time);
    body.push(4u8); // IP长度
    body.extend_from_slice(&ip_addr.octets());
    body.extend_from_slice(&tcp_port.to_be_bytes());
    body.extend_from_slice(&udp_port.to_be_bytes());
    body
}

/// 构建 JT1078 0x9206 录像文件上传指令请求体
/// JT/T 1078-2016 §5.7 录像文件上传指令
fn build_file_upload_body(
    channel: u8,
    start_time: &[u8; 6],
    end_time: &[u8; 6],
    alarm_flag: u32,
    resource_type: u8,
    stream_type: u8,
    storage_type: u8,
    upload_mode: u8,
    ftp_ip: &[u8; 4],
    ftp_port: u16,
    ftp_username: &str,
    ftp_password: &str,
    ftp_file_path: &str,
) -> Vec<u8> {
    let mut body = Vec::with_capacity(64);
    body.push(channel);
    body.extend_from_slice(start_time);
    body.extend_from_slice(end_time);
    body.extend_from_slice(&alarm_flag.to_be_bytes());
    body.push(resource_type);
    body.push(stream_type);
    body.push(storage_type);
    body.push(upload_mode);
    body.extend_from_slice(ftp_ip);
    body.extend_from_slice(&ftp_port.to_be_bytes());
    body.push(ftp_username.len() as u8);
    body.extend_from_slice(ftp_username.as_bytes());
    body.push(ftp_password.len() as u8);
    body.extend_from_slice(ftp_password.as_bytes());
    body.push(ftp_file_path.len() as u8);
    body.extend_from_slice(ftp_file_path.as_bytes());
    body
}

/// 构建 JT1078 0x9208 报警附件上传指令请求体
/// T/GDRTA 等地方标准
fn build_alarm_attachment_upload_body(
    channel: u8,
    alarm_type: u8,
    alarm_time: &[u8; 6],
    attachment_type: u8,
    upload_mode: u8,
    server_ip: &str,
    server_port: u16,
) -> Vec<u8> {
    let ip_addr: std::net::Ipv4Addr = server_ip.parse().unwrap_or_else(|_| {
        tracing::warn!(
            "[JT1078-CMD] 无法解析服务器IP '{}' 为IPv4，回退到127.0.0.1",
            server_ip
        );
        std::net::Ipv4Addr::new(127, 0, 0, 1)
    });

    let mut body = Vec::with_capacity(20);
    body.push(channel);
    body.push(alarm_type);
    body.extend_from_slice(alarm_time);
    body.push(attachment_type);
    body.push(upload_mode);
    body.push(4u8); // IP长度
    body.extend_from_slice(&ip_addr.octets());
    body.extend_from_slice(&server_port.to_be_bytes());
    body
}

/// 构建 JT1078 0x9301 云台方向控制请求体
/// 方向值: 0=上, 1=下, 2=左, 3=右, 4=左上, 5=右上, 6=左下, 7=右下
/// 速度: 0-10
fn build_ptz_direction_body(channel: u8, direction: u8, speed: u8) -> Vec<u8> {
    vec![channel, direction.min(7), speed.min(10)]
}

/// 构建 JT1078 0x9302 云台方向停止请求体
fn build_ptz_direction_stop_body(channel: u8, direction: u8) -> Vec<u8> {
    vec![channel, direction.min(7)]
}

/// 构建 JT1078 0x9303 云台变倍控制请求体
/// 变倍值: 0=1x, 1=2x, 2=4x, 3=8x
fn build_ptz_zoom_body(channel: u8, zoom: u8) -> Vec<u8> {
    vec![channel, zoom.min(3)]
}

/// 构建 JT1078 0x9304 云台光圈控制请求体
fn build_ptz_iris_body(channel: u8, iris: u8) -> Vec<u8> {
    vec![channel, iris]
}

/// 构建 JT1078 0x9305 云台聚焦控制请求体
fn build_ptz_focus_body(channel: u8, focus: u8) -> Vec<u8> {
    vec![channel, focus]
}

/// 构建 JT1078 0x9306 云台预置位调用请求体
fn build_ptz_preset_body(channel: u8, preset_id: u16) -> Vec<u8> {
    let mut body = vec![channel];
    body.extend_from_slice(&preset_id.to_be_bytes());
    body
}

/// 将 "YYMMDDHHmmss" 字符串解析为 6 字节 BCD 数组
fn parse_bcd_time(s: &str) -> [u8; 6] {
    let mut result = [0u8; 6];
    let digits: Vec<u8> = s
        .chars()
        .filter(|c| c.is_ascii_digit())
        .take(12)
        .map(|c| c as u8 - b'0')
        .collect();
    for (i, pair) in digits.chunks(2).enumerate() {
        if pair.len() == 2 {
            result[i] = (pair[0] << 4) | pair[1];
        } else if pair.len() == 1 {
            result[i] = pair[0] << 4;
        }
    }
    result
}

// ============== 路由处理器 ==============

/// POST /api/jt1078/command/realtime-av
#[utoipa::path(
    post,
    path = "/api/jt1078/command/realtime-av",
    tag = "JT1078",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn request_realtime_av(
    body: web::Json<RealtimeAVRequest>,
    pool: web::Data<PgPool>,
) -> HttpResponse {
    // [P0 修复] 先提取 body 字段（web::Json 不可重复借用，提前解构）
    let terminal_no = body.terminal_no.clone();
    let channel = body.channel;
    let av_type = body.av_type;
    let stream_type = body.stream_type;
    let server_ip_req = body.server_ip.clone();
    let server_port_req = body.server_port;
    let frame_type_req = body.frame_type;
    let transport_strategy_req = body.transport_strategy.clone();

    let server_ip = server_ip_req.unwrap_or_else(get_server_ip);
    // 解析传输策略：请求参数 > 环境变量 > 默认 tcp_only（推流统一走 TCP 8988）
    let strategy = transport_strategy_req
        .as_deref()
        .map(|s| parse_transport_strategy(s))
        .unwrap_or_else(TransportStrategy::from_env);

    // 推流端口默认走 9788 专用视频端口，可通过环境变量覆盖
    let server_port =
        server_port_req.unwrap_or(crate::protocols::jt1078::DEFAULT_JT1078_TCP_PUSH_PORT);

    tracing::info!(
        "[JT1078] 实时音视频请求: device={} ch={} type={} stream={} frame_type={:?} strategy={} ip={}:{}",
        terminal_no, channel, av_type, stream_type,
        frame_type_req, strategy.as_str(), server_ip, server_port
    );

    // tcp_port 默认 9788（专用视频端口），通过 0x9101 告知终端推流目标端口
    let tcp_port: u16 = std::env::var("JT1078_COMMAND_TCP_PORT")
        .ok()
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(crate::protocols::jt1078::DEFAULT_JT1078_TCP_PUSH_PORT);
    // [P0 修复] 从环境变量读取报文格式(standard|enhanced|binary)，默认 standard
    let format = RealtimeAvFormat::from_env();
    // 帧类型：0=全部, 1=I帧, 2=非I帧
    let frame_type = frame_type_req.unwrap_or(0);

    // 首次发送：使用 strategy.initial_udp_port() 决定是否启用 UDP
    let initial_udp = strategy.initial_udp_port();
    let cmd_body = build_realtime_av_body(
        &server_ip,
        tcp_port,
        initial_udp,
        channel,
        av_type,
        stream_type,
        frame_type,
        format,
    );

    crate::utils::log::debug_event(
        "A",
        "0x9101 request prepared",
        serde_json::json!({
            "terminal_no": terminal_no,
            "channel": channel,
            "av_type": av_type,
            "stream_type": stream_type,
            "frame_type": frame_type,
            "transport_strategy": strategy.as_str(),
            "server_ip": server_ip,
            "tcp_port": tcp_port,
            "udp_port": initial_udp,
            "format": format.as_str(),
            "cmd_body_len": cmd_body.len(),
        }),
    );

    match send_jt808_command(
        pool.get_ref(),
        &terminal_no,
        0x9101,
        &cmd_body,
        "realtime_av",
    )
    .await
    {
        Ok(cmd_id) => {
            tracing::info!("[JT1078] 实时音视频指令已下发: {}", cmd_id);

            // [P0 增强] TCP→UDP 自动回退编排
            // 触发条件：策略为 AutoFallback，且初始发送的 udp_port=0（即纯 TCP 模式）
            if strategy == TransportStrategy::AutoFallback && initial_udp == 0 {
                // 防止对同一 device:channel 重复触发回退任务
                if fallback_registry::is_fallback_active(&terminal_no, channel) {
                    tracing::warn!(
                        "[JT1078-FALLBACK] device={}:{} 已有活跃的回退任务，跳过本次触发",
                        terminal_no,
                        channel
                    );
                } else {
                    // 解析首次指令的 flow_no（从 command_id 中提取）
                    let first_flow_no = cmd_id
                        .rsplit('_')
                        .next()
                        .and_then(|s| s.parse::<u16>().ok())
                        .unwrap_or(0);

                    let stream_id = format!("{}:{}", terminal_no, channel);
                    let request_id = format!(
                        "fb-{}-{}{:x}",
                        chrono::Utc::now().timestamp_millis(),
                        terminal_no,
                        rand_u32()
                    );

                    // 注册回退任务
                    fallback_registry::register(
                        request_id.clone(),
                        terminal_no.clone(),
                        channel,
                        stream_id.clone(),
                        strategy,
                        std::env::var("JT1078_FALLBACK_WAIT_SECS")
                            .ok()
                            .and_then(|s| s.parse::<u64>().ok())
                            .unwrap_or(crate::protocols::jt1078::DEFAULT_FALLBACK_WAIT_SECS),
                        first_flow_no,
                    );

                    let terminal_no_clone = terminal_no.clone();
                    let server_ip_clone = server_ip.clone();
                    let pool_clone = pool.get_ref().clone();
                    let format_clone = format;
                    let request_id_clone = request_id.clone();
                    let wait_secs = std::env::var("JT1078_FALLBACK_WAIT_SECS")
                        .ok()
                        .and_then(|s| s.parse::<u64>().ok())
                        .unwrap_or(crate::protocols::jt1078::DEFAULT_FALLBACK_WAIT_SECS);

                    tokio::spawn(async move {
                        schedule_tcp_udp_fallback(
                            terminal_no_clone,
                            stream_id,
                            server_ip_clone,
                            tcp_port,
                            channel,
                            av_type,
                            stream_type,
                            frame_type,
                            format_clone,
                            pool_clone,
                            wait_secs,
                            request_id_clone,
                        )
                        .await;
                    });

                    tracing::info!(
                        "[JT1078-FALLBACK] 📋 已注册回退任务: request_id={} device={}:{} wait={}s",
                        request_id,
                        terminal_no,
                        channel,
                        wait_secs
                    );
                }
            }

            HttpResponse::Ok().json(serde_json::json!({
                "success": true,
                "message": format!("已下发实时音视频请求到终端 {}（策略: {}）", terminal_no, strategy.as_str()),
                "command_id": cmd_id,
                "transport_strategy": strategy.as_str(),
                "fallback_active": strategy == TransportStrategy::AutoFallback && initial_udp == 0,
            }))
        },
        Err(e) => {
            tracing::error!("[JT1078] 实时音视频指令下发失败: {}", e);
            HttpResponse::InternalServerError().json(CommandResponse {
                success: false,
                message: format!("指令下发失败: {}", e),
                command_id: None,
            })
        },
    }
}

/// 简单的伪随机 u32（用于生成 request_id 后缀）
fn rand_u32() -> u32 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| (d.as_nanos() as u32).wrapping_mul(2654435761))
        .unwrap_or(0)
}

/// 解析传输策略字符串
fn parse_transport_strategy(s: &str) -> TransportStrategy {
    match s.trim().to_ascii_lowercase().as_str() {
        "tcp_only" | "tcp" => TransportStrategy::TcpOnly,
        "udp_only" | "udp" => TransportStrategy::UdpOnly,
        "both" | "dual" => TransportStrategy::Both,
        "auto_fallback" | "auto" | "fallback" => TransportStrategy::AutoFallback,
        _ => TransportStrategy::AutoFallback,
    }
}

/// TCP→UDP 自动回退编排器
///
/// 1. 等待 `wait_secs` 秒（每 1 秒轮询一次，更精准）
/// 2. 检查 `MediaHub.get_stream_stats(stream_id).total_frames` 是否 > 0
/// 3. 若仍为 0（TCP 推流未到达），自动重发 0x9101（udp_port=8988 统一网关，启用 UDP 推流）
///
/// 全程通过 `fallback_registry` 跟踪状态变化
#[allow(clippy::too_many_arguments)]
async fn schedule_tcp_udp_fallback(
    terminal_no: String,
    stream_id: String,
    server_ip: String,
    tcp_port: u16,
    channel: u8,
    av_type: u8,
    stream_type: u8,
    frame_type: u8,
    format: RealtimeAvFormat,
    pool: PgPool,
    wait_secs: u64,
    request_id: String,
) {
    use std::time::Duration;
    use tokio::time::sleep;

    tracing::info!(
        "[JT1078-FALLBACK] ⏱️  request={} 等待 {} 秒后检查 {} 是否收到视频帧...",
        request_id,
        wait_secs,
        stream_id
    );

    // 轮询式检测：每 1 秒检查一次，最多 wait_secs 次
    let media_hub = crate::video::media_hub::MediaHub::global();
    let mut frame_count: u64 = 0;
    for elapsed in 1..=wait_secs {
        sleep(Duration::from_secs(1)).await;
        frame_count = media_hub
            .get_stream_stats(&stream_id)
            .await
            .map(|s| s.total_frames)
            .unwrap_or(0);
        if frame_count > 0 {
            tracing::info!(
                "[JT1078-FALLBACK] ⏱️  request={} 第 {} 秒检测到 {} 帧",
                request_id,
                elapsed,
                frame_count
            );
            break;
        }
    }

    if frame_count > 0 {
        tracing::info!(
            "[JT1078-FALLBACK] ✅ request={} {} 已收到 {} 帧，TCP 推流成功，无需回退",
            request_id,
            stream_id,
            frame_count
        );
        fallback_registry::update_status(
            &terminal_no,
            channel,
            FallbackStatus::TcpSucceeded,
            Some(format!("已收到 {} 帧", frame_count)),
        );
        return;
    }

    tracing::warn!(
        "[JT1078-FALLBACK] ⚠️ request={} {} 在 {} 秒内未收到任何视频帧，自动尝试 UDP 回退",
        request_id,
        stream_id,
        wait_secs
    );

    // 重新发送 0x9101，启用 UDP
    let fallback_udp = crate::protocols::jt1078::DEFAULT_JT1078_UDP_PUSH_PORT;
    let cmd_body = build_realtime_av_body(
        &server_ip,
        tcp_port,
        fallback_udp,
        channel,
        av_type,
        stream_type,
        frame_type,
        format,
    );

    match send_jt808_command(
        &pool,
        &terminal_no,
        0x9101,
        &cmd_body,
        "realtime_av_fallback",
    )
    .await
    {
        Ok(cmd_id) => {
            // 记录回退指令的 flow_no
            if let Some(flow_no) = cmd_id
                .rsplit('_')
                .next()
                .and_then(|s| s.parse::<u16>().ok())
            {
                fallback_registry::record_fallback_flow_no(&terminal_no, channel, flow_no);
            }
            fallback_registry::update_status(
                &terminal_no,
                channel,
                FallbackStatus::UdpFallbackTriggered,
                Some(format!("回退指令: {}", cmd_id)),
            );
            tracing::info!(
                "[JT1078-FALLBACK] ✅ request={} UDP 回退指令已下发: {} (udp_port={})",
                request_id,
                cmd_id,
                fallback_udp
            );
        },
        Err(e) => {
            fallback_registry::update_status(
                &terminal_no,
                channel,
                FallbackStatus::UdpFallbackFailed,
                Some(e.clone()),
            );
            tracing::error!(
                "[JT1078-FALLBACK] ❌ request={} UDP 回退指令下发失败: {}",
                request_id,
                e
            );
        },
    }
}

/// POST /api/jt1078/command/camera-capture
#[utoipa::path(
    post,
    path = "/api/jt1078/command/camera-capture",
    tag = "JT1078",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn camera_capture(
    body: web::Json<CameraCaptureRequest>,
    pool: web::Data<PgPool>,
) -> HttpResponse {
    let count = body.count.unwrap_or(1);
    let interval = body.interval.unwrap_or(5);
    let quality = body.quality.unwrap_or(5);

    tracing::info!(
        "[JT1078] 拍照请求: device={} ch={} count={} interval={}s quality={}",
        body.terminal_no,
        body.channel,
        count,
        interval,
        quality
    );

    let cmd_body = build_camera_capture_body(body.channel, interval, count, quality);

    match send_jt808_command(
        pool.get_ref(),
        &body.terminal_no,
        0x8801,
        &cmd_body,
        "camera_capture",
    )
    .await
    {
        Ok(cmd_id) => HttpResponse::Ok().json(CommandResponse {
            success: true,
            message: format!("已下发拍照请求到终端 {}", body.terminal_no),
            command_id: Some(cmd_id),
        }),
        Err(e) => {
            tracing::error!("[JT1078] 拍照指令下发失败: {}", e);
            HttpResponse::InternalServerError().json(CommandResponse {
                success: false,
                message: format!("指令下发失败: {}", e),
                command_id: None,
            })
        },
    }
}

/// POST /api/jt1078/command/query-resource
#[utoipa::path(
    post,
    path = "/api/jt1078/command/query-resource",
    tag = "JT1078",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn query_resources(
    body: web::Json<ResourceQueryRequest>,
    pool: web::Data<PgPool>,
) -> HttpResponse {
    let resource_type = body.resource_type.unwrap_or(0);

    tracing::info!(
        "[JT1078] 资源查询: device={} type={}",
        body.terminal_no,
        resource_type
    );

    let channel = body.channel.unwrap_or(1).clamp(1, 8); // P0: 支持多通道(1-8)
    let cmd_body = build_query_resource_body(channel, resource_type);

    match send_jt808_command(
        pool.get_ref(),
        &body.terminal_no,
        0x9205,
        &cmd_body,
        "query_resource",
    )
    .await
    {
        Ok(cmd_id) => HttpResponse::Ok().json(CommandResponse {
            success: true,
            message: format!("已下发资源查询到终端 {}", body.terminal_no),
            command_id: Some(cmd_id),
        }),
        Err(e) => {
            tracing::error!("[JT1078] 资源查询指令下发失败: {}", e);
            HttpResponse::InternalServerError().json(CommandResponse {
                success: false,
                message: format!("指令下发失败: {}", e),
                command_id: None,
            })
        },
    }
}

/// POST /api/jt1078/command/stream-control
#[utoipa::path(
    post,
    path = "/api/jt1078/command/stream-control",
    tag = "JT1078",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn stream_control(
    body: web::Json<StreamControlRequest>,
    pool: web::Data<PgPool>,
) -> HttpResponse {
    tracing::info!(
        "[JT1078] 流控制: device={} ch={} cmd={} val={:?}",
        body.terminal_no,
        body.channel,
        body.command,
        body.value
    );

    let (msg_id, cmd_body) = match body.command.as_str() {
        "stop" => {
            let body = build_stop_av_body(body.channel, 0);
            (0x9102u16, body)
        },
        "start" => {
            let server_ip = get_server_ip();
            let tcp_port: u16 = std::env::var("JT1078_COMMAND_TCP_PORT")
                .ok()
                .and_then(|s| s.parse::<u16>().ok())
                .unwrap_or(crate::protocols::jt1078::DEFAULT_JT1078_TCP_PUSH_PORT);
            // [8988统一网关] TCP 8988 推流，UDP 禁用(0)，frame_type=0 默认全部帧
            let body = build_realtime_av_body(
                &server_ip,
                tcp_port,
                0,
                body.channel,
                2,
                0,
                0,
                RealtimeAvFormat::from_env(),
            );
            (0x9101u16, body)
        },
        "switch" => {
            let stream_type = body.value.unwrap_or(0.0) as u8;
            let cmd_body = vec![body.channel, stream_type];
            (0x9102u16, cmd_body)
        },
        _ => {
            return HttpResponse::BadRequest().json(CommandResponse {
                success: false,
                message: format!("不支持的流控制命令: {}", body.command),
                command_id: None,
            });
        },
    };

    match send_jt808_command(
        pool.get_ref(),
        &body.terminal_no,
        msg_id,
        &cmd_body,
        "stream_control",
    )
    .await
    {
        Ok(cmd_id) => HttpResponse::Ok().json(CommandResponse {
            success: true,
            message: format!(
                "已下发 {} 流控制指令到终端 {}",
                body.command, body.terminal_no
            ),
            command_id: Some(cmd_id),
        }),
        Err(e) => {
            tracing::error!("[JT1078] 流控制指令下发失败: {}", e);
            HttpResponse::InternalServerError().json(CommandResponse {
                success: false,
                message: format!("指令下发失败: {}", e),
                command_id: None,
            })
        },
    }
}

/// GET /api/jt1078/command/audio-start/{terminal_no}
#[utoipa::path(
    get,
    path = "/api/jt1078/command/audio-start/{terminal_no}",
    tag = "JT1078",
    params(("terminal_no" = String, Path, description = "终端编号")),
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn start_audio_intercom(
    path: web::Path<String>,
    pool: web::Data<PgPool>,
) -> HttpResponse {
    let terminal_no = path.into_inner();
    tracing::info!("[JT1078] 启动音频对讲: device={}", terminal_no);

    // 音频对讲使用 0x9101 实时音视频请求
    // [P0修复] av_type=2 表示双向对讲音频 (JT/T 1078-2016: 0=音视频 1=视频 2=双向对讲 3=音频(监听))
    let server_ip = get_server_ip();
    // tcp_port=0 表示复用 JT808 指令通道(8988)，UDP 禁用(0)
    let cmd_body = build_realtime_av_body(&server_ip, 0, 0, 1, 2, 0, 0, RealtimeAvFormat::Standard);

    match send_jt808_command(
        pool.get_ref(),
        &terminal_no,
        0x9101,
        &cmd_body,
        "audio_start",
    )
    .await
    {
        Ok(cmd_id) => HttpResponse::Ok().json(CommandResponse {
            success: true,
            message: format!("已发起音频对讲请求到终端 {}", terminal_no),
            command_id: Some(cmd_id),
        }),
        Err(e) => {
            tracing::error!("[JT1078] 音频对讲指令下发失败: {}", e);
            HttpResponse::InternalServerError().json(CommandResponse {
                success: false,
                message: format!("指令下发失败: {}", e),
                command_id: None,
            })
        },
    }
}

/// GET /api/jt1078/command/audio-stop/{terminal_no}
#[utoipa::path(
    get,
    path = "/api/jt1078/command/audio-stop/{terminal_no}",
    tag = "JT1078",
    params(("terminal_no" = String, Path, description = "终端编号")),
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn stop_audio_intercom(path: web::Path<String>, pool: web::Data<PgPool>) -> HttpResponse {
    let terminal_no = path.into_inner();
    tracing::info!("[JT1078] 停止音频对讲: device={}", terminal_no);

    let cmd_body = build_stop_av_body(1, 0);

    match send_jt808_command(
        pool.get_ref(),
        &terminal_no,
        0x9102,
        &cmd_body,
        "audio_stop",
    )
    .await
    {
        Ok(cmd_id) => HttpResponse::Ok().json(CommandResponse {
            success: true,
            message: format!("已停止终端 {} 的音频对讲", terminal_no),
            command_id: Some(cmd_id),
        }),
        Err(e) => {
            tracing::error!("[JT1078] 停止音频对讲指令下发失败: {}", e);
            HttpResponse::InternalServerError().json(CommandResponse {
                success: false,
                message: format!("指令下发失败: {}", e),
                command_id: None,
            })
        },
    }
}

/// POST /api/jt1078/command/replay-av
#[utoipa::path(
    post,
    path = "/api/jt1078/command/replay-av",
    tag = "JT1078",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn replay_av(body: web::Json<ReplayAVRequest>, pool: web::Data<PgPool>) -> HttpResponse {
    let channel = body.channel;
    let media_type = body.media_type.unwrap_or(0); // 音视频
    let stream_type = body.stream_type.unwrap_or(0); // 主码流
    let storage_type = body.storage_type.unwrap_or(0); // 主存储器
    let mode = body.mode.unwrap_or(0); // 正常回放
    let factor = body.factor.unwrap_or(1); // 1倍速

    let server_ip = body.server_ip.clone().unwrap_or_else(get_server_ip);
    let tcp_port = body
        .tcp_port
        .unwrap_or(crate::protocols::jt1078::DEFAULT_JT1078_TCP_PUSH_PORT);
    let udp_port = body.udp_port.unwrap_or(0);

    // 解析时间，默认最近1小时
    let start_time = body.start_time.as_deref().unwrap_or("260714120000");
    let end_time = body.end_time.as_deref().unwrap_or("260714130000");
    let start_bcd = parse_bcd_time(start_time);
    let end_bcd = parse_bcd_time(end_time);

    tracing::info!(
        "[JT1078] 远程录像回放: device={} ch={} media_type={} stream={} storage={} mode={} factor={} time={}-{} ip={}:{}",
        body.terminal_no, channel, media_type, stream_type, storage_type, mode, factor,
        start_time, end_time, server_ip, udp_port
    );

    let cmd_body = build_replay_av_body(
        channel,
        media_type,
        stream_type,
        storage_type,
        mode,
        factor,
        &start_bcd,
        &end_bcd,
        &server_ip,
        tcp_port,
        udp_port,
    );

    match send_jt808_command(
        pool.get_ref(),
        &body.terminal_no,
        0x9201,
        &cmd_body,
        "replay_av",
    )
    .await
    {
        Ok(cmd_id) => HttpResponse::Ok().json(CommandResponse {
            success: true,
            message: format!("已下发远程录像回放请求到终端 {}", body.terminal_no),
            command_id: Some(cmd_id),
        }),
        Err(e) => {
            tracing::error!("[JT1078] 远程录像回放指令下发失败: {}", e);
            HttpResponse::InternalServerError().json(CommandResponse {
                success: false,
                message: format!("指令下发失败: {}", e),
                command_id: None,
            })
        },
    }
}

/// POST /api/jt1078/command/file-upload
#[utoipa::path(
    post,
    path = "/api/jt1078/command/file-upload",
    tag = "JT1078",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn file_upload(
    body: web::Json<FileUploadRequest>,
    pool: web::Data<PgPool>,
) -> HttpResponse {
    let channel = body.channel;
    let alarm_flag = body.alarm_flag.unwrap_or(0);
    let resource_type = body.resource_type.unwrap_or(0);
    let stream_type = body.stream_type.unwrap_or(0);
    let storage_type = body.storage_type.unwrap_or(0);
    let upload_mode = body.upload_mode.unwrap_or(0);

    // 解析时间，默认最近1小时
    let start_time = body.start_time.as_deref().unwrap_or("260714120000");
    let end_time = body.end_time.as_deref().unwrap_or("260714130000");
    let start_bcd = parse_bcd_time(start_time);
    let end_bcd = parse_bcd_time(end_time);

    // FTP 服务器配置
    let default_ip = get_server_ip();
    let ftp_ip: std::net::Ipv4Addr = body
        .ftp_server_ip
        .as_deref()
        .unwrap_or(&default_ip)
        .parse()
        .unwrap_or_else(|_| {
            tracing::warn!("[JT1078] FTP IP 解析失败，回退到 {}", default_ip);
            std::net::Ipv4Addr::new(127, 0, 0, 1)
        });
    let ftp_port = body.ftp_server_port.unwrap_or(21);
    let ftp_username = body.ftp_username.as_deref().unwrap_or("admin");
    let ftp_password = body.ftp_password.as_deref().unwrap_or("admin123");
    let ftp_file_path = body.ftp_file_path.as_deref().unwrap_or("/upload/");

    tracing::info!(
        "[JT1078] 录像文件上传(0x9206): device={} ch={} time={}-{} alarm={} resource={} stream={} storage={} mode={} ftp={}:{}",
        body.terminal_no, channel, start_time, end_time, alarm_flag, resource_type,
        stream_type, storage_type, upload_mode, ftp_ip, ftp_port
    );

    let cmd_body = build_file_upload_body(
        channel,
        &start_bcd,
        &end_bcd,
        alarm_flag,
        resource_type,
        stream_type,
        storage_type,
        upload_mode,
        &ftp_ip.octets(),
        ftp_port,
        ftp_username,
        ftp_password,
        ftp_file_path,
    );

    match send_jt808_command(
        pool.get_ref(),
        &body.terminal_no,
        0x9206,
        &cmd_body,
        "file_upload",
    )
    .await
    {
        Ok(cmd_id) => HttpResponse::Ok().json(CommandResponse {
            success: true,
            message: format!("已下发录像文件上传指令(0x9206)到终端 {}", body.terminal_no),
            command_id: Some(cmd_id),
        }),
        Err(e) => {
            tracing::error!("[JT1078] 录像文件上传指令下发失败: {}", e);
            HttpResponse::InternalServerError().json(CommandResponse {
                success: false,
                message: format!("指令下发失败: {}", e),
                command_id: None,
            })
        },
    }
}

/// POST /api/jt1078/command/alarm-attachment-upload
#[utoipa::path(
    post,
    path = "/api/jt1078/command/alarm-attachment-upload",
    tag = "JT1078",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn alarm_attachment_upload(
    body: web::Json<AlarmAttachmentUploadRequest>,
    pool: web::Data<PgPool>,
) -> HttpResponse {
    let channel = body.channel;
    let alarm_type = body.alarm_type.unwrap_or(0);
    let attachment_type = body.attachment_type.unwrap_or(0);
    let upload_mode = body.upload_mode.unwrap_or(0);

    let server_ip = body.server_ip.clone().unwrap_or_else(get_server_ip);
    let server_port = body.server_port.unwrap_or(8080);

    // 解析报警时间
    let alarm_time = body.alarm_time.as_deref().unwrap_or("260714120000");
    let alarm_bcd = parse_bcd_time(alarm_time);

    tracing::info!(
        "[JT1078] 报警附件上传(0x9208): device={} ch={} alarm_type={} attach_type={} time={} mode={} ip={}:{}",
        body.terminal_no, channel, alarm_type, attachment_type, alarm_time, upload_mode, server_ip, server_port
    );

    let cmd_body = build_alarm_attachment_upload_body(
        channel,
        alarm_type,
        &alarm_bcd,
        attachment_type,
        upload_mode,
        &server_ip,
        server_port,
    );

    match send_jt808_command(
        pool.get_ref(),
        &body.terminal_no,
        0x9208,
        &cmd_body,
        "alarm_attachment_upload",
    )
    .await
    {
        Ok(cmd_id) => HttpResponse::Ok().json(CommandResponse {
            success: true,
            message: format!("已下发报警附件上传指令(0x9208)到终端 {}", body.terminal_no),
            command_id: Some(cmd_id),
        }),
        Err(e) => {
            tracing::error!("[JT1078] 报警附件上传指令下发失败: {}", e);
            HttpResponse::InternalServerError().json(CommandResponse {
                success: false,
                message: format!("指令下发失败: {}", e),
                command_id: None,
            })
        },
    }
}

/// POST /api/jt1078/command/ptz
/// 云台控制命令 (0x9301-0x9306)
#[utoipa::path(
    post,
    path = "/api/jt1078/command/ptz",
    tag = "JT1078",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn ptz_control(
    body: web::Json<PtzControlRequest>,
    pool: web::Data<PgPool>,
) -> HttpResponse {
    let terminal_no = body.terminal_no.clone();
    let channel = body.channel;

    tracing::info!(
        "[JT1078-PTZ] 云台控制: device={} ch={} cmd={}",
        terminal_no,
        channel,
        body.command
    );

    let (msg_id, cmd_body, cmd_name) = match body.command.as_str() {
        "direction" => {
            let dir = body.direction.unwrap_or(0);
            let speed = body.speed.unwrap_or(5);
            let b = build_ptz_direction_body(channel, dir, speed);
            (0x9301u16, b, "ptz_direction")
        },
        "direction_stop" => {
            let dir = body.direction.unwrap_or(0);
            let b = build_ptz_direction_stop_body(channel, dir);
            (0x9302u16, b, "ptz_direction_stop")
        },
        "zoom" => {
            let zoom = body.zoom.unwrap_or(0);
            let b = build_ptz_zoom_body(channel, zoom);
            (0x9303u16, b, "ptz_zoom")
        },
        "iris" => {
            let iris = body.iris.unwrap_or(0);
            let b = build_ptz_iris_body(channel, iris);
            (0x9304u16, b, "ptz_iris")
        },
        "focus" => {
            let focus = body.focus.unwrap_or(0);
            let b = build_ptz_focus_body(channel, focus);
            (0x9305u16, b, "ptz_focus")
        },
        "preset" => {
            let preset_id = body.preset_id.unwrap_or(1);
            let b = build_ptz_preset_body(channel, preset_id);
            (0x9306u16, b, "ptz_preset")
        },
        _ => {
            return HttpResponse::BadRequest().json(CommandResponse {
                success: false,
                message: format!("未知的云台控制命令: {}", body.command),
                command_id: None,
            });
        },
    };

    match send_jt808_command(pool.get_ref(), &terminal_no, msg_id, &cmd_body, cmd_name).await {
        Ok(cmd_id) => HttpResponse::Ok().json(CommandResponse {
            success: true,
            message: format!("云台指令 {} 已下发到终端 {}", cmd_name, terminal_no),
            command_id: Some(cmd_id),
        }),
        Err(e) => HttpResponse::InternalServerError().json(CommandResponse {
            success: false,
            message: format!("{} 下发失败: {}", cmd_name, e),
            command_id: None,
        }),
    }
}

/// GET /api/jt1078/command/fallback-status
/// 查询所有活跃的 TCP→UDP 回退任务状态
#[utoipa::path(
    get,
    path = "/api/jt1078/command/fallback-status",
    tag = "JT1078",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn list_fallback_status() -> HttpResponse {
    let records = fallback_registry::list_all();
    HttpResponse::Ok().json(serde_json::json!({
        "success": true,
        "count": records.len(),
        "records": records,
    }))
}

/// GET /api/jt1078/command/fallback-status/{terminal_no}/{channel}
/// 查询指定设备通道的回退状态
#[utoipa::path(
    get,
    path = "/api/jt1078/command/fallback-status/{terminal_no}/{channel}",
    tag = "JT1078",
    params(
        ("terminal_no" = String, Path, description = "终端编号"),
        ("channel" = String, Path, description = "通道号")
    ),
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_fallback_status(path: web::Path<(String, u8)>) -> HttpResponse {
    let (terminal_no, channel) = path.into_inner();
    match fallback_registry::get(&terminal_no, channel) {
        Some(rec) => HttpResponse::Ok().json(serde_json::json!({
            "success": true,
            "record": rec,
        })),
        None => HttpResponse::Ok().json(serde_json::json!({
            "success": true,
            "record": null,
            "message": format!("device={}:{} 无回退记录", terminal_no, channel),
        })),
    }
}

/// 注册 JT1078 命令交互路由
pub fn configure_jt1078_command_routes(cfg: &mut web::ServiceConfig) {
    cfg.service(
        web::scope("/api/jt1078/command")
            .route("/realtime-av", web::post().to(request_realtime_av))
            .route("/camera-capture", web::post().to(camera_capture))
            .route("/query-resource", web::post().to(query_resources))
            .route("/stream-control", web::post().to(stream_control))
            .route("/audio-start/{terminal_no}", web::get().to(start_audio_intercom))
            .route("/audio-stop/{terminal_no}", web::get().to(stop_audio_intercom))
            .route("/replay-av", web::post().to(replay_av))
            .route("/file-upload", web::post().to(file_upload))
            .route("/alarm-attachment-upload", web::post().to(alarm_attachment_upload))
            .route("/ptz", web::post().to(ptz_control))
            // 回退状态查询
            .route("/fallback-status", web::get().to(list_fallback_status))
            .route(
                "/fallback-status/{terminal_no}/{channel}",
                web::get().to(get_fallback_status),
            ),
    );
}

/// 终端上线后自动查询视频通道数
/// 在终端完成 JT808 注册(0x0100)和鉴权(0x0102)后调用
/// 下发 0x9205 查询资源列表指令，获取终端实际支持的通道数
pub async fn query_resources_online(terminal_no: &str) {
    tracing::info!(
        "[JT1078] 终端上线后自动查询资源: device={}",
        terminal_no
    );

    // 获取数据库连接池
    let pool = crate::database::read_write_pool::get_read_write_pool().read_pool().clone();

    // 对通道 1 发送 0x9205 查询，获取实际通道数
    let cmd_body = build_query_resource_body(1, 0); // resource_type=0 表示所有资源类型
    
    match send_jt808_command(
        &pool,
        terminal_no,
        0x9205,
        &cmd_body,
        "query_resource_online",
    )
    .await
    {
        Ok(cmd_id) => {
            tracing::info!(
                "[JT1078] 终端上线资源查询指令已下发: device={}, cmd_id={}",
                terminal_no, cmd_id
            );
            // 注意：实际通道数需要等待终端回复 0x1205 后解析
            // 通道数解析逻辑在协议处理器中完成，结果写入数据库
        }
        Err(e) => {
            tracing::warn!(
                "[JT1078] 终端上线资源查询指令下发失败: device={}, error={}",
                terminal_no, e
            );
            // 下发失败不影响终端上线流程，仅记录警告
        }
    }
}
