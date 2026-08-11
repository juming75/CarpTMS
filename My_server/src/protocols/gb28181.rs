//! / GB28181-2016 视频监控联网协议实现
// 基于《公共安全视频监控联网系统信息传输、交换、控制技术要求》标准

use super::base::{Protocol, ProtocolData, ProtocolError};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::str::FromStr;
use tracing::{debug, info};

/// GB28181协议版本
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GB28181Version {
    /// GB28181-2011版本
    V2011,
    /// GB28181-2016版本
    V2016,
}

/// SIP方法类型
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SipMethod {
    /// INVITE - 邀请(建立会话)
    Invite,
    /// ACK - 确认
    Ack,
    /// BYE - 结束会话
    Bye,
    /// REGISTER - 注册
    Register,
    /// MESSAGE - 消息
    Message,
    /// OPTIONS - 查询能力
    Options,
    /// INFO - 信息
    Info,
    /// SUBSCRIBE - 订阅
    Subscribe,
    /// NOTIFY - 通知
    Notify,
    /// UPDATE - 更新
    Update,
    /// CANCEL - 取消
    Cancel,
    /// REFER - 转接（跨域视频转接）
    Refer,
}

impl std::str::FromStr for SipMethod {
    type Err = ();

    /// 从字符串解析
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_uppercase().as_str() {
            "INVITE" => Ok(SipMethod::Invite),
            "ACK" => Ok(SipMethod::Ack),
            "BYE" => Ok(SipMethod::Bye),
            "REGISTER" => Ok(SipMethod::Register),
            "MESSAGE" => Ok(SipMethod::Message),
            "OPTIONS" => Ok(SipMethod::Options),
            "INFO" => Ok(SipMethod::Info),
            "SUBSCRIBE" => Ok(SipMethod::Subscribe),
            "NOTIFY" => Ok(SipMethod::Notify),
            "UPDATE" => Ok(SipMethod::Update),
            "CANCEL" => Ok(SipMethod::Cancel),
            "REFER" => Ok(SipMethod::Refer),
            _ => Err(()),
        }
    }
}

impl SipMethod {
    /// 转换为字符串
    pub fn as_str(&self) -> &'static str {
        match self {
            SipMethod::Invite => "INVITE",
            SipMethod::Ack => "ACK",
            SipMethod::Bye => "BYE",
            SipMethod::Register => "REGISTER",
            SipMethod::Message => "MESSAGE",
            SipMethod::Options => "OPTIONS",
            SipMethod::Info => "INFO",
            SipMethod::Subscribe => "SUBSCRIBE",
            SipMethod::Notify => "NOTIFY",
            SipMethod::Update => "UPDATE",
            SipMethod::Cancel => "CANCEL",
            SipMethod::Refer => "REFER",
        }
    }
}

/// GB28181设备类型
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GB28181DeviceType {
    /// IPC - 网络摄像机
    IPC,
    /// NVR - 网络录像机
    NVR,
    /// DVR - 数字录像机
    DVR,
    /// 解码器
    Decoder,
    /// 中心服务器
    Server,
    /// 未知类型
    Unknown,
}

impl GB28181DeviceType {
    /// 从设备ID解析
    pub fn from_terminal_no(terminal_no: &str) -> Self {
        if terminal_no.len() >= 20 {
            // GB28181设备ID为20位
            match &terminal_no[0..2] {
                "11" => GB28181DeviceType::IPC,
                "12" => GB28181DeviceType::NVR,
                "13" => GB28181DeviceType::DVR,
                "14" => GB28181DeviceType::Decoder,
                "21" => GB28181DeviceType::Server,
                _ => GB28181DeviceType::Unknown,
            }
        } else {
            GB28181DeviceType::Unknown
        }
    }
}

/// GB28181设备信息
#[derive(Debug, Clone)]
pub struct GB28181DeviceInfo {
    /// 设备ID (20位)
    pub terminal_no: String,
    /// 设备名称
    pub device_name: String,
    /// 设备类型
    pub device_type: GB28181DeviceType,
    /// 制造商ID
    pub manufacturer_id: String,
    /// 型号
    pub model: String,
    /// 固件版本
    pub firmware_version: String,
    /// IP地址
    pub ip_address: String,
    /// 端口
    pub port: u16,
    /// 在线状态
    pub online: bool,
    /// 最后心跳时间
    pub last_heartbeat: Option<u64>,
}

/// GB28181 SIP消息
#[derive(Debug, Clone)]
pub struct GB28181SipMessage {
    /// SIP方法
    pub method: SipMethod,
    /// From URI
    pub from: String,
    /// To URI
    pub to: String,
    /// Call-ID
    pub call_id: String,
    /// CSeq
    pub cseq: u32,
    /// Via headers
    pub via: Vec<String>,
    /// Content-Type
    pub content_type: Option<String>,
    /// Content-Length
    pub content_length: usize,
    /// SDP内容 (用于INVITE)
    pub sdp: Option<String>,
    /// 其他headers
    pub headers: HashMap<String, String>,
    /// 原始消息
    pub raw: String,
}

