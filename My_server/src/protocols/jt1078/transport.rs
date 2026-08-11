// JT1078 传输策略、回退注册表与 0x9101 报文构建
//
// 从 protocols/jt1078.rs 拆出的子模块。
// 包含 RealtimeAvFormat、TransportStrategy、fallback_registry、build_realtime_av_body。

use serde::{Deserialize, Serialize};

/// 0x9101 实时音视频请求报文格式模式
///
/// 不同厂商固件对 0x9101 报文体的 IP 字段格式有差异，本枚举用于在标准格式和旧版二进制回退之间切换。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RealtimeAvFormat {
    /// **JT/T 1078-2016 §5.5.1 标准变长格式（默认）**
    ///
    /// 消息体结构（共 N+8 字节）：
    /// | 字段       | 长度 | 说明                                       |
    /// |------------|------|--------------------------------------------|
    /// | IP长度     | 1B   | 后续 IP 字符串字节数                       |
    /// | 服务器IP   | N B  | ASCII 字符串，如 `"115.231.221.70"`        |
    /// | TCP 端口   | 2B   | 大端，0 = 复用 JT808 指令通道（默认）      |
    /// | UDP 端口   | 2B   | 大端，设备推流目标端口（默认 9788）        |
    /// | 通道号     | 1B   | 逻辑通道号（1-8）                          |
    /// | AV 类型    | 1B   | 0=音视频, 1=视频, 2=双向对讲, 3=音频(监听) |
    /// | 码流类型   | 1B   | 0=主码流(H.264), 1=子码流                  |
    Standard,

    /// **T/GDRTA 002-2019 增强变长格式（标准格式 + 帧类型字段）**
    ///
    /// 在 `Standard` 格式末尾追加 1 字节 **帧类型**：
    /// - 0 = 全部帧（默认）
    /// - 1 = 仅 I 帧（关键帧，用于低带宽缩略图场景）
    /// - 2 = 仅非 I 帧
    ///
    /// 适用于支持增强协议的地方标准终端（如广东/上海/江苏等省级 JT1078 扩展版）。
    /// **注意**：严格按 JT/T 1078-2016 实现的终端可能拒绝该额外字节。
    StandardEnhanced,

    /// **旧版固件回退：11 字节定长（4 字节二进制 IP）**
    ///
    /// 适用于不支持变长 IP 字符串的旧版终端固件。
    /// 消息体结构（共 11 字节）：
    /// | 字段       | 长度 | 说明                                       |
    /// |------------|------|--------------------------------------------|
    /// | 服务器IP   | 4B   | IPv4 二进制，大端序                        |
    /// | TCP 端口   | 2B   | 大端                                       |
    /// | UDP 端口   | 2B   | 大端                                       |
    /// | 通道号     | 1B   | 逻辑通道号                                |
    /// | AV 类型    | 1B   | 0=音视频, 1=视频, 2=双向对讲, 3=音频(监听) |
    /// | 码流类型   | 1B   | 0=主码流, 1=子码流                         |
    Binary,

    /// **二进制回退 + 帧类型字段（12 字节）**
    ///
    /// 旧版固件回退路径，附加帧类型字段。
    BinaryEnhanced,
}

impl Default for RealtimeAvFormat {
    fn default() -> Self {
        // 默认走 JT1078-2016 标准变长格式
        Self::Standard
    }
}

impl RealtimeAvFormat {
    /// 从环境变量 `JT1078_9101_FORMAT` 解析格式模式
    ///
    /// 取值：
    /// - `standard` (默认)：JT/T 1078-2016 §5.5.1 标准变长
    /// - `standard_enhanced` / `enhanced` / `gdrta`：T/GDRTA 002-2019 增强（带帧类型）
    /// - `binary` / `fallback` / `legacy` / `11byte`：11 字节二进制回退
    /// - `binary_enhanced` / `binary_enhanced_fallback`：12 字节二进制 + 帧类型
    ///
    /// 大小写不敏感，未设置时返回 `Standard`。
    pub fn from_env() -> Self {
        let raw = std::env::var("JT1078_9101_FORMAT")
            .ok()
            .map(|s| s.trim().to_ascii_lowercase());
        match raw.as_deref() {
            Some("standard") | None => Self::Standard,
            Some("standard_enhanced") | Some("enhanced") | Some("gdrta") | Some("t-gdrta-002") => {
                Self::StandardEnhanced
            },
            Some("binary") | Some("fallback") | Some("legacy") | Some("11byte") => Self::Binary,
            Some("binary_enhanced") | Some("binary_enhanced_fallback") => Self::BinaryEnhanced,
            _ => Self::Standard,
        }
    }

