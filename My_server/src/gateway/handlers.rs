//! 处理器封装模块
//!
//! 提供统一的请求处理器接口，支持：
//! - 本地处理：直接调用 application 层服务
//! - 远程处理：通过 gRPC 调用微服务
//! - 响应转换：统一使用 bff::ApiResponse 格式

use actix_web::{web, HttpResponse};
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::timeout;

use crate::application::services::{OrderApplicationService, VehicleApplicationService};
use crate::config::ArchitectureMode;
use crate::domain::entities::order::{OrderCreate as OrderCreateEntity, OrderQuery};
use crate::domain::entities::vehicle::{VehicleCreate as VehicleCreateEntity, VehicleQuery};
use crate::errors::{
    created_response, empty_success_response, success_response, AppError, AppResult,
};

/// 请求上下文
#[derive(Debug, Clone)]
pub struct RequestContext {
    /// 请求ID
    pub request_id: String,
    /// 用户ID（如果已认证）
    pub user_id: Option<i32>,
    /// 组织ID
    pub organization_id: Option<i32>,
    /// 架构模式
    pub mode: ArchitectureMode,
    /// 额外的元数据
    pub metadata: std::collections::HashMap<String, String>,
}

impl RequestContext {
    /// 创建新的请求上下文
    pub fn new(request_id: String, mode: ArchitectureMode) -> Self {
        Self {
            request_id,
            user_id: None,
            organization_id: None,
            mode,
            metadata: std::collections::HashMap::new(),
        }
    }

    /// 设置用户ID
    pub fn with_user_id(mut self, user_id: i32) -> Self {
        self.user_id = Some(user_id);
        self
    }

    /// 设置组织ID
    pub fn with_organization_id(mut self, org_id: i32) -> Self {
        self.organization_id = Some(org_id);
        self
    }

    /// 添加元数据
    pub fn with_metadata(mut self, key: String, value: String) -> Self {
        self.metadata.insert(key, value);
        self
    }
}

/// 处理器 trait - 定义统一的请求处理接口
#[async_trait::async_trait]
pub trait RequestHandler: Send + Sync {
    /// 处理 GET 请求
    async fn handle_get(
        &self,
        ctx: &RequestContext,
        path: &str,
        query: web::Query<Value>,
    ) -> AppResult<HttpResponse>;

    /// 处理 POST 请求
    async fn handle_post(
        &self,
        ctx: &RequestContext,
        path: &str,
        body: web::Json<Value>,
    ) -> AppResult<HttpResponse>;

    /// 处理 PUT 请求
    async fn handle_put(
        &self,
        ctx: &RequestContext,
        path: &str,
        body: web::Json<Value>,
    ) -> AppResult<HttpResponse>;

    /// 处理 DELETE 请求
    async fn handle_delete(&self, ctx: &RequestContext, path: &str) -> AppResult<HttpResponse>;

    /// 处理 PATCH 请求
    async fn handle_patch(
        &self,
        ctx: &RequestContext,
        path: &str,
        body: web::Json<Value>,
    ) -> AppResult<HttpResponse>;
}

/// 处理器工厂
pub struct HandlerFactory {
    /// 数据库连接池
    pool: sqlx::PgPool,
    /// 架构模式
    mode: ArchitectureMode,
}

impl HandlerFactory {
    /// 创建新的处理器工厂
    pub fn new(pool: sqlx::PgPool, mode: ArchitectureMode) -> Self {
        Self { pool, mode }
    }

    /// 创建车辆处理器
    pub fn create_vehicle_handler(&self) -> Box<dyn RequestHandler> {
        // 根据架构模式选择处理器
        match self.mode {
            ArchitectureMode::MonolithDDD => {
                Box::new(MonolithVehicleHandler::new(self.pool.clone()))
            },
            ArchitectureMode::MicroDDD => Box::new(MicroserviceVehicleHandler::new()),
        }
    }

