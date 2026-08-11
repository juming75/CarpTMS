//! JT1078-2019 视频协议实现
// 基于《道路运输车辆卫星定位系统 车载视频终端通讯协议》标准

mod cache_stats;
mod commands;
mod header;
mod std_header;
mod transport;

pub use cache_stats::{
    get_header_cache_stats, reset_header_cache_stats, HeaderCacheStats, InvalidateReason,
};
pub use commands::Jt1078Command;
pub use header::{
    bcd_to_string, hex_dump_jt1078_header, parse_wire_header, FrameFlags, Jt1078Frame,
    Jt1078Header, Jt1078HeaderVariant, Jt1078WireHeader,
};
pub use std_header::{subpackage, StdJt1078Header, JT1078_STD_MAGIC, STD_MAX_BODY};
pub use transport::{
    build_realtime_av_body, fallback_registry, FallbackRecord, FallbackStatus, RealtimeAvFormat,
    TransportStrategy, DEFAULT_FALLBACK_WAIT_SECS, DEFAULT_JT1078_TCP_PUSH_PORT,
    DEFAULT_JT1078_UDP_PUSH_PORT,
};

use super::base::{Protocol, ProtocolData, ProtocolError};
use log::debug;
use serde::{Deserialize, Serialize};

/// JT1078协议版本
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Jt1078Version {
    /// JT1078-2016版本
    V2016,
    /// JT1078-2019版本
    V2019,
}

/// 视频数据类型
///
/// 对应 JT/T 1078-2016 包头中 V 字段（数据类型，低4位有效）：
/// - 0: 视频I帧（关键帧）
/// - 1: 视频P帧（预测帧）
/// - 2: 视频B帧（双向预测帧）
/// - 3: 音频
/// - 4: 透传
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VideoDataType {
    /// I帧(关键帧) — V=0
    IFrame,
    /// P帧(预测帧) — V=1
    PFrame,
    /// B帧(双向预测帧) — V=2
    BFrame,
    /// 音频帧 — V=3
    AudioFrame,
    /// 透传数据 — V=4
    Transparent,
    /// 未知类型
    Unknown,
}

impl From<u8> for VideoDataType {
    fn from(val: u8) -> Self {
        // JT1078-2016: V字段低4位为数据类型
        // 0=I帧, 1=P帧, 2=B帧, 3=音频, 4=透传
        match val & 0x0F {
            0x00 => VideoDataType::IFrame,
            0x01 => VideoDataType::PFrame,
            0x02 => VideoDataType::BFrame,
            0x03 => VideoDataType::AudioFrame,
            0x04 => VideoDataType::Transparent,
            _ => VideoDataType::Unknown,
        }
    }
}

impl VideoDataType {
    /// 从关键帧标志创建 VideoDataType（MediaHub 兼容层）
    pub fn from_is_keyframe(is_keyframe: bool) -> Self {
        if is_keyframe {
            VideoDataType::IFrame
        } else {
            VideoDataType::PFrame
        }
    }
}

/// JT1078 协议帧（统一视图）：国标帧优先，厂商变体帧回退
///
/// 合规策略：严格按 JT/T 1078-2016 数据帧头定义解析（Standard 分支）；
/// 仅当国标严格校验不通过时，才回退到厂商 20B/18B/17B 启发式变体（Vendor 分支），
/// 保证存量非标设备的兼容性。厂商私有协议扩展只允许使用国标保留位
/// （数据类型 5-15、分包标记 4-15）。
#[derive(Debug, Clone)]
pub enum Jt1078ParsedFrame {
    /// 国标帧（JT/T 1078-2016 严格解析）
    Standard(StdJt1078Header, Vec<u8>),
    /// 厂商变体帧（启发式回退）
    Vendor(Jt1078Frame),
}

impl Jt1078ParsedFrame {
    /// 统一解析入口：国标优先，厂商回退
    pub fn parse(data: &[u8]) -> Option<Self> {
        if let Some(std) = StdJt1078Header::parse(data) {
            if data.len() >= std.header_length {
                return Some(Self::Standard(
                    std.clone(),
                    data[std.header_length..].to_vec(),
                ));
            }
        }
        Jt1078Frame::from_bytes(data).map(Self::Vendor)
    }

