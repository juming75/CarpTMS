//! JT1078音频对讲命令实现
//!
//! 实现0x9101实时音频对讲请求命令
//! 根据JT/T 1078-2016协议规范
//! 支持JT808-2011/JT808-2013/JT808-2019协议版本（统一使用主模块 Jt808Version）

use serde::{Deserialize, Serialize};
use tracing::{debug, info};

/// [P0修复] 统一使用主模块的 Jt808Version 枚举，删除本地重复定义。
/// 原本地枚举只有 V2011/V2019（缺少 V2013），与 protocols/jt808/version.rs 不兼容。
use crate::protocols::jt808::version::Jt808Version;

/// 0x9101实时音频控制命令
/// 用于平台向终端发起实时音频对讲请求
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RealtimeAudioControlCommand {
    /// 服务器标志（流媒体服务器ID）
    pub server_flag: u8,
    /// 音视频资源类型
    /// 0: 音视频, 1: 音频, 2: 视频, 3: 视频或音视频
    pub resource_type: u8,
    /// 音频参数
    pub audio_params: AudioControlParams,
    /// 逻辑通道号
    pub channel: u8,
}

/// 音频控制参数
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioControlParams {
    /// 音频格式
    /// 0: G.721, 1: G.722, 2: G.723, 3: G.728, 4: G.729
    /// 5: G.726(6位), 6: G.726(5位), 7: G.726(4位), 8: G.726(3位)
    /// 9: G.726(2位), 10: G.711_u, 11: G.711_a, 12: ADPCM, 13: MP3
    /// 14: 其他
    pub audio_format: u8,
    /// 音频采样率
    /// 0: 8KHz, 1: 22KHz, 2: 32KHz, 3: 44KHz, 4: 48KHz
    pub sample_rate: u8,
    /// 音频声道数
    /// 0: 单声道, 1: 立体声
    pub channels: u8,
    /// 音频位数
    /// 0: 8位, 1: 16位, 2: 32位
    pub bit_depth: u8,
}

/// 0x9102实时音视频传输状态应答
/// 终端收到0x9101后的应答
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RealtimeAVStatusResponse {
    /// 应答流水号（对应0x9101的流水号）
    pub response_serial: u16,
    /// 音视频资源类型
    pub resource_type: u8,
    /// 结果
    /// 0: 成功, 1: 失败, 2: 通道不支持
    pub result: u8,
}

/// 音频对讲命令构建器
/// 用于构建符合JT1078协议的音频对讲命令包
pub struct AudioCommandBuilder {
    /// 终端手机号（设备ID）
    pub terminal_phone: String,
    /// 消息流水号
    pub message_serial: u16,
    /// 音频控制参数
    pub audio_params: AudioControlParams,
    /// 逻辑通道号
    pub channel: u8,
    /// 服务器标识
    pub server_flag: u8,
    /// JT808协议版本
    pub version: Jt808Version,
}

impl AudioCommandBuilder {
    /// 创建新的音频命令构建器
    pub fn new(terminal_phone: String) -> Self {
        Self {
            terminal_phone,
            message_serial: 0,
            audio_params: AudioControlParams {
                audio_format: 10, // G.711_u (常用格式)
                sample_rate: 0,   // 8KHz
                channels: 0,      // 单声道
                bit_depth: 1,     // 16位
            },
            channel: 0,
            server_flag: 0,
            version: Jt808Version::V2011,
        }
    }

    /// 设置协议版本
    pub fn with_version(mut self, version: Jt808Version) -> Self {
        self.version = version;
        self
    }

    /// 设置消息流水号
    pub fn with_serial(mut self, serial: u16) -> Self {
        self.message_serial = serial;
        self
    }

    /// 设置音频格式
    pub fn with_audio_format(mut self, format: u8) -> Self {
        self.audio_params.audio_format = format;
        self
    }

    /// 设置采样率
    pub fn with_sample_rate(mut self, rate: u8) -> Self {
        self.audio_params.sample_rate = rate;
        self
    }

    /// 设置声道数
    pub fn with_channels(mut self, channels: u8) -> Self {
        self.audio_params.channels = channels;
        self
    }

    /// 设置位深度
    pub fn with_bit_depth(mut self, depth: u8) -> Self {
        self.audio_params.bit_depth = depth;
        self
    }

    /// 设置通道号
    pub fn with_channel(mut self, channel: u8) -> Self {
        self.channel = channel;
        self
    }

    /// 设置服务器标识
    pub fn with_server_flag(mut self, flag: u8) -> Self {
        self.server_flag = flag;
        self
    }

    /// 构建0x9101实时音频控制命令
    /// 命令格式（共8字节）：
    /// - 字节1: 服务器标识
    /// - 字节2: 音视频资源类型 (0表示仅音频)
    /// - 字节3: 音频格式
    /// - 字节4: 音频采样率
    /// - 字节5: 音频声道数
    /// - 字节6: 音频位数
    /// - 字节7-8: 保留
    pub fn build_9101_command(&self) -> Vec<u8> {
        let body = vec![
            self.server_flag,
            1, // 音视频资源类型 (0=仅音频)
            self.audio_params.audio_format,
            self.audio_params.sample_rate,
            self.audio_params.channels,
            self.audio_params.bit_depth,
            0, // 保留字节
            0, // 保留字节
        ];

        debug!(
            "Built 0x9101 command for terminal {}, body: {:02x?}",
            self.terminal_phone, body
        );

        body
    }