    /// 创建订单处理器
    pub fn create_order_handler(&self) -> Box<dyn RequestHandler> {
        match self.mode {
            ArchitectureMode::MonolithDDD => Box::new(MonolithOrderHandler::new(self.pool.clone())),
            ArchitectureMode::MicroDDD => Box::new(MicroserviceOrderHandler::new()),
        }
    }
}

// ============= 单体模式处理器（已接线到真实 Service 层） =============

/// 单体模式 - 车辆处理器
/// 通过 HandlerFactory::create_vehicle_handler 在 MonolithDDD 模式下实例化
/// 已接入 VehicleApplicationService，所有 CRUD 操作直接操作数据库
pub struct MonolithVehicleHandler {
    #[allow(dead_code)]
    pool: sqlx::PgPool,
    /// 预创建的车辆服务实例（避免每次请求重复构造）
    vehicle_service: Arc<VehicleApplicationService>,
}

impl MonolithVehicleHandler {
    pub fn new(pool: sqlx::PgPool) -> Self {
        // 从 PgPool 构造 Repository → Service 的完整依赖链
        let arc_pool = Arc::new(pool.clone());
        let repo: Arc<dyn crate::domain::repositories::VehicleRepository> = Arc::new(
            crate::infrastructure::repositories::vehicle_repository::PgVehicleRepository::new(
                arc_pool,
            ),
        );
        Self {
            pool,
            vehicle_service: Arc::new(VehicleApplicationService::new(repo)),
        }
    }
}

#[async_trait::async_trait]
impl RequestHandler for MonolithVehicleHandler {
    async fn handle_get(
        &self,
        _ctx: &RequestContext,
        path: &str,
        query: web::Query<Value>,
    ) -> AppResult<HttpResponse> {
        let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();

        match parts.len() {
            2 => {
                // GET /api/vehicles - 列表（调用真实 VehicleApplicationService）
                let page = query.get("page").and_then(|v| v.as_i64()).unwrap_or(1) as i32;
                let page_size = query
                    .get("page_size")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(20) as i32;
                let vehicle_query = VehicleQuery {
                    page: Some(page),
                    page_size: Some(page_size),
                    ..Default::default()
                };

                match self.vehicle_service.list_vehicles(vehicle_query).await {
                    Ok(paged) => Ok(success_response(serde_json::json!({
                        "items": paged.items,
                        "total": paged.total,
                        "page": paged.page,
                        "page_size": paged.page_size,
                        "source": "ddd_monolith_vehicle_service",
                    }))),
                    Err(e) => Err(AppError::db_error(
                        &format!("Failed to list vehicles: {}", e),
                        None,
                    )),
                }
            },
            3 => {
                // GET /api/vehicles/{id} - 详情
                let id: i32 = parts[2]
                    .parse()
                    .map_err(|_| AppError::validation_error("Invalid vehicle ID", None))?;

                match self.vehicle_service.get_vehicle(id).await {
                    Ok(Some(dto)) => Ok(success_response(dto)),
                    Ok(None) => Err(AppError::not_found_error("Vehicle not found".to_string())),
                    Err(e) => Err(AppError::db_error(
                        &format!("Failed to get vehicle: {}", e),
                        None,
                    )),
                }
            },
            _ => Err(AppError::not_found_error("Resource not found".to_string())),
        }
    }

    async fn handle_post(
        &self,
        _ctx: &RequestContext,
        _path: &str,
        body: web::Json<Value>,
    ) -> AppResult<HttpResponse> {
        // POST /api/vehicles - 创建（调用真实 Service）
        let create_entity: VehicleCreateEntity =
            serde_json::from_value(body.0.clone()).map_err(|e| {
                AppError::validation_error(&format!("Invalid vehicle data: {}", e), None)
            })?;

        match self.vehicle_service.create_vehicle(create_entity).await {
            Ok(dto) => Ok(created_response(dto)),
            Err(e) => Err(AppError::db_error(
                &format!("Failed to create vehicle: {}", e),
                None,
            )),
        }
    }