    /// 逻辑通道号
    pub fn logic_channel(&self) -> u8 {
        match self {
            Self::Standard(h, _) => h.logic_channel,
            Self::Vendor(f) => f.header.logic_channel,
        }
    }
    /// SIM 卡号
    pub fn sim_card_no(&self) -> &str {
        match self {
            Self::Standard(h, _) => &h.sim_card_no,
            Self::Vendor(f) => &f.header.sim_card_no,
        }
    }
    /// 数据类型
    pub fn video_data_type(&self) -> VideoDataType {
        match self {
            Self::Standard(h, _) => h.video_data_type(),
            Self::Vendor(f) => f.header.get_video_data_type(),
        }
    }
    /// 负载数据
    pub fn payload(&self) -> &Vec<u8> {
        match self {
            Self::Standard(_, p) => p,
            Self::Vendor(f) => &f.payload,
        }
    }
    /// 是否分包帧：
    /// - 国标：分包标记 ∈ {首包/尾包/中间包} 即分包；原子包非分包
    ///   （UDP 层已按分包标记重组，到达本层的国标帧通常为原子包或已重组完整帧）
    /// - 厂商：帧属性 bit13
    pub fn is_fragmented(&self) -> bool {
        match self {
            Self::Standard(h, _) => !h.is_atomic(),
            Self::Vendor(f) => f.header.is_fragmented(),
        }
    }
    /// 帧号/时间参考（国标：时间戳低16位；厂商：last_frame_interval）
    pub fn frame_no(&self) -> u16 {
        match self {
            Self::Standard(h, _) => h.timestamp.unwrap_or(0) as u16,
            Self::Vendor(f) => f.header.last_frame_interval,
        }
    }
}

/// JT1078协议
pub struct Jt1078Protocol {
    version: Jt1078Version,
    channel_count: u8,
}

impl Default for Jt1078Protocol {
    fn default() -> Self {
        Self::new()
    }
}

impl Jt1078Protocol {
    /// 创建新的JT1078协议实例
    pub fn new() -> Self {
        Self {
            version: Jt1078Version::V2019,
            channel_count: 4, // 默认4个逻辑通道
        }
    }

    /// 设置协议版本
    pub fn with_version(mut self, version: Jt1078Version) -> Self {
        self.version = version;
        self
    }

    /// 设置通道数量
    pub fn with_channel_count(mut self, count: u8) -> Self {
        self.channel_count = count.min(16); // 最多16个通道
        self
    }

    /// 解析JT1078视频帧（国标优先，厂商回退）
    pub fn parse_frame(&self, data: &[u8]) -> Option<Jt1078ParsedFrame> {
        Jt1078ParsedFrame::parse(data)
    }

    /// 解析JT1078命令
    ///
    /// **重要说明**：JT1078命令（如0x9101、0x9207等）是通过JT808协议承载的，
    /// 它们具有JT808帧格式（起始符0x7E），不应该在JT1078层解析。
    /// 本方法仅用于处理JT1078视频数据帧，对于JT808命令应返回错误。
    pub fn parse_command(&self, data: &[u8]) -> Result<ProtocolData, ProtocolError> {
        if data.len() < 4 {
            return Err(ProtocolError::ParsingError(
                "JT1078 data too short".to_string(),
            ));
        }

        // 检查是否为JT808命令（以0x7E开头）
        if data[0] == 0x7E {
            return Err(ProtocolError::ParsingError(
                "JT808 command detected - should be handled by JT808 protocol layer".to_string(),
            ));
        }

        // 检查是否为JT1078视频帧（以"01cd"开头）
        if data[0] != 0x30 || data[1] != 0x31 || data[2] != 0x63 || data[3] != 0x64 {
            return Err(ProtocolError::ParsingError(
                "Invalid JT1078 start flag".to_string(),
            ));
        }

        // 解析为视频帧
        if let Some(frame) = self.parse_frame(data) {
            let data_type = frame.video_data_type();
            let stream_key = format!("{}_ch{}", frame.sim_card_no(), frame.logic_channel());

            let mut protocol_data = ProtocolData::new(stream_key, format!("video_{:?}", data_type))
                .with_raw_data(data.to_vec());

            protocol_data.params.insert(
                "data_type".to_string(),
                format!("{:?}", frame.video_data_type()),
            );
            protocol_data.params.insert(
                "logic_channel".to_string(),
                frame.logic_channel().to_string(),
            );
            protocol_data
                .params
                .insert("sim_card_no".to_string(), frame.sim_card_no().to_string());
            let variant = match &frame {
                Jt1078ParsedFrame::Standard(_, _) => "standard",
                Jt1078ParsedFrame::Vendor(_) => "vendor",
            };
            protocol_data
                .params
                .insert("header_variant".to_string(), variant.to_string());

            return Ok(protocol_data);
        }

        Err(ProtocolError::ParsingError(
            "Failed to parse JT1078 video frame".to_string(),
        ))
    }

