//! / JT808 协议版本检测与版本特定解析
//!
//! 支持 JT/T 808-2011、JT/T 808-2013（原生/兼容）、JT/T 808-2019 四个变体。
//!
//! ## 版本间关键差异
//!
//! | 特性 | 2011 | 2013(原生) | 2013(兼容) | 2019 |
//! |------|------|-----------|-----------|------|
//! | 消息头长度 | 12字节 | 12字节 | 17字节 | 17字节 |
//! | 手机号长度 | 6字节BCD | 6字节BCD | 10字节BCD | 10字节BCD |
//! | 手机号位宽 | 12位 | 12位 | 20位 | 20位 |
//! | 消息体属性bit14 | 保留 | 版本标志(1) | 版本标志(1) | 版本标志(1) |
//! | 协议版本号 | 无 | 无 | 0x00 (1字节) | 0x01 (1字节) |
//! | 分包信息 | bit13判断(+4B) | bit13判断(+4B) | bit13判断(+4B) | bit13判断(+4B) |
//!
//! > **V2013 原生 vs 兼容**：
//! > - V2013 原生：12字节帧头，bit14=1，无版本号字节，6字节BCD phone
//! > - V2013 兼容：17字节帧头（2019格式），ver_byte=0x00，10字节BCD phone，消息体沿用2013格式
//! > - 实际解析时 V2013 兼容设备被归类为 `Jt808Version::V2019`（帧头布局相同），
//! >   仅当数据 < 17字节 + bit14=1 时才检测为 `Jt808Version::V2013` 原生

use serde::{Deserialize, Serialize};
use std::fmt;
use tracing::{debug, info, warn};

/// JT808 协议版本
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Jt808Version {
    /// JT/T 808-2011（原始版本）
    V2011,
    /// JT/T 808-2013（修正版本）
    V2013,
    /// JT/T 808-2019（最新版本）
    V2019,
}

impl Jt808Version {
    /// 获取版本名称
    pub fn name(&self) -> &'static str {
        match self {
            Jt808Version::V2011 => "JT/T 808-2011",
            Jt808Version::V2013 => "JT/T 808-2013",
            Jt808Version::V2019 => "JT/T 808-2019",
        }
    }

    /// 获取版本号字节（用于消息体属性中的版本标识）
    pub fn version_byte(&self) -> Option<u8> {
        match self {
            Jt808Version::V2011 => None,
            Jt808Version::V2013 => Some(0), // V2013使用0x00作为版本标识
            Jt808Version::V2019 => Some(1), // V2019使用0x01作为版本标识
        }
    }

    /// 手机号字节长度
    pub fn phone_bytes(&self) -> usize {
        match self {
            Jt808Version::V2011 => 6,
            Jt808Version::V2013 => 6,  // V2013使用6字节BCD手机号
            Jt808Version::V2019 => 10, // V2019使用10字节BCD手机号
        }
    }

    /// 消息头最小长度（不含子包信息）
    pub fn header_min_len(&self) -> usize {
        match self {
            Jt808Version::V2011 | Jt808Version::V2013 => 12, // 消息ID(2)+属性(2)+手机号(6)+流水号(2)=12
            Jt808Version::V2019 => 17, // 消息ID(2)+属性(2)+版本号(1)+手机号(10)+流水号(2)=17
        }
    }

    /// 是否在属性之后包含版本号字段
    ///
    /// V2013 原生（12字节帧头）无版本号字节。
    /// V2013 兼容（17字节帧头，ver_byte=0x00）被解析器归类为 V2019，
    /// 因此 V2013 枚举值仅代表原生设备，返回 false。
    pub fn has_version_field(&self) -> bool {
        match self {
            Jt808Version::V2011 => false,
            Jt808Version::V2013 => false, // V2013原生: 12字节头, 无版本号字节
            Jt808Version::V2019 => true,  // V2019及V2013兼容(ver_byte=0x00)
        }
    }
}

impl fmt::Display for Jt808Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.name())
    }
}

/// 版本感知的帧头解析结果
#[derive(Debug, Clone)]
pub struct VersionedFrameHeader {
    /// 消息ID
    pub msg_id: u16,
    /// 消息体属性（原始值）
    pub msg_attr: u16,
    /// 消息体长度
    pub body_len: usize,
    /// 是否分包
    pub is_packet: bool,
    /// 手机号（BCD解码后的十进制字符串，含前导零）
    pub phone: String,
    /// 手机号原始BCD字节（用于应答帧直接回写，不做二次编码）
    ///
    /// V2011/V2013: 6字节BCD
    /// V2019: 10字节BCD
    pub phone_bcd: Vec<u8>,
    /// 流水号
    pub flow_no: u16,
    /// 检测到的版本
    pub version: Jt808Version,
    /// 消息头总长度（含所有扩展字段）
    pub header_len: usize,
}

