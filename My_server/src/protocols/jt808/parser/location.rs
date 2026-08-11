//! 位置相关消息解析：0x0200 / 0x0201 / 0x0704 / 0x1201
//! 包含坐标字节序智能检测、DMS 回退、厂商偏移检测、报警标志解析

use super::frame::{
    BATCH_ITEM_LEN_MAX, BATCH_ITEM_LEN_MIN, MIN_BODY_0X0200, MIN_BODY_0X0704, MIN_BODY_0X1201,
};
use super::models::{AlarmType, GpsStatus, LocationReport, ParseError, SensorData};
use super::version::Jt808Version;
use chrono::{DateTime, Utc};
use tracing::{debug, info, trace, warn};

// ==================== 坐标常量 ====================

/// 坐标除数 (1/1,000,000 度)
pub(super) const COORD_DIVISOR: f64 = 1_000_000.0;

/// DMS 格式坐标除数（整数版，用于度分秒解析）
pub(super) const DMS_DIVISOR: u64 = 1_000_000;
pub(super) const DMS_MINUTE_DIVISOR: u64 = 10_000;

/// 速度除数 (1/10 km/h)
pub(super) const SPEED_DIVISOR: f64 = 10.0;

/// 中国地理边界近似范围
pub(super) const CHINA_LAT_MIN: f64 = 18.0;
pub(super) const CHINA_LAT_MAX: f64 = 54.0;
pub(super) const CHINA_LNG_MIN: f64 = 73.0;
pub(super) const CHINA_LNG_MAX: f64 = 136.0;

/// 全局坐标有效范围
pub(super) const GLOBAL_LAT_MIN: f64 = -90.0;
pub(super) const GLOBAL_LAT_MAX: f64 = 90.0;
pub(super) const GLOBAL_LNG_MIN: f64 = -180.0;
pub(super) const GLOBAL_LNG_MAX: f64 = 180.0;

/// GPS 状态位掩码
pub(super) const GPS_STATUS_VALID_BIT: u32 = 0x00000002;
pub(super) const GPS_STATUS_INVALID_BIT: u32 = 0x00000001;
pub(super) const SATELLITE_COUNT_SHIFT: u32 = 16;
pub(super) const SATELLITE_COUNT_MASK: u32 = 0xFF;

