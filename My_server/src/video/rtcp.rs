//! RTCP 协议模块（Phase 1.3 完整实现）
//!
//! 提供：
//! - RTCP 包解析/编码（SR/RR/SDES/BYE/APP 通用头）
//! - SR 发送者信息 / RR 接收报告块（fraction_lost/抖动/LSR/DLSR）
//! - SDES 源描述项（CNAME/NAME/TOOL 等）与 BYE 解析/构建
//! - NTP 时间同步（NTP 64-bit ↔ Unix 秒 / RTP 时间戳线性映射）
//! - SRTCP 保护薄封装（调用 `srtp::SrtpCryptoContext::protect_rtcp`）
//!
//! TWCC 反馈与 RTCP 的融合见 `gcc.rs`（TwccFeedbackPacket ↔ RTCP PT=205 FMT=15）。
//!
//! 参考 RFC 3550 §6 / RFC 3711 §3.4。

use crate::video::srtp::SrtpCryptoContext;

/// RTCP 保护头长度（4 字节固定头 + 4 字节 SSRC）：
/// SRTCP 从此偏移开始加密，SSRC 保持明文（RFC 3711 §3.4）
pub const RTCP_HEADER_LEN: usize = 8;
/// RTCP 固定头长度（V/P/RC + PT + length）
pub const RTCP_FIXED_HEADER_LEN: usize = 4;
/// SR 发送者信息块长度（SSRC 4 + NTP 8 + RTP 时间戳 4 + 包计数 4 + 字节计数 4）
pub const SENDER_INFO_LEN: usize = 24;
/// 接收报告块长度（SSRC 4 + fraction_lost 1 + cumulative 3 + ext_hsn 4 + jitter 4 + LSR 4 + DLSR 4）
pub const REPORT_BLOCK_LEN: usize = 24;

/// NTP 纪元（1900-01-01）与 Unix 纪元（1970-01-01）之间的秒数差
pub const NTP_UNIX_OFFSET: u64 = 2_208_988_800;

/// RTCP 包类型（RFC 3550 §6.4）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RtcpType {
    /// 发送者报告 200
    Sr = 200,
    /// 接收者报告 201
    Rr = 201,
    /// 源描述 202
    Sdes = 202,
    /// 再见 203
    Bye = 203,
    /// 应用自定义 204
    App = 204,
}

impl RtcpType {
    /// 由数值解析
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            200 => Some(RtcpType::Sr),
            201 => Some(RtcpType::Rr),
            202 => Some(RtcpType::Sdes),
            203 => Some(RtcpType::Bye),
            204 => Some(RtcpType::App),
            _ => None,
        }
    }
}

/// 解析后的 RTCP 包
#[derive(Debug, Clone)]
pub struct RtcpPacket {
    /// 版本（应恒为 2）
    pub version: u8,
    /// 填充标志
    pub padding: bool,
    /// 计数/子类型（RC：接收报告数；SDES：块数；BYE：源数）
    pub count: u8,
    /// 包类型
    pub packet_type: RtcpType,
    /// 载荷长度（字节，不含 4 字节固定头；由 length 字段还原）
    pub payload_len: usize,
    /// 载荷（含 SSRC 起的原始字节）
    pub payload: Vec<u8>,
}

impl RtcpPacket {
    /// 解析单个 RTCP 包（不处理复合包中的粘包）
    pub fn parse(data: &[u8]) -> Option<Self> {
        if data.len() < RTCP_FIXED_HEADER_LEN {
            return None;
        }
        let version = (data[0] >> 6) & 0x03;
        let padding = (data[0] & 0x20) != 0;
        let count = data[0] & 0x1F;
        let packet_type = RtcpType::from_u8(data[1])?;
        // length 字段 = 整包 32-bit 字数 - 1（含固定头），故固定头后的载荷 = length * 4 字节
        let payload_len = (u16::from_be_bytes([data[2], data[3]]) as usize) * 4;
        if RTCP_FIXED_HEADER_LEN + payload_len > data.len() {
            return None;
        }
        Some(Self {
            version,
            padding,
            count,
            packet_type,
            payload_len,
            payload: data[RTCP_FIXED_HEADER_LEN..RTCP_FIXED_HEADER_LEN + payload_len].to_vec(),
        })
    }

