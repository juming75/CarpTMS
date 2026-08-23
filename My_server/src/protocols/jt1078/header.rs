//! JT1078 帧头与帧结构解析
//! 支持国标 30B 标准格式（优先，严格校验）与 20B/18B/17B 厂商变体的启发式回退

use super::std_header::StdJt1078Header;
use super::VideoDataType;
use serde::{Deserialize, Serialize};

/// 帧头变体识别结果
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Jt1078HeaderVariant {
    /// JT/T 1078-2016 国标 30B/26B/18B RTP 风格帧头（严格匹配）
    Standard,
    /// 厂商 20B/18B/17B 变体（启发式回退，兼容存量设备）
    Vendor,
}

/// 统一的线上帧头描述符：收流路径（UDP/TCP）的唯一解析入口
///
/// 解析顺序：国标严格解析优先，失败时回退厂商启发式。
/// 在国标基础上，厂商私有扩展仅允许使用国标保留位
/// （数据类型高4位的 5-15、分包标记低4位的 4-15），不破坏标准字段布局。
#[derive(Debug, Clone)]
pub struct Jt1078WireHeader {
    /// 识别出的帧头变体
    pub variant: Jt1078HeaderVariant,
    /// SIM 卡号（BCD 解码）
    pub sim_card_no: String,
    /// 逻辑通道号
    pub logic_channel: u8,
    /// 数据类型（0=I帧 1=P帧 2=B帧 3=音频 4=透传；厂商变体保留原始字节低4位）
    pub data_type: u8,
    /// 分包首包标志（国标：分包标记=0001；厂商：帧属性 bit4）
    pub is_start: bool,
    /// 分包尾包标志（国标：分包标记=0010；厂商：帧属性 bit3）
    pub is_end: bool,
    /// 帧头实际长度（国标 30/26/18，厂商 20/18/17）
    pub header_length: usize,
    /// 数据体长度（国标：体长度字段 WORD；厂商：帧属性低12位）
    pub body_length: usize,
    /// 包序号（仅国标帧头存在，厂商变体为 0）
    pub sequence: u16,
}

impl Jt1078WireHeader {
    /// 流标识（SIM_通道）
    pub fn stream_key(&self) -> String {
        format!("{}_{}", self.sim_card_no, self.logic_channel)
    }
}

/// 统一帧头解析入口：国标 30B 严格解析优先，厂商变体启发式回退
///
/// 适用于 UDP 单包与 TCP 流式探测（仅要求能解析出帧头，
/// 不要求数据体完整；数据体是否收齐由 `body_length` 与总长比较判断）。
pub fn parse_wire_header(data: &[u8]) -> Option<Jt1078WireHeader> {
    // ① 国标严格解析（JT/T 1078-2016）
    if let Some(std) = StdJt1078Header::parse(data) {
        return Some(Jt1078WireHeader {
            variant: Jt1078HeaderVariant::Standard,
            logic_channel: std.logic_channel,
            data_type: std.data_type,
            is_start: std.is_first(),
            is_end: std.is_last(),
            header_length: std.header_length,
            body_length: std.body_len as usize,
            sequence: std.sequence,
            sim_card_no: std.sim_card_no,
        });
    }

    // ② 厂商变体启发式回退（存量非标设备兼容）
    let vendor = Jt1078Header::from_bytes(data)?;
    let flags = vendor.parse_frame_flags();
    // ★ [P0-3 修复] 厂商变体 data_type 规则与国标严格对齐（合法值 0-4）：
    //   厂商20B变体帧头 data[4] 实际是 V/CC/RTP 扩展位（如PT=98高4位=0x6），
    //   之前误取 data[4] 低4位当作 data_type，会把 SIM 标志帧误解析成 Unknown，
    //   导致 header_length 错算→body 乱码→首屏黑屏。现在统一校验：
    //   ① 如果原始数据足够长（>=16），优先用国标 data[15]>>4 作为权威值；
    //   ② 最终结果必须 <=4，否则整个厂商帧头作废（返回 None），避免解析错误传播。
    let std_based_type = if data.len() >= 16 {
        Some(data[15] >> 4)
    } else {
        None
    };
    let vendor_raw_type = vendor.data_type & 0x0F;
    let data_type = match (std_based_type, vendor_raw_type) {
        (Some(t), _) if t <= 4 => t,
        (_, t) if t <= 4 => t,
        _ => return None,
    };
    Some(Jt1078WireHeader {
        variant: Jt1078HeaderVariant::Vendor,
        logic_channel: vendor.logic_channel,
        data_type,
        is_start: flags.first_packet,
        is_end: flags.last_packet,
        header_length: vendor.header_length,
        body_length: vendor.get_body_length(),
        sequence: 0,
        sim_card_no: vendor.sim_card_no,
    })
}