    /// 构建完整的JT808协议包（包含消息头）
    /// 支持JT808-2011 (6字节BCD手机号) 和 JT808-2019 (10字节BCD终端标识)
    pub fn build_complete_packet(&self) -> Vec<u8> {
        let body = self.build_9101_command();
        self.build_packet_with_body(0x9101, &body)
    }

    /// 构建0x9203停止实时音视频传输命令
    pub fn build_9203_stop_command(&self) -> Vec<u8> {
        let body = vec![1, self.channel];

        self.build_packet_with_body(0x9203, &body)
    }

    /// 构建通用JT808命令包（版本感知）
    fn build_packet_with_body(&self, msg_id: u16, body: &[u8]) -> Vec<u8> {
        let body_len = body.len();

        let (header_capacity, has_version_field) = match self.version {
            Jt808Version::V2011 => (12, false),
            // [P0修复] V2013: bit14=1, 版本号=0x00, 手机号6字节BCD (与V2019头布局相同)
            Jt808Version::V2013 => (13, true),
            Jt808Version::V2019 => (17, true),
        };

        let mut packet = Vec::with_capacity(header_capacity + body_len + 2);

        // 起始标识符
        packet.push(0x7e);

        // 消息ID
        packet.push((msg_id >> 8) as u8);
        packet.push(msg_id as u8);

        // 消息体属性
        let mut body_property = body_len as u16;
        if has_version_field {
            body_property |= 0x4000;
        }
        packet.push((body_property >> 8) as u8);
        packet.push(body_property as u8);

        // 版本号字段 (仅V2013/V2019)
        if has_version_field {
            match self.version {
                Jt808Version::V2013 => packet.push(0x00), // V2013协议版本号
                Jt808Version::V2019 => packet.push(0x01), // V2019协议版本号
                _ => {},
            }
        }

        // 终端手机号/标识
        match self.version {
            Jt808Version::V2011 => {
                let phone_bytes = self.encode_phone_bcd_v2011(&self.terminal_phone);
                packet.extend_from_slice(&phone_bytes);
            },
            // [P0修复] V2013: 6字节BCD (与V2011相同)
            Jt808Version::V2013 => {
                let phone_bytes = self.encode_phone_bcd_v2011(&self.terminal_phone);
                packet.extend_from_slice(&phone_bytes);
            },
            Jt808Version::V2019 => {
                let phone_bytes = self.encode_phone_bcd_v2019(&self.terminal_phone);
                packet.extend_from_slice(&phone_bytes);
            },
        }

        // 消息流水号
        packet.push((self.message_serial >> 8) as u8);
        packet.push(self.message_serial as u8);

        // 消息体
        packet.extend_from_slice(body);

        // 校验码
        let checksum = Self::calculate_checksum(&packet[1..]);
        packet.push(checksum);

        // 结束标识符
        packet.push(0x7e);

        // 转义处理
        let escaped = self.escape_frame(&packet);

        info!(
            "Built JT808 packet for 0x{:04X} command, version={:?}, total size: {} bytes",
            msg_id,
            self.version,
            escaped.len()
        );

        escaped
    }

    /// 编码手机号为BCD格式（6字节，JT808-2011）
    fn encode_phone_bcd_v2011(&self, phone: &str) -> [u8; 6] {
        let mut result = [0x00; 6];
        let clean_phone = phone.replace(|c: char| !c.is_ascii_digit(), "");

        let padded = format!("{:0>12}", &clean_phone[..clean_phone.len().min(12)]);

        for (i, item) in result.iter_mut().enumerate() {
            let high = padded
                .chars()
                .nth(i * 2)
                .unwrap_or('0')
                .to_digit(10)
                .unwrap_or(0) as u8;
            let low = padded
                .chars()
                .nth(i * 2 + 1)
                .unwrap_or('0')
                .to_digit(10)
                .unwrap_or(0) as u8;
            *item = (high << 4) | low;
        }

        result
    }

    /// 编码终端标识为BCD格式（10字节，JT808-2019）
    fn encode_phone_bcd_v2019(&self, phone: &str) -> [u8; 10] {
        let mut result = [0x00; 10];
        let clean_phone = phone.replace(|c: char| !c.is_ascii_digit(), "");

        let padded = format!("{:0>20}", &clean_phone[..clean_phone.len().min(20)]);

        for (i, item) in result.iter_mut().enumerate() {
            let high = padded
                .chars()
                .nth(i * 2)
                .unwrap_or('0')
                .to_digit(10)
                .unwrap_or(0) as u8;
            let low = padded
                .chars()
                .nth(i * 2 + 1)
                .unwrap_or('0')
                .to_digit(10)
                .unwrap_or(0) as u8;
            *item = (high << 4) | low;
        }

        result
    }

