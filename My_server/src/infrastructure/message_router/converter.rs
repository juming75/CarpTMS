//! / 消息转换器
// 实现 JT808 协议数据与统一消息格式的双向转换

use std::collections::HashMap;
use tracing::debug;

use super::types::UnifiedMessage;
use crate::protocols::jt808::models::{AlarmType, LocationReport, SensorData};

/// JT808 到统一消息转换器
pub struct JT808ToUnifiedConverter;

impl JT808ToUnifiedConverter {
    /// 转换位置汇报消息 (0x0200)
    pub fn convert_location_report(
        phone: String,
        location: &LocationReport,
    ) -> Result<UnifiedMessage, String> {
        debug!(
            "Converting location report for device: {}, lat={}, lng={}",
            phone, location.latitude, location.longitude
        );

        // 构建传感器数据 payload
        let sensor_payload = Self::build_sensor_data_payload(&location.sensor_data);

        let _payload = serde_json::json!({
            "phone": phone,
            "latitude": location.latitude,
            "longitude": location.longitude,
            "altitude": location.altitude,
            "speed": location.speed,
            "direction": location.direction,
            "timestamp": location.timestamp.to_rfc3339(),
            "alarm_flag": location.alarm_flag,
            "status": location.status,
            "sensor_data": sensor_payload,
        });

        Ok(UnifiedMessage::location_data(
            phone,
            location.latitude,
            location.longitude,
            location.speed,
            location.direction,
            Some(sensor_payload),
        ))
    }

    /// 构建传感器数据 payload
    fn build_sensor_data_payload(sensor: &SensorData) -> serde_json::Value {
        let mut map = serde_json::Map::new();

        map.insert(
            "terminal_no".to_string(),
            serde_json::Value::String(sensor.terminal_no.clone()),
        );

        if let Some(fuel) = sensor.fuel {
            map.insert("fuel".to_string(), serde_json::json!(fuel));
        }

        if let Some(water_temp) = sensor.water_temp {
            map.insert("water_temp".to_string(), serde_json::json!(water_temp));
        }

        if let Some(oil_temp) = sensor.oil_temp {
            map.insert("oil_temp".to_string(), serde_json::json!(oil_temp));
        }

        if let Some(engine_rpm) = sensor.engine_rpm {
            map.insert("engine_rpm".to_string(), serde_json::json!(engine_rpm));
        }

        if let Some(load_weight) = sensor.load_weight {
            map.insert("load_weight".to_string(), serde_json::json!(load_weight));
        }

        if let Some(mileage) = sensor.mileage {
            map.insert("mileage".to_string(), serde_json::json!(mileage));
        }

        if let Some(io_status) = sensor.io_status {
            map.insert(
                "io_status".to_string(),
                serde_json::Value::Number(io_status.into()),
            );
        }

        if !sensor.analog_inputs.is_empty() {
            let analog_map: serde_json::Value = sensor
                .analog_inputs
                .iter()
                .map(|(id, value)| (format!("analog_{}", id), serde_json::json!(value)))
                .collect();
            map.insert("analog_inputs".to_string(), analog_map);
        }

        if !sensor.alarms.is_empty() {
            let alarm_list: Vec<String> = sensor
                .alarms
                .iter()
                .map(|alarm| match alarm {
                    AlarmType::Emergency => "emergency_sos".to_string(),
                    AlarmType::Overspeed => "overspeed".to_string(),
                    AlarmType::FatigueDriving => "fatigue_driving".to_string(),
                    AlarmType::DangerWarning => "danger_warning".to_string(),
                    AlarmType::GnssModuleFault => "gnss_module_fault".to_string(),
                    AlarmType::GnssAntennaFault => "gnss_antenna_fault".to_string(),
                    AlarmType::GnssAntennaShort => "gnss_antenna_short".to_string(),
                    AlarmType::PowerUnderVoltage => "power_under_voltage".to_string(),
                    AlarmType::PowerOff => "power_off".to_string(),
                    AlarmType::LcdFault => "lcd_fault".to_string(),
                    AlarmType::IllegalDisplacement => "illegal_displacement".to_string(),
                    AlarmType::GpsLost => "gps_lost".to_string(),
                    AlarmType::Custom(s) => s.clone(),
                })
                .collect();
            map.insert(
                "alarms".to_string(),
                serde_json::Value::Array(
                    alarm_list
                        .into_iter()
                        .map(serde_json::Value::String)
                        .collect(),
                ),
            );
        }

        serde_json::Value::Object(map)
    }

