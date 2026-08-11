//! 附加信息/传感器数据解析：0x0200 附加信息项、JT-2011 扩展指令 E7、称重传感器

use super::models::{ParseError, SensorData};
use super::sensor_types::{WeightSensorV2, WeightTextSensor};
use tracing::debug;

/// 温度除数 (1/100 °C)
const TEMP_DIVISOR: f64 = 100.0;

/// 称重传感器V2单条数据大小 (18字节)
const WEIGHT_SENSOR_V2_SIZE: usize = 18;

/// 传感器分隔符 ';' (0x3B)
const SENSOR_SEPARATOR: u8 = 0x3B;

/// 解析附加数据(传感器数据核心)
pub(super) fn parse_additional_data(data: &[u8]) -> Result<SensorData, ParseError> {
    parse_additional_data_with_alarm(data, 0)
}

/// 解析附加数据(传感器数据核心)，含报警标志解析
pub(super) fn parse_additional_data_with_alarm(
    data: &[u8],
    alarm_flag: u32,
) -> Result<SensorData, ParseError> {
    let mut sensor = SensorData::new();
    let mut offset = 0;

    while offset + 2 <= data.len() {
        let item_id = data[offset];
        let item_len = data[offset + 1] as usize;
        offset += 2;

        if offset + item_len > data.len() {
            debug!("Invalid item length for ID 0x{:02X}", item_id);
            break;
        }

        let item_data = &data[offset..offset + item_len];

        match item_id {
            // 里程 (1/10km)
            0x01 if item_len >= 4 => {
                let mileage =
                    u32::from_be_bytes([item_data[0], item_data[1], item_data[2], item_data[3]])
                        as f64
                        / 10.0;
                sensor.mileage = Some(mileage);
                debug!("Mileage: {:.1} km", mileage);
            },

            // 油量 (1/10L)
            0x02 if item_len >= 2 => {
                let fuel = u16::from_be_bytes([item_data[0], item_data[1]]) as f64 / 10.0;
                sensor.fuel = Some(fuel);
                debug!("Fuel: {:.1} L", fuel);
            },

            // 温度
            0x03 if item_len >= 1 => {
                let temp = item_data[0] as i8 as f64;
                sensor.water_temp = Some(temp);
                debug!("Temperature: {:.1}°C", temp);
            },

            // 速度1 (可能是发动机转速相关)
            0x04 if item_len >= 1 => {
                sensor.engine_rpm = Some(item_data[0] as i32);
                debug!("Engine RPM: {}", item_data[0]);
            },

            // IO状态
            0x25 if item_len >= 2 => {
                let io_status = u16::from_be_bytes([item_data[0], item_data[1]]) as u32;
                sensor.io_status = Some(io_status);
                debug!("IO Status: 0x{:04X}", io_status);
            },

            // 模拟量
            0x2E if item_len >= 3 => {
                let analog_id = item_data[0];
                let analog_value = u16::from_be_bytes([item_data[1], item_data[2]]) as f64;
                sensor.analog_inputs.push((analog_id, analog_value));
                debug!("Analog {}: {:.1}", analog_id, analog_value);
            },

            // 载重
            0x31 if item_len >= 2 => {
                let load = u16::from_be_bytes([item_data[0], item_data[1]]) as f64;
                sensor.load_weight = Some(load);
                debug!("Load Weight: {:.1} kg", load);
            },

            // ADAS 报警附加信息（主动安全附件协议 T/JSATL 12）
            0x64 => {
                sensor.adas_alarm = super::adas::parse_adas_alarm(item_data);
            },

            // DMS 驾驶员状态监测报警附加信息
            0x65 => {
                sensor.dms_alarm = super::dms::parse_dms_alarm(item_data);
            },

            // 盲区报警附加信息
            0x67 => {
                sensor.blind_spot_alarm = super::blind_spot::parse_blind_spot_alarm(item_data);
            },

            // 扩展指令 (E7 02) - JT-2011增强版
            0xE7 if item_len >= 2 && item_data[0] == 0x02 => {
                debug!("Parsing JT-2011 extended command E7 02");
                parse_extended_command(item_data, &mut sensor)?;
            },

            // 称重信息扩展(4字节)
            0xE8 if item_len >= 4 => {
                let sensor_positions = u16::from_be_bytes([item_data[0], item_data[1]]);
                let received_sensors = u16::from_be_bytes([item_data[2], item_data[3]]);
                debug!(
                    "Weight extension: positions=0x{:04X}, received=0x{:04X}",
                    sensor_positions, received_sensors
                );
            },

            // 称重传感器数据(0xE9-0xFF)
            0xE9..=0xFF => {
                // 首先尝试解析二进制格式(18字节)
                let binary_sensors = parse_weight_sensors_v2(item_data);
                if !binary_sensors.is_empty() {
                    debug!(
                        "Parsed {} weight sensors (binary format)",
                        binary_sensors.len()
                    );
                    for sensor_v2 in &binary_sensors {
                        sensor
                            .sensors
                            .push((sensor_v2.address, sensor_v2.pressure as f64));
                    }
                } else {
                    // 尝试解析文本格式(Addr=xxx,T=xxx,P=xxx;)
                    let text_sensors = parse_weight_text_sensors(item_data);
                    if !text_sensors.is_empty() {
                        debug!("Parsed {} weight sensors (text format)", text_sensors.len());
                        for text_sensor in &text_sensors {
                            sensor
                                .sensors
                                .push((text_sensor.address as u8, text_sensor.pressure as f64));
                        }
                    } else {
                        debug!(
                            "Unknown weight data item: 0x{:02X} (length: {})",
                            item_id, item_len
                        );
                    }
                }
            },

            _ => {
                debug!(
                    "Unknown additional data item: 0x{:02X} (length: {})",
                    item_id, item_len
                );
            },
        }

        offset += item_len;
    }

    // 解析报警
    sensor.alarms = super::location::parse_alarms(alarm_flag);

    Ok(sensor)
}