    /// 构建JT1078命令
    pub fn build_command(
        &self,
        terminal_id: &str,
        command_id: Jt1078Command,
        body: Option<&[u8]>,
        sequence_no: u16,
    ) -> Result<Vec<u8>, ProtocolError> {
        let mut packet = Vec::new();

        // 起始标识符 "01cd"
        packet.extend_from_slice(&[0x30, 0x31, 0x63, 0x64]);

        // 命令ID
        packet.extend_from_slice(&command_id.as_u16().to_be_bytes());

        // 消息体属性
        let body_len = body.map(|b| b.len()).unwrap_or(0);
        let body_property = if body_len > 0 { body_len as u16 } else { 0 };
        packet.extend_from_slice(&body_property.to_be_bytes());

        // 终端ID (4字节)
        let terminal_id_bytes = hex::decode(terminal_id)
            .map_err(|_| ProtocolError::ParsingError("Invalid terminal ID".to_string()))?;
        let terminal_id_fixed: Vec<u8> = terminal_id_bytes
            .iter()
            .take(4)
            .cloned()
            .chain(std::iter::repeat(0))
            .take(4)
            .collect();
        packet.extend_from_slice(&terminal_id_fixed);

        // 消息流水号
        packet.extend_from_slice(&sequence_no.to_be_bytes());

        // 消息包封装项
        packet.push(0x00); // 分包标志

        // 消息体
        if let Some(body) = body {
            packet.extend_from_slice(body);
        }

        Ok(packet)
    }
}

impl Protocol for Jt1078Protocol {
    fn parse(&self, data: &[u8]) -> Result<ProtocolData, ProtocolError> {
        debug!("Parsing JT1078 protocol data");

        // 检查是否是视频帧 (起始标识符 "01cd")
        if data.len() >= 4
            && data[0] == 0x30
            && data[1] == 0x31
            && data[2] == 0x63
            && data[3] == 0x64
        {
            // 尝试解析为视频帧
            if data.len() >= 16 {
                if let Some(frame) = self.parse_frame(data) {
                    let data_type = frame.video_data_type();
                    let protocol_data = ProtocolData::new(
                        format!("channel_{}", frame.logic_channel()),
                        format!("video_{:?}", data_type),
                    )
                    .with_raw_data(data.to_vec());

                    return Ok(protocol_data);
                }
            }

            // 尝试解析为命令
            return self.parse_command(data);
        }

        Err(ProtocolError::ParsingError(
            "Invalid JT1078 protocol data".to_string(),
        ))
    }

    fn generate(&self, data: &ProtocolData) -> Result<Vec<u8>, ProtocolError> {
        debug!(
            "Generating JT1078 protocol data for command: {}",
            data.command
        );

        // 根据命令类型生成响应
        if let Ok(command_id) = u16::from_str_radix(data.command.trim_start_matches("0x"), 16) {
            let _command = Jt1078Command::try_from(command_id);
            // 从params中提取终端ID和流水号
            let terminal_id = data
                .params
                .get("terminal_id")
                .cloned()
                .unwrap_or_else(|| "00000000".to_string());
            let sequence_no = data
                .params
                .get("sequence_no")
                .and_then(|s| s.parse::<u16>().ok())
                .unwrap_or(0);

            // 生成平台应答
            return self.build_command(&terminal_id, Jt1078Command::PlatformAck, None, sequence_no);
        }

        Err(ProtocolError::UnsupportedCommand(format!(
            "Unsupported JT1078 command: {}",
            data.command
        )))
    }

    fn name(&self) -> &str {
        "JT1078"
    }

    fn version(&self) -> &str {
        match self.version {
            Jt1078Version::V2016 => "2016",
            Jt1078Version::V2019 => "2019",
        }
    }

    fn validate(&self, data: &[u8]) -> bool {
        // 检查起始标识符
        if data.len() < 4 {
            return false;
        }

        data[0] == 0x30 && data[1] == 0x31 && data[2] == 0x63 && data[3] == 0x64
    }

    fn supported_commands(&self) -> Vec<&str> {
        vec![
            "terminal_register",
            "terminal_heartbeat",
            "realtime_av_request",
            "history_av_request",
            "camera_capture",
            "query_resource_list",
        ]
    }
}

#[cfg(test)]
mod tests;
