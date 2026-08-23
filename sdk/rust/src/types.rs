//! CarpTMS SDK 类型定义
//!
//! 与后端 My_server 的领域实体 / API 响应对齐。

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 分页响应（与后端 schemas::PagedResponse 对齐，使用 list 字段）
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct PaginatedResponse<T> {
    pub list: Vec<T>,
    pub total: i64,
    pub page: i32,
    pub page_size: i32,
    pub pages: i32,
}

/// 统一响应信封（后端 ApiResponse：{ code, message, data }）
#[derive(Debug, Clone, Deserialize)]
pub struct ApiResponseEnvelope<T> {
    pub code: i32,
    pub message: String,
    pub data: T,
}

/// 登录用户信息
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AuthUser {
    pub id: i32,
    pub username: String,
    pub role: String,
}

/// 登录响应
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AuthResponse {
    pub access_token: String,
    pub refresh_token: String,
    /// 是否需要修改密码（首次登录或密码过期）
    #[serde(default)]
    pub password_required: bool,
    pub user: AuthUser,
}

/// 登录请求体
#[derive(Debug, Clone, Serialize)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
}

/// 车辆实体（与后端 domain::entities::vehicle::Vehicle 对齐，精简常用字段）
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Vehicle {
    pub vehicle_id: i32,
    pub vehicle_name: String,
    pub license_plate: String,
    pub vehicle_type: String,
    pub vehicle_color: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plate_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fuel_type: Option<String>,
    pub vehicle_brand: String,
    pub vehicle_model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine_no: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_no: Option<String>,
    pub register_date: String,
    pub inspection_date: String,
    pub insurance_date: String,
    pub seating_capacity: i32,
    pub load_capacity: f64,
    pub vehicle_length: f64,
    pub vehicle_width: f64,
    pub vehicle_height: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_no: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub communication_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sim_card_no: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol_version: Option<String>,
    pub group_id: i32,
    pub operation_status: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation_route: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation_area: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation_company: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver_phone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver_license_no: Option<String>,
    pub video_channel_count: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled_channels: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remark: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_gps_time: Option<String>,
    pub status: i32,
    pub create_time: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_time: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_count: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary_terminal_no: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub online_status: Option<String>,
    #[serde(default)]
    pub is_simulation: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mileage: Option<f64>,
    #[serde(default)]
    pub is_active: bool,
}

/// 车辆更新请求（所有字段可选）
#[derive(Debug, Clone, Default, Serialize)]
pub struct UpdateVehicleRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vehicle_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub license_plate: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vehicle_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vehicle_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plate_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fuel_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vehicle_brand: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vehicle_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine_no: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame_no: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terminal_no: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terminal_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub communication_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sim_card_no: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group_id: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation_status: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub driver_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub driver_phone: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video_channel_count: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled_channels: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remark: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<i32>,
}

/// 实时位置信息
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Location {
    #[serde(default)]
    pub vehicle_id: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_no: Option<String>,
    pub latitude: f64,
    pub longitude: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub altitude: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gps_time: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub online_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
}

/// 视频流地址
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct StreamUrl {
    #[serde(default)]
    pub stream_id: String,
    #[serde(default, rename = "url", alias = "play_url")]
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_codec: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_id: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_no: Option<String>,
}

/// JT808 指令请求体
#[derive(Debug, Clone, Serialize)]
pub struct Jt808Command {
    pub terminal_no: String,
    /// 命令类型：字符串（position_query / text_message / ...）或数字（0x8201）
    pub command_type: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parameters: Option<Value>,
}

/// 指令响应
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct CommandResponse {
    #[serde(default)]
    pub success: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow_no: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "cmd_id")]
    pub cmd_id: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_no: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// 轨迹点（与后端 infrastructure::cache::TrajectoryPoint 对齐）
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct TrajectoryPoint {
    pub terminal_no: String,
    pub latitude: f64,
    pub longitude: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub altitude: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<i32>,
    pub timestamp: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    #[serde(default)]
    pub is_parking: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parking_duration: Option<i32>,
}

/// 轨迹查询结果（与后端 TrajectoryResult 对齐）
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct TrajectoryResult {
    pub terminal_no: String,
    #[serde(default)]
    pub trajectory_type: String,
    pub start_time: String,
    pub end_time: String,
    #[serde(default)]
    pub total_distance: f64,
    #[serde(default)]
    pub total_duration: i64,
    #[serde(default)]
    pub points_count: usize,
    pub points: Vec<TrajectoryPoint>,
}