    /// 解析复合 RTCP 包（一个 UDP 报文中可能携带多个 RTCP 包）
    pub fn parse_compound(data: &[u8]) -> Vec<Self> {
        let mut packets = Vec::new();
        let mut offset = 0;
        while offset + RTCP_FIXED_HEADER_LEN <= data.len() {
            match Self::parse(&data[offset..]) {
                Some(pkt) => {
                    offset += RTCP_FIXED_HEADER_LEN + pkt.payload_len;
                    packets.push(pkt);
                },
                None => break,
            }
        }
        packets
    }

    /// 包内 SSRC（载荷前 4 字节）
    pub fn ssrc(&self) -> Option<u32> {
        if self.payload.len() < 4 {
            return None;
        }
        Some(u32::from_be_bytes([
            self.payload[0],
            self.payload[1],
            self.payload[2],
            self.payload[3],
        ]))
    }

    /// 重新编码为字节流
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(RTCP_FIXED_HEADER_LEN + self.payload.len());
        let mut b0 = 0x80u8; // V=2
        if self.padding {
            b0 |= 0x20;
        }
        b0 |= self.count & 0x1F;
        out.push(b0);
        out.push(self.packet_type as u8);
        // length = 包内总字数 - 1 = payload 字数（固定头占 1 字）
        let words = (self.payload.len() / 4) as u16;
        out.extend_from_slice(&words.to_be_bytes());
        out.extend_from_slice(&self.payload);
        out
    }
}

/// RTCP 发送者报告（SR）字段
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RtcpSenderReport {
    /// 发送者 SSRC
    pub ssrc: u32,
    /// NTP 时间戳（秒）
    pub ntp_seconds: u32,
    /// NTP 时间戳（小数部分）
    pub ntp_fraction: u32,
    /// RTP 时间戳
    pub rtp_timestamp: u32,
    /// 发送包数
    pub packet_count: u32,
    /// 发送字节数
    pub octet_count: u32,
}

impl RtcpSenderReport {
    /// 从 SR 包解析
    pub fn parse(packet: &RtcpPacket) -> Option<Self> {
        if packet.packet_type != RtcpType::Sr || packet.payload.len() < SENDER_INFO_LEN {
            return None;
        }
        let p = &packet.payload;
        Some(Self {
            ssrc: u32::from_be_bytes([p[0], p[1], p[2], p[3]]),
            ntp_seconds: u32::from_be_bytes([p[4], p[5], p[6], p[7]]),
            ntp_fraction: u32::from_be_bytes([p[8], p[9], p[10], p[11]]),
            rtp_timestamp: u32::from_be_bytes([p[12], p[13], p[14], p[15]]),
            packet_count: u32::from_be_bytes([p[16], p[17], p[18], p[19]]),
            octet_count: u32::from_be_bytes([p[20], p[21], p[22], p[23]]),
        })
    }

    /// 构建 SR 包字节流（无接收报告块）
    pub fn build(&self) -> Vec<u8> {
        let mut pkt = Vec::with_capacity(RTCP_FIXED_HEADER_LEN + SENDER_INFO_LEN);
        pkt.push(0x80); // V=2, RC=0
        pkt.push(RtcpType::Sr as u8);
        // length = 总字数 - 1 = 发送者信息字数（固定头占 1 字）
        let words = (SENDER_INFO_LEN / 4) as u16;
        pkt.extend_from_slice(&words.to_be_bytes());
        pkt.extend_from_slice(&self.ssrc.to_be_bytes());
        pkt.extend_from_slice(&self.ntp_seconds.to_be_bytes());
        pkt.extend_from_slice(&self.ntp_fraction.to_be_bytes());
        pkt.extend_from_slice(&self.rtp_timestamp.to_be_bytes());
        pkt.extend_from_slice(&self.packet_count.to_be_bytes());
        pkt.extend_from_slice(&self.octet_count.to_be_bytes());
        pkt
    }
}

/// 接收报告块（RFC 3550 §6.4.2，SR/RR 共用）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RtcpReportBlock {
    /// 被报告的源 SSRC
    pub source_ssrc: u32,
    /// 丢包率（0-255，对应 0-100%，256 为 100%）
    pub fraction_lost: u8,
    /// 累计丢包数（24-bit 有符号）
    pub cumulative_lost: i32,
    /// 扩展最高接收序列号
    pub extended_highest_seq: u32,
    /// 到达间隔抖动（RTP 时间戳单位）
    pub jitter: u32,
    /// 最近收到的 SR 的 NTP 中间 32 位（Last SR，无则 0）
    pub last_sr: u32,
    /// 距收到该 SR 的延迟（1/65536 秒）
    pub delay_since_last_sr: u32,
}