/// 解析扩展指令 (E7 02) - JT-2011增强版
pub(super) fn parse_extended_command(
    data: &[u8],
    sensor: &mut SensorData,
) -> Result<(), ParseError> {
    // 跳过扩展指令标识 (02)
    let mut offset = 1;

    if offset + 2 > data.len() {
        return Err(ParseError::InvalidLength);
    }

    // 传感器长度
    let sensor_length = u16::from_be_bytes([data[offset], data[offset + 1]]) as usize;
    offset += 2;

    debug!(
        "Sensor length: {}, data[offset-2]: 0x{:02X}, data[offset-1]: 0x{:02X}",
        sensor_length,
        data[offset - 2],
        data[offset - 1]
    );

    debug!("Extended command sensor length: {}", sensor_length);

    // 解析传感器数据
    // 传感器长度是从传感器长度字段之后开始计算的
    let sensor_end = offset + sensor_length;
    while offset + WEIGHT_SENSOR_V2_SIZE <= sensor_end {
        // 传感器序号
        let sensor_id = data[offset];
        offset += 1;

        // 传感器压力值 (3字节)
        let pressure = if offset + 3 <= sensor_end {
            u32::from_be_bytes([0, data[offset], data[offset + 1], data[offset + 2]])
        } else {
            0
        };
        offset += 3;

        // 传感器温度 (3字节)
        let temperature = if offset + 3 <= sensor_end {
            u32::from_be_bytes([0, data[offset], data[offset + 1], data[offset + 2]])
        } else {
            0
        };
        offset += 3;

        // G-sensor X-Axis (2字节)
        let accel_x = if offset + 2 <= sensor_end {
            i16::from_be_bytes([data[offset], data[offset + 1]])
        } else {
            0
        };
        offset += 2;

        // G-sensor Y-Axis (2字节)
        let accel_y = if offset + 2 <= sensor_end {
            i16::from_be_bytes([data[offset], data[offset + 1]])
        } else {
            0
        };
        offset += 2;

        // G-sensor Z-Axis (2字节)
        let accel_z = if offset + 2 <= sensor_end {
            i16::from_be_bytes([data[offset], data[offset + 1]])
        } else {
            0
        };
        offset += 2;

        // Horizontal Angle (2字节)
        let tilt_horizontal = if offset + 2 <= sensor_end {
            u16::from_be_bytes([data[offset], data[offset + 1]])
        } else {
            0
        };
        offset += 2;

        // Vertical Angle (2字节)
        let tilt_vertical = if offset + 2 <= sensor_end {
            u16::from_be_bytes([data[offset], data[offset + 1]])
        } else {
            0
        };
        offset += 2;

        // 传感器分割标识 (1字节: 3B)
        if offset < sensor_end && data[offset] == SENSOR_SEPARATOR {
            offset += 1;
        }

        // 存储传感器数据,使用压力值作为主要数值
        sensor.sensors.push((sensor_id, pressure as f64));

        // 转换温度为摄氏度
        let temp_c = temperature as f64 / TEMP_DIVISOR;
        // 转换倾斜角为度
        let tilt_h = tilt_horizontal as f64 / 100.0;
        let tilt_v = tilt_vertical as f64 / 100.0;

        debug!(
            "Sensor {}: pressure={}, temp={:.2}°C, accel=({},{},{})mg, tilt=({:.2}°, {:.2}°)",
            sensor_id, pressure, temp_c, accel_x, accel_y, accel_z, tilt_h, tilt_v
        );
    }

    // 确保offset不超过sensor_end
    if offset > sensor_end {
        offset = sensor_end;
    }

    // 传感器检验码 (2字节)
    if offset + 2 <= data.len() {
        let checksum = u16::from_be_bytes([data[offset], data[offset + 1]]);
        offset += 2;
        debug!("Sensor checksum: 0x{:04X}", checksum);
    }

    // 解析总重数据
    // 总重 (单位:1kg) - F9 04 00 00 10 CE
    // F9 = 总重标识, 04 = 长度(4字节), 00 00 10 CE = 总重数值
    if offset + 6 <= data.len() && data[offset] == 0xF9 {
        let weight_len = data[offset + 1] as usize;
        offset += 2;
        if offset + weight_len <= data.len() {
            let total_weight_kg = match weight_len {
                1 => data[offset] as f64,
                2 => u16::from_be_bytes([data[offset], data[offset + 1]]) as f64,
                4 => u32::from_be_bytes([
                    data[offset],
                    data[offset + 1],
                    data[offset + 2],
                    data[offset + 3],
                ]) as f64,
                _ => 0.0,
            };
            sensor.total_weight_kg = Some(total_weight_kg);
            debug!("Total weight (1kg): {:.1} kg", total_weight_kg);
            offset += weight_len;
        }
    }

    // 总重 (单位:0.1kg) - 55 08 00 00 00 00 00 00 A8 0C
    // 55 = 总重标识, 08 = 长度(8字节), 00 00 00 00 00 00 A8 0C = 总重数值
    // 08表示后面8个字节,直接使用完整的8字节数据
    if offset + 3 <= data.len() && data[offset] == 0x55 {
        let weight_len = data[offset + 1] as usize;
        offset += 2;
        if offset + weight_len <= data.len() {
            let total_weight_01kg = match weight_len {
                1 => data[offset] as f64 / 10.0,
                2 => u16::from_be_bytes([data[offset], data[offset + 1]]) as f64 / 10.0,
                4 => {
                    u32::from_be_bytes([
                        data[offset],
                        data[offset + 1],
                        data[offset + 2],
                        data[offset + 3],
                    ]) as f64
                        / 10.0
                },
                8 => {
                    u64::from_be_bytes([
                        data[offset],
                        data[offset + 1],
                        data[offset + 2],
                        data[offset + 3],
                        data[offset + 4],
                        data[offset + 5],
                        data[offset + 6],
                        data[offset + 7],
                    ]) as f64
                        / 10.0
                },
                _ => 0.0,
            };
            sensor.total_weight_01kg = Some(total_weight_01kg);
            debug!("Total weight (0.1kg): {:.1} kg", total_weight_01kg);
        }
    }

    Ok(())
}