/// 版本感知的帧头解析器
/// 改进：基于"字段布局+内容合法性"而非启发式判断进行版本检测
/// 优先尝试2019布局，失败再回退2013/2011布局
pub fn parse_versioned_header(data: &[u8]) -> Result<VersionedFrameHeader, &'static str> {
    if data.len() < 15 {
        return Err("帧数据太短，无法解析帧头");
    }

    let msg_id = u16::from_be_bytes([data[1], data[2]]);
    let msg_attr = u16::from_be_bytes([data[3], data[4]]);
    let body_len = (msg_attr & 0x03FF) as usize;
    let has_subpackage = ((msg_attr >> 13) & 0x01) == 1;
    let version_flag = ((msg_attr >> 14) & 0x01) == 1;

    // V2019/V2013兼容模式解析（17字节头，10字节BCD手机号）
    let try_parse_v2019 = || -> Option<(String, Vec<u8>, u16, usize)> {
        if data.len() < 18 {
            return None;
        }

        let ver_byte = data[5];
        // V2019 版本字节为 0x01；ver_byte=0x00 为 V2013 兼容模式（17字节头布局相同），
        // 按文档约定归类为 V2019，两者均在此按 17 字节布局解析
        if ver_byte != 0x01 && ver_byte != 0x00 {
            return None;
        }

        let phone_start = 6;
        let header_len = if has_subpackage { 21 } else { 17 };

        let phone_end = phone_start + 10;
        if phone_end + 2 > data.len() {
            return None;
        }

        let phone_bytes = &data[phone_start..phone_end];
        let phone_bcd = phone_bytes.to_vec();
        let phone = parse_bcd_phone(phone_bytes);
        let flow_no = u16::from_be_bytes([data[phone_end], data[phone_end + 1]]);

        debug!(
            "[JT808-V2019-DEBUG] raw header bytes[0-20]: {}",
            (0..std::cmp::min(21, data.len()))
                .map(|i| format!("{:02X}", data[i]))
                .collect::<Vec<_>>()
                .join(" ")
        );
        debug!("[JT808-V2019-DEBUG] ver_byte={}, phone_start={}, phone_end={}, header_len={}, phone={}, flow_no={}", 
            ver_byte, phone_start, phone_end, header_len, phone, flow_no);

        let expected_len = header_len + body_len + 2;
        if data.len() >= expected_len || data.len() >= header_len + 2 {
            Some((phone, phone_bcd, flow_no, header_len))
        } else {
            None
        }
    };

    // V2011原生解析（12字节头，6字节BCD手机号，无版本字节）
    let try_parse_v2011 = || -> Option<(String, Vec<u8>, u16, usize)> {
        if data.len() < 12 {
            return None;
        }

        let header_len = if has_subpackage { 16 } else { 12 };

        if data.len() < header_len {
            return None;
        }

        let phone_bcd = data[5..11].to_vec();
        let phone = parse_bcd_phone(&data[5..11]);
        let flow_no = u16::from_be_bytes([data[11], data[12]]);

        Some((phone, phone_bcd, flow_no, header_len))
    };

    // V2013原生解析（13字节头：12 + 1版本字节，6字节BCD手机号）
    let try_parse_v2013 = || -> Option<(String, Vec<u8>, u16, usize)> {
        if data.len() < 13 {
            return None;
        }
        // data[5] 是版本字节，V2013 必须为 0x00
        if data[5] != 0x00 {
            return None;
        }
        let header_len = if has_subpackage { 17 } else { 13 };
        if data.len() < header_len {
            return None;
        }
        let phone_bcd = data[6..12].to_vec();
        let phone = parse_bcd_phone(&data[6..12]);
        let flow_no = u16::from_be_bytes([data[12], data[13]]);
        Some((phone, phone_bcd, flow_no, header_len))
    };

    // 版本检测逻辑：
    // - version_flag=1 (bit14=1): 可能是V2019（16/20字节头/10B BCD）或V2013（13字节头/6B BCD）
    // - version_flag=0 (bit14=0): 标准为V2011，但部分V2013设备不设置bit14
    //   → 通过 data[5] 区分：0x00 表示V2013版本字节，非0x00 表示V2011 BCD手机号首位
    let (version, phone, phone_bcd, flow_no, header_len) = if version_flag {
        // bit14=1: 优先尝试V2019(ver=0x01)，失败则尝试V2013(ver=0x00)
        if let Some((p, bcd, fn_, hl)) = try_parse_v2019() {
            info!("[JT808-VERSION] Using JT808-2019 format (version_flag=1, phone={}, flow_no={}, header_len={}, body_len={})",
                  p, fn_, hl, body_len);
            (Jt808Version::V2019, p, bcd, fn_, hl)
        } else if let Some((p, bcd, fn_, hl)) = try_parse_v2013() {
            info!("[JT808-VERSION] Using JT808-2013 format (version_flag=1, phone={}, flow_no={}, header_len={}, body_len={})",
                  p, fn_, hl, body_len);
            (Jt808Version::V2013, p, bcd, fn_, hl)
        } else if let Some((p, bcd, fn_, hl)) = try_parse_v2011() {
            // V2013原生设备：12字节头（同V2011布局）但设置了bit14，归类为V2013
            info!("[JT808-VERSION] Using JT808-2013 format (version_flag=1, 12-byte header, phone={}, flow_no={}, header_len={}, body_len={})",
                  p, fn_, hl, body_len);
            (Jt808Version::V2013, p, bcd, fn_, hl)
        } else {
            return Err("无法解析帧头，所有版本布局都不匹配");
        }
    } else {
        // bit14=0: 标准为V2011，但部分V2013设备未设置bit14
        // 通过 data[5] 智能判断：
        //   data[5]==0x00 → 可能是V2013版本字节 → 优先V2013，回退V2011
        //   data[5]!=0x00 → 可能是V2011 BCD手机号首位 → 优先V2011，回退V2013
        let v2013_hint = data.len() > 5 && data[5] == 0x00;
        if v2013_hint {
            // data[5]==0x00: 优先V2013
            if let Some((p, bcd, fn_, hl)) = try_parse_v2013() {
                info!("[JT808-VERSION] Using JT808-2013 format (version_flag=0, data[5]=0x00 hint, phone={}, flow_no={}, header_len={}, body_len={})",
                      p, fn_, hl, body_len);
                (Jt808Version::V2013, p, bcd, fn_, hl)
            } else if let Some((p, bcd, fn_, hl)) = try_parse_v2011() {
                warn!("[JT808-VERSION] V2013 hint failed, fallback to JT808-2011 (version_flag=0, phone={}, flow_no={}, header_len={}, body_len={})",
                      p, fn_, hl, body_len);
                (Jt808Version::V2011, p, bcd, fn_, hl)
            } else {
                return Err("无法解析帧头，V2013和V2011布局都不匹配");
            }
        } else {
            // data[5]!=0x00: 优先V2011
            if let Some((p, bcd, fn_, hl)) = try_parse_v2011() {
                info!("[JT808-VERSION] Using JT808-2011 format (version_flag=0, phone={}, flow_no={}, header_len={}, body_len={})",
                      p, fn_, hl, body_len);
                (Jt808Version::V2011, p, bcd, fn_, hl)
            } else if let Some((p, bcd, fn_, hl)) = try_parse_v2013() {
                warn!("[JT808-VERSION] V2011 failed, fallback to JT808-2013 (version_flag=0, phone={}, flow_no={}, header_len={}, body_len={})",
                      p, fn_, hl, body_len);
                (Jt808Version::V2013, p, bcd, fn_, hl)
            } else {
                return Err("无法解析帧头，V2011和V2013布局都不匹配");
            }
        }
    };

    Ok(VersionedFrameHeader {
        msg_id,
        msg_attr,
        body_len,
        is_packet: has_subpackage,
        phone,
        phone_bcd,
        flow_no,
        version,
        header_len,
    })
}