/// JT1078协议帧头
///
/// 标准JT/T 1078-2016帧头结构（20字节）:
/// 字节0-3: 起始标识符 "01cd" (0x30316364) 或标准RTP扩展头"JT1078"(0x4A543130)
/// 字节4: 数据类型(低4位有效) — 0=I帧, 1=P帧, 2=B帧, 3=音频, 4=透传
/// 字节5: 逻辑通道号(完整1字节)
/// 字节6-7: 帧属性(数据体长度)
/// 字节8-13: SIM卡号(6字节，BCD编码) ⚠️ 这是设备ID，不是时间戳！
/// 字节14-15: WdLastIFrameInterval(与上一I帧的时间间隔，2字节)
/// 字节16-17: WdLastFrameInterval(与上一帧的时间间隔，2字节)
/// 字节18-19: 保留(2字节)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Jt1078Header {
    /// 起始标识符
    pub start_flag: u32,
    /// 数据类型
    pub data_type: u8,
    /// 逻辑通道号(完整1字节)
    pub logic_channel: u8,
    /// 帧属性(数据体长度)
    pub frame_property: u16,
    /// SIM卡号(6字节BCD编码，设备ID)
    pub sim_card_no: String,
    /// 与上一I帧的时间间隔(2字节)
    pub last_i_frame_interval: u16,
    /// 与上一帧的时间间隔(2字节)
    pub last_frame_interval: u16,
    /// 保留字段
    pub reserved: u16,
    /// 帧头长度(17或20字节)
    pub header_length: usize,
}

/// 将BCD编码字节转换为字符串
/// BCD编码：每个字节存储两个十进制数字，高4位和低4位各一个
/// 例如：0x87 → "87"，0x90 → "90"
pub fn bcd_to_string(bcd: &[u8]) -> String {
    bcd.iter()
        .map(|&b| {
            let high_nibble = b >> 4;
            let low_nibble = b & 0x0F;
            format!("{}{}", high_nibble, low_nibble)
        })
        .collect()
}

