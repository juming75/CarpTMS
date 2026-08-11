//! 协议层共享类型
//!
//! 设备标识、GPS 位置等跨服务共享的数据类型。

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// 设备唯一标识
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DeviceId {
    /// 手机号 (SIM 卡号, 12 位)
    pub phone: String,
    /// 终端 ID (可选, 用于区分同一 SIM 的多终端)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terminal_id: Option<String>,
}

impl DeviceId {
    /// 创建仅含手机号的设备标识
    pub fn from_phone(phone: impl Into<String>) -> Self {
        Self {
            phone: phone.into(),
            terminal_id: None,
        }
    }

    /// 创建含终端 ID 的设备标识
    pub fn new(phone: impl Into<String>, terminal_id: impl Into<String>) -> Self {
        Self {
            phone: phone.into(),
            terminal_id: Some(terminal_id.into()),
        }
    }
}

impl std::fmt::Display for DeviceId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.terminal_id {
            Some(tid) => write!(f, "{}:{}", self.phone, tid),
            None => write!(f, "{}", self.phone),
        }
    }
}

/// GPS 位置点
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct GpsPoint {
    /// 纬度 (WGS84)
    pub latitude: f64,
    /// 经度 (WGS84)
    pub longitude: f64,
    /// 速度 (km/h)
    pub speed: f32,
    /// 方向 (角度, 0-360, 正北为 0)
    pub direction: f32,
    /// 海拔 (米, 可选)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub altitude: Option<f64>,
    /// 时间戳
    pub timestamp: DateTime<Utc>,
    /// 里程 (km, 可选)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mileage: Option<f64>,
}

impl GpsPoint {
    /// 计算与另一个点的距离 (米)
    pub fn distance_to(&self, other: &GpsPoint) -> f64 {
        let r = 6_371_000.0; // 地球半径 (米)
        let d_lat = (other.latitude - self.latitude).to_radians();
        let d_lon = (other.longitude - self.longitude).to_radians();
        let a = (d_lat / 2.0).sin().powi(2)
            + self.latitude.to_radians().cos()
                * other.latitude.to_radians().cos()
                * (d_lon / 2.0).sin().powi(2);
        let c = 2.0 * a.sqrt().asin();
        r * c
    }

    /// 是否有效位置 (非零坐标)
    pub fn is_valid(&self) -> bool {
        self.latitude.abs() > 0.001 || self.longitude.abs() > 0.001
    }
}

/// 设备状态
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceStatus {
    /// 在线
    Online,
    /// 离线
    Offline,
    /// 休眠
    Sleeping,
    /// 报警中
    Alarming,
}

/// 设备信息摘要 (跨服务传递)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceInfo {
    /// 设备标识
    pub device_id: DeviceId,
    /// 车牌号
    pub plate_number: Option<String>,
    /// 协议版本 (JT808 2011/2013/2019)
    pub protocol_version: u8,
    /// 设备状态
    pub status: DeviceStatus,
    /// 最后心跳时间
    pub last_heartbeat: Option<DateTime<Utc>>,
    /// 连接的服务实例 ID
    pub connected_to: Option<String>,
}

/// 报警标志位 (JT808 标准)
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct AlarmFlags {
    /// 紧急报警
    pub emergency: bool,
    /// 超速报警
    pub overspeed: bool,
    /// 疲劳驾驶
    pub fatigue: bool,
    /// 危险预警
    pub danger: bool,
    /// GNSS 模块故障
    pub gnss_fault: bool,
    /// 通讯故障
    pub comm_fault: bool,
    /// 原始值 (完整 32 位标志)
    pub raw: u32,
}

impl AlarmFlags {
    /// 从 JT808 报警标志位解析
    pub fn from_jt808(flags: u32) -> Self {
        Self {
            emergency: flags & 0x01 != 0,
            overspeed: flags & 0x02 != 0,
            fatigue: flags & 0x04 != 0,
            danger: flags & 0x08 != 0,
            gnss_fault: flags & 0x40 != 0,
            comm_fault: flags & 0x80 != 0,
            raw: flags,
        }
    }

    /// 是否有任何报警
    pub fn has_alarm(&self) -> bool {
        self.raw != 0
    }

    /// 转为 JSON Value
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_device_id_display() {
        let id = DeviceId::from_phone("浙GA1234");
        assert_eq!(id.to_string(), "浙GA1234");

        let id_with_term = DeviceId::new("浙GA1234", "T001");
        assert_eq!(id_with_term.to_string(), "浙GA1234:T001");
    }

    #[test]
    fn test_gps_distance() {
        let a = GpsPoint {
            latitude: 30.0,
            longitude: 120.0,
            speed: 0.0,
            direction: 0.0,
            altitude: None,
            timestamp: Utc::now(),
            mileage: None,
        };
        let b = GpsPoint {
            latitude: 30.001,
            longitude: 120.001,
            speed: 0.0,
            direction: 0.0,
            altitude: None,
            timestamp: Utc::now(),
            mileage: None,
        };
        let dist = a.distance_to(&b);
        // 约 140 米
        assert!(dist > 100.0 && dist < 200.0, "distance = {}", dist);
    }

    #[test]
    fn test_alarm_flags() {
        let flags = AlarmFlags::from_jt808(0x03);
        assert!(flags.emergency);
        assert!(flags.overspeed);
        assert!(!flags.fatigue);
        assert!(flags.has_alarm());
    }
}
