//! / 设备领域实体

use chrono::NaiveDateTime;
use serde::{Deserialize, Serialize};

/// 设备实体
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Device {
    /// 设备ID
    pub device_id: i32,
    /// 设备名称
    pub device_name: String,
    /// 设备类型
    pub device_type: String,
    /// 设备型号
    pub device_model: String,
    /// 制造商
    pub manufacturer: String,
    /// 序列号
    pub serial_number: String,
    /// 通信类型
    pub communication_type: String,
    /// SIM卡号
    pub sim_card_no: Option<String>,
    pub protocol_version: Option<String>,
    /// IP地址
    pub ip_address: Option<String>,
    /// 端口
    pub port: Option<i32>,
    /// MAC地址
    pub mac_address: Option<String>,
    /// 安装日期
    pub install_date: Option<NaiveDateTime>,
    /// 安装地址
    pub install_address: Option<String>,
    /// 安装技师
    pub install_technician: Option<String>,
    /// 状态
    pub status: i16,
    /// 备注
    pub remark: Option<String>,
    // ===== 视频设备专用字段 =====
    /// 视频协议 (GB28181/RTSP/ONVIF)
    pub video_protocol: Option<String>,
    /// 视频通道数
    pub channel_count: Option<i32>,
    /// 主码流分辨率 (1080P/720P/D1)
    pub main_resolution: Option<String>,
    /// 子码流分辨率
    pub sub_resolution: Option<String>,
    /// 帧率 (fps)
    pub frame_rate: Option<i32>,
    /// 码率 (kbps)
    pub bitrate: Option<i32>,
    /// 视频登录用户名
    pub video_username: Option<String>,
    /// 视频登录密码
    pub video_password: Option<String>,
    /// 是否支持云台控制 (PTZ)
    pub ptz_capable: Option<bool>,
    /// 是否支持音频
    pub audio_support: Option<bool>,
    /// 摄像头朝向 (前/后/左/右/内)
    pub camera_direction: Option<String>,
    /// 存储天数
    pub storage_days: Option<i32>,
    /// 网络类型 (4G/WiFi/Ethernet)
    pub network_type: Option<String>,
    /// 设备经度
    pub device_lng: Option<f64>,
    /// 设备纬度
    pub device_lat: Option<f64>,
    /// 安装位置名称
    pub location_name: Option<String>,
    /// 创建用户ID
    pub create_user_id: i32,
    /// 创建时间
    pub create_time: NaiveDateTime,
    /// 更新时间
    pub update_time: Option<NaiveDateTime>,
    /// 更新用户ID
    pub update_user_id: Option<i32>,
}

/// 设备创建实体
#[derive(Debug, Clone, Serialize, Deserialize, validator::Validate)]
pub struct DeviceCreate {
    /// 设备ID
    #[validate(length(min = 1, max = 50))]
    pub device_id: String,
    /// 设备名称
    #[validate(length(min = 1, max = 100))]
    pub device_name: String,
    /// 设备类型
    #[validate(length(min = 1, max = 50))]
    pub device_type: String,
    /// 设备型号
    #[validate(length(min = 1, max = 50))]
    pub device_model: String,
    /// 制造商
    #[validate(length(min = 1, max = 100))]
    pub manufacturer: String,
    /// 序列号
    #[validate(length(min = 1, max = 50))]
    pub serial_number: String,
    /// 通信类型
    #[validate(length(min = 1, max = 50))]
    pub communication_type: String,
    /// SIM卡号
    pub sim_card_no: Option<String>,
    pub protocol_version: Option<String>,
    /// IP地址
    pub ip_address: Option<String>,
    /// 端口
    pub port: Option<i32>,
    /// MAC地址
    pub mac_address: Option<String>,
    /// 安装日期
    pub install_date: Option<NaiveDateTime>,
    /// 安装地址
    pub install_address: Option<String>,
    /// 安装技师
    pub install_technician: Option<String>,
    /// 状态
    pub status: i16,
    /// 备注
    pub remark: Option<String>,
    // ===== 视频设备专用字段 =====
    /// 视频协议 (GB28181/RTSP/ONVIF)
    pub video_protocol: Option<String>,
    /// 视频通道数
    pub channel_count: Option<i32>,
    /// 主码流分辨率 (1080P/720P/D1)
    pub main_resolution: Option<String>,
    /// 子码流分辨率
    pub sub_resolution: Option<String>,
    /// 帧率 (fps)
    pub frame_rate: Option<i32>,
    /// 码率 (kbps)
    pub bitrate: Option<i32>,
    /// 视频登录用户名
    pub video_username: Option<String>,
    /// 视频登录密码
    pub video_password: Option<String>,
    /// 是否支持云台控制 (PTZ)
    pub ptz_capable: Option<bool>,
    /// 是否支持音频
    pub audio_support: Option<bool>,
    /// 摄像头朝向 (前/后/左/右/内)
    pub camera_direction: Option<String>,
    /// 存储天数
    pub storage_days: Option<i32>,
    /// 网络类型 (4G/WiFi/Ethernet)
    pub network_type: Option<String>,
    /// 设备经度
    pub device_lng: Option<f64>,
    /// 设备纬度
    pub device_lat: Option<f64>,
    /// 安装位置名称
    pub location_name: Option<String>,
    /// 创建用户ID
    pub create_user_id: i32,
}