impl std::str::FromStr for GB28181SipMessage {
    type Err = ProtocolError;

    /// 从字符串解析SIP消息
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let lines: Vec<&str> = s.lines().collect();
        if lines.is_empty() {
            return Err(ProtocolError::ParsingError("Empty SIP message".to_string()));
        }

        // 解析请求行
        let request_line = lines[0];
        let parts: Vec<&str> = request_line.split_whitespace().collect();
        if parts.len() < 2 {
            return Err(ProtocolError::ParsingError(
                "Invalid SIP request line".to_string(),
            ));
        }

        let method = SipMethod::from_str(parts[0]).map_err(|_| {
            ProtocolError::ParsingError(format!("Unknown SIP method: {}", parts[0]))
        })?;

        // 解析headers
        let mut via = Vec::new();
        let mut from = String::new();
        let mut to = String::new();
        let mut call_id = String::new();
        let mut cseq = 0u32;
        let mut content_type: Option<String> = None;
        let mut content_length = 0usize;
        let mut headers = HashMap::new();

        let mut body_start = 0;

        for (i, line) in lines.iter().enumerate().skip(1) {
            if line.is_empty() {
                body_start = i + 1;
                break;
            }

            if let Some((key, value)) = line.split_once(':') {
                let key = key.trim();
                let value = value.trim();
                headers.insert(key.to_lowercase(), value.to_string());

                match key.to_lowercase().as_str() {
                    "via" => via.push(value.to_string()),
                    "from" => from = value.to_string(),
                    "to" => to = value.to_string(),
                    "call-id" => call_id = value.to_string(),
                    "cseq" => {
                        if let Some(seq) = value.split_whitespace().next() {
                            cseq = seq.parse().unwrap_or(0);
                        }
                    },
                    "content-type" => content_type = Some(value.to_string()),
                    "content-length" => {
                        content_length = value.parse().unwrap_or(0);
                    },
                    _ => {},
                }
            }
        }

        // 解析SDP内容
        let mut sdp = None;
        if body_start < lines.len() && content_type.as_deref() == Some("application/sdp") {
            sdp = Some(lines[body_start..].join("\r\n"));
        }

        Ok(Self {
            method,
            from,
            to,
            call_id,
            cseq,
            via,
            content_type,
            content_length,
            sdp,
            headers,
            raw: s.to_string(),
        })
    }
}

impl GB28181SipMessage {
    /// 构建SIP请求消息
    pub fn build_request(&self) -> String {
        let mut message = String::new();

        // 请求行
        message.push_str(&format!("{} SIP/2.0\r\n", self.method.as_str()));

        // Via
        for via in &self.via {
            message.push_str(&format!("Via: {}\r\n", via));
        }

        // From
        message.push_str(&format!("From: {}\r\n", self.from));

        // To
        message.push_str(&format!("To: {}\r\n", self.to));

        // Call-ID
        message.push_str(&format!("Call-ID: {}\r\n", self.call_id));

        // CSeq
        message.push_str(&format!("CSeq: {} {}\r\n", self.cseq, self.method.as_str()));

        // Content-Type
        if let Some(content_type) = &self.content_type {
            message.push_str(&format!("Content-Type: {}\r\n", content_type));
        }

        // Content-Length
        message.push_str(&format!("Content-Length: {}\r\n", self.content_length));

        // 其他headers
        for (key, value) in &self.headers {
            match key.to_lowercase().as_str() {
                "via" | "from" | "to" | "call-id" | "cseq" | "content-type" | "content-length" => {
                },
                _ => {
                    message.push_str(&format!("{}: {}\r\n", key, value));
                },
            }
        }

        // SDP内容
        if let Some(sdp) = &self.sdp {
            message.push_str("\r\n");
            message.push_str(sdp);
        }

        message
    }
}

/// GB28181控制命令类型
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GB28181ControlCommand {
    /// 云台控制
    PTZ,
    /// 预置位设置
    PresetSet,
    /// 预置位调用
    PresetCall,
    /// 报警布防
    AlarmSet,
    /// 报警撤防
    AlarmReset,
    /// 录像控制
    Record,
    /// 抓拍
    Capture,
    /// 重启设备
    Reboot,
    /// 设备配置
    Config,
}

/// GB28181协议
pub struct GB28181Protocol {
    version: GB28181Version,
    sip_domain: String,
    sip_port: u16,
    devices: HashMap<String, GB28181DeviceInfo>,
}

impl Default for GB28181Protocol {
    fn default() -> Self {
        Self::new()
    }
}