/// 解析称重传感器文本数据
/// 格式: Addr=3755,T=1926,P=64390;Addr=3575,T=1411,P=59355;...
fn parse_weight_text_sensors(data: &[u8]) -> Vec<WeightTextSensor> {
    let mut sensors = Vec::new();

    // 将字节数据转换为字符串
    let text = match String::from_utf8(data.to_vec()) {
        Ok(s) => s,
        Err(_) => return sensors,
    };

    // 按分号分隔多个传感器
    for sensor_str in text.split(';') {
        let sensor_str = sensor_str.trim();
        if sensor_str.is_empty() {
            continue;
        }

        // 解析 Addr=xxx,T=xxx,P=xxx
        let mut address: Option<u16> = None;
        let mut temperature: Option<u16> = None;
        let mut pressure: Option<u32> = None;

        for part in sensor_str.split(',') {
            let part = part.trim();
            if let Some(val) = part.strip_prefix("Addr=") {
                address = val.parse().ok();
            } else if let Some(val) = part.strip_prefix("T=") {
                temperature = val.parse().ok();
            } else if let Some(val) = part.strip_prefix("P=") {
                pressure = val.parse().ok();
            }
        }

        if let (Some(addr), Some(temp), Some(press)) = (address, temperature, pressure) {
            sensors.push(WeightTextSensor {
                address: addr,
                temperature: temp,
                pressure: press,
            });
        }
    }

    sensors
}

