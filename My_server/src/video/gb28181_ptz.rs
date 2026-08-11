//! GB28181 PTZ 云台控制（Phase 1.2）
//!
//! 实现 GB/T 28181 云台控制指令编码与 MANSCDP 封装：
//! - 8 字节 PTZ 指令码（A5 帧头 + 指令码 + 参数 + 校验和）
//! - MANSCDP `<Control>` XML 封装（DeviceControl / PTZCmd）
//! - 平台侧对设备上报 PTZCmd 的解析与校验
//!
//! ## 指令码布局（8 字节）
//! | 偏移 | 含义 |
//! |---|---|
//! | 0 | 帧头 0xA5 |
//! | 1 | 组合码 0x0F |
//! | 2 | 指令码（见 [`PtzCommandCode`]） |
//! | 3-6 | 指令参数（按指令码定义） |
//! | 7 | 校验和 = 前 7 字节累加和 mod 256 |
//!
//! ## 方向/变焦参数（指令码 0x01）
//! - 参数 1（字节 3）方向组合：bit0 上 / bit1 下 / bit2 左 / bit3 右 / bit4 变倍+ / bit5 变倍-
//! - 参数 2（字节 4）水平速度 0-255
//! - 参数 3（字节 5）垂直速度 0-255
//! - 参数 4（字节 6）变倍速度（高 4 位，低 4 位保留 0）

use serde::{Deserialize, Serialize};

/// PTZ 指令码帧头
pub const PTZ_HEADER_BYTE: u8 = 0xA5;
/// PTZ 指令码组合码
pub const PTZ_COMBO_BYTE: u8 = 0x0F;

/// PTZ 指令码类型
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum PtzCommandCode {
    /// 方向/变倍控制
    DirectionZoom = 0x01,
    /// 预置位（设置/调用/删除）
    Preset = 0x02,
    /// 聚焦（近/远）
    Focus = 0x03,
    /// 光圈（开/关）
    Iris = 0x04,
    /// 循环扫描（组开始/停止）
    Scan = 0x05,
    /// 辅助开关
    AuxSwitch = 0x06,
}

/// 云台方向
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PtzDirection {
    Up,
    Down,
    Left,
    Right,
    UpLeft,
    UpRight,
    DownLeft,
    DownRight,
}

impl PtzDirection {
    /// 方向字节编码（bit0 上 / bit1 下 / bit2 左 / bit3 右）
    pub fn as_byte(self) -> u8 {
        match self {
            PtzDirection::Up => 0x01,
            PtzDirection::Down => 0x02,
            PtzDirection::Left => 0x04,
            PtzDirection::Right => 0x08,
            PtzDirection::UpLeft => 0x05,
            PtzDirection::UpRight => 0x09,
            PtzDirection::DownLeft => 0x06,
            PtzDirection::DownRight => 0x0A,
        }
    }
}

/// 预置位操作
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PresetOp {
    /// 设置预置位
    Set,
    /// 调用预置位
    Call,
    /// 删除预置位
    Delete,
}

impl PresetOp {
    fn as_byte(self) -> u8 {
        match self {
            PresetOp::Set => 0x81,
            PresetOp::Call => 0x82,
            PresetOp::Delete => 0x83,
        }
    }
}

/// 计算 PTZ 校验和（前 7 字节累加和 mod 256）
fn checksum(cmd: &[u8; 8]) -> u8 {
    cmd[..7].iter().fold(0u16, |acc, &b| acc + b as u16) as u8
}

/// 组装完整 8 字节 PTZ 指令（自动填充帧头/组合码/校验和）
fn assemble(command: PtzCommandCode, p1: u8, p2: u8, p3: u8, p4: u8) -> [u8; 8] {
    let mut cmd = [
        PTZ_HEADER_BYTE,
        PTZ_COMBO_BYTE,
        command as u8,
        p1,
        p2,
        p3,
        p4,
        0,
    ];
    cmd[7] = checksum(&cmd);
    cmd
}

/// 构建方向控制指令（h_speed/v_speed: 0-255）
pub fn build_direction_cmd(direction: PtzDirection, h_speed: u8, v_speed: u8) -> [u8; 8] {
    assemble(
        PtzCommandCode::DirectionZoom,
        direction.as_byte(),
        h_speed,
        v_speed,
        0,
    )
}

/// 构建变倍指令（zoom_in=true 变倍+，否则变倍-）
pub fn build_zoom_cmd(zoom_in: bool, speed: u8) -> [u8; 8] {
    let direction_byte = if zoom_in { 0x10 } else { 0x20 };
    // 变倍速度占字节 6 高 4 位
    assemble(
        PtzCommandCode::DirectionZoom,
        direction_byte,
        0,
        0,
        (speed & 0x0F) << 4,
    )
}

