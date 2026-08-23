//! 车辆领域实体

use chrono::{DateTime, NaiveDateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::FromRow;

/// 车辆实体
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, FromRow)]
pub struct Vehicle {
    /// 车辆ID
    pub vehicle_id: i32,
    /// 车辆名称
    pub vehicle_name: String,
    /// 车牌号
    pub license_plate: String,
    /// 车辆类型
    pub vehicle_type: String,
    /// 车辆颜色
    pub vehicle_color: String,
    /// 车牌颜色（蓝/黄/绿等）
    pub plate_color: Option<String>,
    /// 动力类型（汽油/柴油/电动）
    pub fuel_type: Option<String>,
    /// 车辆品牌
    pub vehicle_brand: String,
    /// 车辆型号
    pub vehicle_model: String,
    /// 发动机号（允许为空）
    pub engine_no: Option<String>,
    /// 车架号（允许为空）
    pub frame_no: Option<String>,
    /// 注册日期
    pub register_date: NaiveDateTime,
    /// 年检日期
    pub inspection_date: NaiveDateTime,
    /// 保险日期
    pub insurance_date: NaiveDateTime,
    /// 座位数
    pub seating_capacity: i32,
    /// 载重
    pub load_capacity: f64,
    /// 车辆长度
    pub vehicle_length: f64,
    /// 车辆宽度
    pub vehicle_width: f64,
    /// 车辆高度
    pub vehicle_height: f64,
    /// 终端手机号
    pub terminal_no: Option<String>,
    /// 终端类型
    pub terminal_type: Option<String>,
    /// 通信类型
    pub communication_type: Option<String>,
    /// SIM卡号
    pub sim_card_no: Option<String>,
    pub protocol_version: Option<String>,
    /// 安装日期
    pub install_date: Option<NaiveDateTime>,
    /// 安装地址
    pub install_address: Option<String>,
    /// 安装技师
    pub install_technician: Option<String>,
    /// 车主编号
    pub own_no: Option<String>,
    /// 车主姓名
    pub own_name: Option<String>,
    /// 车主性别
    pub own_gender: Option<String>,
    /// 车主电话
    pub own_phone: Option<String>,
    /// 联系电话1
    pub contact1_phone: Option<String>,
    /// 联系人2姓名
    pub contact2_name: Option<String>,
    /// 联系人2电话
    pub contact2_phone: Option<String>,
    /// 车主身份证号
    pub own_id_card: Option<String>,
    /// 工作单位
    pub work_unit: Option<String>,
    /// 车主地址
    pub own_address: Option<String>,
    /// 车主邮箱
    pub own_email: Option<String>,
    /// 车组ID
    pub group_id: i32,
    /// 运营状态
    pub operation_status: i32,
    /// 运营路线
    pub operation_route: Option<String>,
    /// 运营区域
    pub operation_area: Option<String>,
    /// 运营公司
    pub operation_company: Option<String>,
    /// 服务开始时间
    pub service_start_time: Option<NaiveDateTime>,
    /// 服务结束时间
    pub service_end_time: Option<NaiveDateTime>,
    /// 二级维护时间
    pub secondary_maintenance_time: Option<NaiveDateTime>,
    /// 核准总质量
    pub approved_total_weight: Option<f64>,
    /// 厂商代码
    pub manufacturer_code: Option<String>,
    /// 自编号
    pub custom_no: Option<String>,
    /// 服务密码
    pub service_password: Option<String>,
    /// 修正系数
    pub correction_factor: Option<f64>,
    /// 司机姓名
    pub driver_name: Option<String>,
    /// 司机电话
    pub driver_phone: Option<String>,
    /// 司机驾照号
    pub driver_license_no: Option<String>,
    /// 购买价格
    pub purchase_price: Option<f64>,
    /// 年费
    pub annual_fee: Option<f64>,
    /// 保险费
    pub insurance_fee: Option<f64>,
    /// 服务费
    pub service_fee: Option<f64>,
    /// 视频通道总数（默认8通道，与三一平台一致）
    pub video_channel_count: i32,
    /// 启用的视频通道列表，逗号分隔，如 "1,2,3,4,5,6,7,8"
    pub enabled_channels: Option<String>,
    /// 中控安装配置信息：格式「空车重(kg),传感器编号1,传感器编号2,...」，例 12000,3637,3755,3575,3624,3745,3608
    pub installation_info: Option<String>,