/// 解析称重传感器数据V2(18字节格式)
///
/// 数据格式(18字节):
/// - 字节0: 传感器序号
/// - 字节1-3: 压力原始值 (3字节大端)
/// - 字节4-6: 温度值 (3字节大端,单位0.01℃)
/// - 字节7-8: X轴加速度 (mg)
/// - 字节9-10: Y轴加速度 (mg)
/// - 字节11-12: Z轴加速度 (mg)
/// - 字节13-14: 水平倾斜角 (0.01度)
/// - 字节15-16: 垂直倾斜角 (0.01度)
/// - 字节17: 分隔符 ';' (0x3B)
fn parse_weight_sensors_v2(data: &[u8]) -> Vec<WeightSensorV2> {
    let mut sensors = Vec::new();
    let mut i = 0;

    while i + WEIGHT_SENSOR_V2_SIZE <= data.len() {
        // 检查是否是传感器数据(以地址02-07开头)
        let address = data[i];
        if !(2..=7).contains(&address) {
            i += 1;
            continue;
        }

        // 解析传感器数据(18字节)
        let pressure =
            ((data[i + 1] as u32) << 16) | ((data[i + 2] as u32) << 8) | (data[i + 3] as u32);
        let temperature =
            ((data[i + 4] as u32) << 16) | ((data[i + 5] as u32) << 8) | (data[i + 6] as u32);
        let accel_x = u16::from_be_bytes([data[i + 7], data[i + 8]]);
        let accel_y = u16::from_be_bytes([data[i + 9], data[i + 10]]);
        let accel_z = u16::from_be_bytes([data[i + 11], data[i + 12]]);
        let tilt_horizontal = u16::from_be_bytes([data[i + 13], data[i + 14]]);
        let tilt_vertical = u16::from_be_bytes([data[i + 15], data[i + 16]]);

        sensors.push(WeightSensorV2 {
            address,
            pressure,
            temperature,
            accel_x,
            accel_y,
            accel_z,
            tilt_horizontal,
            tilt_vertical,
        });

        i += WEIGHT_SENSOR_V2_SIZE;
    }

    sensors
}
