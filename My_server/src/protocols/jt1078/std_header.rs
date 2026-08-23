//! JT/T 1078-2016 国标数据帧头严格解析器
//!
//! 依据 JT/T 1078-2016 数据帧头定义（RTP 风格，完整头最大 30 字节）：
//!
//! | 起始字节 | 字段 | 类型 | 说明 |
//! |---|---|---|---|
//! | 0  | 帧头标识 | DWORD | 固定 0x30 0x31 0x63 0x64（"01cd"）|
//! | 4  | V(2b) P(1b) X(1b) CC(4b) | BYTE | V=2，X=0，CC=1 |
//! | 5  | M(1b) + PT(7b) | BYTE | M=帧边界标志，PT=负载类型 |
//! | 6  | 包序号 | WORD | 每发一包加 1 |
//! | 8  | SIM卡号 | BCD[6] | 终端 SIM 卡号 |
//! | 14 | 逻辑通道号 | BYTE | JT/T 1076-2016 表2 |
//! | 15 | 数据类型(高4b) + 分包标记(低4b) | BYTE | 见下 |
//! | 16 | 时间戳 | BYTE[8] | 帧相对时间(ms)；数据类型=0100(透传)时无此字段 |
//! | 24 | Last I Frame Interval | WORD | 仅视频帧存在 |
//! | 26 | Last Frame Interval | WORD | 仅视频帧存在 |
//! | 28 | 数据体长度 | WORD | 后续数据体长度（不含本字段）|
//! | 30 | 数据体 | BYTE[n] | 长度不超过 950 字节 |
//!
//! 数据类型（字节15高4位）：0000=视频I帧 0001=视频P帧 0010=视频B帧 0011=音频帧 0100=透传
//! 分包标记（字节15低4位）：0000=原子包 0001=首包 0010=尾包 0011=中间包
//! 5-15 为保留值，可作为厂商私有扩展位（解析为 Unknown，不拒绝）。
//!
//! 帧头总长随数据类型变化：视频帧 30B / 音频帧 26B（无两个间隔字段）/ 透传 18B（无时间戳与间隔）。

use super::header::bcd_to_string;
use super::VideoDataType;

/// 帧头标识 "01cd"
pub const JT1078_STD_MAGIC: [u8; 4] = [0x30, 0x31, 0x63, 0x64];
/// 字节4 固定位：V=2, X=0, CC=1（P 允许 0/1）
pub const STD_BYTE4_MASK: u8 = 0x81;
/// 国标单包数据体上限
pub const STD_MAX_BODY: usize = 950;

/// 分包标记（字节15低4位）
pub mod subpackage {
    /// 原子包，不可拆分
    pub const ATOMIC: u8 = 0;
    /// 分包处理的第一个包
    pub const FIRST: u8 = 1;
    /// 分包处理的最后一个包
    pub const LAST: u8 = 2;
    /// 分包处理的中间包
    pub const MIDDLE: u8 = 3;
}

/// 国标帧头解析结果
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StdJt1078Header {
    /// M 标志位（完整数据帧边界）
    pub marker: bool,
    /// 负载类型 PT（7位）
    pub payload_type: u8,
    /// 包序号
    pub sequence: u16,
    /// SIM卡号（BCD[6] 解码后字符串）
    pub sim_card_no: String,
    /// 逻辑通道号
    pub logic_channel: u8,
    /// 数据类型（字节15高4位：0=I帧 1=P帧 2=B帧 3=音频 4=透传）
    pub data_type: u8,
    /// 分包标记（字节15低4位）
    pub subpackage_mark: u8,
    /// 时间戳（ms，帧相对时间）；透传帧无此字段
    pub timestamp: Option<u64>,
    /// 与上一关键帧间隔（ms）；非视频帧无此字段
    pub last_i_frame_interval: Option<u16>,
    /// 与上一帧间隔（ms）；非视频帧无此字段
    pub last_frame_interval: Option<u16>,
    /// 数据体长度（字节28-29 WORD，透传/音频帧位置前移）
    pub body_len: u16,
    /// 帧头实际长度（30/26/18，随数据类型变化）
    pub header_length: usize,
}