/// 解析0x0200位置信息汇报(核心方法)
/// 智能检测经纬度字节序（兼容部分使用小端的中国GPS终端）
/// 先按大端解析，如果结果不合理则尝试小端和偏移量诊断
pub(super) fn detect_lat_lng(body: &[u8], lat_offset: usize, lng_offset: usize) -> (f64, f64) {
    // 打印原始坐标字节用于调试
    if lat_offset + 8 <= body.len() {
        debug!(
            "[JT808] Raw coordinate bytes at offset {}: {:02x?}",
            lat_offset,
            &body[lat_offset..lat_offset + 8]
        );
    }

    // 大端解析
    let lat_raw = i32::from_be_bytes([
        body[lat_offset],
        body[lat_offset + 1],
        body[lat_offset + 2],
        body[lat_offset + 3],
    ]);
    let lng_raw = i32::from_be_bytes([
        body[lng_offset],
        body[lng_offset + 1],
        body[lng_offset + 2],
        body[lng_offset + 3],
    ]);
    let lat_be = lat_raw as f64 / COORD_DIVISOR;
    let lng_be = lng_raw as f64 / COORD_DIVISOR;

    // 中国地理边界近似范围
    fn is_valid_china(lat: f64, lng: f64) -> bool {
        (CHINA_LAT_MIN..=CHINA_LAT_MAX).contains(&lat)
            && (CHINA_LNG_MIN..=CHINA_LNG_MAX).contains(&lng)
    }

    fn is_valid_global(lat: f64, lng: f64) -> bool {
        (GLOBAL_LAT_MIN..=GLOBAL_LAT_MAX).contains(&lat)
            && (GLOBAL_LNG_MIN..=GLOBAL_LNG_MAX).contains(&lng)
            && lat != 0.0
            && lng != 0.0
    }

    if is_valid_china(lat_be, lng_be) {
        debug!(
            "[JT808] Coordinate parsed via big-endian (standard): lat={:.6}, lng={:.6}",
            lat_be, lng_be
        );
        return (lat_be, lng_be);
    }

    // 小端解析
    let lat_le = i32::from_le_bytes([
        body[lat_offset],
        body[lat_offset + 1],
        body[lat_offset + 2],
        body[lat_offset + 3],
    ]) as f64
        / COORD_DIVISOR;
    let lng_le = i32::from_le_bytes([
        body[lng_offset],
        body[lng_offset + 1],
        body[lng_offset + 2],
        body[lng_offset + 3],
    ]) as f64
        / COORD_DIVISOR;

    if is_valid_china(lat_le, lng_le) {
        warn!(
            "[JT808] ⚠️ 非标准终端：坐标使用小端序(标准JT808规定大端序) lat={:.6}, lng={:.6}",
            lat_le, lng_le
        );
        debug!(
            "[JT808] Coordinate parsed via little-endian (non-standard): lat={:.6}, lng={:.6}",
            lat_le, lng_le
        );
        return (lat_le, lng_le);
    }

    // 如果大端为0但小端非零且在合理范围，录取小端
    if lat_be == 0.0 && lng_be == 0.0 && is_valid_global(lat_le, lng_le) {
        warn!(
            "[JT808] ⚠️ 非标准终端：大端坐标为0，回退小端序 lat={:.6}, lng={:.6}",
            lat_le, lng_le
        );
        debug!("[JT808] Coordinate parsed via little-endian fallback (big-endian was zero): lat={:.6}, lng={:.6}", lat_le, lng_le);
        return (lat_le, lng_le);
    }

    // Phase 4 修复：DMS（度分秒）格式检测
    // 某些厂商终端以 DDMM.mmmm 格式发送坐标，而非标准十进制度。
    // 例如 raw=114302800 → 114°30.2800' → 114.504666°
    // 检测条件：decimal_degree 超出合理范围但 dms 值在范围中
    // 边界修复：分钟必须 <60，秒分数必须 <1.0，且度数不超过经纬度上限
    let try_dms = |raw: i32, is_lat: bool| -> Option<f64> {
        let abs = raw.unsigned_abs() as u64;
        let deg = (abs / DMS_DIVISOR) as u32;
        let min = ((abs % DMS_DIVISOR) / DMS_MINUTE_DIVISOR) as u32;
        let sec_frac = ((abs % DMS_MINUTE_DIVISOR) as f64) / DMS_MINUTE_DIVISOR as f64;

        // DMS 边界校验：分钟、秒分数必须合法，否则是误判
        if min >= 60 || sec_frac >= 1.0 {
            return None;
        }

        let deg_max = if is_lat { 90 } else { 180 };
        if deg > deg_max {
            return None;
        }

        let decimal = deg as f64 + (min as f64 + sec_frac) / 60.0;
        if decimal > deg_max as f64 {
            return None;
        }

        let signed = if raw < 0 { -decimal } else { decimal };
        let valid = if is_lat {
            (-90.0..=90.0).contains(&signed) && signed != 0.0
        } else {
            (-180.0..=180.0).contains(&signed) && signed != 0.0
        };
        if valid {
            Some(signed)
        } else {
            None
        }
    };

    if let (Some(lat_dms), Some(lng_dms)) = (try_dms(lat_raw, true), try_dms(lng_raw, false)) {
        if is_valid_global(lat_dms, lng_dms) || is_valid_china(lat_dms, lng_dms) {
            warn!(
                "[JT808] ⚠️ DMS format detected: raw_lat={}, raw_lng={} → lat={:.6}, lng={:.6}",
                lat_raw, lng_raw, lat_dms, lng_dms
            );
            // Phase 4: 最终 clamp 保护（地图 API 安全）
            return (lat_dms.clamp(-90.0, 90.0), lng_dms.clamp(-180.0, 180.0));
        }
    }

    // 如果一个坐标有效而另一个无效，尝试偏移量诊断
    // 这是常见的设备实现问题：消息体中多了一个字节
    if is_valid_global(lat_be, lng_be) {
        return (lat_be, lng_be);
    }

    // 多偏移量诊断：某些终端在消息体前多加了字段
    warn!(
            "[JT808] Coordinates out of China range: lat_be={:.6}, lng_be={:.6}, lat_le={:.6}, lng_le={:.6} — attempting offset diagnosis",
            lat_be, lng_be, lat_le, lng_le
        );

    // 尝试多种偏移量：+1, -1, +2, -2, +4, +6, +8
    let offsets_to_try = [1usize, 2, 4, 6, 8];
    for diag_off in offsets_to_try.iter() {
        // 正偏移：坐标数据可能在后面
        if lat_offset + diag_off + 8 <= body.len() {
            let lat_d = i32::from_be_bytes([
                body[lat_offset + diag_off],
                body[lat_offset + diag_off + 1],
                body[lat_offset + diag_off + 2],
                body[lat_offset + diag_off + 3],
            ]) as f64
                / COORD_DIVISOR;
            let lng_d = i32::from_be_bytes([
                body[lng_offset + diag_off],
                body[lng_offset + diag_off + 1],
                body[lng_offset + diag_off + 2],
                body[lng_offset + diag_off + 3],
            ]) as f64
                / COORD_DIVISOR;
            if is_valid_china(lat_d, lng_d) {
                warn!(
                        "[JT808] ⚠️ Offset diagnosis: +{} bytes yields valid China coords lat={:.6}, lng={:.6} — terminal may use vendor-private format",
                        diag_off, lat_d, lng_d
                    );
                return (lat_d, lng_d);
            }
        }
    }

    // 尝试小端偏移量诊断
    for diag_off in offsets_to_try.iter() {
        if lat_offset + diag_off + 8 <= body.len() {
            let lat_d = i32::from_le_bytes([
                body[lat_offset + diag_off],
                body[lat_offset + diag_off + 1],
                body[lat_offset + diag_off + 2],
                body[lat_offset + diag_off + 3],
            ]) as f64
                / COORD_DIVISOR;
            let lng_d = i32::from_le_bytes([
                body[lng_offset + diag_off],
                body[lng_offset + diag_off + 1],
                body[lng_offset + diag_off + 2],
                body[lng_offset + diag_off + 3],
            ]) as f64
                / COORD_DIVISOR;
            if is_valid_china(lat_d, lng_d) {
                warn!(
                        "[JT808] ⚠️ Offset diagnosis (LE): +{} bytes yields valid China coords lat={:.6}, lng={:.6}",
                        diag_off, lat_d, lng_d
                    );
                return (lat_d, lng_d);
            }
        }
    }

    // 最后尝试：如果大端解析出的纬度在合理范围但经度不合理，检查经度是否可能在其他位置
    // 这是针对部分设备经度数据偏移的情况
    if (CHINA_LAT_MIN..=CHINA_LAT_MAX).contains(&lat_be) && !is_valid_global(lat_be, lng_be) {
        // 尝试用纬度后面的8个字节作为经度
        if lat_offset + 12 <= body.len() {
            let alt_lng = i32::from_be_bytes([
                body[lat_offset + 8],
                body[lat_offset + 9],
                body[lat_offset + 10],
                body[lat_offset + 11],
            ]) as f64
                / COORD_DIVISOR;
            if is_valid_china(lat_be, alt_lng) {
                warn!(
                        "[JT808] ⚠️ Latitude OK but longitude invalid, found valid longitude at offset+8: lat={:.6}, lng={:.6}",
                        lat_be, alt_lng
                    );
                return (lat_be, alt_lng);
            }
        }
    }

    warn!(
            "[JT808] ⚠️ All coordinate parsing attempts failed, returning NaN. raw_lat={}, raw_lng={}, body[{},{}]={:02x?}",
            lat_raw, lng_raw, lat_offset, lng_offset,
            &body[..body.len().min(16)]
        );
    (f64::NAN, f64::NAN)
}

