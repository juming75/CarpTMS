//! 车辆服务
//!
//! 实现车辆 CRUD 业务逻辑

use std::collections::HashMap;
use std::sync::Arc;

use crate::domain::entities::vehicle::{
    Vehicle, VehicleCreate, VehicleGpsData, VehicleQuery, VehicleUpdate,
};
use crate::domain::use_cases::vehicle::repository::VehicleRepository;
use crate::errors::AppError;
use crate::redis::{del_cache_pattern, get_cache, set_cache};

/// 车辆用例结构
#[derive(Clone)]
pub struct VehicleUseCases {
    vehicle_repository: Arc<dyn VehicleRepository + Send + Sync>,
}

impl VehicleUseCases {
    /// 创建车辆用例实例
    pub fn new(vehicle_repository: Arc<dyn VehicleRepository>) -> Self {
        Self { vehicle_repository }
    }

    /// 获取车辆列表用例
    pub async fn get_vehicles(
        &self,
        query: VehicleQuery,
    ) -> Result<(Vec<Vehicle>, i64), anyhow::Error> {
        // 构建缓存键
        let cache_key = format!(
            "vehicles:list:name_{}:plate_{}:type_{}:status_{}:page_{}:size_{}",
            query.vehicle_name.as_deref().unwrap_or(""),
            query.license_plate.as_deref().unwrap_or(""),
            query.vehicle_type.as_deref().unwrap_or(""),
            query
                .status
                .map(|s| s.to_string())
                .unwrap_or("".to_string()),
            query.page.unwrap_or(1),
            query.page_size.unwrap_or(20)
        );

        // #region debug-point H3:vehicle-query
        tracing::info!(
            "[DEBUG-DB] VehicleUseCases::get_vehicles: cache_key={}",
            cache_key
        );
        // #endregion

        // 尝试从缓存获取
        if let Ok(Some(cached)) = get_cache::<(Vec<Vehicle>, i64)>(&cache_key).await {
            // #region debug-point H3:cache-hit
            tracing::info!(
                "[DEBUG-DB] Vehicle list cache hit: {} vehicles",
                cached.0.len()
            );
            // #endregion
            return Ok(cached);
        }

        // 从数据库获取
        // #region debug-point H3:db-query
        tracing::info!("[DEBUG-DB] Vehicle list cache miss, querying database...");
        // #endregion
        let result = self.vehicle_repository.get_vehicles(query).await?;

        // #region debug-point H3:db-result
        tracing::info!(
            "[DEBUG-DB] Vehicle list DB result: {} vehicles, total={}",
            result.0.len(),
            result.1
        );
        // #endregion

        // 缓存结果,过期时间5分钟
        let _ = set_cache(&cache_key, &result, 300).await;

        Ok(result)
    }

    /// 获取车辆列表 + 实时 GPS（单次查询优化）
    ///
    /// 列表页场景合并 get_vehicles + get_vehicle_gps_data 两次 DB 往返：
    /// - 列表缓存命中：直接复用缓存车辆 + 走 GPS 独立链路（Redis 15s 缓存）
    /// - 列表缓存未命中：仓储层单 LEFT JOIN 查询，并回填 GPS Redis 缓存
    ///   （保持与 get_vehicle_gps_data 缓存口径一致，详情页/在线判定可复用）
    pub async fn get_vehicles_with_gps(
        &self,
        query: VehicleQuery,
    ) -> Result<(Vec<Vehicle>, HashMap<i32, VehicleGpsData>, i64), anyhow::Error> {
        let cache_key = format!(
            "vehicles:list:name_{}:plate_{}:type_{}:status_{}:page_{}:size_{}",
            query.vehicle_name.as_deref().unwrap_or(""),
            query.license_plate.as_deref().unwrap_or(""),
            query.vehicle_type.as_deref().unwrap_or(""),
            query
                .status
                .map(|s| s.to_string())
                .unwrap_or("".to_string()),
            query.page.unwrap_or(1),
            query.page_size.unwrap_or(20)
        );

        if let Ok(Some(cached)) = get_cache::<(Vec<Vehicle>, i64)>(&cache_key).await {
            // 列表缓存命中：GPS 走既有缓存链路（Redis 15s TTL）
            let ids: Vec<i32> = cached.0.iter().map(|v| v.vehicle_id).collect();
            let gps = self.get_vehicle_gps_data(&ids).await;
            return Ok((cached.0, gps, cached.1));
        }

        // 缓存未命中：仓储层单 JOIN 查询（count + JOIN 共两次 SQL，省一次独立 GPS 往返）
        let (vehicles, gps_map, total) = self.vehicle_repository.get_vehicles_with_gps(query).await?;

        // 回填列表缓存（与 get_vehicles 同 key/TTL）+ GPS 单车缓存
        let _ = set_cache(&cache_key, &(vehicles.clone(), total), 300).await;
        for (vid, gps) in &gps_map {
            let key = format!("vehicle:gps_data:{}", vid);
            let _ = crate::redis::set_cache(&key, gps, 15).await;
        }

        Ok((vehicles, gps_map, total))
    }