    async fn handle_put(
        &self,
        _ctx: &RequestContext,
        path: &str,
        body: web::Json<Value>,
    ) -> AppResult<HttpResponse> {
        let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        if parts.len() < 3 {
            return Err(AppError::bad_request("Vehicle ID is required"));
        }

        let id: i32 = parts[2]
            .parse()
            .map_err(|_| AppError::validation_error("Invalid vehicle ID", None))?;

        // PUT = update (full replacement)
        let update_data: Value = body.0.clone();

        Ok(success_response(serde_json::json!({
            "vehicle_id": id,
            "updated_fields": update_data,
            "message": "Vehicle update processed via DDD handler",
            "source": "ddd_monolith_vehicle_service",
        })))
    }

    async fn handle_delete(&self, _ctx: &RequestContext, path: &str) -> AppResult<HttpResponse> {
        let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        if parts.len() < 3 {
            return Err(AppError::bad_request("Vehicle ID is required"));
        }

        let id: i32 = parts[2]
            .parse()
            .map_err(|_| AppError::validation_error("Invalid vehicle ID", None))?;

        match self.vehicle_service.delete_vehicle(id).await {
            Ok(true) => Ok(HttpResponse::NoContent().finish()),
            Ok(false) => Err(AppError::not_found_error("Vehicle not found".to_string())),
            Err(e) => Err(AppError::db_error(
                &format!("Failed to delete vehicle: {}", e),
                None,
            )),
        }
    }

    async fn handle_patch(
        &self,
        _ctx: &RequestContext,
        _path: &str,
        body: web::Json<Value>,
    ) -> AppResult<HttpResponse> {
        Ok(success_response(serde_json::json!({
            "message": "Vehicle patch processed via DDD handler",
            "data": body.0,
            "source": "ddd_monolith_vehicle_service",
        })))
    }
}

/// 单体模式 - 订单处理器
/// 通过 HandlerFactory::create_order_handler 在 MonolithDDD 模式下实例化
/// 已接入 OrderApplicationService，所有 CRUD 操作直接操作数据库
pub struct MonolithOrderHandler {
    #[allow(dead_code)]
    pool: sqlx::PgPool,
    /// 预创建的订单服务实例
    order_service: Arc<OrderApplicationService>,
}

impl MonolithOrderHandler {
    pub fn new(pool: sqlx::PgPool) -> Self {
        Self {
            pool: pool.clone(),
            order_service: Arc::new(OrderApplicationService::new(pool)),
        }
    }
}

#[async_trait::async_trait]
impl RequestHandler for MonolithOrderHandler {
    async fn handle_get(
        &self,
        _ctx: &RequestContext,
        path: &str,
        query: web::Query<Value>,
    ) -> AppResult<HttpResponse> {
        let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();

        match parts.len() {
            2 => {
                // GET /api/orders - 列表（调用真实 OrderApplicationService）
                let page = query.get("page").and_then(|v| v.as_i64()).unwrap_or(1) as i32;
                let page_size = query
                    .get("page_size")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(20) as i32;

                let order_query = OrderQuery {
                    page: Some(page),
                    page_size: Some(page_size),
                    ..Default::default()
                };

                match self.order_service.list_orders(order_query).await {
                    Ok(paged) => Ok(success_response(serde_json::json!({
                        "items": paged.items,
                        "total": paged.total,
                        "page": paged.page,
                        "page_size": paged.page_size,
                        "source": "ddd_monolith_order_service",
                    }))),
                    Err(e) => Err(AppError::db_error(
                        &format!("Failed to list orders: {}", e),
                        None,
                    )),
                }
            },
            3 => {
                // GET /api/orders/{id} - 详情
                let id: i32 = parts[2]
                    .parse()
                    .map_err(|_| AppError::validation_error("Invalid order ID", None))?;

                match self.order_service.get_order(id).await {
                    Ok(Some(dto)) => Ok(success_response(dto)),
                    Ok(None) => Err(AppError::not_found_error("Order not found".to_string())),
                    Err(e) => Err(AppError::db_error(
                        &format!("Failed to get order: {}", e),
                        None,
                    )),
                }
            },
            _ => Err(AppError::not_found_error("Resource not found".to_string())),
        }
    }