/// 设备更新实体
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceUpdate {
    /// 设备名称
    pub device_name: Option<String>,
    /// 设备类型
    pub device_type: Option<String>,
    /// 设备型号
    pub device_model: Option<String>,
    /// 制造商
    pub manufacturer: Option<String>,
    /// 序列号
    pub serial_number: Option<String>,
    /// 通信类型
    pub communication_type: Option<String>,
    /// SIM卡号
    pub sim_card_no: Option<String>,
    pub protocol_version: Option<String>,
    /// IP地址
    pub ip_address: Option<String>,
    /// 端口
    pub port: Option<i32>,
    /// MAC地址
    pub mac_address: Option<String>,
    /// 安装日期
    pub install_date: Option<NaiveDateTime>,
    /// 安装地址
    pub install_address: Option<String>,
    /// 安装技师
    pub install_technician: Option<String>,
    /// 状态
    pub status: Option<i16>,
    /// 备注
    pub remark: Option<String>,
    // ===== 视频设备专用字段 =====
    /// 视频协议 (GB28181/RTSP/ONVIF)
    pub video_protocol: Option<String>,
    /// 视频通道数
    pub channel_count: Option<i32>,
    /// 主码流分辨率 (1080P/720P/D1)
    pub main_resolution: Option<String>,
    /// 子码流分辨率
    pub sub_resolution: Option<String>,
    /// 帧率 (fps)
    pub frame_rate: Option<i32>,
    /// 码率 (kbps)
    pub bitrate: Option<i32>,
    /// 视频登录用户名
    pub video_username: Option<String>,
    /// 视频登录密码
    pub video_password: Option<String>,
    /// 是否支持云台控制 (PTZ)
    pub ptz_capable: Option<bool>,
    /// 是否支持音频
    pub audio_support: Option<bool>,
    /// 摄像头朝向 (前/后/左/右/内)
    pub camera_direction: Option<String>,
    /// 存储天数
    pub storage_days: Option<i32>,
    /// 网络类型 (4G/WiFi/Ethernet)
    pub network_type: Option<String>,
    /// 设备经度
    pub device_lng: Option<f64>,
    /// 设备纬度
    pub device_lat: Option<f64>,
    /// 安装位置名称
    pub location_name: Option<String>,
    /// 更新用户ID
    pub update_user_id: Option<i32>,
}

/// 设备查询条件实体
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DeviceQuery {
    /// 页码
    pub page: Option<i32>,
    /// 每页大小
    pub page_size: Option<i32>,
    /// 设备ID
    pub device_id: Option<String>,
    /// 设备名称
    pub device_name: Option<String>,
    /// 设备类型
    pub device_type: Option<String>,
    /// 制造商
    pub manufacturer: Option<String>,
    /// 状态
    pub status: Option<i16>,
}