    /// 转换报警消息 (0x1201)
    pub fn convert_alarm(
        phone: String,
        alarm_type: String,
        alarm_level: i32,
        description: String,
    ) -> Result<UnifiedMessage, String> {
        debug!(
            "Converting alarm for device: {}, type={}",
            phone, alarm_type
        );

        Ok(UnifiedMessage::alarm_data(
            phone,
            alarm_type,
            alarm_level,
            description,
        ))
    }

    /// 转换传感器数据消息
    pub fn convert_sensor_data(
        terminal_no: String,
        sensor_type: String,
        sensor_value: serde_json::Value,
    ) -> Result<UnifiedMessage, String> {
        debug!(
            "Converting sensor data for device: {}, type={}",
            terminal_no, sensor_type
        );

        Ok(UnifiedMessage::sensor_data(
            terminal_no,
            sensor_type,
            sensor_value,
        ))
    }

    /// 转换设备状态消息
    pub fn convert_device_status(
        terminal_no: String,
        status: String,
        online: bool,
    ) -> Result<UnifiedMessage, String> {
        debug!(
            "Converting device status: {}, status={}, online={}",
            terminal_no, status, online
        );

        Ok(UnifiedMessage::device_status(terminal_no, status, online))
    }

    /// 根据报警标志生成报警消息列表（完整11种 JT808 标准报警类型）
    ///
    /// 对应 JT/T 808-2019 §8.35 报警标志位定义及 models.rs AlarmType 枚举：
    /// bit0=紧急SOS, bit1=超速, bit2=疲劳, bit3=危险预警, bit4=GNSS模块故障,
    /// bit5=GNSS天线未接, bit6=GNSS天线短路, bit7=主电源欠压, bit8=主电源掉电,
    /// bit9=LCD故障, bit10=非法位移
    pub fn extract_alarms_from_flag(alarm_flag: u32) -> Vec<UnifiedMessage> {
        let mut messages = Vec::new();
        let terminal_no = "unknown".to_string(); // 需要从上下文获取

        // bit0: 紧急报警 (SOS)
        if alarm_flag & 1 != 0 {
            messages.push(UnifiedMessage::alarm_data(
                terminal_no.clone(),
                "emergency".to_string(),
                3,
                "紧急报警(SOS)".to_string(),
            ));
        }
        // bit1: 超速报警
        if alarm_flag & (1 << 1) != 0 {
            messages.push(UnifiedMessage::alarm_data(
                terminal_no.clone(),
                "overspeed".to_string(),
                2,
                "超速报警".to_string(),
            ));
        }
        // bit2: 疲劳驾驶
        if alarm_flag & (1 << 2) != 0 {
            messages.push(UnifiedMessage::alarm_data(
                terminal_no.clone(),
                "fatigue_driving".to_string(),
                2,
                "疲劳驾驶".to_string(),
            ));
        }
        // bit3: 危险预警
        if alarm_flag & (1 << 3) != 0 {
            messages.push(UnifiedMessage::alarm_data(
                terminal_no.clone(),
                "danger_warning".to_string(),
                2,
                "危险预警".to_string(),
            ));
        }
        // bit4: GNSS模块故障
        if alarm_flag & (1 << 4) != 0 {
            messages.push(UnifiedMessage::alarm_data(
                terminal_no.clone(),
                "gnss_module_fault".to_string(),
                2,
                "GNSS模块故障".to_string(),
            ));
        }
        // bit5: GNSS天线未接/被剪断
        if alarm_flag & (1 << 5) != 0 {
            messages.push(UnifiedMessage::alarm_data(
                terminal_no.clone(),
                "gnss_antenna_disconnected".to_string(),
                2,
                "GNSS天线未接".to_string(),
            ));
        }
        // bit6: GNSS天线短路
        if alarm_flag & (1 << 6) != 0 {
            messages.push(UnifiedMessage::alarm_data(
                terminal_no.clone(),
                "gnss_antenna_short".to_string(),
                2,
                "GNSS天线短路".to_string(),
            ));
        }
        // bit7: 主电源欠压
        if alarm_flag & (1 << 7) != 0 {
            messages.push(UnifiedMessage::alarm_data(
                terminal_no.clone(),
                "power_under_voltage".to_string(),
                2,
                "主电源欠压".to_string(),
            ));
        }
        // bit8: 主电源掉电
        if alarm_flag & (1 << 8) != 0 {
            messages.push(UnifiedMessage::alarm_data(
                terminal_no.clone(),
                "power_off".to_string(),
                3,
                "主电源掉电".to_string(),
            ));
        }
        // bit9: LCD故障
        if alarm_flag & (1 << 9) != 0 {
            messages.push(UnifiedMessage::alarm_data(
                terminal_no.clone(),
                "lcd_fault".to_string(),
                1,
                "LCD故障".to_string(),
            ));
        }
        // bit10: 非法位移
        if alarm_flag & (1 << 10) != 0 {
            messages.push(UnifiedMessage::alarm_data(
                terminal_no.clone(),
                "illegal_displacement".to_string(),
                2,
                "非法位移".to_string(),
            ));
        }

        messages
    }
}