pub(super) fn parse_0x0200(body: &[u8]) -> Result<LocationReport, ParseError> {
    debug!(
        "Parsing 0x0200 location report, body length: {}",
        body.len()
    );

    // 最小长度: 报警(4) + 状态(4) + 纬度(4) + 经度(4) + 高程(2) + 速度(2) + 方向(2) + 时间(6) = 28
    debug!(
        "[JT808] Checking 0x0200 body length: {} vs MIN_BODY_0X0200 {}",
        body.len(),
        MIN_BODY_0X0200
    );
    if body.len() < MIN_BODY_0X0200 {
        warn!(
            "[JT808] 0x0200 body too short: {} < {}",
            body.len(),
            MIN_BODY_0X0200
        );
        return Err(ParseError::InvalidLength);
    }

    // [P0修复] 检测厂商私有格式：部分终端在消息体开头添加1字节自定义字段
    // 导致坐标和时间解析偏移。通过坐标有效性检测并自动修正。
    let body_offset = detect_vendor_offset(body);
    if body_offset > 0 {
        warn!(
                "[JT808] ⚠️ Vendor-private format detected: skipping {} byte(s) at body start (body_len={})",
                body_offset, body.len()
            );
    }

    let mut offset = body_offset;

    // 报警标志 (4字节)
    let alarm_flag = u32::from_be_bytes([
        body[offset],
        body[offset + 1],
        body[offset + 2],
        body[offset + 3],
    ]);
    offset += 4;

    // 状态 (4字节)
    let status = u32::from_be_bytes([
        body[offset],
        body[offset + 1],
        body[offset + 2],
        body[offset + 3],
    ]);
    offset += 4;

    // 纬度/经度 (各4字节, 1/1000000度) — 智能检测字节序
    let (latitude, longitude) = detect_lat_lng(body, offset, offset + 4);
    offset += 8;

    // 高程 (2字节, 米)
    let altitude = if offset + 2 <= body.len() {
        u16::from_be_bytes([body[offset], body[offset + 1]]) as f64
    } else {
        warn!("[JT808] 0x0200 altitude data missing, using 0");
        0.0
    };
    offset += 2;

    // 速度 (2字节, 1/10km/h)
    let speed = if offset + 2 <= body.len() {
        u16::from_be_bytes([body[offset], body[offset + 1]]) as f64 / 10.0
    } else {
        warn!("[JT808] 0x0200 speed data missing, using 0");
        0.0
    };
    offset += 2;

    // 方向 (2字节, 0-360度)
    let direction = if offset + 2 <= body.len() {
        u16::from_be_bytes([body[offset], body[offset + 1]]) as f64
    } else {
        warn!("[JT808] 0x0200 direction data missing, using 0");
        0.0
    };
    offset += 2;

    // 时间 (BCD码 6字节) — 容错处理：解析失败尝试偏移修正
    let timestamp = if offset + 6 <= body.len() {
        let time_bytes = &body[offset..offset + 6];
        let time_str = bcd_to_string(time_bytes);
        match super::version::parse_bcd_time(&time_str) {
            Ok(ts) => ts,
            Err(e) => {
                warn!("[JT808] 0x0200 BCD time parse failed: {}, trying offset correction. Raw time bytes: {:02x?}", 
                          e, time_bytes);
                // 尝试偏移1字节解析时间（与坐标偏移修正保持一致）
                if body_offset > 0 && offset + 7 <= body.len() {
                    let corrected_time_bytes = &body[offset + 1..offset + 7];
                    let corrected_time_str = bcd_to_string(corrected_time_bytes);
                    if let Ok(ts) = super::version::parse_bcd_time(&corrected_time_str) {
                        info!(
                            "[JT808] ⚠️ Time recovered via +1 byte offset: '{}'",
                            corrected_time_str
                        );
                        offset += 1; // 修正offset以便后续附加数据解析
                        ts
                    } else {
                        warn!(
                            "[JT808] 0x0200 time offset correction also failed, using current time"
                        );
                        chrono::Utc::now()
                    }
                } else {
                    chrono::Utc::now()
                }
            },
        }
    } else {
        warn!("[JT808] 0x0200 time data missing, using current time");
        chrono::Utc::now()
    };
    offset += 6;

    debug!(
        "GPS: lat={:.6}, lon={:.6}, speed={:.1}, timestamp={}",
        latitude, longitude, speed, timestamp
    );

    // 解析附加数据(传感器数据) — 容错处理
    let sensor_data = if offset < body.len() {
        match super::additional::parse_additional_data_with_alarm(&body[offset..], alarm_flag) {
            Ok(sd) => sd,
            Err(e) => {
                warn!(
                    "[JT808] 0x0200 additional data parse failed: {}, skipping",
                    e
                );
                SensorData::default()
            },
        }
    } else {
        SensorData::default()
    };

    debug!(
        "Parsed {} sensor data items",
        sensor_data.analog_inputs.len()
    );

    Ok(LocationReport {
        alarm_flag,
        status,
        latitude,
        longitude,
        altitude,
        speed,
        direction,
        timestamp,
        sensor_data,
    })
}