impl GB28181Protocol {
    /// 创建新的GB28181协议实例
    pub fn new() -> Self {
        Self {
            version: GB28181Version::V2016,
            sip_domain: "3402000000".to_string(), // 默认域编码
            sip_port: 5060,
            devices: HashMap::new(),
        }
    }

    /// 设置协议版本
    pub fn with_version(mut self, version: GB28181Version) -> Self {
        self.version = version;
        self
    }

    /// 设置SIP域
    pub fn with_sip_domain(mut self, domain: String) -> Self {
        self.sip_domain = domain;
        self
    }

    /// 设置SIP端口
    pub fn with_sip_port(mut self, port: u16) -> Self {
        self.sip_port = port;
        self
    }

    /// 添加设备
    pub fn add_device(&mut self, device: GB28181DeviceInfo) {
        self.devices.insert(device.terminal_no.clone(), device);
    }

    /// 获取设备信息
    pub fn get_device(&self, terminal_no: &str) -> Option<&GB28181DeviceInfo> {
        self.devices.get(terminal_no)
    }

    /// 移除设备
    pub fn remove_device(&mut self, terminal_no: &str) {
        self.devices.remove(terminal_no);
    }

    /// 获取所有设备
    pub fn get_all_devices(&self) -> Vec<&GB28181DeviceInfo> {
        self.devices.values().collect()
    }

    /// 构建设备注册请求
    pub fn build_register_request(
        &self,
        terminal_no: &str,
        sequence: u32,
        expires: u32,
    ) -> Result<String, ProtocolError> {
        let from = format!("<sip:{}@{}>", terminal_no, self.sip_domain);
        let to = format!("<sip:{}@{}>", terminal_no, self.sip_domain);
        let call_id = format!("{}@{}", terminal_no, self.sip_domain);

        let message = GB28181SipMessage {
            method: SipMethod::Register,
            from,
            to,
            call_id,
            cseq: sequence,
            via: vec![format!("SIP/2.0/UDP {}:{}", self.sip_domain, self.sip_port)],
            content_type: None,
            content_length: 0,
            sdp: None,
            headers: {
                let mut map = HashMap::new();
                map.insert("Expires".to_string(), expires.to_string());
                map.insert("User-Agent".to_string(), "TMS Server".to_string());
                map.insert(
                    "Contact".to_string(),
                    format!(
                        "<sip:{}@{}:{}>",
                        terminal_no, self.sip_domain, self.sip_port
                    ),
                );
                map
            },
            raw: String::new(),
        };

        Ok(message.build_request())
    }

    /// 构建设备注销请求
    pub fn build_unregister_request(
        &self,
        terminal_no: &str,
        sequence: u32,
    ) -> Result<String, ProtocolError> {
        let mut register_request = self.build_register_request(terminal_no, sequence, 0)?;
        // 注销时Expires=0
        register_request = register_request.replace(&format!("Expires: {}", 0), "Expires: 0");
        Ok(register_request)
    }

    /// 构建实时视频邀请请求
    pub fn build_invite_request(
        &self,
        terminal_no: &str,
        _channel_id: u8,
        sequence: u32,
        sdp: &str,
    ) -> Result<String, ProtocolError> {
        let from = format!("<sip:{}@{}>", terminal_no, self.sip_domain);
        let to = format!("<sip:{}@{}>", terminal_no, self.sip_domain);
        let call_id = format!("{}@{}", terminal_no, self.sip_domain);

        let message = GB28181SipMessage {
            method: SipMethod::Invite,
            from,
            to,
            call_id,
            cseq: sequence,
            via: vec![format!("SIP/2.0/UDP {}:{}", self.sip_domain, self.sip_port)],
            content_type: Some("application/sdp".to_string()),
            content_length: sdp.len(),
            sdp: Some(sdp.to_string()),
            headers: {
                let mut map = HashMap::new();
                map.insert("User-Agent".to_string(), "TMS Server".to_string());
                map.insert(
                    "Contact".to_string(),
                    format!(
                        "<sip:{}@{}:{}>",
                        terminal_no, self.sip_domain, self.sip_port
                    ),
                );
                map
            },
            raw: String::new(),
        };

        Ok(message.build_request())
    }

    /// 构建云台控制指令
    pub fn build_ptz_command(
        &self,
        terminal_no: &str,
        channel_id: u8,
        command: GB28181ControlCommand,
        params: &HashMap<String, String>,
    ) -> Result<Vec<u8>, ProtocolError> {
        // GB28181云台控制通过MANSCDP协议封装
        let mut data = Vec::new();

        // 设备ID (20字节)
        let terminal_no_bytes: Vec<u8> = terminal_no
            .bytes()
            .take(20)
            .chain(std::iter::repeat(0))
            .take(20)
            .collect();
        data.extend_from_slice(&terminal_no_bytes);

        // 命令类型
        data.push(match command {
            GB28181ControlCommand::PTZ => 0x01,
            GB28181ControlCommand::PresetSet => 0x02,
            GB28181ControlCommand::PresetCall => 0x03,
            GB28181ControlCommand::AlarmSet => 0x04,
            GB28181ControlCommand::AlarmReset => 0x05,
            GB28181ControlCommand::Record => 0x06,
            GB28181ControlCommand::Capture => 0x07,
            GB28181ControlCommand::Reboot => 0x08,
            GB28181ControlCommand::Config => 0x09,
        });

        // 通道号
        data.push(channel_id);

        // 参数
        if let Some(speed) = params.get("speed") {
            if let Ok(s) = speed.parse::<u8>() {
                data.push(s);
            }
        }

        Ok(data)
    }
}