    /// 简短的格式描述（用于日志）
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::StandardEnhanced => "standard_enhanced",
            Self::Binary => "binary",
            Self::BinaryEnhanced => "binary_enhanced",
        }
    }

    /// 该格式是否包含帧类型字段
    pub fn has_frame_type(&self) -> bool {
        matches!(self, Self::StandardEnhanced | Self::BinaryEnhanced)
    }
}

/// 默认的推流 UDP 端口（JT1078 专用视频端口 9788）
pub const DEFAULT_JT1078_UDP_PUSH_PORT: u16 = 9788;

/// 默认的 JT1078 推流 TCP 端口（JT1078 专用视频端口 9788）
pub const DEFAULT_JT1078_TCP_PUSH_PORT: u16 = 9788;

/// 默认的 0x9101 推流 TCP→UDP 回退等待时长（秒）
/// 在此时间内若未收到任何视频帧，则发送回退指令（UDP 模式）
pub const DEFAULT_FALLBACK_WAIT_SECS: u64 = 5;

/// TCP/UDP 推流选择策略
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransportStrategy {
    /// **仅 TCP**（默认）：`tcp_port=9788`，`udp_port=0`
    /// 强制终端向专用视频端口 9788 发起 TCP 推流
    TcpOnly,

    /// **仅 UDP**：`tcp_port=9788`（TCP 后备），`udp_port=9788`
    /// 提示终端使用 UDP 向 9788 推流
    UdpOnly,

    /// **TCP + UDP 同时**：`tcp_port=9788, udp_port=9788`
    /// 由终端自行选择传输方式（大多数终端选择 TCP）
    Both,

    /// **TCP 优先 + UDP 自动回退**
    /// 1. 先发 0x9101（`udp_port=0` TCP 唯一）
    /// 2. 等待 N 秒（默认 5s）
    /// 3. 若 `MediaHub` 中流 `total_frames == 0`，自动重发 0x9101（`udp_port=9788`）
    AutoFallback,
}

impl Default for TransportStrategy {
    fn default() -> Self {
        // 默认仅 TCP，推流走 9788 专用视频端口
        Self::TcpOnly
    }
}

impl TransportStrategy {
    /// 从环境变量 `JT1078_TRANSPORT_STRATEGY` 解析策略
    /// 取值：`tcp_only` (默认) | `udp_only` | `both` | `auto_fallback`
    pub fn from_env() -> Self {
        let raw = std::env::var("JT1078_TRANSPORT_STRATEGY")
            .ok()
            .map(|s| s.trim().to_ascii_lowercase());
        match raw.as_deref() {
            Some("tcp_only") | Some("tcp") => Self::TcpOnly,
            Some("udp_only") | Some("udp") => Self::UdpOnly,
            Some("both") | Some("dual") => Self::Both,
            Some("auto_fallback") | Some("auto") | Some("fallback") => Self::AutoFallback,
            _ => Self::TcpOnly,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::TcpOnly => "tcp_only",
            Self::UdpOnly => "udp_only",
            Self::Both => "both",
            Self::AutoFallback => "auto_fallback",
        }
    }

    /// 根据策略计算首次发送的 udp_port 值
    pub fn initial_udp_port(&self) -> u16 {
        match self {
            // TCP 优先：先禁用 UDP
            Self::TcpOnly | Self::AutoFallback => 0,
            // UDP 优先或双传输：使用 8988 统一网关
            Self::UdpOnly | Self::Both => DEFAULT_JT1078_UDP_PUSH_PORT,
        }
    }

    /// 回退时的 udp_port 值（仅 AutoFallback 使用）
    pub fn fallback_udp_port(&self) -> u16 {
        DEFAULT_JT1078_UDP_PUSH_PORT
    }
}

/// 0x9101 自动回退状态（TCP→UDP）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum FallbackStatus {
    /// 等待 N 秒（监控 TCP 推流是否到达）
    Monitoring,
    /// TCP 推流成功，无需回退
    TcpSucceeded,
    /// TCP 推流失败，已自动发送 UDP 回退指令
    UdpFallbackTriggered,
    /// UDP 回退指令也失败
    UdpFallbackFailed,
    /// 回退任务异常
    Error,
}