/// 检测0x0200消息体是否存在厂商私有前缀字段
/// 返回需要跳过的字节数（0或1）
///
/// 部分终端在标准0x0200消息体前添加1字节自定义字段（如协议版本号），
/// 导致后续坐标和时间字段偏移1字节，解析出无效值。
/// 通过检测标准解析的坐标是否超出中国范围，并验证偏移+1后的坐标是否有效来判断。
pub(super) fn detect_vendor_offset(body: &[u8]) -> usize {
    if body.len() < 29 {
        return 0;
    }

    // 标准解析（offset=0）
    let lat_std = i32::from_be_bytes([body[8], body[9], body[10], body[11]]) as f64 / COORD_DIVISOR;
    let lng_std =
        i32::from_be_bytes([body[12], body[13], body[14], body[15]]) as f64 / COORD_DIVISOR;

    let std_valid = (CHINA_LAT_MIN..=CHINA_LAT_MAX).contains(&lat_std)
        && (CHINA_LNG_MIN..=CHINA_LNG_MAX).contains(&lng_std);
    debug!(
        "[JT808] Vendor offset detection: std_coords=({:.6},{:.6}), valid_china={}",
        lat_std, lng_std, std_valid
    );

    if std_valid {
        return 0;
    }

    // 尝试偏移+1
    let lat_off =
        i32::from_be_bytes([body[9], body[10], body[11], body[12]]) as f64 / COORD_DIVISOR;
    let lng_off =
        i32::from_be_bytes([body[13], body[14], body[15], body[16]]) as f64 / COORD_DIVISOR;

    let off_valid = (CHINA_LAT_MIN..=CHINA_LAT_MAX).contains(&lat_off)
        && (CHINA_LNG_MIN..=CHINA_LNG_MAX).contains(&lng_off);

    if off_valid {
        info!(
                "[JT808] Vendor offset detected: std_coords=({:.6},{:.6}) invalid, offset+1=({:.6},{:.6}) valid",
                lat_std, lng_std, lat_off, lng_off
            );
        return 1;
    }

    0
}