    /// 备注
    pub remark: Option<String>,
    /// 最近一次 GPS/北斗定位数据上报时间
    pub last_gps_time: Option<NaiveDateTime>,
    /// 状态
    pub status: i32,
    /// 创建时间
    pub create_time: NaiveDateTime,
    /// 更新时间
    pub update_time: Option<NaiveDateTime>,
    /// 创建用户ID
    pub create_user_id: i32,
    /// 更新用户ID
    pub update_user_id: Option<i32>,
    /// 终端绑定数量（列表查询时通过子查询填充）
    #[sqlx(skip)]
    pub terminal_count: Option<i32>,
    /// 主终端编号（列表查询时通过子查询填充）
    #[sqlx(skip)]
    pub primary_terminal_no: Option<String>,
    pub online_status: Option<String>,
    pub is_simulation: bool,
    pub simulation_source: Option<String>,
    pub mileage: Option<f64>,
    pub is_active: bool,
    // 实时 GPS 状态（经纬度/速度/方向/GPS时间/在线）不落主表也不进实体：
    // 归属 vehicle_realtime_locations 实时表，由路由层 VehicleResponse DTO
    // 通过 get_vehicle_gps_data() + OnlineStatusService 组装回传（领域实体保持纯表列）
    /// 去前导零终端编号（vehicles 表既有列，查找索引用）
    pub terminal_no_stripped: Option<String>,
    /// 去非数字字符 SIM 卡号（vehicles 表既有列，查找索引用）
    pub sim_card_no_stripped: Option<String>,
}

/// 车辆创建实体
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VehicleCreate {
    /// 车辆名称
    pub vehicle_name: String,
    /// 车牌号
    pub license_plate: String,
    /// 车辆类型
    pub vehicle_type: String,
    /// 车辆颜色
    pub vehicle_color: String,
    /// 车牌颜色（蓝/黄/绿等）
    pub plate_color: Option<String>,
    /// 动力类型（汽油/柴油/电动）
    pub fuel_type: Option<String>,
    /// 车辆品牌
    pub vehicle_brand: String,
    /// 车辆型号
    pub vehicle_model: String,
    /// 发动机号（允许为空，唯一索引允许多NULL）
    pub engine_no: Option<String>,
    /// 车架号（允许为空，唯一索引允许多NULL）
    pub frame_no: Option<String>,
    /// 注册日期
    pub register_date: NaiveDateTime,
    /// 年检日期
    pub inspection_date: NaiveDateTime,
    /// 保险日期
    pub insurance_date: NaiveDateTime,
    /// 座位数
    pub seating_capacity: i32,
    /// 载重
    pub load_capacity: f64,
    /// 车辆长度
    pub vehicle_length: f64,
    /// 车辆宽度
    pub vehicle_width: f64,
    /// 车辆高度
    pub vehicle_height: f64,
    /// 终端手机号
    pub terminal_no: Option<String>,
    /// 终端类型
    pub terminal_type: Option<String>,
    /// 通信类型
    pub communication_type: Option<String>,
    /// SIM卡号
    pub sim_card_no: Option<String>,
    pub protocol_version: Option<String>,
    /// 安装日期
    pub install_date: Option<NaiveDateTime>,
    /// 安装地址
    pub install_address: Option<String>,
    /// 安装技师
    pub install_technician: Option<String>,
    /// 车主编号
    pub own_no: Option<String>,
    /// 车主姓名
    pub own_name: Option<String>,
    /// 车主性别
    pub own_gender: Option<String>,
    /// 车主电话
    pub own_phone: Option<String>,
    /// 联系电话1
    pub contact1_phone: Option<String>,
    /// 联系人2姓名
    pub contact2_name: Option<String>,
    /// 联系人2电话
    pub contact2_phone: Option<String>,
    /// 车主身份证号
    pub own_id_card: Option<String>,
    /// 工作单位
    pub work_unit: Option<String>,
    /// 车主地址
    pub own_address: Option<String>,
    /// 车主邮箱
    pub own_email: Option<String>,
    /// 车组ID
    pub group_id: i32,
    /// 运营状态
    pub operation_status: i32,
    /// 运营路线
    pub operation_route: Option<String>,
    /// 运营区域
    pub operation_area: Option<String>,
    /// 运营公司
    pub operation_company: Option<String>,
    /// 服务开始时间
    pub service_start_time: Option<NaiveDateTime>,
    /// 服务结束时间
    pub service_end_time: Option<NaiveDateTime>,
    /// 二级维护时间
    pub secondary_maintenance_time: Option<NaiveDateTime>,
    /// 核准总质量
    pub approved_total_weight: Option<f64>,
    /// 厂商代码
    pub manufacturer_code: Option<String>,
    /// 自编号
    pub custom_no: Option<String>,
    /// 服务密码
    pub service_password: Option<String>,
    /// 修正系数
    pub correction_factor: Option<f64>,
    /// 司机姓名
    pub driver_name: Option<String>,
    /// 司机电话
    pub driver_phone: Option<String>,
    /// 司机驾照号
    pub driver_license_no: Option<String>,
    /// 购买价格
    pub purchase_price: Option<f64>,
    /// 年费
    pub annual_fee: Option<f64>,
    /// 保险费
    pub insurance_fee: Option<f64>,
    /// 服务费
    pub service_fee: Option<f64>,
    /// 视频通道总数（默认8通道）
    pub video_channel_count: Option<i32>,
    /// 启用的视频通道列表
    pub enabled_channels: Option<String>,
    /// 中控安装配置信息
    pub installation_info: Option<String>,

    /// 备注
    pub remark: Option<String>,
    /// 状态
    pub status: i32,
    /// 创建用户ID
    pub create_user_id: i32,
}