/// 0x9101 自动回退记录（单次请求的回退状态）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FallbackRecord {
    /// 唯一请求 ID（UUID v4）
    pub request_id: String,
    /// 设备/终端 ID
    pub terminal_no: String,
    /// 通道号
    pub channel: u8,
    /// 流 ID
    pub stream_id: String,
    /// 传输策略
    pub strategy: TransportStrategy,
    /// 当前状态
    pub status: FallbackStatus,
    /// 首次发送时间戳（毫秒）
    pub first_sent_at: i64,
    /// TCP 推流成功时间戳（毫秒，None 表示未成功）
    pub tcp_success_at: Option<i64>,
    /// UDP 回退发送时间戳（毫秒，None 表示未发送）
    pub udp_fallback_at: Option<i64>,
    /// 等待秒数
    pub wait_secs: u64,
    /// 首次指令的 flow_no
    pub first_flow_no: u16,
    /// 回退指令的 flow_no（None 表示未发送）
    pub fallback_flow_no: Option<u16>,
    /// 附加信息（错误消息等）
    pub note: Option<String>,
}

/// 全局回退注册表（懒加载单例）
///
/// 记录所有活跃的 TCP→UDP 回退任务，防止对同一 device:channel 重复触发回退。
/// 状态变更通过 Arc<Mutex<...>> 暴露给查询 API。
pub mod fallback_registry {
    use super::{FallbackRecord, FallbackStatus, TransportStrategy};
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use std::time::{SystemTime, UNIX_EPOCH};

    lazy_static::lazy_static! {
        /// 回退记录表：key = "{terminal_no}:{channel}"
        static ref FALLBACK_RECORDS: Arc<Mutex<HashMap<String, FallbackRecord>>> =
            Arc::new(Mutex::new(HashMap::new()));
    }

    /// 获取当前毫秒时间戳
    fn now_ms() -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0)
    }

    /// 检查指定 device:channel 是否已有活跃的回退任务
    pub fn is_fallback_active(terminal_no: &str, channel: u8) -> bool {
        let key = format!("{}:{}", terminal_no, channel);
        if let Ok(records) = FALLBACK_RECORDS.lock() {
            if let Some(rec) = records.get(&key) {
                return matches!(rec.status, FallbackStatus::Monitoring);
            }
        }
        false
    }

    /// 注册新的回退任务
    pub fn register(
        request_id: String,
        terminal_no: String,
        channel: u8,
        stream_id: String,
        strategy: TransportStrategy,
        wait_secs: u64,
        first_flow_no: u16,
    ) {
        let key = format!("{}:{}", terminal_no, channel);
        let rec = FallbackRecord {
            request_id,
            terminal_no: terminal_no.clone(),
            channel,
            stream_id,
            strategy,
            status: FallbackStatus::Monitoring,
            first_sent_at: now_ms(),
            tcp_success_at: None,
            udp_fallback_at: None,
            wait_secs,
            first_flow_no,
            fallback_flow_no: None,
            note: None,
        };
        if let Ok(mut records) = FALLBACK_RECORDS.lock() {
            records.insert(key, rec);
        }
    }

    /// 更新指定回退任务的状态
    pub fn update_status(
        terminal_no: &str,
        channel: u8,
        status: FallbackStatus,
        note: Option<String>,
    ) {
        let key = format!("{}:{}", terminal_no, channel);
        if let Ok(mut records) = FALLBACK_RECORDS.lock() {
            if let Some(rec) = records.get_mut(&key) {
                rec.status = status;
                if let Some(n) = note {
                    rec.note = Some(n);
                }
                match rec.status {
                    FallbackStatus::TcpSucceeded => rec.tcp_success_at = Some(now_ms()),
                    FallbackStatus::UdpFallbackTriggered => rec.udp_fallback_at = Some(now_ms()),
                    _ => {},
                }
            }
        }
    }

    /// 记录回退指令的 flow_no
    pub fn record_fallback_flow_no(terminal_no: &str, channel: u8, flow_no: u16) {
        let key = format!("{}:{}", terminal_no, channel);
        if let Ok(mut records) = FALLBACK_RECORDS.lock() {
            if let Some(rec) = records.get_mut(&key) {
                rec.fallback_flow_no = Some(flow_no);
            }
        }
    }

    /// 移除指定回退记录（任务完成时调用）
    pub fn remove(terminal_no: &str, channel: u8) {
        let key = format!("{}:{}", terminal_no, channel);
        if let Ok(mut records) = FALLBACK_RECORDS.lock() {
            records.remove(&key);
        }
    }

    /// 获取所有回退记录（查询 API 使用）
    pub fn list_all() -> Vec<FallbackRecord> {
        FALLBACK_RECORDS
            .lock()
            .map(|records| records.values().cloned().collect())
            .unwrap_or_default()
    }

    /// 获取指定 device:channel 的回退记录
    pub fn get(terminal_no: &str, channel: u8) -> Option<FallbackRecord> {
        let key = format!("{}:{}", terminal_no, channel);
        FALLBACK_RECORDS
            .lock()
            .ok()
            .and_then(|r| r.get(&key).cloned())
    }

    /// 清理超过 TTL 的已完成回退记录（默认 5 分钟）
    pub fn cleanup_expired(ttl_secs: i64) {
        let cutoff = now_ms() - ttl_secs * 1000;
        if let Ok(mut records) = FALLBACK_RECORDS.lock() {
            records.retain(|_, rec| {
                // Monitoring 状态保留
                if matches!(rec.status, FallbackStatus::Monitoring) {
                    return true;
                }
                // 其他状态：保留最近 TTL 内的
                let latest = rec
                    .tcp_success_at
                    .or(rec.udp_fallback_at)
                    .unwrap_or(rec.first_sent_at);
                latest >= cutoff
            });
        }
    }
}

