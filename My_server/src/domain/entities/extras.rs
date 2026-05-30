//! 从 models.rs 迁移过来的补充实体类型
//!
//! 这些类型之前定义在 src/models.rs 中，已迁移到领域实体层以统一模型定义。
//! src/models.rs 中对应的定义已标记为废弃，建议使用此处的定义。

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::FromRow;

/// 订单明细
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrderItem {
    pub item_id: i32,
    pub order_id: i32,
    pub item_name: String,
    pub item_description: Option<String>,
    pub quantity: i32,
    pub unit_price: f64,
    pub total_price: f64,
    pub create_time: DateTime<Utc>,
    pub update_time: Option<DateTime<Utc>>,
}

/// 车辆实时位置
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct VehicleRealtimeLocation {
    pub id: i64,
    pub vehicle_id: i32,
    pub latitude: f64,
    pub longitude: f64,
    pub speed: f64,
    pub direction: i32,
    pub altitude: f64,
    pub accuracy: Option<f64>,
    pub status: i32,
    pub timestamp: DateTime<Utc>,
    pub update_time: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
}

/// 告警
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Alarm {
    pub id: i32,
    pub vehicle_id: i32,
    pub alarm_type: String,
    pub alarm_level: String,
    pub alarm_content: String,
    pub status: String,
    pub timestamp: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// 物流轨迹
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct LogisticsTrack {
    pub track_id: i32,
    pub order_id: i32,
    pub vehicle_id: i32,
    pub track_time: Option<DateTime<Utc>>,
    pub latitude: f64,
    pub longitude: f64,
    pub address: Option<String>,
    pub status: i32,
    pub remark: Option<String>,
    pub create_time: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
}

/// 报表模板
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct ReportTemplate {
    pub id: i32,
    pub name: String,
    pub template_type: String,
    pub content: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}