impl Protocol for GB28181Protocol {
    fn parse(&self, data: &[u8]) -> Result<ProtocolData, ProtocolError> {
        debug!("Parsing GB28181 protocol data");

        // GB28181使用SIP协议,数据应该是文本格式
        if data.is_empty() {
            return Err(ProtocolError::ParsingError(
                "Empty GB28181 data".to_string(),
            ));
        }

        // 尝试解析为SIP消息
        let message_str = String::from_utf8_lossy(data);
        match GB28181SipMessage::from_str(&message_str) {
            Ok(sip_message) => {
                // 提取设备ID
                let terminal_no = sip_message
                    .from
                    .strip_prefix("<sip:")
                    .and_then(|s| s.strip_suffix('>'))
                    .and_then(|s| s.split('@').next())
                    .unwrap_or("unknown")
                    .to_string();

                let method_str = format!("{:?}", sip_message.method);
                let mut protocol_data = ProtocolData::new(terminal_no.to_string(), method_str)
                    .with_raw_data(data.to_vec());

                protocol_data
                    .params
                    .insert("call_id".to_string(), sip_message.call_id.clone());
                protocol_data
                    .params
                    .insert("cseq".to_string(), sip_message.cseq.to_string());

                // 如果是INVITE消息且包含SDP,解析SDP
                if sip_message.method == SipMethod::Invite {
                    if let Some(sdp) = &sip_message.sdp {
                        protocol_data.params.insert("sdp".to_string(), sdp.clone());
                        info!("GB28181 INVITE with SDP received");
                    }
                }

                Ok(protocol_data)
            },
            Err(e) => Err(ProtocolError::ParsingError(format!(
                "Failed to parse SIP message: {}",
                e
            ))),
        }
    }

    fn generate(&self, data: &ProtocolData) -> Result<Vec<u8>, ProtocolError> {
        debug!(
            "Generating GB28181 protocol data for command: {}",
            data.command
        );

        // 根据命令类型生成响应
        match data.command.to_lowercase().as_str() {
            "register" => {
                let terminal_no = data
                    .params
                    .get("terminal_no")
                    .cloned()
                    .unwrap_or_else(|| "00000000000000000000".to_string());
                let sequence = data
                    .params
                    .get("sequence")
                    .and_then(|s| s.parse::<u32>().ok())
                    .unwrap_or(1);
                let expires = data
                    .params
                    .get("expires")
                    .and_then(|s| s.parse::<u32>().ok())
                    .unwrap_or(3600);

                let message = self.build_register_request(&terminal_no, sequence, expires)?;
                Ok(message.into_bytes())
            },
            "invite" => {
                let terminal_no = data
                    .params
                    .get("terminal_no")
                    .cloned()
                    .unwrap_or_else(|| "00000000000000000000".to_string());
                let channel_id = data
                    .params
                    .get("channel_id")
                    .and_then(|s| s.parse::<u8>().ok())
                    .unwrap_or(1);
                let sequence = data
                    .params
                    .get("sequence")
                    .and_then(|s| s.parse::<u32>().ok())
                    .unwrap_or(1);
                let sdp = data.params.get("sdp").cloned().unwrap_or_else(String::new);

                let message =
                    self.build_invite_request(&terminal_no, channel_id, sequence, &sdp)?;
                Ok(message.into_bytes())
            },
            _ => Err(ProtocolError::UnsupportedCommand(format!(
                "Unsupported GB28181 command: {}",
                data.command
            ))),
        }
    }

    fn name(&self) -> &str {
        "GB28181"
    }

    fn version(&self) -> &str {
        match self.version {
            GB28181Version::V2011 => "2011",
            GB28181Version::V2016 => "2016",
        }
    }

    fn validate(&self, data: &[u8]) -> bool {
        if data.is_empty() {
            return false;
        }

        // 检查是否以SIP方法开头
        let message_str = String::from_utf8_lossy(data);
        let first_line = message_str.lines().next().unwrap_or("");
        let methods = [
            "INVITE", "ACK", "BYE", "REGISTER", "MESSAGE", "OPTIONS", "INFO", "SUBSCRIBE",
            "NOTIFY", "REFER",
        ];
        methods.iter().any(|m| first_line.starts_with(m))
    }