/// 统一消息到 JT808 转换器
pub struct UnifiedToJT808Converter;

impl UnifiedToJT808Converter {
    /// 转换为 JT808 终端通用应答 (0x8001)
    ///
    /// [P0修复] 原名 to_0x8100 有误：0x8100 是"终端注册应答"(RegisterAck)，
    /// 其格式为 [应答流水号(2B)] + [结果(1B)] + [鉴权码(变长)]。
    /// 而 0x8001 才是"终端通用应答"，格式为 [应答流水号(2)] + [应答ID(2)] + [结果(1)]。
    /// 原代码生成的是 0x8001 格式，现修正命名以消除歧义。
    pub fn to_0x8001(msg_id: u16, flow_no: u16, result: u8) -> Result<Vec<u8>, String> {
        // JT808 0x8001 终端通用应答格式
        // [应答流水号(2)][应答ID(2)][结果(1)]
        let mut data = Vec::with_capacity(5);

        data.extend_from_slice(&flow_no.to_be_bytes());
        data.extend_from_slice(&msg_id.to_be_bytes());
        data.push(result);

        Ok(data)
    }

    /// 转换为 JT808 终端参数查询 (0x8101)
    pub fn to_0x8101(params: &HashMap<u32, serde_json::Value>) -> Result<Vec<u8>, String> {
        // JT808 0x8101 终端参数查询格式
        // [参数总数(1)][参数ID列表(4*N)]
        let mut data = Vec::new();

        data.push(params.len() as u8);

        for param_id in params.keys() {
            data.extend_from_slice(&param_id.to_be_bytes());
        }

        Ok(data)
    }

    /// 转换为 JT808 终端控制指令 (0x8300)
    pub fn to_0x8300(command_word: u8, _params: &serde_json::Value) -> Result<Vec<u8>, String> {
        // JT808 0x8300 终端控制指令格式
        // [命令字(1)][参数列表]
        let data = vec![command_word];

        // 根据命令字处理不同的参数
        match command_word {
            0x01 => {
                // 终端复位
                // 无额外参数
            },
            0x02 => {
                // 终端关机
                // 无额外参数
            },
            0x03 => {
                // 恢复出厂设置
                // 无额外参数
            },
            0x04 => {
                // 关闭终端网络连接
                // 无额外参数
            },
            0x05 => {
                // 关闭终端所有无线通信
                // 无额外参数
            },
            _ => {
                return Err(format!("Unknown command word: 0x{:02X}", command_word));
            },
        }

        Ok(data)
    }

    /// 转换为 JT808 摄像头立即拍摄指令 (0x8801) — JT/T 808 国标 7 字节消息体
    /// [摄像头通道ID(1)][命令字(2)][亮度(1)][对比度(1)][饱和度(1)][色度(1)]
    pub fn to_0x8801(params: &crate::protocols::jt808::TakePhotoParams) -> Vec<u8> {
        params.encode_body()
    }

    /// 录像控制命令的厂商自定义消息 ID。
    ///
    /// 国标 0x8802 实为"存储多媒体数据检索"，JT/T 808 中并无录像控制命令；
    /// 按 JT/T 808 消息 ID 分配规则，0xF000-0xFFFF 为厂商自定义保留段，
    /// 故录像控制分配厂商 ID 0xF802，不再占用国标 0x8802。
    pub const RECORD_CONTROL_VENDOR_MSG_ID: u16 = 0xF802;

    /// 转换为 JT808 存储多媒体数据检索指令 (0x8802) — JT/T 808 国标消息体
    ///
    /// 消息体（15字节）：[多媒体类型(1)][通道ID(1)][事件项编码(1)][开始时间BCD(6)][结束时间BCD(6)]
    /// 多媒体类型：0=图像, 1=音频, 2=视频；时间格式 YYMMDDHHmmss
    pub fn to_0x8802(
        media_type: u8,
        channel_id: u8,
        event_code: u8,
        start_time: &str,
        end_time: &str,
    ) -> Vec<u8> {
        let mut data = Vec::with_capacity(15);
        data.push(media_type);
        data.push(channel_id);
        data.push(event_code);
        data.extend_from_slice(&encode_bcd_time6(start_time));
        data.extend_from_slice(&encode_bcd_time6(end_time));
        data
    }

