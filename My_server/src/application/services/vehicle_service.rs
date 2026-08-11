//! 车辆应用服务

use async_trait::async_trait;
use std::sync::Arc;

use crate::application::{
    dto::{VehicleDto, VehicleSummaryDto},
    ApplicationService, PagedResult,
};
use crate::domain::entities::vehicle::{VehicleCreate, VehicleQuery, VehicleUpdate};
use crate::domain::repositories::VehicleRepository;
use crate::errors::AppError;
use crate::errors::AppResult;

/// 车辆应用服务
pub struct VehicleApplicationService {
    repository: Arc<dyn VehicleRepository>,
}

impl VehicleApplicationService {
    /// 创建服务实例
    pub fn new(repository: Arc<dyn VehicleRepository>) -> Self {
        Self { repository }
    }

    /// 创建车辆
    pub async fn create_vehicle(&self, vehicle: VehicleCreate) -> AppResult<VehicleDto> {
        let vehicle = self.repository.create_vehicle(vehicle).await?;
        Ok(VehicleDto::from(vehicle))
    }

    /// 更新车辆
    pub async fn update_vehicle(
        &self,
        vehicle_id: i32,
        vehicle: VehicleUpdate,
    ) -> AppResult<Option<VehicleDto>> {
        let result = self.repository.update_vehicle(vehicle_id, vehicle).await?;
        Ok(result.map(VehicleDto::from))
    }

    /// 删除车辆
    pub async fn delete_vehicle(&self, vehicle_id: i32) -> AppResult<bool> {
        self.repository
            .delete_vehicle(vehicle_id)
            .await
            .map_err(AppError::from)
    }

    /// 获取单个车辆
    pub async fn get_vehicle(&self, vehicle_id: i32) -> AppResult<Option<VehicleDto>> {
        let result = self.repository.get_vehicle(vehicle_id).await?;
        Ok(result.map(VehicleDto::from))
    }

    /// 获取车辆列表
    pub async fn list_vehicles(&self, query: VehicleQuery) -> AppResult<PagedResult<VehicleDto>> {
        tracing::info!(
            "[DEBUG] list_vehicles called with query: page={:?}, page_size={:?}",
            query.page,
            query.page_size
        );

        let result = self.repository.get_vehicles(query.clone()).await;

        match &result {
            Ok((vehicles, total)) => {
                tracing::info!(
                    "[DEBUG] Repository returned {} vehicles, total={}",
                    vehicles.len(),
                    total
                );
            },
            Err(e) => {
                tracing::error!("[DEBUG] Repository error: {:?}", e);
            },
        }

        let (vehicles, total) = result?;

        let items: Vec<VehicleDto> = vehicles.into_iter().map(VehicleDto::from).collect();

        let page = query.page.unwrap_or(1);
        let page_size = query.page_size.unwrap_or(20);

        Ok(PagedResult::new(items, total, page, page_size))
    }

    /// 获取车辆简要列表
    pub async fn list_vehicles_summary(
        &self,
        query: VehicleQuery,
    ) -> AppResult<PagedResult<VehicleSummaryDto>> {
        let (vehicles, total) = self.repository.get_vehicles(query.clone()).await?;

        let items: Vec<VehicleSummaryDto> =
            vehicles.into_iter().map(VehicleSummaryDto::from).collect();

        let page = query.page.unwrap_or(1);
        let page_size = query.page_size.unwrap_or(20);

        Ok(PagedResult::new(items, total, page, page_size))
    }

    /// 批量获取车辆
    pub async fn get_vehicles_batch(&self, vehicle_ids: &[i32]) -> AppResult<Vec<VehicleDto>> {
        let vehicles = self.repository.get_vehicles_batch(vehicle_ids).await?;
        Ok(vehicles.into_iter().map(VehicleDto::from).collect())
    }
}

#[async_trait]
impl ApplicationService for VehicleApplicationService {
    fn name(&self) -> &str {
        "VehicleApplicationService"
    }

    async fn initialize(&self) -> AppResult<()> {
        Ok(())
    }
}

/// 车辆服务 trait（用于依赖注入）
#[async_trait]
pub trait VehicleService: Send + Sync {
    /// 创建车辆
    async fn create(&self, vehicle: VehicleCreate) -> AppResult<VehicleDto>;

    /// 更新车辆
    async fn update(
        &self,
        vehicle_id: i32,
        vehicle: VehicleUpdate,
    ) -> AppResult<Option<VehicleDto>>;

    /// 删除车辆
    async fn delete(&self, vehicle_id: i32) -> AppResult<bool>;

    /// 获取单个车辆
    async fn get(&self, vehicle_id: i32) -> AppResult<Option<VehicleDto>>;

    /// 获取车辆列表
    async fn list(&self, query: VehicleQuery) -> AppResult<PagedResult<VehicleDto>>;
}

#[async_trait]
impl VehicleService for VehicleApplicationService {
    async fn create(&self, vehicle: VehicleCreate) -> AppResult<VehicleDto> {
        self.create_vehicle(vehicle).await
    }

    async fn update(
        &self,
        vehicle_id: i32,
        vehicle: VehicleUpdate,
    ) -> AppResult<Option<VehicleDto>> {
        self.update_vehicle(vehicle_id, vehicle).await
    }

    async fn delete(&self, vehicle_id: i32) -> AppResult<bool> {
        self.delete_vehicle(vehicle_id).await
    }

    async fn get(&self, vehicle_id: i32) -> AppResult<Option<VehicleDto>> {
        self.get_vehicle(vehicle_id).await
    }

    async fn list(&self, query: VehicleQuery) -> AppResult<PagedResult<VehicleDto>> {
        self.list_vehicles(query).await
    }
}