    fn supported_commands(&self) -> Vec<&str> {
        vec![
            "register",
            "unregister",
            "invite",
            "bye",
            "message",
            "info",
            "subscribe",
            "notify",
            "refer",
        ]
    }
}

// ==================== Phase 1.2 扩展：SUBSCRIBE/NOTIFY/REFER/INFO ====================

/// GB28181 事件订阅类型
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Gb28181EventType {
    /// 目录变更
    Catalog,
    /// 报警事件
    Alarm,
    /// 移动设备位置数据
    MobilePosition,
}

impl Gb28181EventType {
    pub fn as_str(self) -> &'static str {
        match self {
            Gb28181EventType::Catalog => "Catalog",
            Gb28181EventType::Alarm => "Alarm",
            Gb28181EventType::MobilePosition => "MobilePosition",
        }
    }

    /// 从字符串解析
    pub fn from_event_name(name: &str) -> Option<Self> {
        match name.trim() {
            "Catalog" => Some(Gb28181EventType::Catalog),
            "Alarm" => Some(Gb28181EventType::Alarm),
            "MobilePosition" => Some(Gb28181EventType::MobilePosition),
            _ => None,
        }
    }
}

/// 报警事件通知（设备→平台 NOTIFY MANSCDP 消息体）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlarmNotify {
    pub device_id: String,
    pub sn: u32,
    /// 报警级别（1-4）
    pub alarm_priority: u8,
    /// 报警方式（1=电话 2=设备 3=短信 4=GPS 5=视频 6=设备故障 7=其他）
    pub alarm_method: u8,
    /// 报警类型（按报警方式细分）
    pub alarm_type: u32,
    /// 报警时间（BCD 格式，如 26-08-10 12:00:00）
    pub alarm_time: String,
    /// 报警描述
    pub alarm_description: String,
}

/// 移动位置通知（设备→平台 NOTIFY MANSCDP 消息体）
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MobilePositionNotify {
    pub device_id: String,
    pub sn: u32,
    /// 位置时间（BCD 格式）
    pub time: String,
    pub longitude: f64,
    pub latitude: f64,
    /// 速度（km/h）
    pub speed: f64,
    /// 方向（度）
    pub direction: f64,
}

impl GB28181Protocol {
    /// 构建 SUBSCRIBE 事件订阅请求（平台→设备）
    pub fn build_subscribe_request(
        &self,
        device_id: &str,
        sequence: u32,
        event_type: Gb28181EventType,
        expires: u32,
    ) -> Result<String, ProtocolError> {
        let from = format!("<sip:{}@{}>", device_id, self.sip_domain);
        let to = format!("<sip:{}@{}>", device_id, self.sip_domain);
        let call_id = format!("subscribe-{}@{}", device_id, self.sip_domain);

        // MANSCDP 订阅消息体
        let body = format!(
            "<?xml version=\"1.0\" encoding=\"GB2312\"?>\r\n\
             <Query>\r\n\
             <CmdType>{}</CmdType>\r\n\
             <SN>{}</SN>\r\n\
             <DeviceID>{}</DeviceID>\r\n\
             </Query>\r\n",
            event_type.as_str(),
            sequence,
            device_id
        );

        let message = GB28181SipMessage {
            method: SipMethod::Subscribe,
            from,
            to,
            call_id,
            cseq: sequence,
            via: vec![format!("SIP/2.0/UDP {}:{}", self.sip_domain, self.sip_port)],
            content_type: Some("Application/MANSCDP+xml".to_string()),
            content_length: body.len(),
            sdp: Some(body),
            headers: {
                let mut map = HashMap::new();
                map.insert("Event".to_string(), event_type.as_str().to_string());
                map.insert("Expires".to_string(), expires.to_string());
                map
            },
            raw: String::new(),
        };

        Ok(message.build_request())
    }

    /// 构建 NOTIFY 事件通知请求（平台→上级平台/客户端，或设备侧模拟）
    pub fn build_notify_request(
        &self,
        device_id: &str,
        sequence: u32,
        event_type: Gb28181EventType,
        body_xml: &str,
    ) -> Result<String, ProtocolError> {
        let from = format!("<sip:{}@{}>", device_id, self.sip_domain);
        let to = format!("<sip:{}@{}>", device_id, self.sip_domain);
        let call_id = format!("subscribe-{}@{}", device_id, self.sip_domain);

        let message = GB28181SipMessage {
            method: SipMethod::Notify,
            from,
            to,
            call_id,
            cseq: sequence,
            via: vec![format!("SIP/2.0/UDP {}:{}", self.sip_domain, self.sip_port)],
            content_type: Some("Application/MANSCDP+xml".to_string()),
            content_length: body_xml.len(),
            sdp: Some(body_xml.to_string()),
            headers: {
                let mut map = HashMap::new();
                map.insert("Event".to_string(), event_type.as_str().to_string());
                map.insert("Subscription-State".to_string(), "active".to_string());
                map
            },
            raw: String::new(),
        };

        Ok(message.build_request())
    }