/// 构建 JT/T 1078-2016 0x9101 实时音视频请求体
///
/// # 协议规范 (JT/T 1078-2016 §5.5.1)
///
/// 消息体格式由 `format` 参数决定：
/// - `RealtimeAvFormat::Standard`（默认）：变长 IP 字符串格式，兼容主流车载终端固件
/// - `RealtimeAvFormat::StandardEnhanced`：变长 + 帧类型字段（地方标准）
/// - `RealtimeAvFormat::Binary`：11 字节定长二进制 IP，旧版固件回退
/// - `RealtimeAvFormat::BinaryEnhanced`：12 字节二进制 + 帧类型
///
/// # AV 类型语义
///
/// 0=音视频, 1=视频, 2=双向对讲(音频), 3=音频(监听), 4=中心广播, 5=透传
///（JT/T 1078-2016 §5.5.1 音视频类型定义）
///
/// # 帧类型语义
///
/// - 0 = 全部帧（默认）
/// - 1 = 仅 I 帧（关键帧，用于低带宽缩略图场景）
/// - 2 = 仅非 I 帧
///
/// **注意**：当 `format` 为 `Standard` 或 `Binary` 时，**不包含** `frame_type` 字段。
/// 仅当 `format` 为 `StandardEnhanced` 或 `BinaryEnhanced` 时，才在报文末尾追加 `frame_type` 字节。
///
/// # 端口约定
///
/// - `tcp_port=0` 表示终端复用 JT808 指令通道（默认 8988）推送视频
/// - `udp_port=0` 表示禁用 UDP
/// - `udp_port=9788` 是 JT1078 默认 UDP 推流端口
///
/// # Examples
///
/// ```
/// use carptms::protocols::jt1078::{build_realtime_av_body, RealtimeAvFormat};
/// // 标准变长格式
/// let body = build_realtime_av_body("115.231.221.70", 0, 9788, 1, 0, 0, 0, RealtimeAvFormat::Standard);
/// // 增强变长格式（带帧类型）
/// let body = build_realtime_av_body("115.231.221.70", 0, 9788, 1, 0, 0, 1, RealtimeAvFormat::StandardEnhanced);
/// // 二进制回退格式
/// let body = build_realtime_av_body("115.231.221.70", 0, 9788, 1, 0, 0, 0, RealtimeAvFormat::Binary);
/// ```
pub fn build_realtime_av_body(
    server_ip: &str,
    tcp_port: u16,
    udp_port: u16,
    channel: u8,
    av_type: u8,
    stream_type: u8,
    frame_type: u8,
    format: RealtimeAvFormat,
) -> Vec<u8> {
    let ip_trimmed = server_ip.trim();
    if ip_trimmed.is_empty() {
        log::error!("[JT1078] build_realtime_av_body: 服务器IP为空，使用 127.0.0.1");
    }

    let has_frame_type = format.has_frame_type();
    let effective_frame_type = if has_frame_type { frame_type } else { 0 };

    let mut body = match format {
        RealtimeAvFormat::Standard | RealtimeAvFormat::StandardEnhanced => {
            build_realtime_av_body_standard(
                ip_trimmed,
                tcp_port,
                udp_port,
                channel,
                av_type,
                stream_type,
            )
        },
        RealtimeAvFormat::Binary | RealtimeAvFormat::BinaryEnhanced => {
            build_realtime_av_body_binary(
                ip_trimmed,
                tcp_port,
                udp_port,
                channel,
                av_type,
                stream_type,
            )
        },
    };

    if has_frame_type {
        body.push(effective_frame_type);
        log::debug!(
            "[JT1078] 0x9101 增强格式追加帧类型字段: frame_type={} (0=全部, 1=I帧, 2=非I帧)",
            effective_frame_type
        );
    }

    body
}