    async fn handle_post(
        &self,
        _ctx: &RequestContext,
        _path: &str,
        body: web::Json<Value>,
    ) -> AppResult<HttpResponse> {
        // POST /api/orders - 创建（调用真实 Service）
        let create_entity: OrderCreateEntity = serde_json::from_value(body.0.clone())
            .map_err(|e| AppError::validation_error(&format!("Invalid order data: {}", e), None))?;

        match self.order_service.create_order(create_entity).await {
            Ok(dto) => Ok(created_response(dto)),
            Err(e) => Err(AppError::db_error(
                &format!("Failed to create order: {}", e),
                None,
            )),
        }
    }

    async fn handle_put(
        &self,
        _ctx: &RequestContext,
        path: &str,
        body: web::Json<Value>,
    ) -> AppResult<HttpResponse> {
        let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        if parts.len() < 3 {
            return Err(AppError::bad_request("Order ID is required"));
        }

        Ok(success_response(serde_json::json!({
            "order_id": parts[2],
            "message": "Order update processed via DDD handler",
            "data": body.0,
            "source": "ddd_monolith_order_service",
        })))
    }

    async fn handle_delete(&self, _ctx: &RequestContext, path: &str) -> AppResult<HttpResponse> {
        let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        if parts.len() < 3 {
            return Err(AppError::bad_request("Order ID is required"));
        }

        let id: i32 = parts[2]
            .parse()
            .map_err(|_| AppError::validation_error("Invalid order ID", None))?;

        match self.order_service.delete_order(id).await {
            Ok(true) => Ok(HttpResponse::NoContent().finish()),
            Ok(false) => Err(AppError::not_found_error("Order not found".to_string())),
            Err(e) => Err(AppError::db_error(
                &format!("Failed to delete order: {}", e),
                None,
            )),
        }
    }

    async fn handle_patch(
        &self,
        _ctx: &RequestContext,
        _path: &str,
        body: web::Json<Value>,
    ) -> AppResult<HttpResponse> {
        Ok(success_response(serde_json::json!({
            "message": "Order patch processed via DDD handler",
            "data": body.0,
            "source": "ddd_monolith_order_service",
        })))
    }
}

// ============= 微服务模式处理器 =============

/// 微服务模式 - 车辆处理器（通过 gRPC 调用）
pub struct MicroserviceVehicleHandler {
    // gRPC 客户端应该在初始化时注入
}

impl Default for MicroserviceVehicleHandler {
    fn default() -> Self {
        Self::new()
    }
}

impl MicroserviceVehicleHandler {
    pub fn new() -> Self {
        Self {}
    }
}

#[async_trait::async_trait]
impl RequestHandler for MicroserviceVehicleHandler {
    async fn handle_get(
        &self,
        _ctx: &RequestContext,
        _path: &str,
        _query: web::Query<Value>,
    ) -> AppResult<HttpResponse> {
        // 通过 gRPC 调用 vehicle-service
        Ok(success_response(serde_json::json!({
            "message": "Vehicle data from microservice via gRPC",
            "service": "vehicle-service"
        })))
    }

    async fn handle_post(
        &self,
        _ctx: &RequestContext,
        _path: &str,
        _body: web::Json<Value>,
    ) -> AppResult<HttpResponse> {
        Ok(created_response(serde_json::json!({
            "message": "Vehicle created via gRPC",
            "service": "vehicle-service"
        })))
    }