/// 车辆更新实体
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct VehicleUpdate {
    /// 车辆名称
    pub vehicle_name: Option<String>,
    /// 车牌号
    pub license_plate: Option<String>,
    /// 车辆类型
    pub vehicle_type: Option<String>,
    /// 车辆颜色
    pub vehicle_color: Option<String>,
    /// 车牌颜色（蓝/黄/绿等）
    pub plate_color: Option<String>,
    /// 动力类型（汽油/柴油/电动）
    pub fuel_type: Option<String>,
    /// 车辆品牌
    pub vehicle_brand: Option<String>,
    /// 车辆型号
    pub vehicle_model: Option<String>,
    /// 发动机号
    pub engine_no: Option<String>,
    /// 车架号
    pub frame_no: Option<String>,
    /// 注册日期
    pub register_date: Option<NaiveDateTime>,
    /// 年检日期
    pub inspection_date: Option<NaiveDateTime>,
    /// 保险日期
    pub insurance_date: Option<NaiveDateTime>,
    /// 座位数
    pub seating_capacity: Option<i32>,
    /// 载重
    pub load_capacity: Option<f64>,
    /// 车辆长度
    pub vehicle_length: Option<f64>,
    /// 车辆宽度
    pub vehicle_width: Option<f64>,
    /// 车辆高度
    pub vehicle_height: Option<f64>,
    /// 终端手机号
    pub terminal_no: Option<String>,
    /// 终端类型
    pub terminal_type: Option<String>,
    /// 通信类型
    pub communication_type: Option<String>,
    /// SIM卡号
    pub sim_card_no: Option<String>,
    pub protocol_version: Option<String>,
    /// 安装日期
    pub install_date: Option<NaiveDateTime>,
    /// 安装地址
    pub install_address: Option<String>,
    /// 安装技师
    pub install_technician: Option<String>,
    /// 车主编号
    pub own_no: Option<String>,
    /// 车主姓名
    pub own_name: Option<String>,
    /// 车主性别
    pub own_gender: Option<String>,
    /// 车主电话
    pub own_phone: Option<String>,
    /// 联系电话1
    pub contact1_phone: Option<String>,
    /// 联系人2姓名
    pub contact2_name: Option<String>,
    /// 联系人2电话
    pub contact2_phone: Option<String>,
    /// 车主身份证号
    pub own_id_card: Option<String>,
    /// 工作单位
    pub work_unit: Option<String>,
    /// 车主地址
    pub own_address: Option<String>,
    /// 车主邮箱
    pub own_email: Option<String>,
    /// 车组ID
    pub group_id: Option<i32>,
    /// 运营状态
    pub operation_status: Option<i32>,
    /// 运营路线
    pub operation_route: Option<String>,
    /// 运营区域
    pub operation_area: Option<String>,
    /// 运营公司
    pub operation_company: Option<String>,
    /// 服务开始时间
    pub service_start_time: Option<NaiveDateTime>,
    /// 服务结束时间
    pub service_end_time: Option<NaiveDateTime>,
    /// 二级维护时间
    pub secondary_maintenance_time: Option<NaiveDateTime>,
    /// 核准总质量
    pub approved_total_weight: Option<f64>,
    /// 厂商代码
    pub manufacturer_code: Option<String>,
    /// 自编号
    pub custom_no: Option<String>,
    /// 服务密码
    pub service_password: Option<String>,
    /// 修正系数
    pub correction_factor: Option<f64>,
    /// 司机姓名
    pub driver_name: Option<String>,
    /// 司机电话
    pub driver_phone: Option<String>,
    /// 司机驾照号
    pub driver_license_no: Option<String>,
    /// 购买价格
    pub purchase_price: Option<f64>,
    /// 年费
    pub annual_fee: Option<f64>,
    /// 保险费
    pub insurance_fee: Option<f64>,
    /// 服务费
    pub service_fee: Option<f64>,
    /// 视频通道总数
    pub video_channel_count: Option<i32>,
    /// 启用的视频通道列表
    pub enabled_channels: Option<String>,
    /// 中控安装配置信息
    pub installation_info: Option<String>,

    /// 备注
    pub remark: Option<String>,
    /// 状态
    pub status: Option<i32>,
    pub update_user_id: Option<i32>,
}

/// GPS 实时数据结构（用于车辆列表/详情在线状态判定）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VehicleGpsData {
    pub speed: Option<f64>,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    /// 方向（度，来自 vehicle_locations.direction）
    #[serde(default)]
    pub direction: Option<i32>,
    pub gps_timestamp: Option<DateTime<Utc>>,
}

/// 车辆查询条件实体
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct VehicleQuery {
    pub page: Option<i32>,
    pub page_size: Option<i32>,
    pub vehicle_name: Option<String>,
    pub license_plate: Option<String>,
    pub vehicle_type: Option<String>,
    pub status: Option<i32>,
}