/// 解析0x0201位置数据批量上报
pub(super) fn parse_0x0201(body: &[u8]) -> Result<LocationReport, ParseError> {
    debug!("Parsing 0x0201 batch location report");

    // 简化实现:只取第一个位置数据
    if body.len() < 28 {
        return Err(ParseError::InvalidLength);
    }

    // 前几个字节与0x0200格式相同
    parse_0x0200(body)
}

/// 解析0x0704定位数据批量上报 - 返回单个（向后兼容，默认V2011格式）
pub(super) fn parse_0x0704(body: &[u8]) -> Result<LocationReport, ParseError> {
    parse_0x0704_with_version(body, Jt808Version::V2011)
}

/// 解析0x0704定位数据批量上报 - 版本感知，返回单个
pub(super) fn parse_0x0704_with_version(
    body: &[u8],
    version: Jt808Version,
) -> Result<LocationReport, ParseError> {
    match parse_0x0704_batch_with_version(body, version) {
        Ok(mut reports) => {
            if reports.is_empty() {
                Err(ParseError::InvalidLength)
            } else {
                Ok(reports.remove(0))
            }
        },
        Err(e) => Err(e),
    }
}

/// 解析0x0704定位数据批量上报 - 返回所有位置（向后兼容，默认V2011格式）
pub(super) fn parse_0x0704_batch(body: &[u8]) -> Result<Vec<LocationReport>, ParseError> {
    parse_0x0704_batch_with_version(body, Jt808Version::V2011)
}