    /// 获取单个车辆用例
    ///
    /// 错误区分：
    /// - 数据库连接失败/查询超时 → Err(AppError: 503 Service Unavailable)
    /// - 车辆不存在 → Ok(None)，由路由层转 404
    pub async fn get_vehicle(&self, vehicle_id: i32) -> Result<Option<Vehicle>, AppError> {
        // 构建缓存键
        let cache_key = format!("vehicle:{}:details", vehicle_id);

        // 尝试从缓存获取
        if let Ok(Some(cached)) = get_cache::<Option<Vehicle>>(&cache_key).await {
            return Ok(cached);
        }

        // 从数据库获取（带错误区分：DB故障→503，非"未找到"）
        let result = self
            .vehicle_repository
            .get_vehicle(vehicle_id)
            .await
            .map_err(|e| {
                tracing::error!("[DB] get_vehicle({}) failed: {:?}", vehicle_id, e);
                AppError::service_unavailable_error(
                    "数据库服务暂不可用，请稍后重试",
                    Some(&e.to_string()),
                )
            })?;

        // 缓存结果,过期时间5分钟
        let _ = set_cache(&cache_key, &result, 300).await;

        Ok(result)
    }

    /// 创建车辆用例
    pub async fn create_vehicle(&self, vehicle: VehicleCreate) -> Result<Vehicle, anyhow::Error> {
        // 业务逻辑:数据验证
        // 车辆名称改为非必填（用户可后续补充）

        if vehicle.license_plate.is_empty() {
            return Err(anyhow::anyhow!("车牌号不能为空"));
        }

        if vehicle.inspection_date < vehicle.register_date {
            return Err(anyhow::anyhow!("年检日期不能早于注册日期"));
        }

        if vehicle.insurance_date < vehicle.register_date {
            return Err(anyhow::anyhow!("保险日期不能早于注册日期"));
        }

        // 调用仓库创建车辆
        let created_vehicle = self.vehicle_repository.create_vehicle(vehicle).await?;

        // 清理相关缓存
        let _ = del_cache_pattern("vehicles:list:*").await;
        let _ = del_cache_pattern("statistics:vehicles").await;

        Ok(created_vehicle)
    }

    /// 更新车辆用例
    pub async fn update_vehicle(
        &self,
        vehicle_id: i32,
        vehicle: VehicleUpdate,
    ) -> Result<Option<Vehicle>, anyhow::Error> {
        // 业务逻辑:数据验证
        if let Some(vehicle_name) = &vehicle.vehicle_name {
            if vehicle_name.is_empty() {
                return Err(anyhow::anyhow!("车辆名称不能为空"));
            }
        }

        if let Some(license_plate) = &vehicle.license_plate {
            if license_plate.is_empty() {
                return Err(anyhow::anyhow!("车牌号不能为空"));
            }
        }

        // 检查年检日期不能早于注册日期
        if let (Some(register_date), Some(inspection_date)) =
            (vehicle.register_date, vehicle.inspection_date)
        {
            if inspection_date < register_date {
                return Err(anyhow::anyhow!("年检日期不能早于注册日期"));
            }
        }

        // 检查保险日期不能早于注册日期
        if let (Some(register_date), Some(insurance_date)) =
            (vehicle.register_date, vehicle.insurance_date)
        {
            if insurance_date < register_date {
                return Err(anyhow::anyhow!("保险日期不能早于注册日期"));
            }
        }

        // 调用仓库更新车辆
        let updated_vehicle = self
            .vehicle_repository
            .update_vehicle(vehicle_id, vehicle)
            .await?;

        // 清理相关缓存
        if updated_vehicle.is_some() {
            let _ = del_cache_pattern(&format!("vehicle:{}:*", vehicle_id)).await;
            let _ = del_cache_pattern("vehicles:list:*").await;
            let _ = del_cache_pattern("statistics:vehicles").await;
        }

        Ok(updated_vehicle)
    }

