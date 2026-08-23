//! schemas 核心业务层 — 车辆、车组、终端、司机 DTO

use chrono::{DateTime, NaiveDateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::common::{deserialize_dt_utc_option, deserialize_naive_dt_option};

// ============== 车组 ==============

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct VehicleGroupCreate {
    pub group_name: String,
    pub parent_id: Option<i32>,
    pub description: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct VehicleGroupUpdate {
    pub group_name: Option<String>,
    pub parent_id: Option<i32>,
    pub description: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct VehicleGroupResponse {
    pub group_id: i32,
    pub group_name: String,
    pub parent_id: Option<i32>,
    pub parent_name: Option<String>,
    pub description: Option<String>,
    pub vehicle_count: i32,
    pub create_time: DateTime<Utc>,
    pub update_time: Option<DateTime<Utc>>,
}

// ============== 车辆 ==============

#[derive(Debug, Default, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct VehicleCreate {
    pub vehicle_name: Option<String>,
    pub license_plate: Option<String>,
    pub vehicle_type: Option<String>,
    pub vehicle_color: Option<String>,
    pub plate_color: Option<String>,
    pub fuel_type: Option<String>,
    pub vehicle_brand: Option<String>,
    pub vehicle_model: Option<String>,
    pub engine_no: Option<String>,
    pub frame_no: Option<String>,
    #[serde(deserialize_with = "deserialize_dt_utc_option")]
    pub register_date: Option<DateTime<Utc>>,
    #[serde(deserialize_with = "deserialize_dt_utc_option")]
    pub inspection_date: Option<DateTime<Utc>>,
    #[serde(deserialize_with = "deserialize_dt_utc_option")]
    pub insurance_date: Option<DateTime<Utc>>,
    pub seating_capacity: Option<i32>,
    pub load_capacity: Option<f64>,
    pub vehicle_length: Option<f64>,
    pub vehicle_width: Option<f64>,
    pub vehicle_height: Option<f64>,
    pub terminal_no: Option<String>,
    pub terminal_type: Option<String>,
    pub communication_type: Option<String>,
    pub sim_card_no: Option<String>,
    pub protocol_version: Option<String>,
    #[serde(deserialize_with = "deserialize_dt_utc_option")]
    pub install_date: Option<DateTime<Utc>>,
    pub install_address: Option<String>,
    pub install_technician: Option<String>,
    pub own_no: Option<String>,
    pub own_name: Option<String>,
    pub own_gender: Option<String>,
    pub own_phone: Option<String>,
    pub contact1_phone: Option<String>,
    pub contact2_name: Option<String>,
    pub contact2_phone: Option<String>,
    pub own_id_card: Option<String>,
    pub work_unit: Option<String>,
    pub own_address: Option<String>,
    pub own_email: Option<String>,
    pub group_id: Option<i32>,
    pub operation_status: Option<i32>,
    pub operation_route: Option<String>,
    pub operation_area: Option<String>,
    pub operation_company: Option<String>,
    pub service_start_time: Option<NaiveDateTime>,
    pub service_end_time: Option<NaiveDateTime>,
    pub secondary_maintenance_time: Option<NaiveDateTime>,
    pub approved_total_weight: Option<f64>,
    pub manufacturer_code: Option<String>,
    pub custom_no: Option<String>,
    pub service_password: Option<String>,
    pub correction_factor: Option<f64>,
    pub driver_name: Option<String>,
    pub driver_phone: Option<String>,
    pub driver_license_no: Option<String>,
    pub purchase_price: Option<f64>,
    pub annual_fee: Option<f64>,
    pub insurance_fee: Option<f64>,
    pub service_fee: Option<f64>,
    pub video_channel_count: Option<i32>,
    pub enabled_channels: Option<String>,
    pub remark: Option<String>,
    pub create_user_id: Option<i32>,
}