/// 强制指定版本的帧头解析（跳过自动检测）
///
/// 用于以下场景：
/// - 设备已注册且版本已知，但设备未正确设置 bit14
/// - 自动检测失败或检测到错误版本
/// - 需要通过 DB/DCM 配置的协议版本强制解析
pub fn parse_versioned_header_forced(
    data: &[u8],
    forced_version: Jt808Version,
) -> Result<VersionedFrameHeader, &'static str> {
    if data.len() < 15 {
        return Err("帧数据太短，无法解析帧头");
    }

    let msg_id = u16::from_be_bytes([data[1], data[2]]);
    let msg_attr = u16::from_be_bytes([data[3], data[4]]);
    let body_len = (msg_attr & 0x03FF) as usize;
    let has_subpackage = ((msg_attr >> 13) & 0x01) == 1;

    let (phone, phone_bcd, flow_no, header_len) = match forced_version {
        Jt808Version::V2011 => {
            if data.len() < 12 {
                return Err("V2011: 数据太短");
            }
            let hl = if has_subpackage { 16 } else { 12 };
            if data.len() < hl {
                return Err("V2011: 数据不足帧头");
            }
            let bcd = data[5..11].to_vec();
            let p = parse_bcd_phone(&data[5..11]);
            let fn_ = u16::from_be_bytes([data[11], data[12]]);
            (p, bcd, fn_, hl)
        },
        Jt808Version::V2013 => {
            // V2013: data[5] 是版本字节，phone 在 data[6..12]
            if data.len() < 13 {
                return Err("V2013: 数据太短");
            }
            let hl = if has_subpackage { 17 } else { 13 };
            if data.len() < hl {
                return Err("V2013: 数据不足帧头");
            }
            let bcd = data[6..12].to_vec();
            let p = parse_bcd_phone(&data[6..12]);
            let fn_ = u16::from_be_bytes([data[12], data[13]]);
            (p, bcd, fn_, hl)
        },
        Jt808Version::V2019 => {
            // V2019: data[5] 是版本字节，phone 在 data[6..16]
            if data.len() < 18 {
                return Err("V2019: 数据太短");
            }
            let hl = if has_subpackage { 21 } else { 17 };
            let phone_end = 6 + 10;
            if phone_end + 2 > data.len() {
                return Err("V2019: 数据不足");
            }
            let bcd = data[6..phone_end].to_vec();
            let p = parse_bcd_phone(&data[6..phone_end]);
            let fn_ = u16::from_be_bytes([data[phone_end], data[phone_end + 1]]);
            (p, bcd, fn_, hl)
        },
    };

    info!(
        "[JT808-VERSION] Forced {:?} parse: phone={}, flow_no={}, header_len={}, body_len={}",
        forced_version, phone, flow_no, header_len, body_len
    );

    Ok(VersionedFrameHeader {
        msg_id,
        msg_attr,
        body_len,
        is_packet: has_subpackage,
        phone,
        phone_bcd,
        flow_no,
        version: forced_version,
        header_len,
    })
}

/// BCD编码的手机号解析（支持6字节和10字节）
///
/// # 容错说明
/// JT/T 808 协议标准规定 BCD 编码采用左补零方式达到字段固定宽度。
/// 但部分旧厂商设备可能使用 0xF（半字节填充符）标记无效位。
/// 本函数过滤 0xF(nibble=15) 字符以兼容非标准设备，同时不影响标准左补零设备。
fn parse_bcd_phone(data: &[u8]) -> String {
    let mut result = String::with_capacity(data.len() * 2);
    for &byte in data {
        let high = (byte >> 4) & 0x0F;
        let low = byte & 0x0F;
        // [v17] 容错: 跳过 0xF 半字节（非标准填充符，JT/T 808 标准规定使用左补零）
        if high <= 9 {
            result.push((b'0' + high) as char);
        }
        if low <= 9 {
            result.push((b'0' + low) as char);
        }
    }
    result
}

/// 从字符串解析协议版本
///
/// 支持的格式:
/// - "JT808-2011", "2011", "v2011" -> V2011
/// - "JT808-2013", "2013", "v2013" -> V2013  
/// - "JT808-2019", "2019", "v2019" -> V2019
pub fn parse_protocol_version_str(s: &str) -> Option<Jt808Version> {
    let lower = s.to_lowercase();
    let s = lower.trim();
    if s.contains("2011") || s == "v2011" {
        Some(Jt808Version::V2011)
    } else if s.contains("2013") || s == "v2013" {
        Some(Jt808Version::V2013)
    } else if s.contains("2019") || s == "v2019" {
        Some(Jt808Version::V2019)
    } else {
        None
    }
}