    /// 构建 REFER 跨域视频转接请求（平台→设备，Refer-To 指向目标域会话）
    pub fn build_refer_request(
        &self,
        device_id: &str,
        sequence: u32,
        refer_to_uri: &str,
    ) -> Result<String, ProtocolError> {
        let from = format!("<sip:{}@{}>", device_id, self.sip_domain);
        let to = format!("<sip:{}@{}>", device_id, self.sip_domain);
        let call_id = format!("refer-{}@{}", device_id, self.sip_domain);

        let message = GB28181SipMessage {
            method: SipMethod::Refer,
            from,
            to,
            call_id,
            cseq: sequence,
            via: vec![format!("SIP/2.0/UDP {}:{}", self.sip_domain, self.sip_port)],
            content_type: None,
            content_length: 0,
            sdp: None,
            headers: {
                let mut map = HashMap::new();
                map.insert("Refer-To".to_string(), format!("<{}>", refer_to_uri));
                map.insert("Event".to_string(), "refer".to_string());
                map
            },
            raw: String::new(),
        };

        Ok(message.build_request())
    }
}

/// 构建报警通知 MANSCDP 消息体
pub fn build_alarm_notify_xml(alarm: &AlarmNotify) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"GB2312\"?>\r\n\
         <Notify>\r\n\
         <CmdType>Alarm</CmdType>\r\n\
         <SN>{}</SN>\r\n\
         <DeviceID>{}</DeviceID>\r\n\
         <AlarmPriority>{}</AlarmPriority>\r\n\
         <AlarmMethod>{}</AlarmMethod>\r\n\
         <AlarmType>{}</AlarmType>\r\n\
         <AlarmTime>{}</AlarmTime>\r\n\
         <AlarmDescription>{}</AlarmDescription>\r\n\
         </Notify>\r\n",
        alarm.sn,
        alarm.device_id,
        alarm.alarm_priority,
        alarm.alarm_method,
        alarm.alarm_type,
        alarm.alarm_time,
        alarm.alarm_description
    )
}

/// 构建移动位置通知 MANSCDP 消息体
pub fn build_mobile_position_notify_xml(pos: &MobilePositionNotify) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"GB2312\"?>\r\n\
         <Notify>\r\n\
         <CmdType>MobilePosition</CmdType>\r\n\
         <SN>{}</SN>\r\n\
         <DeviceID>{}</DeviceID>\r\n\
         <Time>{}</Time>\r\n\
         <Longitude>{:.6}</Longitude>\r\n\
         <Latitude>{:.6}</Latitude>\r\n\
         <Speed>{:.1}</Speed>\r\n\
         <Direction>{:.1}</Direction>\r\n\
         </Notify>\r\n",
        pos.sn, pos.device_id, pos.time, pos.longitude, pos.latitude, pos.speed, pos.direction
    )
}

/// 提取 MANSCDP XML 标签文本值（轻量解析）
fn extract_manscdp_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{}>", tag);
    let close = format!("</{}>", tag);
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(xml[start..end].trim().to_string())
}

/// 解析报警通知 MANSCDP
pub fn parse_alarm_notify(xml: &str) -> Option<AlarmNotify> {
    if extract_manscdp_tag(xml, "CmdType")?.as_str() != "Alarm" {
        return None;
    }
    Some(AlarmNotify {
        sn: extract_manscdp_tag(xml, "SN")?.parse().ok()?,
        device_id: extract_manscdp_tag(xml, "DeviceID")?,
        alarm_priority: extract_manscdp_tag(xml, "AlarmPriority")
            .and_then(|s| s.parse().ok())
            .unwrap_or(1),
        alarm_method: extract_manscdp_tag(xml, "AlarmMethod")
            .and_then(|s| s.parse().ok())
            .unwrap_or(2),
        alarm_type: extract_manscdp_tag(xml, "AlarmType")
            .and_then(|s| s.parse().ok())
            .unwrap_or(0),
        alarm_time: extract_manscdp_tag(xml, "AlarmTime").unwrap_or_default(),
        alarm_description: extract_manscdp_tag(xml, "AlarmDescription").unwrap_or_default(),
    })
}

/// 解析移动位置通知 MANSCDP
pub fn parse_mobile_position_notify(xml: &str) -> Option<MobilePositionNotify> {
    if extract_manscdp_tag(xml, "CmdType")?.as_str() != "MobilePosition" {
        return None;
    }
    Some(MobilePositionNotify {
        sn: extract_manscdp_tag(xml, "SN")?.parse().ok()?,
        device_id: extract_manscdp_tag(xml, "DeviceID")?,
        time: extract_manscdp_tag(xml, "Time").unwrap_or_default(),
        longitude: extract_manscdp_tag(xml, "Longitude")?.parse().ok()?,
        latitude: extract_manscdp_tag(xml, "Latitude")?.parse().ok()?,
        speed: extract_manscdp_tag(xml, "Speed")
            .and_then(|s| s.parse().ok())
            .unwrap_or(0.0),
        direction: extract_manscdp_tag(xml, "Direction")
            .and_then(|s| s.parse().ok())
            .unwrap_or(0.0),
    })
}

