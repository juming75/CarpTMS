//! 车辆仓库接口
//!
//! 定义车辆数据的持久化接口

use std::collections::HashMap;

use crate::domain::entities::vehicle::{
    Vehicle, VehicleCreate, VehicleGpsData, VehicleQuery, VehicleUpdate,
};

/// 车辆仓库接口
#[async_trait::async_trait]
pub trait VehicleRepository: Send + Sync {
    /// 获取车辆列表
    async fn get_vehicles(&self, query: VehicleQuery)
        -> Result<(Vec<Vehicle>, i64), anyhow::Error>;

    /// 获取车辆列表 + 实时 GPS（单次查询优化）
    ///
    /// 列表页场景合并 get_vehicles + get_vehicle_gps_data 两次查询为一次 LEFT JOIN。
    /// 默认实现回退为两次查询（保持 trait 兼容），仓库实现可覆写为单 JOIN。
    async fn get_vehicles_with_gps(
        &self,
        query: VehicleQuery,
    ) -> Result<(Vec<Vehicle>, HashMap<i32, VehicleGpsData>, i64), anyhow::Error> {
        let (vehicles, total) = self.get_vehicles(query).await?;
        let ids: Vec<i32> = vehicles.iter().map(|v| v.vehicle_id).collect();
        let gps = self.get_vehicle_gps_data(&ids).await;
        Ok((vehicles, gps, total))
    }

    /// 获取单个车辆
    async fn get_vehicle(&self, vehicle_id: i32) -> Result<Option<Vehicle>, anyhow::Error>;

    /// 批量获取车辆信息 (数据库批量查询优化)
    async fn get_vehicles_batch(&self, vehicle_ids: &[i32]) -> Result<Vec<Vehicle>, anyhow::Error>;

    /// 批量查询车辆最新 GPS 数据（用于在线状态判定）
    /// 降级策略：查询失败或表不存在时返回空 HashMap
    async fn get_vehicle_gps_data(&self, vehicle_ids: &[i32]) -> HashMap<i32, VehicleGpsData>;

    /// 创建车辆
    async fn create_vehicle(&self, vehicle: VehicleCreate) -> Result<Vehicle, anyhow::Error>;

    /// 更新车辆
    async fn update_vehicle(
        &self,
        vehicle_id: i32,
        vehicle: VehicleUpdate,
    ) -> Result<Option<Vehicle>, anyhow::Error>;

    /// 删除车辆
    async fn delete_vehicle(&self, vehicle_id: i32) -> Result<bool, anyhow::Error>;

    /// 检查车辆是否有关联数据
    async fn has_related_data(&self, vehicle_id: i32) -> Result<bool, anyhow::Error>;

    /// 根据SIM卡号获取车辆信息（用于JT1078视频流设备ID匹配）
    async fn get_vehicle_by_sim_card(
        &self,
        sim_card_no: &str,
    ) -> Result<Option<Vehicle>, anyhow::Error>;
}