/// 构建停止指令（方向/变倍停止）
pub fn build_stop_cmd() -> [u8; 8] {
    assemble(PtzCommandCode::DirectionZoom, 0, 0, 0, 0)
}

/// 构建聚焦指令（near=true 聚焦近，否则聚焦远；speed: 0-255）
pub fn build_focus_cmd(near: bool, speed: u8) -> [u8; 8] {
    assemble(
        PtzCommandCode::Focus,
        if near { 0x01 } else { 0x02 },
        speed,
        0,
        0,
    )
}

/// 构建光圈指令（open=true 光圈开，否则光圈关；speed: 0-255）
pub fn build_iris_cmd(open: bool, speed: u8) -> [u8; 8] {
    assemble(
        PtzCommandCode::Iris,
        if open { 0x01 } else { 0x02 },
        speed,
        0,
        0,
    )
}

/// 构建预置位指令（index: 1-255）
pub fn build_preset_cmd(op: PresetOp, index: u8) -> [u8; 8] {
    assemble(PtzCommandCode::Preset, op.as_byte(), 0, index, 0)
}

/// 构建循环扫描指令（group: 扫描组号，start=true 开始/ false 停止）
pub fn build_scan_cmd(group: u8, start: bool) -> [u8; 8] {
    assemble(
        PtzCommandCode::Scan,
        if start { 0x01 } else { 0x02 },
        group,
        0,
        0,
    )
}

/// 构建辅助开关指令（aux_no: 开关编号，on=true 开/ false 关）
pub fn build_aux_switch_cmd(aux_no: u8, on: bool) -> [u8; 8] {
    assemble(
        PtzCommandCode::AuxSwitch,
        aux_no,
        if on { 0x01 } else { 0x00 },
        0,
        0,
    )
}

/// PTZ 指令转十六进制字符串（大写，如 "A50F01020F000021"）
pub fn to_hex(cmd: &[u8; 8]) -> String {
    cmd.iter().map(|b| format!("{:02X}", b)).collect()
}

/// 校验 PTZ 指令（帧头/组合码/校验和）
pub fn validate_ptz_cmd(cmd: &[u8]) -> bool {
    if cmd.len() != 8 {
        return false;
    }
    let bytes: [u8; 8] = cmd.try_into().unwrap_or([0; 8]);
    bytes[0] == PTZ_HEADER_BYTE && bytes[1] == PTZ_COMBO_BYTE && bytes[7] == checksum(&bytes)
}

/// 从十六进制字符串解析 PTZ 指令（校验失败返回 None）
pub fn from_hex(hex: &str) -> Option<[u8; 8]> {
    let hex = hex.trim();
    if hex.len() != 16 {
        return None;
    }
    let mut cmd = [0u8; 8];
    for i in 0..8 {
        cmd[i] = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    if validate_ptz_cmd(&cmd) {
        Some(cmd)
    } else {
        None
    }
}

/// 构建 MANSCDP DeviceControl XML（平台→设备下发 PTZ）
pub fn build_ptz_manscdp(device_id: &str, sn: u32, ptz_hex: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"GB2312\"?>\r\n\
         <Control>\r\n\
         <CmdType>DeviceControl</CmdType>\r\n\
         <SN>{}</SN>\r\n\
         <DeviceID>{}</DeviceID>\r\n\
         <PTZCmd>{}</PTZCmd>\r\n\
         </Control>\r\n",
        sn, device_id, ptz_hex
    )
}

/// 解析后的 PTZ 控制消息
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PtzControlInfo {
    /// 命令类型（DeviceControl）
    pub cmd_type: String,
    /// 命令序列号
    pub sn: u32,
    /// 目标设备/通道 ID
    pub device_id: String,
    /// PTZ 指令（8 字节）
    pub ptz_cmd: [u8; 8],
}

/// 提取 MANSCDP XML 中指定标签的文本值（简易解析，不依赖 XML 库）
fn extract_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{}>", tag);
    let close = format!("</{}>", tag);
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(xml[start..end].trim().to_string())
}