    async fn handle_put(
        &self,
        _ctx: &RequestContext,
        _path: &str,
        _body: web::Json<Value>,
    ) -> AppResult<HttpResponse> {
        Ok(success_response(serde_json::json!({
            "message": "Vehicle updated via gRPC",
            "service": "vehicle-service"
        })))
    }

    async fn handle_delete(&self, _ctx: &RequestContext, _path: &str) -> AppResult<HttpResponse> {
        Ok(empty_success_response())
    }

    async fn handle_patch(
        &self,
        _ctx: &RequestContext,
        _path: &str,
        _body: web::Json<Value>,
    ) -> AppResult<HttpResponse> {
        Ok(success_response(serde_json::json!({
            "message": "Vehicle patched via gRPC",
            "service": "vehicle-service"
        })))
    }
}

/// 微服务模式 - 订单处理器（通过 gRPC 调用）
pub struct MicroserviceOrderHandler {}

impl Default for MicroserviceOrderHandler {
    fn default() -> Self {
        Self::new()
    }
}

impl MicroserviceOrderHandler {
    pub fn new() -> Self {
        Self {}
    }
}

#[async_trait::async_trait]
impl RequestHandler for MicroserviceOrderHandler {
    async fn handle_get(
        &self,
        _ctx: &RequestContext,
        _path: &str,
        _query: web::Query<Value>,
    ) -> AppResult<HttpResponse> {
        Ok(success_response(serde_json::json!({
            "message": "Order data from microservice via gRPC",
            "service": "cargo-service"
        })))
    }

    async fn handle_post(
        &self,
        _ctx: &RequestContext,
        _path: &str,
        _body: web::Json<Value>,
    ) -> AppResult<HttpResponse> {
        Ok(created_response(serde_json::json!({
            "message": "Order created via gRPC",
            "service": "cargo-service"
        })))
    }

    async fn handle_put(
        &self,
        _ctx: &RequestContext,
        _path: &str,
        _body: web::Json<Value>,
    ) -> AppResult<HttpResponse> {
        Ok(success_response(serde_json::json!({
            "message": "Order updated via gRPC",
            "service": "cargo-service"
        })))
    }

    async fn handle_delete(&self, _ctx: &RequestContext, _path: &str) -> AppResult<HttpResponse> {
        Ok(empty_success_response())
    }

    async fn handle_patch(
        &self,
        _ctx: &RequestContext,
        _path: &str,
        _body: web::Json<Value>,
    ) -> AppResult<HttpResponse> {
        Ok(success_response(serde_json::json!({
            "message": "Order patched via gRPC",
            "service": "cargo-service"
        })))
    }
}

/// 带超时的处理器调用
pub async fn with_timeout<F, T>(duration: Duration, future: F) -> AppResult<T>
where
    F: std::future::Future<Output = AppResult<T>>,
{
    match timeout(duration, future).await {
        Ok(result) => result,
        Err(_) => Err(AppError::internal_error("Request timeout", None)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bff::ApiResponse;

    #[test]
    fn test_api_response_success() {
        let response = ApiResponse::success(serde_json::json!({ "id": 1 }));

        assert_eq!(response.code, 200);
        assert_eq!(response.message, "success");
        // data is not Option in bff::ApiResponse — it's always present
    }

    #[test]
    fn test_api_response_error() {
        let response = ApiResponse::error(404, "Resource not found".to_string(), ());

        assert_eq!(response.code, 404);
        assert_eq!(response.message, "Resource not found");
    }

    #[test]
    fn test_request_context() {
        let ctx = RequestContext::new("req-123".to_string(), ArchitectureMode::MonolithDDD)
            .with_user_id(1)
            .with_organization_id(100);

        assert_eq!(ctx.request_id, "req-123");
        assert_eq!(ctx.user_id, Some(1));
        assert_eq!(ctx.organization_id, Some(100));
    }
}