// ==================== Phase 1.2 扩展：INFO MANSRTSP（RTP 动态参数更新） ====================

/// MANSRTSP 命令类型（会话内 INFO 携带，用于回放/下载流的动态控制）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MansRtspCommand {
    /// 播放/恢复
    Play,
    /// 暂停
    Pause,
    /// 停止
    Teardown,
}

impl MansRtspCommand {
    pub fn as_str(self) -> &'static str {
        match self {
            MansRtspCommand::Play => "PLAY",
            MansRtspCommand::Pause => "PAUSE",
            MansRtspCommand::Teardown => "TEARDOWN",
        }
    }

    /// 从首行动词解析
    pub fn from_verb(verb: &str) -> Option<Self> {
        match verb.to_uppercase().as_str() {
            "PLAY" => Some(MansRtspCommand::Play),
            "PAUSE" => Some(MansRtspCommand::Pause),
            "TEARDOWN" => Some(MansRtspCommand::Teardown),
            _ => None,
        }
    }
}

/// MANSRTSP 消息（INFO 消息体，用于 RTP 动态参数更新）
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MansRtspMessage {
    /// 命令
    pub command: MansRtspCommand,
    /// 会话内序列号
    pub cseq: u32,
    /// 倍速（可选，如 2.0/4.0）
    pub scale: Option<f64>,
    /// 播放范围（可选，如 "npt=30-")
    pub range: Option<String>,
}

impl MansRtspMessage {
    /// 序列化为 INFO 消息体文本
    pub fn to_body(&self) -> String {
        let mut body = format!("{} MANSRTSP/1.0\r\nCSeq: {}\r\n", self.command.as_str(), self.cseq);
        if let Some(scale) = self.scale {
            body.push_str(&format!("Scale: {:.1}\r\n", scale));
        }
        if let Some(range) = &self.range {
            body.push_str(&format!("Range: {}\r\n", range));
        }
        body
    }