/// 终端手机号格式标准化（数据库存储 / 内部比较用）
///
/// # JT/T 808-2019 国标规范 (GB/T 32960.3-2016 + JT/T 808-2019)
///
/// ## 协议帧中终端手机号字段的物理定义
///
/// | 版本   | 帧头位置           | BCD字节 | 十进制位宽 | 代码引用            |
/// |--------|-------------------|---------|-----------|--------------------|
/// | V2011  | data[5..11]       | **6字节**  | **12位**  | `parser.rs:185`    |
/// | V2013  | data[6..12]       | **6字节**  | **12位**  | `version.rs:173`   |
/// | V2019  | data[6..16] 或 [7..17]** | **10字节** | **20位** | `version.rs:134/141`|
///
/// ## BCD 解析规则 (parse_bcd_phone, version.rs:209)
/// 每个BCD字节拆分为高4bit和低4bit，各转为1位十进制数字:
/// ```text
/// 字节 0x13 → high='1', low='3' → 数字串追加 "13"
/// 6字节BCD → 12位十进制; 10字节BCD → 20位十进制
/// ```
///
/// ## 归一化规则（内部存储格式）
///
/// - **输入校验**: 必须为纯 ASCII 数字 `'0'-'9'` (JT808 BCD 编码只包含0-9)
/// - **去前导零**: 模拟 BCD 解析时的语义 — 前导零不影响数值身份
/// - **版本对齐**:
///   - **V2019**: 左侧补零到 **20位** (与协议帧10字节BCD字段等宽)
/// - **V2011/V2013**: 左侧补零到 **12位** (与协议帧6字节BCD字段等宽)
///   **若输入超过12位，截取后12位**（适配19位物联网卡号→2013协议帧）
///     协议帧 phone 字段为固定宽度 BCD[6]=12位，不存在可变长度
///
/// # 示例
/// ```
/// use jt808::version::{normalize_terminal_no, Jt808Version};
///
/// // V2019 (帧中10字节BCD = 固定20位):
/// normalize("87908182638", V2019).unwrap()  => "00000000087908182638"
/// normalize("013500058549", V2019).unwrap() => "00000000013500058549"
/// normalize("沪A600087", V2019).unwrap_err()  // 非数字被拒绝
///
/// // V2011/V2013 (帧中6字节BCD = 固定12位):
/// normalize("87908182638", V2011).unwrap()   => "087908182638"      (补零到12位)
/// normalize("087908182638", V2013).unwrap()  => "087908182638"      (去零后补回12位)
/// normalize("000", V2011).unwrap()            => "000000000000"      (全零→协议等宽)
/// ```
///
/// # 参数
/// * `phone` - 原始终端手机号（来自 `parse_bcd_phone()` 解析结果或用户输入）
/// * `version` - JT808 协议版本（决定目标格式宽度）
///
/// # 返回值
/// * `Ok(String)` - 归一化后的纯数字字符串
/// * `Err(&'static str)` - 输入含非数字字符或空字符串
pub fn normalize_terminal_no(phone: &str, version: Jt808Version) -> Result<String, &'static str> {
    let trimmed = phone.trim();

    // [P0] JT808 国标: 终端手机号字段为 BCD 编码，仅允许 '0'-'9'
    if trimmed.is_empty() {
        return Err("终端手机号不能为空");
    }
    if !trimmed.chars().all(|c| c.is_ascii_digit()) {
        return Err("终端手机号必须为纯数字(JT808 BCD编码)");
    }

    // 去除前导零 (BCD 编码中前导零无语义意义)
    let stripped = trimmed.trim_start_matches('0');

    Ok(if stripped.is_empty() {
        // 全零输入 (如 "000...") → 返回对应版本的协议帧字段等宽零串
        match version {
            // V2019: 10字节 BCD = 20位
            Jt808Version::V2019 => "00000000000000000000",
            // V2011/V2013: 6字节 BCD = 12位
            Jt808Version::V2011 | Jt808Version::V2013 => "000000000000",
        }
        .to_string()
    } else {
        match version {
            // V2019: 对齐 10字节 BCD 字段宽度 = 20位
            Jt808Version::V2019 => format!("{:0>20}", stripped),
            // V2011/V2013: 协议帧6字节BCD固定12位 → 截取后12位
            Jt808Version::V2011 | Jt808Version::V2013 => {
                let s = format!("{:0>12}", stripped);
                if s.len() > 12 {
                    s[s.len() - 12..].to_string()
                } else {
                    s
                }
            },
        }
    })
}

/// 安全版 normalize_terminal_no — 内部 fallback 调用
/// 失败时返回空字符串（用于无法向上传播 Result 的调用点）
pub fn normalize_terminal_no_safe(phone: &str, version: Jt808Version) -> String {
    normalize_terminal_no(phone, version).unwrap_or_default()
}

/// 去除手机号前导零（DCM Key 和数据库查询的统一匹配标准）
///
/// # 核心问题
/// 不同协议版本的终端可能上报不同长度的手机号：
/// - V2011/V2013: 帧中6字节BCD = 12位（可能带前导零）
/// - V2019: 帧中10字节BCD = 20位（可能带前导零）
/// - 物联网卡号: 13-19位不等，数据库可能存原始长度
///
/// # 解决方案
/// 使用"去除前导零后的原始数字"作为统一匹配标准：
/// - DCM Key 统一用去零后的值
/// - terminal_no：存储和查询都去零（协议层身份）
/// - sim_card_no：存储保持原始值，查询时做 TRIM(LEADING '0') 匹配（物理卡号，兼容不同上报格式）
/// - terminal_id：存储和查询都保持原始值（制造商序列号）
/// - 仅在编码下行帧时按版本补零到对应位宽
///
/// # 示例
/// ```
/// strip_leading_zeros("00000000087908182638") => "87908182638"  (20位→11位)
/// strip_leading_zeros("013500058549")            => "13500058549"  (12位→11位)
/// strip_leading_zeros("1064900010123456789")     => "1064900010123456789"  (19位不变)
/// strip_leading_zeros("000000000000")            => "0"  (全零)
/// ```
pub fn strip_leading_zeros(phone: &str) -> String {
    let trimmed = phone.trim();
    if trimmed.is_empty() {
        return "".to_string();
    }
    if !trimmed.chars().all(|c| c.is_ascii_digit()) {
        // 【DIAG】添加调用者定位，追踪非数字输入来源（如 'aqu'/'aqv' 等异常值）
        tracing::warn!(
            "[JT808] [{}] strip_leading_zeros 收到非数字输入 '{}' (len={})",
            std::module_path!(),
            phone,
            phone.len()
        );
        return "".to_string();
    }
    let stripped = trimmed.trim_start_matches('0');
    if stripped.is_empty() {
        "0".to_string()
    } else {
        stripped.to_string()
    }
}