impl RtcpReportBlock {
    /// 从 24 字节块解析
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < REPORT_BLOCK_LEN {
            return None;
        }
        // 累计丢包为 24-bit 有符号整数
        let cum_raw = ((bytes[5] as u32) << 16) | ((bytes[6] as u32) << 8) | (bytes[7] as u32);
        let cumulative_lost = if cum_raw & 0x800000 != 0 {
            -(1 << 24) + cum_raw as i32
        } else {
            cum_raw as i32
        };
        Some(Self {
            source_ssrc: u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
            fraction_lost: bytes[4],
            cumulative_lost,
            extended_highest_seq: u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]),
            jitter: u32::from_be_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]),
            last_sr: u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]),
            delay_since_last_sr: u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]),
        })
    }

    /// 编码为 24 字节块
    pub fn encode(&self) -> [u8; REPORT_BLOCK_LEN] {
        let mut out = [0u8; REPORT_BLOCK_LEN];
        out[0..4].copy_from_slice(&self.source_ssrc.to_be_bytes());
        out[4] = self.fraction_lost;
        // 24-bit 补码：取低 24 位（保留符号位，负值可往返）
        let cum_raw = (self.cumulative_lost as u32) & 0x00FF_FFFF;
        out[5] = (cum_raw >> 16) as u8;
        out[6] = (cum_raw >> 8) as u8;
        out[7] = cum_raw as u8;
        out[8..12].copy_from_slice(&self.extended_highest_seq.to_be_bytes());
        out[12..16].copy_from_slice(&self.jitter.to_be_bytes());
        out[16..20].copy_from_slice(&self.last_sr.to_be_bytes());
        out[20..24].copy_from_slice(&self.delay_since_last_sr.to_be_bytes());
        out
    }
}

/// RTCP 接收者报告（RR）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RtcpReceiverReport {
    /// 报告者 SSRC
    pub ssrc: u32,
    /// 接收报告块（最多 31 个）
    pub blocks: Vec<RtcpReportBlock>,
}

impl RtcpReceiverReport {
    /// 从 RR 包解析
    pub fn parse(packet: &RtcpPacket) -> Option<Self> {
        if packet.packet_type != RtcpType::Rr || packet.payload.len() < 4 {
            return None;
        }
        let p = &packet.payload;
        let ssrc = u32::from_be_bytes([p[0], p[1], p[2], p[3]]);
        let mut blocks = Vec::new();
        let mut offset = 4;
        while offset + REPORT_BLOCK_LEN <= p.len() {
            if let Some(block) = RtcpReportBlock::parse(&p[offset..]) {
                blocks.push(block);
            }
            offset += REPORT_BLOCK_LEN;
        }
        Some(Self { ssrc, blocks })
    }

    /// 构建 RR 包字节流
    pub fn build(&self) -> Vec<u8> {
        let payload_len = 4 + REPORT_BLOCK_LEN * self.blocks.len();
        let mut pkt = Vec::with_capacity(RTCP_FIXED_HEADER_LEN + payload_len);
        pkt.push(0x80 | ((self.blocks.len() as u8) & 0x1F));
        pkt.push(RtcpType::Rr as u8);
        let words = (payload_len / 4) as u16;
        pkt.extend_from_slice(&words.to_be_bytes());
        pkt.extend_from_slice(&self.ssrc.to_be_bytes());
        for block in &self.blocks {
            pkt.extend_from_slice(&block.encode());
        }
        pkt
    }
}

/// SDES 项类型（RFC 3550 §6.5）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SdesItemType {
    End = 0,
    Cname = 1,
    Name = 2,
    Email = 3,
    Phone = 4,
    Location = 5,
    Tool = 6,
    Note = 7,
}

impl SdesItemType {
    /// 由数值解析
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(SdesItemType::End),
            1 => Some(SdesItemType::Cname),
            2 => Some(SdesItemType::Name),
            3 => Some(SdesItemType::Email),
            4 => Some(SdesItemType::Phone),
            5 => Some(SdesItemType::Location),
            6 => Some(SdesItemType::Tool),
            7 => Some(SdesItemType::Note),
            _ => None,
        }
    }
}

/// SDES 项
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SdesItem {
    pub item_type: SdesItemType,
    pub value: String,
}