/// 解析 MANSCDP DeviceControl XML 中的 PTZCmd
pub fn parse_ptz_manscdp(xml: &str) -> Option<PtzControlInfo> {
    let cmd_type = extract_tag(xml, "CmdType")?;
    if cmd_type != "DeviceControl" {
        return None;
    }
    let sn: u32 = extract_tag(xml, "SN")?.parse().ok()?;
    let device_id = extract_tag(xml, "DeviceID")?;
    let ptz_hex = extract_tag(xml, "PTZCmd")?;
    let ptz_cmd = from_hex(&ptz_hex)?;
    Some(PtzControlInfo {
        cmd_type,
        sn,
        device_id,
        ptz_cmd,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_direction_cmd_structure() {
        let cmd = build_direction_cmd(PtzDirection::Up, 0x80, 0x40);
        assert_eq!(cmd[0], 0xA5);
        assert_eq!(cmd[1], 0x0F);
        assert_eq!(cmd[2], 0x01);
        assert_eq!(cmd[3], 0x01); // 上
        assert_eq!(cmd[4], 0x80);
        assert_eq!(cmd[5], 0x40);
        assert_eq!(cmd[6], 0x00);
        // 校验和 = (A5+0F+01+01+80+40+00) mod 256 = 0x76
        assert_eq!(cmd[7], 0x76);
        assert!(validate_ptz_cmd(&cmd));
    }

    #[test]
    fn test_combined_directions() {
        assert_eq!(PtzDirection::UpLeft.as_byte(), 0x05);
        assert_eq!(PtzDirection::DownRight.as_byte(), 0x0A);
    }

    #[test]
    fn test_zoom_cmd() {
        let cmd = build_zoom_cmd(true, 0x08);
        assert_eq!(cmd[2], 0x01);
        assert_eq!(cmd[3], 0x10); // 变倍+
        assert_eq!(cmd[6], 0x80); // 速度 8 << 4
        assert!(validate_ptz_cmd(&cmd));

        let cmd = build_zoom_cmd(false, 0x04);
        assert_eq!(cmd[3], 0x20); // 变倍-
        assert_eq!(cmd[6], 0x40);
    }

    #[test]
    fn test_stop_cmd() {
        let cmd = build_stop_cmd();
        assert_eq!(&cmd[..7], &[0xA5, 0x0F, 0x01, 0, 0, 0, 0]);
        assert!(validate_ptz_cmd(&cmd));
    }

    #[test]
    fn test_preset_cmd() {
        let cmd = build_preset_cmd(PresetOp::Call, 5);
        assert_eq!(cmd[2], 0x02);
        assert_eq!(cmd[3], 0x82);
        assert_eq!(cmd[5], 5);
        assert!(validate_ptz_cmd(&cmd));
    }

    #[test]
    fn test_focus_iris_scan_aux() {
        assert!(validate_ptz_cmd(&build_focus_cmd(true, 100)));
        assert!(validate_ptz_cmd(&build_iris_cmd(false, 50)));
        let scan = build_scan_cmd(2, true);
        assert_eq!(scan[2], 0x05);
        assert_eq!(scan[3], 0x01);
        assert_eq!(scan[4], 2);
        let aux = build_aux_switch_cmd(1, true);
        assert_eq!(aux[2], 0x06);
        assert_eq!(aux[4], 0x01);
    }

    #[test]
    fn test_hex_roundtrip() {
        let cmd = build_direction_cmd(PtzDirection::Right, 0x0F, 0);
        let hex = to_hex(&cmd);
        assert_eq!(hex.len(), 16);
        assert_eq!(from_hex(&hex), Some(cmd));
    }

    #[test]
    fn test_validate_rejects_corrupted() {
        let mut cmd = build_direction_cmd(PtzDirection::Up, 10, 10);
        cmd[4] ^= 0xFF; // 破坏参数 → 校验和失配
        assert!(!validate_ptz_cmd(&cmd));
        assert!(from_hex(&to_hex(&cmd)).is_none());
        assert!(!validate_ptz_cmd(&[0xA5, 0x0F])); // 长度不足
    }

    #[test]
    fn test_manscdp_roundtrip() {
        let cmd = build_preset_cmd(PresetOp::Set, 3);
        let hex = to_hex(&cmd);
        let xml = build_ptz_manscdp("34020000001320000001", 17, &hex);
        assert!(xml.contains("<CmdType>DeviceControl</CmdType>"));

        let parsed = parse_ptz_manscdp(&xml).expect("parse PTZ MANSCDP");
        assert_eq!(parsed.cmd_type, "DeviceControl");
        assert_eq!(parsed.sn, 17);
        assert_eq!(parsed.device_id, "34020000001320000001");
        assert_eq!(parsed.ptz_cmd, cmd);
    }

    #[test]
    fn test_parse_rejects_wrong_cmdtype() {
        let xml = "<?xml version=\"1.0\"?>\r\n<Query><CmdType>Catalog</CmdType><SN>1</SN></Query>";
        assert!(parse_ptz_manscdp(xml).is_none());
    }

    #[test]
    fn test_parse_rejects_bad_checksum() {
        let xml = "<Control><CmdType>DeviceControl</CmdType><SN>1</SN>\
                   <DeviceID>123</DeviceID><PTZCmd>A50F010000000000</PTZCmd></Control>";
        // 校验和应为 (A5+0F+01)=B5 而非 00
        assert!(parse_ptz_manscdp(xml).is_none());
    }
}