/// JT1078 帧头 hex dump — 用于协议验证（确认 offset 8-13 到底是 SIM卡号还是手机号）
///
/// 生成可读的帧头字段对照表，关键观察：
/// - offset 8..14 (6字节BCD): 与 JT808注册 terminal_no 比较，验证是否为11位手机号归一化后的B2字节
/// - offset 14..18: 上一I帧间隔 / 上一帧间隔 (可验证字节14-15是否为有效时间值)
///
/// # 输出示例
/// ```text
/// JT1078 Frame Header (20B)  | raw_phone=13800138000 | terminal_no=000000000013800138000
///  Offset│ Field       │ Hex                    │ Decoded
/// ───────┼─────────────┼────────────────────────┼────────────────────────
///  0..4  │ StartFlag   │ 30 31 63 64            │ "01cd"
///  4     │ DataType    │ 00                      │ IFrame(0)  ch=01
///  6..8  │ FrameProp   │ 05 00                   │ body_len=5 无分包
///  8..14 │ SIM(BCD)    │ 87 90 18 26 36 40       │ "879018263640" ← 若=terminal_no则证实
///  14..16│ LastI       │ 00 00                   │ 0ms
///  16..18│ LastFrame   │ 00 50                   │ 80ms
///  18..20│ Reserved    │ 00 00                   │
/// ```
pub fn hex_dump_jt1078_header(
    data: &[u8],
    raw_phone: Option<&str>,
    terminal_no: Option<&str>,
) -> String {
    if data.len() < 20 {
        return format!("JT1078 header too short ({}B, need >= 20B)", data.len());
    }

    let _start_flag = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
    let data_type = data[4] & 0x0F;
    let channel = data[5];
    let frame_prop = u16::from_be_bytes([data[6], data[7]]);
    let body_len = frame_prop & 0x0FFF;

    let bcd_raw: String = (8..14)
        .map(|i| format!("{:02X}", data[i]))
        .collect::<Vec<_>>()
        .join(" ");
    let bcd_decoded = bcd_to_string(&data[8..14]);

    let last_i = u16::from_be_bytes([data[14], data[15]]);
    let last_f = u16::from_be_bytes([data[16], data[17]]);
    let _reserved = u16::from_be_bytes([data[18], data[19]]);

    let type_name = match data_type {
        0 => "IFrame(0)",
        1 => "PFrame(1)",
        2 => "BFrame(2)",
        3 => "Audio(3)",
        4 => "Transparent(4)",
        _ => "Unknown",
    };

    let mut out = String::new();
    out.push_str("╔══════════════════════════════════════════════════════════════╗\n");
    out.push_str(&format!(
        "║  JT1078 Frame Header ({}B)  │ raw_phone={} │ terminal_no={}\n",
        if data.len() >= 20 { 20 } else { 17 },
        raw_phone.unwrap_or("N/A"),
        terminal_no.unwrap_or("N/A"),
    ));
    out.push_str("╠══════╤═══════════╤════════════════════════╤══════════════════╣\n");
    out.push_str("║ Off  │ Field     │ Hex                    │ Decoded          ║\n");
    out.push_str("╠══════╪═══════════╪════════════════════════╪══════════════════╣\n");
    out.push_str(&format!(
        "║ 0..4 │ StartFlag │ {:02X} {:02X} {:02X} {:02X}            │ \"01cd\"          ║\n",
        data[0], data[1], data[2], data[3]
    ));
    out.push_str(&format!(
        "║ 4    │ DataType  │ {:02X}                      │ {}       ch={:02} ║\n",
        data[4], type_name, channel
    ));
    let is_fragmented = (frame_prop >> 13) & 0x01 == 1;
    let is_first = (frame_prop >> 4) & 0x01 == 1;
    let is_last = (frame_prop >> 3) & 0x01 == 1;
    let fragment_info = if is_fragmented {
        if is_first && is_last {
            "分包(首+尾)"
        } else if is_first {
            "分包(首包)"
        } else if is_last {
            "分包(尾包)"
        } else {
            "分包(中间)"
        }
    } else {
        "无分包"
    };

    out.push_str(&format!(
        "║ 6..8 │ FrameProp │ {:02X} {:02X}                   │ body_len={:<5} {:>6}║\n",
        data[6], data[7], body_len, fragment_info
    ));
    out.push_str(&format!(
        "║ 8..14│ SIM(BCD)  │ {}       │ \"{}\" ← 验证点 ║\n",
        bcd_raw, bcd_decoded
    ));
    out.push_str(&format!(
        "║ 14..16│ LastI     │ {:02X} {:02X}                   │ {}ms             ║\n",
        data[14], data[15], last_i
    ));
    out.push_str(&format!(
        "║ 16..18│ LastFrame │ {:02X} {:02X}                   │ {}ms             ║\n",
        data[16], data[17], last_f
    ));
    out.push_str(&format!(
        "║ 18..20│ Reserved  │ {:02X} {:02X}                   │                  ║\n",
        data[18], data[19]
    ));

    // 关键验证：SIM(BCD) 与 terminal_no / terminal_no 比较
    out.push_str("╠══════╧═══════════╧════════════════════════╧══════════════════╣\n");
    let bcd_stripped = bcd_decoded.trim_start_matches('0');

    if let Some(phone) = raw_phone {
        let phone_stripped = phone.trim_start_matches('0');
        if bcd_stripped == phone_stripped {
            out.push_str(&format!(
                "║ ✅ VERIFIED: BCD=\"{}\" == terminal_no=\"{}\"  → JT1078存的是手机号  ║\n",
                bcd_stripped, phone_stripped
            ));
        } else if bcd_decoded == phone {
            out.push_str(&format!(
                "║ ✅ MATCH (full): BCD=\"{}\" == terminal_no=\"{}\"                   ║\n",
                bcd_decoded, phone
            ));
        } else {
            out.push_str(&format!(
                "║ ❌ MISMATCH: BCD=\"{}\" != terminal_no=\"{}\"                     ║\n",
                bcd_stripped, phone_stripped
            ));
        }
    }
    if let Some(did) = terminal_no {
        let did_stripped = did.trim_start_matches('0');
        if bcd_decoded.contains(did_stripped) || did_stripped.contains(bcd_stripped) {
            out.push_str(
                &"║ ℹ️  BCD is RELATED to terminal_no: partial match detected          ║\n"
                    .to_string(),
            );
        }
    }
    out.push_str("╚══════════════════════════════════════════════════════════════╝");

    out
}