/// SDES 块（一个源的一组描述项）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SdesChunk {
    /// 源 SSRC/CSRC
    pub ssrc: u32,
    /// 描述项列表
    pub items: Vec<SdesItem>,
}

impl SdesChunk {
    /// 从字节流解析一个块，返回（块, 消耗字节数）
    pub fn parse(data: &[u8]) -> Option<(Self, usize)> {
        if data.len() < 4 {
            return None;
        }
        let ssrc = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
        let mut items = Vec::new();
        let mut offset = 4;
        while offset < data.len() {
            let type_byte = data[offset];
            if type_byte == 0 {
                // END 项：填充到 32-bit 边界
                offset += 1;
                while offset % 4 != 0 && offset < data.len() {
                    offset += 1;
                }
                return Some((Self { ssrc, items }, offset));
            }
            if offset + 2 > data.len() {
                return None;
            }
            let item_type = SdesItemType::from_u8(type_byte)?;
            let len = data[offset + 1] as usize;
            if offset + 2 + len > data.len() {
                return None;
            }
            let value = String::from_utf8_lossy(&data[offset + 2..offset + 2 + len]).to_string();
            items.push(SdesItem { item_type, value });
            offset += 2 + len;
        }
        // 未见 END 也接受（容错）
        Some((Self { ssrc, items }, offset))
    }

    /// 编码为字节流（含 END 填充到 32-bit 边界）
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&self.ssrc.to_be_bytes());
        for item in &self.items {
            out.push(item.item_type as u8);
            out.push(item.value.len() as u8);
            out.extend_from_slice(item.value.as_bytes());
        }
        out.push(0); // END
        while out.len() % 4 != 0 {
            out.push(0);
        }
        out
    }
}

/// RTCP 源描述（SDES）包
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RtcpSdes {
    pub chunks: Vec<SdesChunk>,
}

impl RtcpSdes {
    /// 从 SDES 包解析
    pub fn parse(packet: &RtcpPacket) -> Option<Self> {
        if packet.packet_type != RtcpType::Sdes {
            return None;
        }
        let mut chunks = Vec::new();
        let mut offset = 0;
        while offset < packet.payload.len() {
            match SdesChunk::parse(&packet.payload[offset..]) {
                Some((chunk, consumed)) => {
                    chunks.push(chunk);
                    offset += consumed;
                },
                None => break,
            }
        }
        Some(Self { chunks })
    }

    /// 构建 SDES 包字节流
    pub fn build(&self) -> Vec<u8> {
        let mut payload = Vec::new();
        for chunk in &self.chunks {
            payload.extend_from_slice(&chunk.encode());
        }
        let mut pkt = Vec::with_capacity(RTCP_FIXED_HEADER_LEN + payload.len());
        pkt.push(0x80 | ((self.chunks.len() as u8) & 0x1F));
        pkt.push(RtcpType::Sdes as u8);
        let words = (payload.len() / 4) as u16;
        pkt.extend_from_slice(&words.to_be_bytes());
        pkt.extend_from_slice(&payload);
        pkt
    }
}

/// RTCP BYE 包
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RtcpBye {
    /// 离开的源 SSRC/CSRC 列表
    pub sources: Vec<u32>,
    /// 离开原因（可选）
    pub reason: Option<String>,
}

impl RtcpBye {
    /// 从 BYE 包解析
    pub fn parse(packet: &RtcpPacket) -> Option<Self> {
        if packet.packet_type != RtcpType::Bye {
            return None;
        }
        let p = &packet.payload;
        let mut sources = Vec::new();
        let mut offset = 0;
        while offset + 4 <= p.len() && sources.len() < packet.count as usize {
            sources.push(u32::from_be_bytes([
                p[offset],
                p[offset + 1],
                p[offset + 2],
                p[offset + 3],
            ]));
            offset += 4;
        }
        // 可选原因字段：长度 1 字节 + 文本（填充到 32-bit）
        let reason = if offset < p.len() {
            let len = p[offset] as usize;
            if offset + 1 + len <= p.len() {
                Some(String::from_utf8_lossy(&p[offset + 1..offset + 1 + len]).to_string())
            } else {
                None
            }
        } else {
            None
        };
        Some(Self { sources, reason })
    }