/// 终端手机号 → 协议帧BCD格式（发送命令/编码帧头时使用）
///
/// # 用途
/// 将内部归一化的终端手机号转换为**协议帧中 phone 字段的精确宽度**，
/// 确保编码后的字节流符合 JT/T 808 帧结构定义。
///
/// # 国标帧字段宽度
///
/// | 版本   | 协议帧 phone 字段 | BCD 字节数 | 目标十进制位宽 |
/// |--------|------------------|-----------|--------------|
/// | V2011  | data[5..11]      | 6 字节     | **12 位**     |
/// | V2013  | data[6..12]      | 6 字节     | **12 位**     |
/// | V2019  | data[6..16]      | 10 字节    | **20 位**     |
///
/// # 转换规则
/// - **V2019**: 左补零到 **20位** (填满10字节 BCD)
/// - **V2011/V2013**: 左补零到 **12位** (填满6字节 BCD)
/// - 如果输入长度已超过目标宽度，直接使用原值(截断由调用方处理)
///
/// # 示例
/// ```
/// // 编码到 V2019 帧:
/// to_protocol("87908182638", V2019)       => "00000000087908182638"  (20位)
/// to_protocol("00000000087908182638", V2019) => "00000000087908182638"  (已是20位)
///
/// // 编码到 V2011 帧:
/// to_protocol("87908182638", V2011)       => "087908182638"            (补零到12位)
/// ```
///
/// # 注意
/// 输入应为已通过 `normalize_terminal_no` 校验的纯数字字符串。
/// 非数字输入会产生异常协议帧，此函数记录 warn 日志但不阻断。
pub fn to_protocol_terminal_no(phone: &str, version: Jt808Version) -> String {
    // [P2] 防御: 检测非数字输入
    if !phone.is_empty() && !phone.chars().all(|c| c.is_ascii_digit()) {
        tracing::warn!(
            "[JT808] to_protocol_terminal_no 收到非数字输入 '{}'，可能产生异常协议帧！",
            phone
        );
    }

    match version {
        // V2019: 对齐协议帧 10字节BCD = 固定20位十进制
        Jt808Version::V2019 => format!("{:0>20}", phone),
        // V2011/V2013: 对齐协议帧 6字节BCD = 固定12位十进制
        Jt808Version::V2011 | Jt808Version::V2013 => format!("{:0>12}", phone),
    }
}

/// 鉴权结果枚举
#[derive(Debug)]
pub enum AuthResult {
    Success(String),
    Failed {
        received: String,
        received_digits: String,
        expected_base: String,
        expected_12digit: String,
        expected_20digit: Option<String>,
    },
}

impl AuthResult {
    pub fn is_success(&self) -> bool {
        matches!(self, AuthResult::Success(_))
    }

    pub fn to_auth_code(&self) -> u8 {
        if self.is_success() {
            0
        } else {
            1
        }
    }
}

/// 统一鉴权码比较函数
///
/// 支持多种鉴权码格式匹配策略：
/// 1. 去零格式比较（主流终端使用）
/// 2. 纯数字部分比较（处理带前缀的鉴权码）
/// 3. 12位补零格式比较（最常见，跨版本兼容）
/// 4. 20位补零格式比较（仅V2019，严格标准实现）
/// 5. 前缀匹配（处理终端在鉴权码后附加IMEI/版本号的情况，如 `020232654673860108076897305V1.2`）
pub fn compare_auth_codes(
    received: &str,
    expected_base: &str,
    version: Jt808Version,
) -> AuthResult {
    let received_stripped = strip_leading_zeros(received);
    let expected_stripped = strip_leading_zeros(expected_base);
    let received_digits: String = received.chars().filter(|c| c.is_ascii_digit()).collect();

    if received_stripped == expected_stripped {
        return AuthResult::Success("去零格式匹配".to_string());
    }

    if received_digits == expected_stripped {
        return AuthResult::Success("纯数字部分匹配".to_string());
    }

    let expected_12digit = format!("{:0>12}", expected_stripped);
    if received == expected_12digit || received_digits == expected_12digit {
        return AuthResult::Success("12位补零格式匹配".to_string());
    }

    // [兼容] 部分终端在 0x0102 鉴权码后附加 IMEI + 软件版本号（无分隔符）
    // 例：020232654673860108076897305V1.2 -> 前12位即为平台下发的鉴权码
    if received_digits.starts_with(&expected_12digit) {
        return AuthResult::Success("12位前缀匹配(含IMEI/版本后缀)".to_string());
    }
    if received_stripped.starts_with(&expected_stripped) && !expected_stripped.is_empty() {
        return AuthResult::Success("去零前缀匹配(含IMEI/版本后缀)".to_string());
    }

    if version == Jt808Version::V2019 {
        let expected_20digit = format!("{:0>20}", expected_stripped);
        if received == expected_20digit || received_digits == expected_20digit {
            return AuthResult::Success("20位补零格式匹配".to_string());
        }

        if received_digits.starts_with(&expected_20digit) {
            return AuthResult::Success("20位前缀匹配(含IMEI/版本后缀)".to_string());
        }

        AuthResult::Failed {
            received: received.to_string(),
            received_digits,
            expected_base: expected_stripped,
            expected_12digit,
            expected_20digit: Some(expected_20digit),
        }
    } else {
        AuthResult::Failed {
            received: received.to_string(),
            received_digits,
            expected_base: expected_stripped,
            expected_12digit,
            expected_20digit: None,
        }
    }
}