impl Jt1078Header {
    /// 判断指定字节范围是否为有效的BCD编码（每字节都是合法BCD：0x00-0x99）
    pub(crate) fn is_valid_bcd(data: &[u8]) -> bool {
        data.iter().all(|&b| (b >> 4) <= 9 && (b & 0x0F) <= 9)
    }

    /// 判断16位值是否为合理的时间间隔（毫秒）
    /// 合理范围：0 ~ 60000ms（1分钟内的帧间隔都是合理的）
    fn is_reasonable_interval(val: u16) -> bool {
        val <= 60000
    }

    /// 从字节数组解析帧头（启发式特征识别）
    ///
    /// 支持三种格式（均为 JT/T 1078-2016 标准合规变体）：
    /// 1. **标准完整格式(20字节)**：12位SIM卡号(6B BCD) + 时间间隔 + 保留字段
    /// 2. **标准无保留字段格式(18字节)**：12位SIM卡号(6B BCD) + 时间间隔，无保留字段
    /// 3. **标准短SIM格式(17字节)**：6位SIM卡号(3B BCD) + 时间间隔 + 保留字段
    ///
    /// # 判断策略（启发式，优先级从高到低）
    ///
    /// 1. **优先尝试20字节标准格式**：
    ///    - 字节8-13 必须是有效的6字节BCD（SIM卡号）
    ///    - 字节14-15（上一I帧间隔）必须是合理值（0-60000ms）
    ///    - 字节16-17（上一帧间隔）必须是合理值（0-60000ms）
    ///
    /// 2. **其次尝试18字节格式**（标准无保留字段变体）：
    ///    - 字节8-13 必须是有效的6字节BCD
    ///    - 字节14-15、16-17 时间间隔合理
    ///    - 20字节格式下reserved字段值异常（如非零且无意义）
    ///
    /// 3. **最后尝试17字节标准短SIM格式**：
    ///    - 字节8-10 为有效3字节BCD（SIM前6位）
    ///    - 字节11-12、13-14 时间间隔合理
    ///    - 20字节格式下SIM BCD无效（说明SIM位置不对）
    ///
    /// # 字节布局
    ///
    /// **20字节标准格式** (JT/T 1078-2016 §5.3.1.1)：
    /// | 偏移 | 长度 | 字段 |
    /// |------|------|------|
    /// | 0-3  | 4B   | 起始标识 0x30316364 |
    /// | 4    | 1B   | 数据类型 |
    /// | 5    | 1B   | 逻辑通道号（低5位）|
    /// | 6-7  | 2B   | 帧属性（数据体长度+分包标记）|
    /// | 8-13 | 6B   | SIM卡号（12位BCD）|
    /// | 14-15| 2B   | 与上一I帧时间间隔 |
    /// | 16-17| 2B   | 与上一帧时间间隔 |
    /// | 18-19| 2B   | 保留 |
    ///
    /// **18字节标准无保留字段格式**：
    /// 同20字节，但字节18-19（保留字段）不存在
    ///
    /// **17字节标准短SIM格式** (JT/T 1078-2016 标准变体)：
    /// | 偏移 | 长度 | 字段 |
    /// |------|------|------|
    /// | 0-3  | 4B   | 起始标识 |
    /// | 4    | 1B   | 数据类型 |
    /// | 5    | 1B   | 逻辑通道号 |
    /// | 6-7  | 2B   | 帧属性 |
    /// | 8-10 | 3B   | SIM卡号（仅前6位BCD）|
    /// | 11-12| 2B   | 与上一I帧时间间隔 |
    /// | 13-14| 2B   | 与上一帧时间间隔 |
    /// | 15-16| 2B   | 保留 |
    pub fn from_bytes(data: &[u8]) -> Option<Self> {
        if data.len() < 17 {
            return None;
        }

        let start_flag = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);