/// 解析0x0704定位数据批量上报 - 版本感知，返回所有位置
pub(super) fn parse_0x0704_batch_with_version(
    body: &[u8],
    version: Jt808Version,
) -> Result<Vec<LocationReport>, ParseError> {
    debug!(
        "Parsing 0x0704 batch location report (version={:?})",
        version
    );

    if body.len() < MIN_BODY_0X0704 {
        return Err(ParseError::InvalidLength);
    }

    let item_count = u16::from_be_bytes([body[0], body[1]]) as usize;
    let location_type = body[2];

    trace!(
        "[0x0704-TRACE] batch report: item_count={}, location_type=0x{:02X} ({}, body_len={})",
        item_count,
        location_type,
        if location_type == 0 {
            "连续上报"
        } else if location_type == 1 {
            "最后位置"
        } else {
            "未知"
        },
        body.len()
    );

    let mut offset = 3;
    let mut reports: Vec<LocationReport> = Vec::with_capacity(item_count);
    let mut skipped = 0usize;

    for i in 0..item_count {
        // 长度前缀检测逻辑：
        // - V2019: 标准要求每个数据项前有2字节长度前缀
        // - V2011/V2013: 不应该有长度前缀
        // 但实际终端可能不严格遵循标准，因此增加容错检测
        let (item_data, has_length_prefix) = if offset + 2 > body.len() {
            warn!(
                "[0x0704-TRACE] item {} truncated (offset={}, body_len={}), stopping",
                i,
                offset,
                body.len()
            );
            break;
        } else {
            // V2019: 必须有2字节长度前缀
            if version == Jt808Version::V2019 {
                let item_len = u16::from_be_bytes([body[offset], body[offset + 1]]) as usize;
                debug!("[JT808-PARSER] 0x0704 V2019 item {} checking length prefix: {} bytes (range: {}-{})", i, item_len, BATCH_ITEM_LEN_MIN, BATCH_ITEM_LEN_MAX);
                if item_len >= BATCH_ITEM_LEN_MIN
                    && item_len <= BATCH_ITEM_LEN_MAX
                    && offset + 2 + item_len <= body.len()
                {
                    debug!(
                        "[JT808-PARSER] 0x0704 V2019 item {} has length prefix: {} bytes",
                        i, item_len
                    );
                    offset += 2;
                    (&body[offset..offset + item_len], true)
                } else {
                    warn!("[JT808-PARSER] 0x0704 V2019 item {} invalid length prefix: raw=[{:02x}, {:02x}], item_len={}, offset={}",
                            i, body[offset], body[offset+1], item_len, offset);
                    // 容错：尝试无长度前缀解析
                    (&body[offset..], false)
                }
            } else {
                // V2011/V2013: 不应该有长度前缀，但容错检测
                let candidate_prefix =
                    u16::from_be_bytes([body[offset], body[offset + 1]]) as usize;
                let has_prefix = (BATCH_ITEM_LEN_MIN..=BATCH_ITEM_LEN_MAX)
                    .contains(&candidate_prefix)
                    && offset + 2 + candidate_prefix <= body.len();

                if has_prefix {
                    debug!("[JT808-PARSER] 0x0704 V2011/V2013 item {} detected length prefix (non-standard): {} bytes", i, candidate_prefix);
                    offset += 2;
                    (&body[offset..offset + candidate_prefix], true)
                } else {
                    (&body[offset..], false)
                }
            }
        };

        match parse_single_location_item(item_data) {
            Ok((report, consumed)) => {
                trace!(
                        "[0x0704-TRACE] item {} ✅ parsed: lat={:.6} lon={:.6} speed={:.1} consumed={} offset={}->{}",
                        i, report.latitude, report.longitude, report.speed, consumed, offset, offset + consumed
                    );
                reports.push(report);
                offset += consumed;
            },
            Err(e) => {
                warn!("[0x0704-TRACE] item {} ❌ parse error: {:?} (item_data_len={}, offset={}), skipping", i, e, item_data.len(), offset);
                skipped += 1;
                // 尝试跳过该项继续解析，而不是丢弃整个批次
                // 在有长度前缀的情况下可以精确跳过；无前缀时尝试按最小长度28跳过
                if version == Jt808Version::V2019 || has_length_prefix {
                    // 有长度前缀：已经跳过了 prefix + item_len
                    offset += item_data.len();
                } else {
                    // 无长度前缀：尝试按最小位置项长度28字节跳过
                    offset += 28;
                }
            },
        }
    }

    if reports.is_empty() {
        return Err(ParseError::InvalidLength);
    }

    if skipped > 0 {
        warn!(
            "[0x0704-TRACE] batch done: parsed={}, skipped={}, total_expected={}",
            reports.len(),
            skipped,
            item_count
        );
    } else {
        trace!(
            "[0x0704-TRACE] batch done: parsed={}, skipped=0, total_expected={}",
            reports.len(),
            item_count
        );
    }
    info!(
        "0x0704 parsed {} location items (skipped {})",
        reports.len(),
        skipped
    );
    Ok(reports)
}