/// BCD时间解析（12字符 → DateTime<Utc>）
/// JT808 位置信息中的日期时间为终端本地时间，国内终端默认东八区，
/// 因此先按东八区构造，再转换为 UTC 存储。
pub fn parse_bcd_time(s: &str) -> Result<chrono::DateTime<chrono::Utc>, &'static str> {
    if s.len() < 12 {
        return Err("BCD时间格式错误");
    }

    // [v15] 修复: BCD是十进制编码，bcd_to_string输出的是十进制字符串，不能用hex(16)解析
    // 例如: BCD 0x23 = 23日, bcd_to_string → "23", from_str_radix("23", 16) = 35(错误!)
    let year = 2000 + s[0..2].parse::<u32>().map_err(|_| "BCD年解析失败")?;
    let month = s[2..4].parse::<u32>().map_err(|_| "BCD月解析失败")?;
    let day = s[4..6].parse::<u32>().map_err(|_| "BCD日解析失败")?;
    let hour = s[6..8].parse::<u32>().map_err(|_| "BCD时解析失败")?;
    let minute = s[8..10].parse::<u32>().map_err(|_| "BCD分解析失败")?;
    let second = s[10..12].parse::<u32>().map_err(|_| "BCD秒解析失败")?;

    let tz = chrono::FixedOffset::east_opt(8 * 3600).ok_or("时区构造失败")?;
    chrono::NaiveDate::from_ymd_opt(year as i32, month, day)
        .and_then(|d| d.and_hms_opt(hour, minute, second))
        .and_then(|dt| dt.and_local_timezone(tz).single())
        .map(|dt| dt.with_timezone(&chrono::Utc))
        .ok_or("BCD时间格式无效")
}

/// 消息体校验和验证
pub fn verify_checksum(data: &[u8], checksum: u8) -> bool {
    let xor_sum = data.iter().fold(0u8, |acc, &b| acc ^ b); // JT808标准: 异或校验
    xor_sum == checksum
}