        if start_flag != 0x30316364 {
            log::warn!("Invalid JT1078 start flag: 0x{:08x}", start_flag);
            return None;
        }

        let data_type = data[4];
        let logic_channel = data[5] & 0x1F;
        let frame_property = u16::from_be_bytes([data[6], data[7]]);

        let body_len = (frame_property & 0x0FFF) as usize;

        if body_len == 0 && data.len() > 100 {
            log::warn!(
                "[JT1078-HEADER] ⚠️ 标准帧属性(0x{:04X})解析出body_len=0，但数据量={}B，优先尝试非标准帧头格式",
                frame_property,
                data.len()
            );
            if let Some(header) =
                Self::try_non_standard_formats(data, start_flag, data_type, logic_channel)
            {
                return Some(header);
            }
            log::warn!("[JT1078-HEADER] ⚠️ 非标准格式未匹配，回退到标准格式尝试");
        }

        // 策略1：尝试20字节标准格式
        if data.len() >= 20 {
            let sim_20 = &data[8..14];
            let last_i_20 = u16::from_be_bytes([data[14], data[15]]);
            let last_f_20 = u16::from_be_bytes([data[16], data[17]]);
            let reserved_20 = u16::from_be_bytes([data[18], data[19]]);

            let sim_valid = Self::is_valid_bcd(sim_20);
            let intervals_valid =
                Self::is_reasonable_interval(last_i_20) && Self::is_reasonable_interval(last_f_20);

            if sim_valid && intervals_valid {
                log::debug!(
                    "[JT1078-HEADER] 匹配 20B 标准格式: SIM={} last_i={} last_f={} reserved=0x{:04X}",
                    bcd_to_string(sim_20),
                    last_i_20,
                    last_f_20,
                    reserved_20
                );
                return Some(Self {
                    start_flag,
                    data_type,
                    logic_channel,
                    frame_property,
                    sim_card_no: bcd_to_string(sim_20),
                    last_i_frame_interval: last_i_20,
                    last_frame_interval: last_f_20,
                    reserved: reserved_20,
                    header_length: 20,
                });
            }
        }