fn parse_single_location_item(data: &[u8]) -> Result<(LocationReport, usize), ParseError> {
    if data.len() < 28 {
        return Err(ParseError::InvalidLength);
    }

    debug!(
        "[JT808-PARSER] 0x0704 item_data first 30 bytes: {:02x?}",
        &data[..data.len().min(30)]
    );

    let mut offset = 0;

    let alarm_flag = u32::from_be_bytes([
        data[offset],
        data[offset + 1],
        data[offset + 2],
        data[offset + 3],
    ]);
    offset += 4;

    let status = u32::from_be_bytes([
        data[offset],
        data[offset + 1],
        data[offset + 2],
        data[offset + 3],
    ]);
    offset += 4;

    let (latitude, longitude) = detect_lat_lng(data, offset, offset + 4);
    debug!("[JT808-PARSER] 0x0704 item raw lat/lng bytes: lat=[{:02x}, {:02x}, {:02x}, {:02x}], lng=[{:02x}, {:02x}, {:02x}, {:02x}]",
            data[offset], data[offset+1], data[offset+2], data[offset+3],
            data[offset+4], data[offset+5], data[offset+6], data[offset+7]);
    offset += 8;

    let altitude = u16::from_be_bytes([data[offset], data[offset + 1]]) as f64;
    offset += 2;

    let speed = u16::from_be_bytes([data[offset], data[offset + 1]]) as f64 / SPEED_DIVISOR;
    offset += 2;

    let direction = u16::from_be_bytes([data[offset], data[offset + 1]]) as f64;
    offset += 2;

    let time_bytes = &data[offset..offset + 6];
    let time_str = bcd_to_string(time_bytes);
    offset += 6;

    debug!(
        "[JT808-PARSER] 0x0704 item time bytes: {:02x?}, bcd_str='{}'",
        time_bytes, time_str
    );

    let timestamp = match super::version::parse_bcd_time(&time_str) {
        Ok(ts) => ts,
        Err(e) => {
            warn!("[JT808-PARSER] 0x0704 item time parse failed: '{}' -> {:?}, trying alternative formats", time_str, e);
            // 尝试其他BCD时间排列格式
            if let Ok(ts) = try_alternative_bcd_time(time_bytes) {
                ts
            } else {
                warn!("[JT808-PARSER] 0x0704 item all time formats failed, using Utc::now()");
                chrono::Utc::now()
            }
        },
    };

    let sensor_data =
        super::additional::parse_additional_data_with_alarm(&data[offset..], alarm_flag)?;

    while offset + 2 <= data.len() {
        let item_len = data[offset + 1] as usize;
        if offset + 2 + item_len > data.len() {
            break;
        }
        offset += 2 + item_len;
    }

    Ok((
        LocationReport {
            alarm_flag,
            status,
            latitude,
            longitude,
            altitude,
            speed,
            direction,
            timestamp,
            sensor_data,
        },
        offset,
    ))
}

/// 尝试备选BCD时间格式解析
fn try_alternative_bcd_time(bytes: &[u8]) -> Result<DateTime<Utc>, &'static str> {
    use super::version::parse_bcd_time;

    // 格式1: YYMMDDHHmmSS (标准)
    if bytes.len() >= 6 {
        let s = bcd_to_string(&bytes[..6]);
        if let Ok(ts) = parse_bcd_time(&s) {
            return Ok(ts);
        }
        // 格式2: 跳过第一个无效字节 (可能是方向字段残留，或字节对齐问题)
        if bytes.len() >= 8 {
            let s2 = bcd_to_string(&bytes[1..7]);
            if let Ok(ts) = parse_bcd_time(&s2) {
                debug!(
                    "[JT808-PARSER] 0x0704 time recovered via byte-offset format: '{}'",
                    s2
                );
                return Ok(ts);
            }
        }
        // 格式3: 跳过前2字节 (方向字段完整残留)
        if bytes.len() >= 10 {
            let s3 = bcd_to_string(&bytes[2..8]);
            if let Ok(ts) = parse_bcd_time(&s3) {
                debug!(
                    "[JT808-PARSER] 0x0704 time recovered via 2-byte offset format: '{}'",
                    s3
                );
                return Ok(ts);
            }
        }
    }
    Err("all alternative BCD formats failed")
}

/// 解析0x1201报警附件上传消息
pub(super) fn parse_0x1201(body: &[u8]) -> Result<LocationReport, ParseError> {
    debug!("Parsing 0x1201 alarm upload");

    if body.len() < MIN_BODY_0X1201 {
        return Err(ParseError::InvalidLength);
    }

    let mut offset = 0;

    // 报警ID (4字节)
    let alarm_id = u32::from_be_bytes([
        body[offset],
        body[offset + 1],
        body[offset + 2],
        body[offset + 3],
    ]);
    offset += 4;

    // 报警标志 (4字节)
    let alarm_flag = u32::from_be_bytes([
        body[offset],
        body[offset + 1],
        body[offset + 2],
        body[offset + 3],
    ]);
    offset += 4;

    // 状态 (4字节)
    let status = u32::from_be_bytes([
        body[offset],
        body[offset + 1],
        body[offset + 2],
        body[offset + 3],
    ]);
    offset += 4;

    // 纬度 (4字节)
    let latitude = i32::from_be_bytes([
        body[offset],
        body[offset + 1],
        body[offset + 2],
        body[offset + 3],
    ]) as f64
        / COORD_DIVISOR;
    offset += 4;

    // 经度 (4字节)
    let longitude = i32::from_be_bytes([
        body[offset],
        body[offset + 1],
        body[offset + 2],
        body[offset + 3],
    ]) as f64
        / COORD_DIVISOR;
    offset += 4;

    // 时间 (6字节 BCD)
    let time_str = bcd_to_string(&body[offset..offset + 6]);
    let timestamp =
        super::version::parse_bcd_time(&time_str).map_err(|_| ParseError::InvalidDateTime)?;

    debug!(
        "Alarm {}: lat={:.6}, lon={:.6}, flag=0x{:08X}",
        alarm_id, latitude, longitude, alarm_flag
    );

    Ok(LocationReport {
        alarm_flag,
        status,
        latitude,
        longitude,
        altitude: 0.0,
        speed: 0.0,
        direction: 0.0,
        timestamp,
        sensor_data: SensorData::new(),
    })
}