    /// 转换为录像控制指令（厂商自定义 0xF802，配合 `RECORD_CONTROL_VENDOR_MSG_ID` 使用）
    ///
    /// 厂商扩展消息体：[通道ID(1)][控制标志(1)][时间间隔(2)][保存标志(1)]
    pub fn to_record_control_vendor(
        channel_id: u8,
        control_flag: u8,
        time_interval: u16,
        save_flag: u8,
    ) -> Vec<u8> {
        let mut data = Vec::with_capacity(5);
        data.push(channel_id);
        data.push(control_flag);
        data.extend_from_slice(&time_interval.to_be_bytes());
        data.push(save_flag);
        data
    }

    /// 解析 WebSocket 指令并转换为 JT808 协议帧
    pub fn parse_websocket_command(
        command: &str,
        params: &serde_json::Value,
    ) -> Result<(u16, Vec<u8>), String> {
        let (msg_id, data) = match command {
            "text_query" => {
                // 文本下发 (0x8300 command_word=0x01)
                if let Some(text) = params.get("text").and_then(|v| v.as_str()) {
                    let mut data = vec![0x01]; // 命令字
                    data.extend_from_slice(text.as_bytes());
                    (0x8300, data)
                } else {
                    return Err("Missing 'text' parameter for text_query".to_string());
                }
            },
            "take_photo" => {
                // 摄像头立即拍摄 (0x8801) — JT/T 808 国标格式
                let mut p = crate::protocols::jt808::TakePhotoParams::default();
                if let Some(v) = params.get("channel_id").and_then(|v| v.as_u64()) {
                    p.channel_id = v as u8;
                }
                if let Some(v) = params.get("save_flag").and_then(|v| v.as_u64()) {
                    p.save = v != 0;
                }
                if let Some(v) = params.get("resolution").and_then(|v| v.as_u64()) {
                    p.resolution = v as u8;
                }
                if let Some(v) = params.get("quality").and_then(|v| v.as_u64()) {
                    p.quality = v as u8;
                }
                if let Some(v) = params.get("lighting").and_then(|v| v.as_u64()) {
                    p.lighting = v != 0;
                }
                if let Some(v) = params.get("high_contrast").and_then(|v| v.as_u64()) {
                    p.high_contrast = v != 0;
                }
                if let Some(v) = params.get("contrast").and_then(|v| v.as_u64()) {
                    p.contrast = v as u8;
                }
                if let Some(v) = params.get("brightness").and_then(|v| v.as_u64()) {
                    p.brightness = v as u8;
                }
                if let Some(v) = params.get("saturation").and_then(|v| v.as_u64()) {
                    p.saturation = v as u8;
                }
                if let Some(v) = params.get("chroma").and_then(|v| v.as_u64()) {
                    p.chroma = v as u8;
                }

                (0x8801, Self::to_0x8801(&p))
            },
            "video_control" => {
                // 录像控制 — 厂商自定义命令 (0xF802)；国标 0x8802 为"存储多媒体数据检索"，不得占用
                let channel_id = params
                    .get("channel_id")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(1) as u8;
                let control_flag = params
                    .get("control_flag")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0) as u8;
                let time_interval = params
                    .get("time_interval")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0) as u16;
                let save_flag = params
                    .get("save_flag")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0) as u8;

                (
                    Self::RECORD_CONTROL_VENDOR_MSG_ID,
                    Self::to_record_control_vendor(channel_id, control_flag, time_interval, save_flag),
                )
            },
            "terminal_reset" => {
                // 终端复位 (0x8300 command_word=0x01)
                (0x8300, vec![0x01])
            },
            "terminal_shutdown" => {
                // 终端关机 (0x8300 command_word=0x02)
                (0x8300, vec![0x02])
            },
            "query_params" => {
                // 查询终端参数 (0x8101)
                let mut params_map = HashMap::new();
                if let Some(param_ids) = params.get("param_ids").and_then(|v| v.as_array()) {
                    for param_id in param_ids {
                        if let Some(id) = param_id.as_u64() {
                            params_map.insert(id as u32, serde_json::Value::Null);
                        }
                    }
                }
                (0x8101, Self::to_0x8101(&params_map)?)
            },
            _ => {
                return Err(format!("Unknown command: {}", command));
            },
        };

        Ok((msg_id, data))
    }
}