        // 策略2：尝试18字节格式（20字节格式SIM有效但时间戳不合理，或者reserved异常）
        // 18字节格式的前18字节与20字节格式完全相同，只是少了最后2字节保留字段
        // 因此 SIM 和 时间间隔 的位置与20字节格式相同
        if data.len() >= 18 {
            let sim_18 = &data[8..14];
            let last_i_18 = u16::from_be_bytes([data[14], data[15]]);
            let last_f_18 = u16::from_be_bytes([data[16], data[17]]);

            let sim_valid = Self::is_valid_bcd(sim_18);
            let intervals_valid =
                Self::is_reasonable_interval(last_i_18) && Self::is_reasonable_interval(last_f_18);

            if sim_valid && intervals_valid {
                // 检查：如果有20字节数据但20字节格式没匹配上，
                // 可能是因为reserved字段"污染"了判断（虽然上面的20B判断没用reserved）
                // 这里作为 fallback，确认SIM和时间间隔都合理就按18B处理
                log::debug!(
                    "[JT1078-HEADER] 匹配 18B 厂商格式: SIM={} last_i={} last_f={}",
                    bcd_to_string(sim_18),
                    last_i_18,
                    last_f_18
                );
                return Some(Self {
                    start_flag,
                    data_type,
                    logic_channel,
                    frame_property,
                    sim_card_no: bcd_to_string(sim_18),
                    last_i_frame_interval: last_i_18,
                    last_frame_interval: last_f_18,
                    reserved: 0,
                    header_length: 18,
                });
            }
        }

        // 策略3：尝试17字节标准短SIM格式
        // 当20B/18B格式的SIM BCD无效时，说明SIM位置可能不同
        if data.len() >= 17 {
            let sim_17 = &data[8..11];
            let last_i_17 = u16::from_be_bytes([data[11], data[12]]);
            let last_f_17 = u16::from_be_bytes([data[13], data[14]]);
            let reserved_17 = u16::from_be_bytes([data[15], data[16]]);

            let sim_valid = Self::is_valid_bcd(sim_17);
            let intervals_valid =
                Self::is_reasonable_interval(last_i_17) && Self::is_reasonable_interval(last_f_17);

            if sim_valid && intervals_valid {
                let sim_prefix = bcd_to_string(sim_17);
                log::debug!(
                    "[JT1078-HEADER] 匹配 17B 标准短SIM格式: SIM_prefix={} last_i={} last_f={} reserved=0x{:04X}",
                    sim_prefix,
                    last_i_17,
                    last_f_17,
                    reserved_17
                );
                return Some(Self {
                    start_flag,
                    data_type,
                    logic_channel,
                    frame_property,
                    sim_card_no: format!("{}------", sim_prefix),
                    last_i_frame_interval: last_i_17,
                    last_frame_interval: last_f_17,
                    reserved: reserved_17,
                    header_length: 17,
                });
            }
        }