/// 标准变长格式实现：IP长度(1B) + IP字符串(ASCII) + TCP(2B) + UDP(2B) + 通道(1B) + AV(1B) + 码流(1B)
fn build_realtime_av_body_standard(
    server_ip: &str,
    tcp_port: u16,
    udp_port: u16,
    channel: u8,
    av_type: u8,
    stream_type: u8,
) -> Vec<u8> {
    let ip_fallback = "127.0.0.1";
    let ip = if server_ip.is_empty() {
        ip_fallback
    } else {
        server_ip
    };
    let ip_bytes = ip.as_bytes();

    if ip_bytes.len() > u8::MAX as usize {
        log::error!(
            "[JT1078] 服务器IP '{}' 超过255字节({})，回退到 127.0.0.1",
            ip,
            ip_bytes.len()
        );
        return build_realtime_av_body_standard(
            ip_fallback,
            tcp_port,
            udp_port,
            channel,
            av_type,
            stream_type,
        );
    }

    log::info!(
        "[JT1078] 0x9101 标准变长格式: ip_len={} ip='{}' tcp={} udp={} ch={} av={} stream={}",
        ip_bytes.len(),
        ip,
        tcp_port,
        udp_port,
        channel,
        av_type,
        stream_type
    );

    let mut body = Vec::with_capacity(1 + ip_bytes.len() + 2 + 2 + 1 + 1 + 1);
    body.push(ip_bytes.len() as u8); // 1B IP长度
    body.extend_from_slice(ip_bytes); // N B IP字符串(ASCII)
    body.extend_from_slice(&tcp_port.to_be_bytes()); // 2B TCP端口(大端)
    body.extend_from_slice(&udp_port.to_be_bytes()); // 2B UDP端口(大端)
    body.push(channel); // 1B 逻辑通道号
    body.push(av_type); // 1B AV类型: 0=音视频 1=视频 2=双向对讲 3=音频(监听) (JT/T 1078-2016)
    body.push(stream_type); // 1B 码流类型: 0=主码流 1=子码流
    body
}

/// 二进制回退格式：IP(4B) + TCP(2B) + UDP(2B) + 通道(1B) + AV(1B) + 码流(1B) = 11B
fn build_realtime_av_body_binary(
    server_ip: &str,
    tcp_port: u16,
    udp_port: u16,
    channel: u8,
    av_type: u8,
    stream_type: u8,
) -> Vec<u8> {
    let ip_addr: std::net::Ipv4Addr = server_ip.parse().unwrap_or_else(|_| {
        log::warn!(
            "[JT1078] 无法解析服务器IP '{}' 为IPv4（二进制模式），回退到 127.0.0.1",
            server_ip
        );
        std::net::Ipv4Addr::new(127, 0, 0, 1)
    });

    log::info!(
        "[JT1078] 0x9101 二进制回退格式: ip={}({:?}) tcp={} udp={} ch={} av={} stream={}",
        server_ip,
        ip_addr,
        tcp_port,
        udp_port,
        channel,
        av_type,
        stream_type
    );

    let mut body = Vec::with_capacity(4 + 2 + 2 + 1 + 1 + 1);
    body.extend_from_slice(&ip_addr.octets()); // 4B IPv4 二进制
    body.extend_from_slice(&tcp_port.to_be_bytes()); // 2B TCP端口
    body.extend_from_slice(&udp_port.to_be_bytes()); // 2B UDP端口
    body.push(channel); // 1B 通道
    body.push(av_type); // 1B AV类型
    body.push(stream_type); // 1B 码流类型
    body
}

#[cfg(test)]
mod tests {
    use super::*;

    // ============== 0x9101 报文构建测试 ==============

    #[test]
    fn test_realtime_av_format_default_and_from_env() {
        assert_eq!(RealtimeAvFormat::default(), RealtimeAvFormat::Standard);
        assert_eq!(RealtimeAvFormat::Standard.as_str(), "standard");
        assert_eq!(RealtimeAvFormat::Binary.as_str(), "binary");
    }