/// 将时间字符串（如 "2026-08-10 12:00:00" 或 "260810120000"）编码为 6 字节 BCD (YYMMDDHHmmss)
///
/// 仅提取数字字符；若给出 14 位 YYYYMMDDHHmmss，取末 12 位（去掉世纪位）。
fn encode_bcd_time6(time_str: &str) -> [u8; 6] {
    let digits: Vec<u8> = time_str
        .chars()
        .filter_map(|c| c.to_digit(10).map(|d| d as u8))
        .collect();
    let start = digits.len().saturating_sub(12);
    let mut result = [0u8; 6];
    for i in 0..6 {
        let hi = digits.get(start + i * 2).unwrap_or(&0);
        let lo = digits.get(start + i * 2 + 1).unwrap_or(&0);
        result[i] = (hi << 4) | lo;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::message_router::{MessagePriority, MessageType};
    use chrono::Utc;

    #[test]
    fn test_convert_location_report() {
        let phone = "13800138000".to_string();
        let location = LocationReport {
            alarm_flag: 0,
            status: 0,
            latitude: 22.5431,
            longitude: 114.0579,
            altitude: 10.0,
            speed: 60.0,
            direction: 90.0,
            timestamp: Utc::now(),
            sensor_data: SensorData::new(),
        };

        let result = JT808ToUnifiedConverter::convert_location_report(phone.clone(), &location);
        assert!(result.is_ok());

        let msg = result.expect("convert_location_report should succeed");
        assert_eq!(msg.msg_type, MessageType::Data);
        assert_eq!(msg.terminal_no, Some(phone.clone()));
        assert_eq!(msg.command, Some("location_report".to_string()));
    }

    #[test]
    fn test_convert_alarm() {
        let result = JT808ToUnifiedConverter::convert_alarm(
            "13800138000".to_string(),
            "overspeed".to_string(),
            2,
            "超速报警".to_string(),
        );
        assert!(result.is_ok());

        let msg = result.expect("convert_alarm should succeed");
        assert_eq!(msg.msg_type, MessageType::Notification);
        assert_eq!(msg.priority, MessagePriority::High);
    }

    #[test]
    fn test_parse_websocket_command() {
        let params = serde_json::json!({
            "channel_id": 1,
            "save_flag": 1,
            "quality": 2,
            "resolution": 1,
            "brightness": 200,
            "contrast": 50,
            "saturation": 64,
            "chroma": 128,
        });

        let result = UnifiedToJT808Converter::parse_websocket_command("take_photo", &params);
        assert!(result.is_ok());

        let (msg_id, data) = result.expect("parse_websocket_command should succeed");
        assert_eq!(msg_id, 0x8801);
        // JT/T 808 国标 0x8801: 通道ID(1) + 命令字(2) + 亮度(1) + 对比度(1) + 饱和度(1) + 色度(1) = 7
        assert_eq!(data.len(), 7);
        assert_eq!(data[0], 1); // 通道ID
        // 命令字: bit0 保存(1) | bit1-2 分辨率(1<<1) | bit3-6 质量(2<<3) = 0x0013
        assert_eq!(u16::from_be_bytes([data[1], data[2]]), 0x0013);
        assert_eq!(data[3], 200); // 亮度
        assert_eq!(data[4], 50); // 对比度 (0-127)
        assert_eq!(data[5], 64); // 饱和度
        assert_eq!(data[6], 128); // 色度
    }

    #[test]
    fn test_parse_websocket_video_control_vendor_id() {
        let params = serde_json::json!({
            "channel_id": 2,
            "control_flag": 1,
            "time_interval": 5,
            "save_flag": 1,
        });

        let (msg_id, data) =
            UnifiedToJT808Converter::parse_websocket_command("video_control", &params)
                .expect("video_control should succeed");
        // 国标 0x8802 为"存储多媒体数据检索"，录像控制必须使用厂商自定义 ID
        assert_eq!(msg_id, UnifiedToJT808Converter::RECORD_CONTROL_VENDOR_MSG_ID);
        assert_eq!(msg_id, 0xF802);
        assert_eq!(data, vec![2, 1, 0, 5, 1]);
    }

    #[test]
    fn test_to_0x8802_multimedia_search() {
        // 国标 0x8802 存储多媒体数据检索：多媒体类型(1)+通道ID(1)+事件项编码(1)+开始BCD(6)+结束BCD(6)
        let body = UnifiedToJT808Converter::to_0x8802(
            0,
            1,
            0,
            "2026-08-10 12:00:00",
            "2026-08-10 13:30:00",
        );
        assert_eq!(body.len(), 15);
        assert_eq!(&body[..3], &[0, 1, 0]);
        assert_eq!(&body[3..9], &[0x26, 0x08, 0x10, 0x12, 0x00, 0x00]);
        assert_eq!(&body[9..15], &[0x26, 0x08, 0x10, 0x13, 0x30, 0x00]);
    }
}