impl StdJt1078Header {
    /// 严格解析国标帧头。
    ///
    /// 校验顺序：magic → 字节4 固定位（V=2, X=0, CC=1）→ 数据类型合法。
    /// 数据不足或字段不符合国标定义时返回 `None`，由调用方回退到厂商变体解析。
    ///
    /// 注意：本函数只解析帧头本身，不要求 `data` 包含完整数据体
    /// （TCP 流式场景可先用部分数据探测头长与体长）。
    pub fn parse(data: &[u8]) -> Option<Self> {
        // 最小可探测长度：magic(4)+byte4(1)+M/PT(1)+seq(2)+SIM(6)+ch(1)+type/mark(1)+body_len(2) = 18
        if data.len() < 18 {
            return None;
        }
        if data[0..4] != JT1078_STD_MAGIC {
            return None;
        }

        // 字节4: V=2(bit7-6=10), P(固定0,容忍1), X=0(bit4), CC=1(bit3-0=0001)
        let b4 = data[4];
        if (b4 & STD_BYTE4_MASK) != STD_BYTE4_MASK
            || (b4 & 0xC0) != 0x80
            || (b4 & 0x10) != 0
            || (b4 & 0x0F) != 1
        {
            return None;
        }

        let marker = (data[5] & 0x80) != 0;
        let payload_type = data[5] & 0x7F;
        let sequence = u16::from_be_bytes([data[6], data[7]]);
        let sim_card_no = bcd_to_string(&data[8..14]);
        let logic_channel = data[14];

        let data_type = data[15] >> 4;
        let subpackage_mark = data[15] & 0x0F;

        // [黑屏修复] 国标数据类型仅允许 0-4（I/P/B/音频/透传）。
        // 若解析出 5-15（保留值），说明 data[4] 极可能是厂商 20B 变体帧的
        // 数据类型字节（如 0x81 = SIM切换标志+P帧），恰好碰巧通过上方字节4
        // V/P/X/CC 校验而被误判为国标帧，此时从 data[15]>>4 取到的只是
        // last_i_frame_interval 的随机高位。必须拒绝国标解析，交由厂商回退路径，
        // 否则这些 SIM 标志帧会被当作 Unknown 丢弃，导致 GOP 残缺、前端黑屏。
        if data_type > 4 {
            return None;
        }

        // 帧头长度随数据类型变化：
        // 透传(4)：无时间戳与间隔字段 → 16 + body_len字段(2) = 18
        // 音频(3)：有时间戳、无间隔字段 → 16 + 8 + 2 = 26
        // 视频(0/1/2)：完整 → 16 + 8 + 4 + 2 = 30
        // 保留类型(5-15，厂商扩展位)：按完整视频帧头处理，保证解析路径安全
        let (header_length, has_timestamp, has_intervals) = match data_type {
            4 => (18usize, false, false),
            3 => (26usize, true, false),
            _ => (30usize, true, true),
        };

        if data.len() < header_length {
            return None;
        }

        let timestamp = if has_timestamp {
            Some(u64::from_be_bytes(data[16..24].try_into().ok()?))
        } else {
            None
        };
        let last_i_frame_interval = if has_intervals {
            Some(u16::from_be_bytes([data[24], data[25]]))
        } else {
            None
        };
        let last_frame_interval = if has_intervals {
            Some(u16::from_be_bytes([data[26], data[27]]))
        } else {
            None
        };
        let body_len = u16::from_be_bytes([data[header_length - 2], data[header_length - 1]]);

        if body_len as usize > STD_MAX_BODY {
            log::debug!(
                "[JT1078-STD] body_len={} 超过国标上限 {}B，可能为厂商扩展",
                body_len,
                STD_MAX_BODY
            );
        }

        Some(Self {
            marker,
            payload_type,
            sequence,
            sim_card_no,
            logic_channel,
            data_type,
            subpackage_mark,
            timestamp,
            last_i_frame_interval,
            last_frame_interval,
            body_len,
            header_length,
        })
    }