    /// 转义完整帧（包含起始/结束标志）
    ///
    /// # P0修复: rposition → position
    /// 从 data[1] 正向搜索第一个 0x7E（帧尾），避免多帧拼接时中间帧被破坏。
    fn escape_frame(&self, data: &[u8]) -> Vec<u8> {
        if data.is_empty() || data[0] != 0x7E {
            return data.to_vec();
        }

        let mut result = vec![0x7E];

        // P0: 正向搜索第一个帧尾 0x7E，避免 rposition 多帧合并
        let end_pos = data[1..]
            .iter()
            .position(|&b| b == 0x7E)
            .map(|p| p + 1)
            .unwrap_or(data.len());

        if end_pos > 1 {
            for &byte in &data[1..end_pos] {
                match byte {
                    0x7E => {
                        result.push(0x7D);
                        result.push(0x02);
                    },
                    0x7D => {
                        result.push(0x7D);
                        result.push(0x01);
                    },
                    _ => {
                        result.push(byte);
                    },
                }
            }
        }

        result.push(0x7E);
        result
    }

    /// 计算异或校验码
    fn calculate_checksum(data: &[u8]) -> u8 {
        data.iter().fold(0, |acc, &b| acc ^ b)
    }
}

/// JT1078音频协议解析器
/// 用于解析终端返回的音频数据和应答
pub struct AudioProtocolParser;

impl AudioProtocolParser {
    /// 解析0x0001终端通用应答
    /// 检查终端是否成功接收0x9101命令
    pub fn parse_terminal_ack(data: &[u8]) -> Option<(u16, u16, u8)> {
        if data.len() < 5 {
            return None;
        }

        // 应答流水号
        let serial = u16::from_be_bytes([data[0], data[1]]);
        // 应答ID
        let ack_id = u16::from_be_bytes([data[2], data[3]]);
        // 结果
        let result = data[4];

        Some((serial, ack_id, result))
    }

    /// 解析JT1078音频帧
    /// 音频帧格式：0x30 0x31 0x63 0x64 + 帧头(12字节) + 音频数据
    pub fn parse_audio_frame(data: &[u8]) -> Option<(u8, Vec<u8>)> {
        if data.len() < 16 {
            return None;
        }

        // 检查起始标识符
        if data[0..4] != [0x30, 0x31, 0x63, 0x64] {
            return None;
        }

        // 数据类型 (字节4) — JT1078-2016标准: 低4位有效, 0x03=音频帧
        let data_type = data[4] & 0x0F;
        if data_type != 0x03 {
            return None;
        }

        // 逻辑通道号 (字节5) — JT1078-2016标准: 完整1字节(范围1-39)，不使用位掩码
        let channel = data[5];

        // 音频数据从第16字节开始
        let audio_data = data[16..].to_vec();

        Some((channel, audio_data))
    }

    /// 验证JT1078协议包
    pub fn validate_jt1078_packet(data: &[u8]) -> bool {
        if data.len() < 4 {
            return false;
        }

        // 检查JT808包
        if data[0] == 0x7e {
            return true;
        }

        // 检查JT1078视频/音频帧
        if data[0..4] == [0x30, 0x31, 0x63, 0x64] {
            return true;
        }

        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_9101_command() {
        let builder = AudioCommandBuilder::new("123456789012".to_string())
            .with_serial(1)
            .with_channel(1);

        let body = builder.build_9101_command();
        assert_eq!(body.len(), 8);
        assert_eq!(body[1], 1); // 音频资源类型
    }

    #[test]
    fn test_build_complete_packet() {
        let builder = AudioCommandBuilder::new("123456789012".to_string())
            .with_serial(1)
            .with_channel(1);

        let packet = builder.build_complete_packet();
        assert!(packet.len() > 12);
        assert_eq!(packet[0], 0x7e); // 起始标识
        assert_eq!(packet[packet.len() - 1], 0x7e); // 结束标识
    }

    #[test]
    fn test_calculate_checksum() {
        let data = vec![0x01, 0x02, 0x03];
        let checksum = AudioCommandBuilder::calculate_checksum(&data);
        assert_eq!(checksum, 0x01 ^ 0x02 ^ 0x03);
    }

    #[test]
    fn test_parse_audio_frame() {
        // 构造一个模拟的JT1078音频帧
        let mut frame = vec![0x30, 0x31, 0x63, 0x64]; // 起始标识
        frame.push(0x03); // 音频数据类型 (JT1078-2016: 0x03=音频帧)
        frame.push(0x01); // 通道1
        frame.extend_from_slice(&[0u8; 10]); // 帧头剩余部分
        frame.extend_from_slice(&[0x00, 0x01, 0x02, 0x03]); // 音频数据

        let result = AudioProtocolParser::parse_audio_frame(&frame);
        assert!(result.is_some());
        let (channel, audio_data) = result.expect("audio frame parse result should be Some");
        assert_eq!(channel, 1);
        assert_eq!(audio_data.len(), 4);
    }
}