    #[test]
    fn test_build_realtime_av_body_standard_basic() {
        let body = build_realtime_av_body(
            "115.231.221.70",
            0,
            9788,
            1,
            0,
            0,
            0,
            RealtimeAvFormat::Standard,
        );
        assert_eq!(body.len(), 22, "标准变长格式应有 22 字节");
        assert_eq!(body[0], 14, "IP 长度字段应为 14");
        assert_eq!(&body[1..15], b"115.231.221.70", "IP 字符串应为 ASCII");
        assert_eq!(&body[15..17], &[0x00, 0x00], "TCP 端口大端 0");
        assert_eq!(&body[17..19], &[0x26, 0x3C], "UDP 端口 9788 大端");
        assert_eq!(body[19], 1, "通道号");
        assert_eq!(body[20], 0, "AV 类型: 音视频");
        assert_eq!(body[21], 0, "码流类型: 主码流");
    }

    #[test]
    fn test_build_realtime_av_body_standard_av_audio() {
        let body =
            build_realtime_av_body("127.0.0.1", 0, 9788, 1, 1, 0, 0, RealtimeAvFormat::Standard);
        assert_eq!(body.len(), 17);
        assert_eq!(body[0], 9, "127.0.0.1 = 9 字节");
        assert_eq!(&body[1..10], b"127.0.0.1");
        assert_eq!(body[15], 1, "AV 类型=1 音频");
    }

    #[test]
    fn test_build_realtime_av_body_standard_av_video() {
        let body =
            build_realtime_av_body("10.0.0.1", 0, 9788, 1, 2, 1, 0, RealtimeAvFormat::Standard);
        assert_eq!(body.len(), 16);
        assert_eq!(body[0], 8);
        assert_eq!(&body[1..9], b"10.0.0.1");
        assert_eq!(body[14], 2, "AV 类型=2 视频");
        assert_eq!(body[15], 1, "码流类型=1 子码流");
    }

    #[test]
    fn test_build_realtime_av_body_standard_sub_stream() {
        let body = build_realtime_av_body(
            "192.168.1.1",
            8988,
            9788,
            4,
            0,
            1,
            0,
            RealtimeAvFormat::Standard,
        );
        assert_eq!(body.len(), 19);
        assert_eq!(body[0], 11);
        assert_eq!(&body[1..12], b"192.168.1.1");
        assert_eq!(&body[12..14], &[0x23, 0x1C], "TCP 端口 8988 大端");
        assert_eq!(&body[14..16], &[0x26, 0x3C], "UDP 端口 9788 大端");
        assert_eq!(body[16], 4, "通道号=4");
        assert_eq!(body[18], 1, "码流=1 子码流");
    }

    #[test]
    fn test_build_realtime_av_body_binary() {
        let body = build_realtime_av_body(
            "115.231.221.70",
            0,
            9788,
            1,
            0,
            0,
            0,
            RealtimeAvFormat::Binary,
        );
        assert_eq!(body.len(), 11, "二进制格式应为 11 字节（无帧类型）");
        assert_eq!(&body[0..4], &[115, 231, 221, 70], "IPv4 二进制大端");
        assert_eq!(&body[4..6], &[0x00, 0x00]);
        assert_eq!(&body[6..8], &[0x26, 0x3C]);
        assert_eq!(body[8], 1, "通道");
        assert_eq!(body[9], 0, "AV");
        assert_eq!(body[10], 0, "码流");
    }

    #[test]
    fn test_build_realtime_av_body_standard_empty_ip() {
        let body = build_realtime_av_body("", 0, 9788, 1, 0, 0, 0, RealtimeAvFormat::Standard);
        assert_eq!(body[0], 9, "127.0.0.1 = 9 字节");
        assert_eq!(&body[1..10], b"127.0.0.1");
    }

    #[test]
    fn test_build_realtime_av_body_standard_long_ip() {
        let long_ip = "a".repeat(300);
        let body =
            build_realtime_av_body(&long_ip, 0, 9788, 1, 0, 0, 0, RealtimeAvFormat::Standard);
        assert_eq!(body.len(), 17);
        assert_eq!(&body[1..10], b"127.0.0.1");
    }

    #[test]
    fn test_build_realtime_av_body_binary_invalid_ip() {
        let body =
            build_realtime_av_body("not-an-ip", 0, 9788, 1, 0, 0, 0, RealtimeAvFormat::Binary);
        assert_eq!(body.len(), 11);
        assert_eq!(&body[0..4], &[127, 0, 0, 1], "非法 IP 回退到 127.0.0.1");
    }