/// 解析报警标志
///
/// 按照 JT/T 808 标准 0x0200 位置报告中的报警标志位（4字节）解析：
/// - bit0: 紧急报警(SOS)
/// - bit1: 超速报警
/// - bit2: 疲劳驾驶
/// - bit3: 危险预警
/// - bit4: GNSS模块故障
/// - bit5: GNSS天线未接或被剪断
/// - bit6: GNSS天线短路
/// - bit7: 终端主电源欠压
/// - bit8: 终端主电源掉电
/// - bit9: 终端LCD/显示器故障
/// - bit10: 非法位移
pub(super) fn parse_alarms(alarm_flag: u32) -> Vec<AlarmType> {
    let mut alarms = Vec::new();

    if alarm_flag & GPS_STATUS_INVALID_BIT != 0 {
        alarms.push(AlarmType::Emergency); // bit0: 紧急(SOS)
    }
    if alarm_flag & GPS_STATUS_VALID_BIT != 0 {
        alarms.push(AlarmType::Overspeed); // bit1: 超速
    }
    if alarm_flag & 0x00000004 != 0 {
        alarms.push(AlarmType::FatigueDriving); // bit2: 疲劳驾驶
    }
    if alarm_flag & 0x00000008 != 0 {
        alarms.push(AlarmType::DangerWarning); // bit3: 危险预警
    }
    if alarm_flag & 0x00000010 != 0 {
        alarms.push(AlarmType::GnssModuleFault); // bit4: GNSS模块故障
    }
    if alarm_flag & 0x00000020 != 0 {
        alarms.push(AlarmType::GnssAntennaFault); // bit5: GNSS天线未接/剪断
    }
    if alarm_flag & 0x00000040 != 0 {
        alarms.push(AlarmType::GnssAntennaShort); // bit6: GNSS天线短路
    }
    if alarm_flag & 0x00000080 != 0 {
        alarms.push(AlarmType::PowerUnderVoltage); // bit7: 主电源欠压
    }
    if alarm_flag & 0x00000100 != 0 {
        alarms.push(AlarmType::PowerOff); // bit8: 主电源掉电
    }
    if alarm_flag & 0x00000200 != 0 {
        alarms.push(AlarmType::LcdFault); // bit9: LCD/显示器故障
    }
    if alarm_flag & 0x00000400 != 0 {
        alarms.push(AlarmType::IllegalDisplacement); // bit10: 非法位移
    }

    alarms
}

/// 提取GPS状态
pub(super) fn extract_gps_status(status: u32) -> GpsStatus {
    // 根据状态位判断GPS有效性
    if status & GPS_STATUS_VALID_BIT != 0 {
        debug!("[JT808] GPS status VALID (raw: 0x{:08X})", status);
        GpsStatus::Valid
    } else if status & GPS_STATUS_INVALID_BIT != 0 {
        debug!("[JT808] GPS status INVALID (raw: 0x{:08X})", status);
        GpsStatus::Invalid
    } else {
        debug!(
            "[JT808] GPS status UNKNOWN (raw: 0x{:08X}) - neither valid nor invalid bit set",
            status
        );
        GpsStatus::Unknown
    }
}

/// 提取卫星数量
pub(super) fn extract_satellite_count(status: u32) -> i32 {
    let count = ((status >> SATELLITE_COUNT_SHIFT) & SATELLITE_COUNT_MASK) as i32;
    debug!(
        "[JT808] Satellite count extracted: {} (from status 0x{:08X})",
        count, status
    );
    count
}

/// BCD码转字符串
pub(super) fn bcd_to_string(data: &[u8]) -> String {
    data.iter()
        .map(|b| {
            let high = (b >> 4) & 0x0F;
            let low = b & 0x0F;
            format!("{}{}", high, low)
        })
        .collect()
}