    /// 构建 BYE 包字节流
    pub fn build(&self) -> Vec<u8> {
        let mut payload = Vec::new();
        for ssrc in &self.sources {
            payload.extend_from_slice(&ssrc.to_be_bytes());
        }
        if let Some(reason) = &self.reason {
            let bytes = reason.as_bytes();
            payload.push(bytes.len() as u8);
            payload.extend_from_slice(bytes);
            while payload.len() % 4 != 0 {
                payload.push(0);
            }
        }
        let mut pkt = Vec::with_capacity(RTCP_FIXED_HEADER_LEN + payload.len());
        pkt.push(0x80 | ((self.sources.len() as u8) & 0x1F));
        pkt.push(RtcpType::Bye as u8);
        let words = (payload.len() / 4) as u16;
        pkt.extend_from_slice(&words.to_be_bytes());
        pkt.extend_from_slice(&payload);
        pkt
    }
}

// ==================== NTP 时间同步 ====================

/// NTP 64-bit 时间戳（秒 + 小数）转 Unix 秒（浮点，含小数精度）
pub fn ntp_to_unix_seconds(ntp_seconds: u32, ntp_fraction: u32) -> f64 {
    let secs = (ntp_seconds as u64).saturating_sub(NTP_UNIX_OFFSET) as f64;
    secs + (ntp_fraction as f64) / (u32::MAX as f64 + 1.0)
}

/// Unix 秒（浮点）转 NTP 64-bit 时间戳
pub fn unix_to_ntp(unix_secs: f64) -> (u32, u32) {
    let ntp = unix_secs + NTP_UNIX_OFFSET as f64;
    let secs = ntp.floor();
    let frac = ((ntp - secs) * (u32::MAX as f64 + 1.0)) as u32;
    (secs as u32, frac)
}

/// NTP 中间 32 位（秒低 16 位 + 小数高 16 位），用于 RR 的 LSR 字段
pub fn ntp_middle32(ntp_seconds: u32, ntp_fraction: u32) -> u32 {
    ((ntp_seconds & 0xFFFF) << 16) | (ntp_fraction >> 16)
}

/// RTP 时间戳 ↔ 墙钟线性映射器（由 SR 锚点建立）
///
/// 用于音视频同步与 NTP 时间还原：`wall = base_wall + (rtp_ts - base_rtp) / clock_rate`
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RtpTimestampMapper {
    /// 锚点 RTP 时间戳
    pub base_rtp_timestamp: u32,
    /// 锚点墙钟时间（Unix 秒，浮点）
    pub base_wall_seconds: f64,
    /// 时钟频率（Hz，如视频 90000 / G.711 音频 8000）
    pub clock_rate: u32,
}

impl RtpTimestampMapper {
    /// 由 SR 报告建立映射锚点
    pub fn from_sender_report(sr: &RtcpSenderReport, clock_rate: u32) -> Self {
        Self {
            base_rtp_timestamp: sr.rtp_timestamp,
            base_wall_seconds: ntp_to_unix_seconds(sr.ntp_seconds, sr.ntp_fraction),
            clock_rate,
        }
    }

    /// RTP 时间戳 → 墙钟 Unix 秒（处理 u32 环绕，取带符号差值）
    pub fn rtp_to_wall(&self, rtp_timestamp: u32) -> f64 {
        let delta = rtp_timestamp.wrapping_sub(self.base_rtp_timestamp) as i32;
        self.base_wall_seconds + delta as f64 / self.clock_rate as f64
    }

    /// 墙钟 Unix 秒 → RTP 时间戳
    pub fn wall_to_rtp(&self, wall_seconds: f64) -> u32 {
        let delta = (wall_seconds - self.base_wall_seconds) * self.clock_rate as f64;
        self.base_rtp_timestamp.wrapping_add(delta as i32 as u32)
    }
}

/// SRTCP 保护薄封装（RFC 3711 §3.4）
///
/// 在 `SrtpCryptoContext` 之上提供包级 API：
/// - `protect`：输入明文 RTCP，输出 `[头|密文|index|tag]`
/// - `unprotect`：输入 SRTCP，输出明文 RTCP
pub struct SrtcpProtector {
    ctx: SrtpCryptoContext,
}

impl SrtcpProtector {
    /// 由 SRTP 会话上下文创建
    pub fn new(ctx: SrtpCryptoContext) -> Self {
        Self { ctx }
    }

    /// 底层会话上下文（供统计/调试）
    pub fn context(&self) -> &SrtpCryptoContext {
        &self.ctx
    }