    // ============== 增强格式（帧类型字段）测试 ==============

    #[test]
    fn test_realtime_av_format_has_frame_type() {
        assert!(
            !RealtimeAvFormat::Standard.has_frame_type(),
            "标准格式无帧类型"
        );
        assert!(
            RealtimeAvFormat::StandardEnhanced.has_frame_type(),
            "增强标准格式有帧类型"
        );
        assert!(!RealtimeAvFormat::Binary.has_frame_type(), "二进制无帧类型");
        assert!(
            RealtimeAvFormat::BinaryEnhanced.has_frame_type(),
            "增强二进制有帧类型"
        );
    }

    #[test]
    fn test_build_realtime_av_body_standard_enhanced_with_frame_type() {
        let body = build_realtime_av_body(
            "115.231.221.70",
            0,
            9788,
            1,
            0,
            0,
            1,
            RealtimeAvFormat::StandardEnhanced,
        );
        assert_eq!(body.len(), 23, "增强标准格式应为 23 字节");
        assert_eq!(body[0], 14);
        assert_eq!(&body[1..15], b"115.231.221.70");
        assert_eq!(body[22], 1, "帧类型=1 (I帧)");
    }

    #[test]
    fn test_build_realtime_av_body_standard_enhanced_frame_type_p_frame() {
        let body = build_realtime_av_body(
            "127.0.0.1",
            0,
            9788,
            1,
            2,
            0,
            2,
            RealtimeAvFormat::StandardEnhanced,
        );
        assert_eq!(body.len(), 18, "1+9+2+2+1+1+1+1 = 18");
        assert_eq!(body[17], 2, "帧类型=2 (非I帧)");
    }

    #[test]
    fn test_build_realtime_av_body_binary_enhanced() {
        let body = build_realtime_av_body(
            "115.231.221.70",
            0,
            9788,
            1,
            0,
            0,
            0,
            RealtimeAvFormat::BinaryEnhanced,
        );
        assert_eq!(body.len(), 12, "增强二进制格式应为 12 字节");
        assert_eq!(&body[0..4], &[115, 231, 221, 70]);
        assert_eq!(body[11], 0, "帧类型=0 (全部)");
    }

    #[test]
    fn test_build_realtime_av_body_standard_ignores_frame_type() {
        let body_with_ft =
            build_realtime_av_body("127.0.0.1", 0, 9788, 1, 0, 0, 1, RealtimeAvFormat::Standard);
        let body_without_ft =
            build_realtime_av_body("127.0.0.1", 0, 9788, 1, 0, 0, 0, RealtimeAvFormat::Standard);
        assert_eq!(
            body_with_ft.len(),
            body_without_ft.len(),
            "Standard 格式应忽略 frame_type"
        );
        assert_eq!(body_with_ft, body_without_ft, "Standard 格式输出应一致");
    }

    // ============== TransportStrategy 测试 ==============

    #[test]
    fn test_transport_strategy_default() {
        assert_eq!(TransportStrategy::default(), TransportStrategy::TcpOnly);
        assert_eq!(TransportStrategy::AutoFallback.as_str(), "auto_fallback");
        assert_eq!(TransportStrategy::TcpOnly.as_str(), "tcp_only");
        assert_eq!(TransportStrategy::UdpOnly.as_str(), "udp_only");
        assert_eq!(TransportStrategy::Both.as_str(), "both");
    }

    #[test]
    fn test_transport_strategy_initial_udp_port() {
        assert_eq!(TransportStrategy::TcpOnly.initial_udp_port(), 0);
        assert_eq!(TransportStrategy::AutoFallback.initial_udp_port(), 0);
        assert_eq!(
            TransportStrategy::UdpOnly.initial_udp_port(),
            DEFAULT_JT1078_UDP_PUSH_PORT
        );
        assert_eq!(
            TransportStrategy::Both.initial_udp_port(),
            DEFAULT_JT1078_UDP_PUSH_PORT
        );
    }

    #[test]
    fn test_transport_strategy_fallback_udp_port() {
        assert_eq!(
            TransportStrategy::AutoFallback.fallback_udp_port(),
            DEFAULT_JT1078_UDP_PUSH_PORT
        );
        assert_eq!(
            TransportStrategy::TcpOnly.fallback_udp_port(),
            DEFAULT_JT1078_UDP_PUSH_PORT
        );
    }