    /// 从 INFO 消息体文本解析
    pub fn from_body(body: &str) -> Option<Self> {
        let mut lines = body.lines();
        let first_line = lines.next()?;
        let verb = first_line.split_whitespace().next()?;
        let command = MansRtspCommand::from_verb(verb)?;

        let mut cseq = None;
        let mut scale = None;
        let mut range = None;
        for line in lines {
            let line = line.trim();
            if let Some((key, value)) = line.split_once(':') {
                match key.trim().to_lowercase().as_str() {
                    "cseq" => cseq = value.trim().parse().ok(),
                    "scale" => scale = value.trim().parse().ok(),
                    "range" => range = Some(value.trim().to_string()),
                    _ => {},
                }
            }
        }

        Some(MansRtspMessage {
            command,
            cseq: cseq?,
            scale,
            range,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sip_method_from_str() {
        assert_eq!(SipMethod::from_str("INVITE"), Ok(SipMethod::Invite));
        assert_eq!(SipMethod::from_str("register"), Ok(SipMethod::Register));
        assert_eq!(SipMethod::from_str("REFER"), Ok(SipMethod::Refer));
        assert!(SipMethod::from_str("UNKNOWN").is_err());
    }

    #[test]
    fn test_device_type_from_id() {
        assert_eq!(
            GB28181DeviceType::from_terminal_no("11123456789012345678"),
            GB28181DeviceType::IPC
        );
        assert_eq!(
            GB28181DeviceType::from_terminal_no("12123456789012345678"),
            GB28181DeviceType::NVR
        );
        assert_eq!(
            GB28181DeviceType::from_terminal_no("21123456789012345678"),
            GB28181DeviceType::Server
        );
    }

    #[test]
    fn test_build_register_request() {
        let protocol = GB28181Protocol::new();
        let request = protocol.build_register_request("11123456789012345678", 1, 3600);

        assert!(request.is_ok());
        let request = request.expect("register request should succeed after assert");
        assert!(request.contains("REGISTER"));
        assert!(request.contains("11123456789012345678"));
        assert!(request.contains("Expires: 3600"));
    }

    #[test]
    fn test_build_subscribe_request() {
        let protocol = GB28181Protocol::new();
        let request = protocol
            .build_subscribe_request(
                "34020000002000000001",
                5,
                Gb28181EventType::Alarm,
                3600,
            )
            .expect("build subscribe");
        assert!(request.starts_with("SUBSCRIBE "));
        assert!(request.contains("Event: Alarm"));
        assert!(request.contains("Expires: 3600"));
        assert!(request.contains("Content-Type: Application/MANSCDP+xml"));
        assert!(request.contains("<CmdType>Alarm</CmdType>"));
    }

    #[test]
    fn test_build_notify_request() {
        let protocol = GB28181Protocol::new();
        let alarm = AlarmNotify {
            device_id: "34020000002000000001".to_string(),
            sn: 3,
            alarm_priority: 1,
            alarm_method: 2,
            alarm_type: 5,
            alarm_time: "26-08-10 12:00:00".to_string(),
            alarm_description: "test alarm".to_string(),
        };
        let body = build_alarm_notify_xml(&alarm);
        let request = protocol
            .build_notify_request(
                "34020000002000000001",
                6,
                Gb28181EventType::Alarm,
                &body,
            )
            .expect("build notify");
        assert!(request.starts_with("NOTIFY "));
        assert!(request.contains("Subscription-State: active"));
        assert!(request.contains("<AlarmDescription>test alarm</AlarmDescription>"));
    }

    #[test]
    fn test_build_refer_request() {
        let protocol = GB28181Protocol::new();
        let request = protocol
            .build_refer_request(
                "34020000002000000001",
                2,
                "sip:34020000001320000001@3402000001",
            )
            .expect("build refer");
        assert!(request.starts_with("REFER "));
        assert!(request.contains("Refer-To: <sip:34020000001320000001@3402000001>"));
        assert!(request.contains("Event: refer"));
    }

    #[test]
    fn test_alarm_notify_roundtrip() {
        let alarm = AlarmNotify {
            device_id: "34020000002000000001".to_string(),
            sn: 9,
            alarm_priority: 2,
            alarm_method: 4,
            alarm_type: 10,
            alarm_time: "26-08-10 08:30:00".to_string(),
            alarm_description: "超速报警".to_string(),
        };
        let xml = build_alarm_notify_xml(&alarm);
        let parsed = parse_alarm_notify(&xml).expect("parse alarm notify");
        assert_eq!(parsed, alarm);
    }

    #[test]
    fn test_mobile_position_notify_roundtrip() {
        let pos = MobilePositionNotify {
            device_id: "34020000002000000001".to_string(),
            sn: 11,
            time: "26-08-10 09:00:00".to_string(),
            longitude: 120.123456,
            latitude: 30.654321,
            speed: 60.5,
            direction: 180.0,
        };
        let xml = build_mobile_position_notify_xml(&pos);
        let parsed = parse_mobile_position_notify(&xml).expect("parse mobile position");
        assert_eq!(parsed, pos);
    }

    #[test]
    fn test_parse_notify_wrong_cmdtype() {
        let xml = "<Notify><CmdType>Keepalive</CmdType><SN>1</SN><DeviceID>x</DeviceID></Notify>";
        assert!(parse_alarm_notify(xml).is_none());
        assert!(parse_mobile_position_notify(xml).is_none());
    }

    #[test]
    fn test_event_type_from_name() {
        assert_eq!(
            Gb28181EventType::from_event_name("Catalog"),
            Some(Gb28181EventType::Catalog)
        );
        assert_eq!(
            Gb28181EventType::from_event_name(" MobilePosition "),
            Some(Gb28181EventType::MobilePosition)
        );
        assert!(Gb28181EventType::from_event_name("unknown").is_none());
    }

    #[test]
    fn test_mansrtsp_roundtrip() {
        let msg = MansRtspMessage {
            command: MansRtspCommand::Play,
            cseq: 4,
            scale: Some(4.0),
            range: Some("npt=30-".to_string()),
        };
        let body = msg.to_body();
        assert!(body.starts_with("PLAY MANSRTSP/1.0"));
        let parsed = MansRtspMessage::from_body(&body).expect("parse MANSRTSP");
        assert_eq!(parsed, msg);
    }

    #[test]
    fn test_mansrtsp_pause_teardown() {
        let pause = MansRtspMessage {
            command: MansRtspCommand::Pause,
            cseq: 5,
            scale: None,
            range: None,
        };
        let parsed = MansRtspMessage::from_body(&pause.to_body()).expect("parse pause");
        assert_eq!(parsed.command, MansRtspCommand::Pause);
        assert!(parsed.scale.is_none());

        let teardown = MansRtspMessage {
            command: MansRtspCommand::Teardown,
            cseq: 6,
            scale: None,
            range: None,
        };
        assert_eq!(
            MansRtspMessage::from_body(&teardown.to_body())
                .expect("parse teardown")
                .command,
            MansRtspCommand::Teardown
        );
    }

    #[test]
    fn test_mansrtsp_invalid() {
        assert!(MansRtspMessage::from_body("FOO MANSRTSP/1.0\r\nCSeq: 1").is_none());
        assert!(MansRtspMessage::from_body("PLAY MANSRTSP/1.0\r\n").is_none()); // 缺 CSeq
    }
}