        // 所有格式都不匹配，回退到20字节标准格式（best-effort）
        // 至少保证能解析出基本字段，即使SIM或时间间隔不合理
        if data.len() >= 20 {
            log::warn!(
                "[JT1078-HEADER] ⚠️ 所有格式均未完美匹配，回退到 20B 标准格式 (data_len={})",
                data.len()
            );
            Some(Self {
                start_flag,
                data_type,
                logic_channel,
                frame_property,
                sim_card_no: bcd_to_string(&data[8..14]),
                last_i_frame_interval: u16::from_be_bytes([data[14], data[15]]),
                last_frame_interval: u16::from_be_bytes([data[16], data[17]]),
                reserved: u16::from_be_bytes([data[18], data[19]]),
                header_length: 20,
            })
        } else if data.len() >= 18 {
            log::warn!(
                "[JT1078-HEADER] ⚠️ 回退到 18B 格式 (data_len={})",
                data.len()
            );
            Some(Self {
                start_flag,
                data_type,
                logic_channel,
                frame_property,
                sim_card_no: bcd_to_string(&data[8..14]),
                last_i_frame_interval: u16::from_be_bytes([data[14], data[15]]),
                last_frame_interval: u16::from_be_bytes([data[16], data[17]]),
                reserved: 0,
                header_length: 18,
            })
        } else {
            log::warn!(
                "[JT1078-HEADER] ⚠️ 回退到 17B 格式 (data_len={})",
                data.len()
            );
            Some(Self {
                start_flag,
                data_type,
                logic_channel,
                frame_property,
                sim_card_no: format!("{}------", bcd_to_string(&data[8..11])),
                last_i_frame_interval: u16::from_be_bytes([data[11], data[12]]),
                last_frame_interval: u16::from_be_bytes([data[13], data[14]]),
                reserved: u16::from_be_bytes([data[15], data[16]]),
                header_length: 17,
            })
        }
    }

    fn try_non_standard_formats(
        data: &[u8],
        start_flag: u32,
        data_type: u8,
        logic_channel: u8,
    ) -> Option<Self> {
        for fp_offset in [8, 10, 12, 14, 16, 18, 20, 22, 24, 26, 28, 30, 32].iter() {
            if data.len() < fp_offset + 2 {
                continue;
            }
            let candidate_prop = u16::from_be_bytes([data[*fp_offset], data[*fp_offset + 1]]);
            let candidate_body_len = (candidate_prop & 0x0FFF) as usize;

            if candidate_body_len == 0 || candidate_body_len > 8000 {
                continue;
            }

            let header_len = *fp_offset + 2;

            if header_len < 17 {
                continue;
            }

            if data.len() < header_len + candidate_body_len {
                continue;
            }

            let mut sim_card_no;

            let sim_after_fp = *fp_offset + 2;
            for sim_len in [6, 5, 4, 3].iter() {
                if sim_after_fp + sim_len <= header_len {
                    let sim_bytes = &data[sim_after_fp..sim_after_fp + sim_len];
                    if Self::is_valid_bcd(sim_bytes) {
                        sim_card_no = bcd_to_string(sim_bytes);
                        if sim_card_no.len() >= 6 {
                            log::warn!(
                                "[JT1078-HEADER] ✅ 非标准格式: fp_offset={}, frame_prop=0x{:04X}, body_len={}, header_len={}, SIM={}",
                                fp_offset, candidate_prop, candidate_body_len, header_len, sim_card_no
                            );
                            return Some(Self {
                                start_flag,
                                data_type,
                                logic_channel,
                                frame_property: candidate_prop,
                                sim_card_no,
                                last_i_frame_interval: 0,
                                last_frame_interval: 0,
                                reserved: 0,
                                header_length: header_len,
                            });
                        }
                    }
                }
            }

            for sim_len in [6, 5, 4, 3].iter() {
                let sim_pos = 8;
                if sim_pos + sim_len <= *fp_offset {
                    let sim_bytes = &data[sim_pos..sim_pos + sim_len];
                    if Self::is_valid_bcd(sim_bytes) {
                        sim_card_no = bcd_to_string(sim_bytes);
                        if sim_card_no.len() >= 6 {
                            log::warn!(
                                "[JT1078-HEADER] ✅ 非标准格式: fp_offset={}, frame_prop=0x{:04X}, body_len={}, header_len={}, SIM={}",
                                fp_offset, candidate_prop, candidate_body_len, header_len, sim_card_no
                            );
                            return Some(Self {
                                start_flag,
                                data_type,
                                logic_channel,
                                frame_property: candidate_prop,
                                sim_card_no,
                                last_i_frame_interval: 0,
                                last_frame_interval: 0,
                                reserved: 0,
                                header_length: header_len,
                            });
                        }
                    }
                }
            }
        }

        log::warn!("[JT1078-HEADER] ❌ 所有非标准格式均未匹配");
        None
    }

    /// 转换为字节数组
    ///
    /// 根据 `header_length` 字段决定输出格式：
    /// - `header_length == 20`：完整 JT/T 1078-2016 标准格式（6B SIM）
    /// - `header_length == 18`：标准无保留字段格式（6B SIM）
    /// - `header_length == 17`：标准短SIM格式（3B SIM，6位BCD）
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(self.header_length);

        bytes.extend_from_slice(&self.start_flag.to_be_bytes());
        bytes.push(self.data_type);
        bytes.push(self.logic_channel);
        bytes.extend_from_slice(&self.frame_property.to_be_bytes());

        // SIM 卡号编码：依据 header_length 决定写入字节数
        // - 17B 短帧头：仅写入 3B (6位BCD前6位)
        // - 18B/20B 完整：写入 6B (12位BCD)
        let sim_bytes = if self.header_length == 17 { 3 } else { 6 };
        for i in 0..sim_bytes {
            let start = i * 2;
            let end = std::cmp::min(start + 2, self.sim_card_no.len());
            let byte_str = if start < self.sim_card_no.len() {
                &self.sim_card_no[start..end]
            } else {
                ""
            };
            let high = byte_str
                .chars()
                .next()
                .unwrap_or('0')
                .to_digit(10)
                .unwrap_or(0) as u8;
            let low = byte_str
                .chars()
                .nth(1)
                .unwrap_or('0')
                .to_digit(10)
                .unwrap_or(0) as u8;
            bytes.push((high << 4) | low);
        }

        bytes.extend_from_slice(&self.last_i_frame_interval.to_be_bytes());
        bytes.extend_from_slice(&self.last_frame_interval.to_be_bytes());

        // 18B 格式无保留字段；17B 和 20B 格式有保留字段(2B)
        if self.header_length != 18 {
            bytes.extend_from_slice(&self.reserved.to_be_bytes());
        }

        bytes
    }

    /// 获取视频数据类型
    pub fn get_video_data_type(&self) -> VideoDataType {
        VideoDataType::from(self.data_type)
    }

    /// 解析帧属性中的分包标志
    /// JT/T 1078-2016标准：帧属性(16位)包含分包信息
    /// | bit15 | bit14 | bit13 | bit12-0 |
    /// |-------|-------|-------|---------|
    /// | 加密标志 | 保留 | 分包标记 | 数据体长度(12位) |
    ///
    /// 分包帧的首包/尾包标志：
    /// 当分包标记(bit13)=1时，数据体中包含分包信息：
    /// | 字节0 | 字节1 | 字节2 | 字节3 | ... |
    /// |-------|-------|-------|-------|-----|
    /// | 分包总数 | 分包序号 | 时间戳(高2字节) | 时间戳(低2字节) | 分包数据 |
    /// 首包：分包序号=0，尾包：分包序号=分包总数-1
    pub fn parse_frame_flags(&self) -> FrameFlags {
        let prop = self.frame_property;
        FrameFlags {
            encrypted: (prop >> 15) & 0x01 == 1,
            first_packet: (prop >> 4) & 0x01 == 1,
            last_packet: (prop >> 3) & 0x01 == 1,
            transport_type: (prop & 0x07) as u8,
        }
    }

    /// 判断是否为分包帧（bit13=1表示需要分包传输）
    pub fn is_fragmented(&self) -> bool {
        (self.frame_property >> 13) & 0x01 == 1
    }

    /// 获取数据体长度（12位）
    pub fn get_body_length(&self) -> usize {
        (self.frame_property & 0x0FFF) as usize
    }

    /// 判断是否为完整帧（未分包或单包完整帧）
    pub fn is_complete_frame(&self) -> bool {
        let flags = self.parse_frame_flags();
        flags.first_packet && flags.last_packet
    }
}

/// JT1078帧属性分包标志
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameFlags {
    /// 是否加密
    pub encrypted: bool,
    /// 是否首包
    pub first_packet: bool,
    /// 是否尾包
    pub last_packet: bool,
    /// 传输类型 (0=RTP, 1=原始数据流)
    pub transport_type: u8,
}

/// JT1078协议帧
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Jt1078Frame {
    /// 帧头
    pub header: Jt1078Header,
    /// 负载数据
    pub payload: Vec<u8>,
}

impl Jt1078Frame {
    /// 从字节数组解析帧
    /// 帧头(17或20字节) + 负载数据
    pub fn from_bytes(data: &[u8]) -> Option<Self> {
        if data.len() < 17 {
            return None;
        }

        let header = Jt1078Header::from_bytes(data)?;
        let payload = data[header.header_length..].to_vec();

        Some(Self { header, payload })
    }

    /// 转换为字节数组
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = self.header.to_bytes();
        bytes.extend_from_slice(&self.payload);
        bytes
    }

    /// 计算帧大小
    pub fn size(&self) -> usize {
        17 + self.payload.len()
    }
}
