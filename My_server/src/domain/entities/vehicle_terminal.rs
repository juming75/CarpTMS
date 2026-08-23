//! 车辆终端关联实体（一车多终端）

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::FromRow;

/// 车辆终端关联实体
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct VehicleTerminal {
    pub id: i32,
    pub vehicle_id: i32,
    pub terminal_no: String, // 终端手机号（JT808帧头BCD编码，唯一身份标识）
    pub vendor_code: Option<String>, // 厂商代码
    pub terminal_type: Option<String>,
    pub communication_type: Option<String>,
    pub sim_card_no: Option<String>,
    pub protocol_version: Option<String>,
    pub install_position: Option<String>, // 安装位置：车头/挂车
    pub is_primary: bool,                 // 是否主终端
    pub status: i32,
    pub install_date: Option<DateTime<Utc>>,
    pub install_address: Option<String>,
    pub install_technician: Option<String>,
    pub remark: Option<String>,
    pub create_time: DateTime<Utc>,
    pub update_time: Option<DateTime<Utc>>,
    pub create_user_id: Option<i32>,
    pub update_user_id: Option<i32>,
    pub terminal_id: Option<String>,
    pub registered_at: Option<DateTime<Utc>>,
    pub last_seen_at: Option<DateTime<Utc>>,
    /// 制造商ID（JT808终端注册必上报）
    pub manufacturer_id: Option<String>,
    /// 终端型号（用于协议兼容性处理）
    pub terminal_model: Option<String>,
}

/// 创建终端请求
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VehicleTerminalCreate {
    pub vehicle_id: i32,
    pub terminal_no: String,
    pub terminal_type: Option<String>,
    pub communication_type: Option<String>,
    pub sim_card_no: Option<String>,
    pub protocol_version: Option<String>,
    pub install_position: Option<String>,
    pub is_primary: Option<bool>,
    pub install_date: Option<DateTime<Utc>>,
    pub install_address: Option<String>,
    pub install_technician: Option<String>,
    pub remark: Option<String>,
    pub create_user_id: Option<i32>,
    /// 制造商ID（JT808终端注册必上报）
    pub manufacturer_id: Option<String>,
    /// 终端型号（用于协议兼容性处理）
    pub terminal_model: Option<String>,
}

/// 更新终端请求
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct VehicleTerminalUpdate {
    pub terminal_type: Option<String>,
    pub communication_type: Option<String>,
    pub sim_card_no: Option<String>,
    pub protocol_version: Option<String>,
    pub install_position: Option<String>,
    pub is_primary: Option<bool>,
    pub status: Option<i32>,
    pub install_date: Option<DateTime<Utc>>,
    pub install_address: Option<String>,
    pub install_technician: Option<String>,
    pub remark: Option<String>,
    pub update_user_id: Option<i32>,
    /// 制造商ID
    pub manufacturer_id: Option<String>,
    /// 终端型号
    pub terminal_model: Option<String>,
}