    /// 原子包（不可拆分，单包即完整帧）
    pub fn is_atomic(&self) -> bool {
        self.subpackage_mark == subpackage::ATOMIC
    }
    /// 分包首包
    pub fn is_first(&self) -> bool {
        self.subpackage_mark == subpackage::FIRST
    }
    /// 分包尾包
    pub fn is_last(&self) -> bool {
        self.subpackage_mark == subpackage::LAST
    }
    /// 分包中间包
    pub fn is_middle(&self) -> bool {
        self.subpackage_mark == subpackage::MIDDLE
    }
    /// 是否视频帧（I/P/B）
    pub fn is_video(&self) -> bool {
        matches!(self.data_type, 0 | 1 | 2)
    }
    /// 映射到 VideoDataType
    pub fn video_data_type(&self) -> VideoDataType {
        VideoDataType::from(self.data_type)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 构造国标帧头测试报文（视频 I 帧原子包）
    fn build_std_video_packet(body: &[u8], subpackage_mark: u8) -> Vec<u8> {
        let mut buf = Vec::with_capacity(30 + body.len());
        buf.extend_from_slice(&JT1078_STD_MAGIC); // 0..4
        buf.push(0x81); // V=2,P=0,X=0,CC=1
        buf.push(0x60); // M=0, PT=96
        buf.extend_from_slice(&7u16.to_be_bytes()); // 包序号
        buf.extend_from_slice(&[0x13, 0x80, 0x00, 0x00, 0x00, 0x00]); // SIM BCD
        buf.push(1); // 逻辑通道号
        buf.push((0 << 4) | subpackage_mark); // 数据类型=I帧 + 分包标记
        buf.extend_from_slice(&1234u64.to_be_bytes()); // 时间戳
        buf.extend_from_slice(&100u16.to_be_bytes()); // Last I Frame Interval
        buf.extend_from_slice(&33u16.to_be_bytes()); // Last Frame Interval
        buf.extend_from_slice(&(body.len() as u16).to_be_bytes()); // 数据体长度
        buf.extend_from_slice(body);
        buf
    }

    #[test]
    fn test_parse_std_video_atomic() {
        let body = vec![0xAA; 200];
        let pkt = build_std_video_packet(&body, subpackage::ATOMIC);
        let h = StdJt1078Header::parse(&pkt).expect("国标30B视频帧头应解析成功");
        assert_eq!(h.header_length, 30);
        assert_eq!(h.sequence, 7);
        assert_eq!(h.sim_card_no, "138000000000");
        assert_eq!(h.logic_channel, 1);
        assert_eq!(h.data_type, 0);
        assert!(h.is_atomic());
        assert!(h.is_video());
        assert_eq!(h.timestamp, Some(1234));
        assert_eq!(h.last_i_frame_interval, Some(100));
        assert_eq!(h.last_frame_interval, Some(33));
        assert_eq!(h.body_len as usize, 200);
        assert_eq!(h.video_data_type(), VideoDataType::IFrame);
        // 帧头+体完整
        assert_eq!(pkt.len(), h.header_length + h.body_len as usize);
    }

    #[test]
    fn test_parse_std_audio_header_26b() {
        let mut pkt = Vec::new();
        pkt.extend_from_slice(&JT1078_STD_MAGIC);
        pkt.push(0x81);
        pkt.push(0x08); // PT=8 (G.711A)
        pkt.extend_from_slice(&1u16.to_be_bytes());
        pkt.extend_from_slice(&[0x13, 0x90, 0x00, 0x00, 0x00, 0x00]);
        pkt.push(2);
        pkt.push(0x30); // 数据类型=3(音频) + 原子包
        pkt.extend_from_slice(&500u64.to_be_bytes()); // 时间戳
        pkt.extend_from_slice(&160u16.to_be_bytes()); // body_len
        let h = StdJt1078Header::parse(&pkt).expect("音频帧头26B应解析成功");
        assert_eq!(h.header_length, 26);
        assert!(h.timestamp.is_some());
        assert!(h.last_i_frame_interval.is_none());
        assert_eq!(h.body_len, 160);
        assert_eq!(h.video_data_type(), VideoDataType::AudioFrame);
    }

    #[test]
    fn test_parse_std_transparent_header_18b() {
        let mut pkt = Vec::new();
        pkt.extend_from_slice(&JT1078_STD_MAGIC);
        pkt.push(0x81);
        pkt.push(0x00);
        pkt.extend_from_slice(&0u16.to_be_bytes());
        pkt.extend_from_slice(&[0x00; 6]);
        pkt.push(1);
        pkt.push(0x40); // 数据类型=4(透传) + 原子包
        pkt.extend_from_slice(&10u16.to_be_bytes()); // body_len（透传无时间戳）
        let h = StdJt1078Header::parse(&pkt).expect("透传帧头18B应解析成功");
        assert_eq!(h.header_length, 18);
        assert!(h.timestamp.is_none());
        assert_eq!(h.body_len, 10);
        assert_eq!(h.video_data_type(), VideoDataType::Transparent);
    }

    #[test]
    fn test_reject_vendor_20b_header() {
        // 厂商 20B 变体：字节4 是数据类型（如 0x00）而非 V/P/X/CC=0x81，
        // 严格解析必须拒绝，交由厂商回退路径处理
        let mut pkt = vec![0u8; 40];
        pkt[0..4].copy_from_slice(&JT1078_STD_MAGIC);
        pkt[4] = 0x00; // 数据类型位（非 0x81）
        pkt[5] = 1; // 通道号
        pkt[8] = 0x13;
        pkt[9] = 0x80;
        assert!(StdJt1078Header::parse(&pkt).is_none());
    }

    #[test]
    fn test_reject_invalid_byte4() {
        let body = vec![0u8; 8];
        let mut pkt = build_std_video_packet(&body, subpackage::ATOMIC);
        pkt[4] = 0x41; // V=1，不符合国标 V=2
        assert!(StdJt1078Header::parse(&pkt).is_none());
        let mut pkt = build_std_video_packet(&body, subpackage::ATOMIC);
        pkt[4] = 0x91; // X=1，国标固定为0
        assert!(StdJt1078Header::parse(&pkt).is_none());
    }

    #[test]
    fn test_parse_std_fragment_marks() {
        let body = vec![0u8; 900];
        let first = build_std_video_packet(&body, subpackage::FIRST);
        let middle = build_std_video_packet(&body, subpackage::MIDDLE);
        let last = build_std_video_packet(&body, subpackage::LAST);
        let h1 = StdJt1078Header::parse(&first).unwrap();
        let h2 = StdJt1078Header::parse(&middle).unwrap();
        let h3 = StdJt1078Header::parse(&last).unwrap();
        assert!(h1.is_first() && !h1.is_last());
        assert!(h2.is_middle());
        assert!(h3.is_last() && !h3.is_first());
    }

    #[test]
    fn test_truncated_header_returns_none() {
        let body = vec![0u8; 8];
        let pkt = build_std_video_packet(&body, subpackage::ATOMIC);
        // 截断到 29B：不足 30B 视频帧头
        assert!(StdJt1078Header::parse(&pkt[..29]).is_none());
        // 最小探测长度以下
        assert!(StdJt1078Header::parse(&pkt[..17]).is_none());
    }
}