/// 去除转义（所有版本共用）
/// JT808协议去转义规则（JT/T 808标准）：
/// - 0x7D 0x01 → 0x7D （转义字符自身）
/// - 0x7D 0x02 → 0x7E （帧起始/结束符）
/// 改进：支持分包和加密场景，对无效转义序列进行容错处理
pub fn unescape(data: &[u8]) -> Result<Vec<u8>, &'static str> {
    if data.is_empty() {
        return Ok(Vec::new());
    }

    let mut result = Vec::with_capacity(data.len());
    let mut i = 0;

    while i < data.len() {
        if data[i] == 0x7D && i + 1 < data.len() {
            match data[i + 1] {
                0x01 => {
                    result.push(0x7D);
                    i += 2;
                },
                0x02 => {
                    result.push(0x7E);
                    i += 2;
                },
                _ => {
                    // 容错处理：无效转义序列，保留原字节
                    result.push(data[i]);
                    result.push(data[i + 1]);
                    i += 2;
                },
            }
        } else {
            result.push(data[i]);
            i += 1;
        }
    }

    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_2011_frame() {
        // 构造一个JT/T 808-2011帧
        let mut data = vec![0x7E];
        data.extend_from_slice(&0x0200u16.to_be_bytes()); // msg_id
        data.extend_from_slice(&0x001Cu16.to_be_bytes()); // msg_attr (28字节body, bit14=0)
        data.extend_from_slice(&[0x01, 0x23, 0x45, 0x67, 0x89, 0x01]); // 6字节BCD手机号
        data.extend_from_slice(&0x0001u16.to_be_bytes()); // 流水号
                                                          // body (28字节位置数据)
        data.extend_from_slice(&[0u8; 28]);
        data.push(0x00); // 校验和
        data.push(0x7E); // 结束符

        let header = parse_versioned_header(&data).expect("parse_versioned_header should succeed");
        assert_eq!(header.msg_id, 0x0200);
        assert_eq!(header.version, Jt808Version::V2011);
        assert_eq!(header.phone, "012345678901");
        assert_eq!(header.body_len, 28);
    }

    #[test]
    fn test_parse_2019_frame() {
        // 构造一个JT/T 808-2019帧
        // 帧头结构（不含起始符0x7E）: [msgId(2)] + [attr(2)] + [版本号(1)] + [phone_BCD(10)] + [flowNo(2)] = 17字节
        let mut data = vec![0x7E];
        data.extend_from_slice(&0x0200u16.to_be_bytes()); // msg_id
        data.extend_from_slice(&0x400Cu16.to_be_bytes()); // msg_attr (bit14=1, body=12)
        data.push(0x01); // 协议版本号
        data.extend_from_slice(&[0x01, 0x23, 0x45, 0x67, 0x89, 0x01, 0x23, 0x45, 0x67, 0x89]); // 10字节BCD手机号
        data.extend_from_slice(&0x0001u16.to_be_bytes()); // 流水号
                                                          // body (12字节)
        data.extend_from_slice(&[0u8; 12]);
        // 校验码和结束符需要正确计算，这里只测试header解析
        data.push(0x00); // 校验和占位
        data.push(0x7E); // 结束符

        let header = parse_versioned_header(&data).expect("parse_versioned_header should succeed");
        assert_eq!(header.msg_id, 0x0200);
        assert_eq!(header.version, Jt808Version::V2019);
        assert_eq!(header.phone, "01234567890123456789");
        assert_eq!(header.header_len, 17); // 帧头17字节（不含起始符0x7E）
        assert_eq!(header.body_len, 12);
    }

    #[test]
    fn test_unescape() {
        let data = vec![0x7E, 0x7D, 0x01, 0x7D, 0x02, 0x7E];
        let result = unescape(&data).expect("unescape should succeed");
        assert_eq!(result, vec![0x7E, 0x7D, 0x7E, 0x7E]);
    }

    #[test]
    fn test_verify_checksum() {
        let data = [0x02, 0x00, 0x00, 0x01];
        let xor_sum = data.iter().fold(0u8, |acc, &b| acc ^ b);
        assert!(verify_checksum(&data, xor_sum));
        assert!(!verify_checksum(&data, xor_sum ^ 0x01));
    }

    #[test]
    fn test_bcd_time() {
        let s = "261211143000";
        let dt = parse_bcd_time(s).expect("parse_bcd_time should succeed");
        // parse_bcd_time 按北京时间(+8)解析后转 UTC 存储，断言时回转+8时区
        let tz = chrono::FixedOffset::east_opt(8 * 3600).unwrap();
        let local = dt.with_timezone(&tz);
        assert_eq!(local.format("%Y-%m-%d %H:%M").to_string(), "2026-12-11 14:30");
    }

    // ==================== normalize_terminal_no 国标合规性测试 ====================

    #[test]
    fn test_normalize_v2019_valid() {
        // JT/T 808-2019: 帧中10字节BCD=20位, 归一化为左补零到20位
        let r = normalize_terminal_no("87908182638", Jt808Version::V2019).unwrap();
        assert_eq!(r.len(), 20);
        assert_eq!(r, "00000000087908182638");

        // 带前导零的11位终端号 (BCD解析结果可能带前导零)
        let r2 = normalize_terminal_no("013500058549", Jt808Version::V2019).unwrap();
        assert_eq!(r2, "00000000013500058549");

        // 已经是20位的输入 (来自其他归一化后的值)
        let r3 = normalize_terminal_no("00000000087908182638", Jt808Version::V2019).unwrap();
        assert_eq!(r3, "00000000087908182638");
    }

    #[test]
    fn test_normalize_v2011_v2013_valid() {
        // JT/T 808-2011/2013: 帧中6字节BCD=固定12位, 归一化补零到12位
        let r1 = normalize_terminal_no("87908182638", Jt808Version::V2011).unwrap();
        assert_eq!(r1, "087908182638"); // 11位 → 左补零到12位
        assert_eq!(r1.len(), 12);

        let r2 = normalize_terminal_no("087908182638", Jt808Version::V2013).unwrap();
        assert_eq!(r2, "087908182638"); // 12位带一个前导零, 去零后补回12位

        let r3 = normalize_terminal_no("013500058549", Jt808Version::V2011).unwrap();
        assert_eq!(r3, "013500058549"); // 12位带前导零, 去零后补回12位
        assert_eq!(r3.len(), 12);
    }

    #[test]
    fn test_normalize_rejects_non_digit() {
        // [P0] 拒绝非数字输入 — 这是导致 "000...沪A..." 的根因
        assert!(normalize_terminal_no("沪A600087", Jt808Version::V2019).is_err());
        assert!(normalize_terminal_no("abc123", Jt808Version::V2019).is_err());
        assert!(normalize_terminal_no("138-0013-8000", Jt808Version::V2019).is_err());
        assert!(normalize_terminal_no("86-12345678", Jt808Version::V2011).is_err());
    }

    #[test]
    fn test_normalize_rejects_empty() {
        assert!(normalize_terminal_no("", Jt808Version::V2019).is_err());
        assert!(normalize_terminal_no("   ", Jt808Version::V2019).is_err()); // 仅空格
    }

    #[test]
    fn test_normalize_all_zeros() {
        // 全零输入: 返回对应版本的协议帧等宽零串
        let r19 = normalize_terminal_no("0000000000", Jt808Version::V2019).unwrap();
        assert_eq!(r19, "00000000000000000000"); // V2019: 20位
        assert_eq!(r19.len(), 20);

        let r11 = normalize_terminal_no("0000000000", Jt808Version::V2011).unwrap();
        assert_eq!(r11, "000000000000"); // V2011: 12位 (6字节BCD)
        assert_eq!(r11.len(), 12);
    }

    #[test]
    fn test_normalize_safe_fallback() {
        // safe 版本: 失败返回空字符串而非 panic
        assert_eq!(
            normalize_terminal_no_safe("沪A600087", Jt808Version::V2019),
            ""
        );
        assert_eq!(
            normalize_terminal_no_safe("87908182638", Jt808Version::V2019),
            "00000000087908182638"
        );
    }

    // ==================== to_protocol_terminal_no 帧编码对齐测试 ====================

    #[test]
    fn test_to_protocol_aligns_frame_width() {
        // to_protocol: 输出必须严格对齐协议帧 phone 字段的 BCD 字节数

        // V2019 → 固定20位 (10字节BCD帧字段)
        let p19_1 = to_protocol_terminal_no("87908182638", Jt808Version::V2019);
        assert_eq!(p19_1, "00000000087908182638");
        assert_eq!(p19_1.len(), 20); // 必须正好20位!

        let p19_2 = to_protocol_terminal_no("00000000087908182638", Jt808Version::V2019);
        assert_eq!(p19_2, "00000000087908182638");
        assert_eq!(p19_2.len(), 20);

        // V2011/V2013 → 固定12位 (6字节BCD帧字段)
        let p11_1 = to_protocol_terminal_no("87908182638", Jt808Version::V2011);
        assert_eq!(p11_1, "087908182638");
        assert_eq!(p11_1.len(), 12); // 必须正好12位!

        let p13_1 = to_protocol_terminal_no("87908182638", Jt808Version::V2013);
        assert_eq!(p13_1, "087908182638"); // 补1个零到12位
        assert_eq!(p13_1.len(), 12);
    }

    // ==================== V2013 版本测试 ====================

    #[test]
    fn test_parse_v2013_native_frame() {
        // V2013原生帧：12字节头，bit14=1，6字节BCD手机号
        // 关键：手机号BCD首字节必须 > 1，否则会被 try_parse_v2019 误认为版本号
        // 使用手机号 "138000000001" → BCD [0x13, 0x80, 0x00, 0x00, 0x00, 0x01]
        // data[5] = 0x13 > 1 → try_parse_v2019 返回 None → 回退到 V2013
        let mut data = vec![0x7E];
        data.extend_from_slice(&0x0200u16.to_be_bytes()); // msg_id
        data.extend_from_slice(&0x401Cu16.to_be_bytes()); // msg_attr (bit14=1, body=28)
        data.extend_from_slice(&[0x13, 0x80, 0x00, 0x00, 0x00, 0x01]); // 6字节BCD手机号
        data.extend_from_slice(&0x0001u16.to_be_bytes()); // 流水号
                                                          // body (28字节位置数据)
        data.extend_from_slice(&[0u8; 28]);
        data.push(0x00); // 校验和
        data.push(0x7E); // 结束符

        let header = parse_versioned_header(&data).expect("parse_versioned_header should succeed");
        assert_eq!(header.msg_id, 0x0200);
        assert_eq!(header.version, Jt808Version::V2013);
        assert_eq!(header.phone, "138000000001");
        assert_eq!(header.header_len, 12);
        assert_eq!(header.body_len, 28);
    }

    #[test]
    fn test_parse_v2013_compatible_frame() {
        // V2013兼容帧：17字节头（2019格式），ver_byte=0x00，10字节BCD手机号
        // 实际解析时被归类为V2019（帧头布局相同）
        let mut data = vec![0x7E];
        data.extend_from_slice(&0x0200u16.to_be_bytes()); // msg_id
        data.extend_from_slice(&0x400Cu16.to_be_bytes()); // msg_attr (bit14=1, body=12)
        data.push(0x00); // 协议版本号 = 0x00 (V2013兼容模式)
        data.extend_from_slice(&[0x01, 0x23, 0x45, 0x67, 0x89, 0x01, 0x23, 0x45, 0x67, 0x89]); // 10字节BCD手机号
        data.extend_from_slice(&0x0001u16.to_be_bytes()); // 流水号
                                                          // body (12字节)
        data.extend_from_slice(&[0u8; 12]);
        data.push(0x00); // 校验和
        data.push(0x7E); // 结束符

        let header = parse_versioned_header(&data).expect("parse_versioned_header should succeed");
        assert_eq!(header.msg_id, 0x0200);
        // V2013兼容模式被归类为V2019（帧头布局相同）
        assert_eq!(header.version, Jt808Version::V2019);
        assert_eq!(header.phone, "01234567890123456789");
        assert_eq!(header.header_len, 17);
        assert_eq!(header.body_len, 12);
    }

    // ==================== 分包消息测试 ====================

    #[test]
    fn test_parse_subpackage_frame() {
        // 分包帧：bit13=1，包含4字节分包信息
        let mut data = vec![0x7E];
        data.extend_from_slice(&0x0200u16.to_be_bytes()); // msg_id
        data.extend_from_slice(&0x201Cu16.to_be_bytes()); // msg_attr (bit13=1, body=28)
        data.extend_from_slice(&[0x01, 0x23, 0x45, 0x67, 0x89, 0x01]); // 6字节BCD手机号
        data.extend_from_slice(&0x0001u16.to_be_bytes()); // 流水号
                                                          // 分包信息 (4字节)
        data.extend_from_slice(&0x0003u16.to_be_bytes()); // 总包数
        data.extend_from_slice(&0x0001u16.to_be_bytes()); // 包序号
                                                          // body (28字节)
        data.extend_from_slice(&[0u8; 28]);
        data.push(0x00); // 校验和
        data.push(0x7E); // 结束符

        let header = parse_versioned_header(&data).expect("parse_versioned_header should succeed");
        assert_eq!(header.msg_id, 0x0200);
        assert_eq!(header.version, Jt808Version::V2011);
        assert_eq!(header.is_packet, true); // 分包标志
        assert_eq!(header.header_len, 16); // 12 + 4(分包信息)
        assert_eq!(header.body_len, 28);
    }

    // ==================== 边界情况测试 ====================

    #[test]
    fn test_parse_minimum_frame() {
        // 最小帧：15字节（起始符+帧头+校验+结束符）
        let mut data = vec![0x7E];
        data.extend_from_slice(&0x0002u16.to_be_bytes()); // msg_id (心跳)
        data.extend_from_slice(&0x0000u16.to_be_bytes()); // msg_attr (body=0)
        data.extend_from_slice(&[0x01, 0x23, 0x45, 0x67, 0x89, 0x01]); // 6字节BCD手机号
        data.extend_from_slice(&0x0001u16.to_be_bytes()); // 流水号
        data.push(0x00); // 校验和
        data.push(0x7E); // 结束符

        let header = parse_versioned_header(&data).expect("parse_versioned_header should succeed");
        assert_eq!(header.msg_id, 0x0002);
        assert_eq!(header.body_len, 0);
        assert_eq!(header.header_len, 12);
    }

    #[test]
    fn test_parse_frame_too_short() {
        // 帧太短（<15字节）
        let data = vec![0x7E, 0x00, 0x02, 0x00, 0x00];
        let result = parse_versioned_header(&data);
        assert!(result.is_err());
    }

    #[test]
    fn test_normalize_long_phone_number() {
        // 超长手机号（19位物联网卡号）→ V2011/V2013截断到12位
        let r = normalize_terminal_no("1064900010123456789", Jt808Version::V2011).unwrap();
        assert_eq!(r.len(), 12);
        assert_eq!(r, "010123456789"); // 取后12位
    }

    #[test]
    fn test_bcd_phone_with_filler() {
        // BCD编码中包含0xF填充符（非标准设备）
        let data = vec![0x01, 0x23, 0x45, 0x67, 0x89, 0xF1]; // 最后一个字节包含0xF
        let phone = parse_bcd_phone(&data);
        assert_eq!(phone, "01234567891"); // 0xF被过滤
    }
}