    // ============== FallbackStatus & FallbackRecord 测试 ==============

    #[test]
    fn test_fallback_status_serialization() {
        let s = serde_json::to_string(&FallbackStatus::TcpSucceeded).unwrap();
        assert!(s.contains("TcpSucceeded"));
        let s = serde_json::to_string(&FallbackStatus::UdpFallbackTriggered).unwrap();
        assert!(s.contains("UdpFallbackTriggered"));
    }

    // ============== fallback_registry 测试 ==============

    #[test]
    fn test_fallback_registry_lifecycle() {
        fallback_registry::remove("99999999", 99);
        assert!(!fallback_registry::is_fallback_active("99999999", 99));

        fallback_registry::register(
            "req-test-1".to_string(),
            "99999999".to_string(),
            99,
            "99999999:99".to_string(),
            TransportStrategy::AutoFallback,
            5,
            1234,
        );
        assert!(fallback_registry::is_fallback_active("99999999", 99));

        let rec = fallback_registry::get("99999999", 99);
        assert!(rec.is_some());
        let rec = rec.unwrap();
        assert_eq!(rec.request_id, "req-test-1");
        assert_eq!(rec.terminal_no, "99999999");
        assert_eq!(rec.channel, 99);
        assert_eq!(rec.first_flow_no, 1234);
        assert_eq!(rec.wait_secs, 5);
        assert!(matches!(rec.status, FallbackStatus::Monitoring));

        fallback_registry::update_status(
            "99999999",
            99,
            FallbackStatus::TcpSucceeded,
            Some("已收到 30 帧".to_string()),
        );
        let rec = fallback_registry::get("99999999", 99).unwrap();
        assert!(matches!(rec.status, FallbackStatus::TcpSucceeded));
        assert!(rec.tcp_success_at.is_some());
        assert!(
            !fallback_registry::is_fallback_active("99999999", 99),
            "完成后不再活跃"
        );

        fallback_registry::remove("99999999", 99);
        assert!(fallback_registry::get("99999999", 99).is_none());
    }

    #[test]
    fn test_fallback_registry_udp_fallback_flow() {
        fallback_registry::remove("88888888", 88);

        fallback_registry::register(
            "req-udp".to_string(),
            "88888888".to_string(),
            88,
            "88888888:88".to_string(),
            TransportStrategy::AutoFallback,
            5,
            1000,
        );

        fallback_registry::update_status(
            "88888888",
            88,
            FallbackStatus::UdpFallbackTriggered,
            Some("回退指令: realtime_av_fallback_88888888_2000".to_string()),
        );
        fallback_registry::record_fallback_flow_no("88888888", 88, 2000);

        let rec = fallback_registry::get("88888888", 88).unwrap();
        assert!(matches!(rec.status, FallbackStatus::UdpFallbackTriggered));
        assert_eq!(rec.fallback_flow_no, Some(2000));
        assert!(rec.udp_fallback_at.is_some());

        fallback_registry::remove("88888888", 88);
    }

    #[test]
    fn test_fallback_registry_list_all() {
        fallback_registry::register(
            "req-a".to_string(),
            "11111111".to_string(),
            1,
            "11111111:1".to_string(),
            TransportStrategy::AutoFallback,
            5,
            1,
        );
        fallback_registry::register(
            "req-b".to_string(),
            "22222222".to_string(),
            2,
            "22222222:2".to_string(),
            TransportStrategy::AutoFallback,
            5,
            2,
        );

        let all = fallback_registry::list_all();
        assert!(all.len() >= 2, "至少应包含2条回退记录，实际 {}", all.len());

        fallback_registry::remove("11111111", 1);
        fallback_registry::remove("22222222", 2);
    }

    #[test]
    fn test_fallback_registry_dedup() {
        fallback_registry::remove("77777777", 7);

        fallback_registry::register(
            "req-1".to_string(),
            "77777777".to_string(),
            7,
            "77777777:7".to_string(),
            TransportStrategy::AutoFallback,
            5,
            1,
        );
        assert!(fallback_registry::is_fallback_active("77777777", 7));

        fallback_registry::register(
            "req-2".to_string(),
            "77777777".to_string(),
            7,
            "77777777:7".to_string(),
            TransportStrategy::AutoFallback,
            5,
            2,
        );
        let rec = fallback_registry::get("77777777", 7).unwrap();
        assert_eq!(rec.request_id, "req-2", "新注册应覆盖旧记录");

        fallback_registry::remove("77777777", 7);
    }
}