    /// 保护 RTCP 包
    pub fn protect(&mut self, rtcp: &mut Vec<u8>) -> Result<(), String> {
        self.ctx.protect_rtcp(rtcp)
    }

    /// 解除 SRTCP 保护
    pub fn unprotect(&mut self, srtcp: &mut Vec<u8>) -> Result<(), String> {
        self.ctx.unprotect_rtcp(srtcp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::video::srtp::SrtpSuite;

    #[test]
    fn test_sr_parse_build() {
        let sr = RtcpSenderReport {
            ssrc: 0xCAFEBABE,
            ntp_seconds: 3_900_000_000,
            ntp_fraction: 0x12345678,
            rtp_timestamp: 0xDEADBEEF,
            packet_count: 42,
            octet_count: 123456,
        };
        let bytes = sr.build();
        assert_eq!(bytes.len(), RTCP_FIXED_HEADER_LEN + SENDER_INFO_LEN);
        let pkt = RtcpPacket::parse(&bytes).expect("parse SR");
        assert_eq!(pkt.packet_type, RtcpType::Sr);
        assert_eq!(pkt.version, 2);
        assert_eq!(pkt.ssrc(), Some(0xCAFEBABE));
        let parsed = RtcpSenderReport::parse(&pkt).expect("parse sender info");
        assert_eq!(parsed, sr);
    }

    #[test]
    fn test_rr_parse_build_with_blocks() {
        let rr = RtcpReceiverReport {
            ssrc: 0x1111,
            blocks: vec![
                RtcpReportBlock {
                    source_ssrc: 0x2222,
                    fraction_lost: 13, // 约 5%
                    cumulative_lost: 7,
                    extended_highest_seq: 0x0001_ABCD,
                    jitter: 320,
                    last_sr: 0x1234_5678,
                    delay_since_last_sr: 65536, // 1 秒
                },
                RtcpReportBlock {
                    source_ssrc: 0x3333,
                    fraction_lost: 0,
                    cumulative_lost: -2, // 负值（乱序补偿场景）
                    extended_highest_seq: 100,
                    jitter: 0,
                    last_sr: 0,
                    delay_since_last_sr: 0,
                },
            ],
        };
        let bytes = rr.build();
        let pkt = RtcpPacket::parse(&bytes).expect("parse RR");
        assert_eq!(pkt.packet_type, RtcpType::Rr);
        assert_eq!(pkt.count, 2);
        let parsed = RtcpReceiverReport::parse(&pkt).expect("parse RR fields");
        assert_eq!(parsed, rr);
    }

    #[test]
    fn test_sdes_parse_build() {
        let sdes = RtcpSdes {
            chunks: vec![SdesChunk {
                ssrc: 0xABCD,
                items: vec![
                    SdesItem {
                        item_type: SdesItemType::Cname,
                        value: "user@host".to_string(),
                    },
                    SdesItem {
                        item_type: SdesItemType::Tool,
                        value: "CarpTMS".to_string(),
                    },
                ],
            }],
        };
        let bytes = sdes.build();
        assert_eq!(bytes.len() % 4, 0);
        let pkt = RtcpPacket::parse(&bytes).expect("parse SDES");
        assert_eq!(pkt.packet_type, RtcpType::Sdes);
        let parsed = RtcpSdes::parse(&pkt).expect("parse SDES chunks");
        assert_eq!(parsed, sdes);
    }

    #[test]
    fn test_bye_parse_build_with_reason() {
        let bye = RtcpBye {
            sources: vec![0x1234, 0x5678],
            reason: Some("session end".to_string()),
        };
        let bytes = bye.build();
        let pkt = RtcpPacket::parse(&bytes).expect("parse BYE");
        assert_eq!(pkt.packet_type, RtcpType::Bye);
        assert_eq!(pkt.count, 2);
        let parsed = RtcpBye::parse(&pkt).expect("parse BYE fields");
        assert_eq!(parsed, bye);

        // 无原因
        let bye_no_reason = RtcpBye {
            sources: vec![0x9999],
            reason: None,
        };
        let pkt2 = RtcpPacket::parse(&bye_no_reason.build()).expect("parse BYE2");
        assert_eq!(RtcpBye::parse(&pkt2).expect("parse"), bye_no_reason);
    }

    #[test]
    fn test_compound_packet_parse() {
        let sr = RtcpSenderReport {
            ssrc: 1,
            ntp_seconds: 2,
            ntp_fraction: 3,
            rtp_timestamp: 4,
            packet_count: 5,
            octet_count: 6,
        };
        let bye = RtcpBye {
            sources: vec![1],
            reason: None,
        };
        let mut compound = sr.build();
        compound.extend_from_slice(&bye.build());

        let packets = RtcpPacket::parse_compound(&compound);
        assert_eq!(packets.len(), 2);
        assert_eq!(packets[0].packet_type, RtcpType::Sr);
        assert_eq!(packets[1].packet_type, RtcpType::Bye);
    }

    #[test]
    fn test_ntp_conversions() {
        // Unix 0 = NTP 2208988800
        let (secs, frac) = unix_to_ntp(0.0);
        assert_eq!(secs, NTP_UNIX_OFFSET as u32);
        assert_eq!(frac, 0);
        // 往返精度 < 1ms
        let unix_in = 1_700_000_000.5;
        let (s, f) = unix_to_ntp(unix_in);
        let unix_out = ntp_to_unix_seconds(s, f);
        assert!((unix_in - unix_out).abs() < 1e-3);
    }

    #[test]
    fn test_ntp_middle32() {
        assert_eq!(ntp_middle32(0x0001_0002, 0xFFFF_0000), 0x0002_FFFF);
    }

    #[test]
    fn test_rtp_timestamp_mapper() {
        let sr = RtcpSenderReport {
            ssrc: 1,
            ntp_seconds: NTP_UNIX_OFFSET as u32 + 1000, // Unix 1000s
            ntp_fraction: 0,
            rtp_timestamp: 90_000, // 锚点 = 第 1 秒（90kHz）
            packet_count: 0,
            octet_count: 0,
        };
        let mapper = RtpTimestampMapper::from_sender_report(&sr, 90_000);
        // 锚点后 0.5s
        let wall = mapper.rtp_to_wall(90_000 + 45_000);
        assert!((wall - 1000.5).abs() < 1e-6);
        // 锚点前（u32 环绕方向）
        let wall_before = mapper.rtp_to_wall(90_000 - 90_000);
        assert!((wall_before - 999.0).abs() < 1e-6);
        // 反向映射往返
        let rtp = mapper.wall_to_rtp(1001.25);
        assert_eq!(rtp, 90_000 + 112_500);
    }

    #[test]
    fn test_srtcp_protect_unprotect_roundtrip() {
        let mk = [0x2Bu8; 16];
        let ms = [0xF9u8; 14];
        let ctx = SrtpCryptoContext::new(SrtpSuite::AesCm128HmacSha1_80, &mk, &ms, 0x1234).unwrap();
        let mut tx = SrtcpProtector::new(ctx);
        let ctx = SrtpCryptoContext::new(SrtpSuite::AesCm128HmacSha1_80, &mk, &ms, 0x1234).unwrap();
        let mut rx = SrtcpProtector::new(ctx);

        let sr = RtcpSenderReport {
            ssrc: 0x1234,
            ntp_seconds: 100,
            ntp_fraction: 200,
            rtp_timestamp: 300,
            packet_count: 10,
            octet_count: 4096,
        };
        let mut plain = sr.build();
        let original = plain.clone();
        tx.protect(&mut plain).unwrap();
        // 加密后头部仍可解析（头 8 字节明文），但 SSRC 区已加密
        assert_ne!(&plain[8..28], &original[8..28], "sender info must be encrypted");
        rx.unprotect(&mut plain).unwrap();
        assert_eq!(plain, original, "SRTCP roundtrip must restore");
    }

    #[test]
    fn test_srtcp_bad_packet_rejected() {
        let mk = [0x2Bu8; 16];
        let ms = [0xF9u8; 14];
        let ctx = SrtpCryptoContext::new(SrtpSuite::AesCm128HmacSha1_80, &mk, &ms, 0x99).unwrap();
        let mut rx = SrtcpProtector::new(ctx);
        // 空包
        let mut empty: Vec<u8> = vec![];
        assert!(rx.unprotect(&mut empty).is_err());
        // 明文 RTCP 直接丢给解保护（无 index/tag）
        let sr = RtcpSenderReport {
            ssrc: 1,
            ntp_seconds: 2,
            ntp_fraction: 3,
            rtp_timestamp: 4,
            packet_count: 5,
            octet_count: 6,
        };
        let mut plain = sr.build();
        assert!(rx.unprotect(&mut plain).is_err());
    }
}