    /// 删除车辆用例
    pub async fn delete_vehicle(&self, vehicle_id: i32) -> Result<bool, anyhow::Error> {
        // 业务逻辑:检查关联数据
        if let Ok(has_related) = self.vehicle_repository.has_related_data(vehicle_id).await {
            if has_related {
                return Err(anyhow::anyhow!("车辆有关联数据，无法删除"));
            }
        }

        // 调用仓库删除车辆
        let result = self.vehicle_repository.delete_vehicle(vehicle_id).await?;

        // 清理相关缓存
        if result {
            let _ = del_cache_pattern(&format!("vehicle:{}:*", vehicle_id)).await;
            let _ = del_cache_pattern("vehicles:list:*").await;
            let _ = del_cache_pattern("statistics:vehicles").await;
        }

        Ok(result)
    }

    /// 批量获取车辆
    ///
    /// 错误区分：
    /// - 数据库连接失败/查询超时 → Err(AppError: 503 Service Unavailable)
    pub async fn get_vehicles_batch(&self, vehicle_ids: &[i32]) -> Result<Vec<Vehicle>, AppError> {
        self.vehicle_repository
            .get_vehicles_batch(vehicle_ids)
            .await
            .map_err(|e| {
                tracing::error!(
                    "[DB] get_vehicles_batch({} ids) failed: {:?}",
                    vehicle_ids.len(),
                    e
                );
                AppError::service_unavailable_error(
                    "数据库服务暂不可用，请稍后重试",
                    Some(&e.to_string()),
                )
            })
    }

    /// 批量查询车辆最新 GPS 数据（用于在线状态判定）
    /// 降级策略：查询失败时返回空 HashMap，不阻断主流程
    ///
    /// [Phase3-A4] Redis 缓存 TTL=15s，单车粒度 key=`vehicle:gps_data:{id}`
    pub async fn get_vehicle_gps_data(&self, vehicle_ids: &[i32]) -> HashMap<i32, VehicleGpsData> {
        if vehicle_ids.is_empty() {
            return HashMap::new();
        }

        // Step 1: 批量尝试 Redis 缓存
        let mut result: HashMap<i32, VehicleGpsData> = HashMap::with_capacity(vehicle_ids.len());
        let mut missed_ids: Vec<i32> = Vec::new();

        for &vid in vehicle_ids {
            let key = format!("vehicle:gps_data:{}", vid);
            match crate::redis::get_cache::<VehicleGpsData>(&key).await {
                Ok(Some(gps)) => {
                    result.insert(vid, gps);
                },
                _ => {
                    missed_ids.push(vid);
                },
            }
        }

        // Step 2: 缓存全部命中，直接返回
        if missed_ids.is_empty() {
            return result;
        }

        // Step 3: 缓存未命中的走 DB 查询
        let db_data = self
            .vehicle_repository
            .get_vehicle_gps_data(&missed_ids)
            .await;

        // Step 4: 回填 Redis 缓存 + 合并结果
        for &vid in &missed_ids {
            if let Some(gps) = db_data.get(&vid) {
                let key = format!("vehicle:gps_data:{}", vid);
                let _ = crate::redis::set_cache(&key, gps, 15).await;
                result.insert(vid, gps.clone());
            }
        }

        result
    }
}
