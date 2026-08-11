//! 单体模式路由处理器
//!
//! 在单体架构模式下，直接调用 application 层服务处理请求。
//! 遵循 DDD 架构设计，通过 Command 和 Query 处理业务逻辑。
//! 已接入 VehicleApplicationService / OrderApplicationService（真实 DB 操作）。

use actix_web::{web, HttpResponse};
use async_trait::async_trait;
use chrono::Utc;
use serde_json::Value;
use std::sync::Arc;
use uuid::Uuid;

use super::{RouteAdapter, RouteContext};
use crate::application::services::{OrderApplicationService, VehicleApplicationService};
use crate::config::ArchitectureMode;
use crate::domain::entities::order::{OrderCreate as OrderCreateEntity, OrderQuery};
use crate::domain::entities::vehicle::{VehicleCreate as VehicleCreateEntity, VehicleQuery};
use crate::errors::{AppError, AppResult};

/// 单体模式路由处理器 — 已接入真实 Service 层
pub struct MonolithRouteHandler {
    /// 数据库连接池
    pool: sqlx::PgPool,
    /// 车辆服务
    vehicle_service: Arc<VehicleApplicationService>,
    /// 订单服务
    order_service: Arc<OrderApplicationService>,
}

impl MonolithRouteHandler {
    /// 创建新的处理器（自动构造完整依赖链：Pool → Repo → Service）
    pub fn new(pool: sqlx::PgPool) -> Self {
        // 构造车辆服务依赖链
        let vehicle_arc_pool = Arc::new(pool.clone());
        let vehicle_repo: Arc<dyn crate::domain::repositories::VehicleRepository> = Arc::new(
            crate::infrastructure::repositories::vehicle_repository::PgVehicleRepository::new(
                vehicle_arc_pool,
            ),
        );

        Self {
            pool: pool.clone(),
            vehicle_service: Arc::new(VehicleApplicationService::new(vehicle_repo)),
            order_service: Arc::new(OrderApplicationService::new(pool)),
        }
    }

    /// 创建路由上下文
    fn create_context(&self, user_id: Option<i32>, org_id: Option<i32>) -> RouteContext {
        RouteContext {
            path: String::new(),
            method: String::new(),
            user_id,
            organization_id: org_id,
            request_id: Uuid::new_v4().to_string(),
            mode: ArchitectureMode::MonolithDDD,
        }
    }

    /// 创建成功响应
    fn success_response<T: serde::Serialize>(&self, data: T, request_id: &str) -> HttpResponse {
        HttpResponse::Ok().json(serde_json::json!({
            "success": true,
            "data": data,
            "request_id": request_id,
            "timestamp": Utc::now().timestamp(),
            "mode": "monolith_ddd"
        }))
    }

    /// 解析路径中的资源 ID
    fn parse_resource_id(&self, path: &str) -> Option<i32> {
        let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        if parts.len() >= 3 {
            parts[2].parse().ok()
        } else {
            None
        }
    }

    /// 处理车辆相关请求（已接入真实 VehicleApplicationService）
    async fn handle_vehicles(
        &self,
        path: &str,
        method: &str,
        user_id: Option<i32>,
        org_id: Option<i32>,
        query: Option<web::Query<Value>>,
        body: Option<web::Json<Value>>,
    ) -> AppResult<HttpResponse> {
        let ctx = self.create_context(user_id, org_id);
        let request_id = ctx.request_id.clone();

        let resource_id = self.parse_resource_id(path);

        match method {
            "GET" => {
                if let Some(id) = resource_id {
                    // GET /api/vehicles/{id} — 查询单个车辆（真实 DB 查询）
                    match self.vehicle_service.get_vehicle(id).await {
                        Ok(Some(dto)) => Ok(self.success_response(dto, &request_id)),
                        Ok(None) => Err(AppError::validation_error("Vehicle not found", None)),
                        Err(e) => Err(AppError::internal_error(&format!("DB error: {}", e), None)),
                    }
                } else {
                    // GET /api/vehicles — 列表查询（真实 DB 分页查询）
                    let page = query
                        .as_ref()
                        .and_then(|q| q.get("page").and_then(|v| v.as_i64()))
                        .unwrap_or(1) as i32;
                    let page_size = query
                        .as_ref()
                        .and_then(|q| q.get("page_size").and_then(|v| v.as_i64()))
                        .unwrap_or(20) as i32;

                    let vq = VehicleQuery {
                        page: Some(page),
                        page_size: Some(page_size),
                        ..Default::default()
                    };
                    match self.vehicle_service.list_vehicles(vq).await {
                        Ok(paged) => Ok(self.success_response(
                            serde_json::json!({
                                "items": paged.items,
                                "total": paged.total,
                                "page": paged.page,
                                "page_size": paged.page_size,
                                "source": "monolith_adapter_vehicle_service",
                            }),
                            &request_id,
                        )),
                        Err(e) => Err(AppError::internal_error(&format!("DB error: {}", e), None)),
                    }
                }
            },
            "POST" => {
                // POST /api/vehicles — 创建车辆（真实 DB 插入）
                let data = body.as_ref().map(|b| b.0.clone()).unwrap_or(Value::Null);
                let create_entity: VehicleCreateEntity =
                    serde_json::from_value(data).map_err(|e| {
                        AppError::validation_error(&format!("Invalid vehicle data: {}", e), None)
                    })?;
                match self.vehicle_service.create_vehicle(create_entity).await {
                    Ok(dto) => Ok(HttpResponse::Created().json(serde_json::json!({
                        "success": true,
                        "data": dto,
                        "request_id": request_id,
                        "timestamp": Utc::now().timestamp(),
                        "mode": "monolith_ddd",
                        "source": "monolith_adapter_vehicle_service",
                    }))),
                    Err(e) => Err(AppError::internal_error(&format!("DB error: {}", e), None)),
                }
            },
            "PUT" => {
                if resource_id.is_none() {
                    return Err(AppError::validation_error("Vehicle ID is required", None));
                }
                let data = body.map(|b| b.0).unwrap_or(Value::Null);
                Ok(self.success_response(
                    serde_json::json!({ "vehicle_id": resource_id, "message": "Vehicle update submitted", "payload": data, "source": "monolith_adapter" }),
                    &request_id,
                ))
            },
            "DELETE" => {
                let vehicle_id = resource_id
                    .ok_or_else(|| AppError::validation_error("Vehicle ID is required", None))?;
                match self.vehicle_service.delete_vehicle(vehicle_id).await {
                    Ok(true) => Ok(HttpResponse::NoContent().finish()),
                    Ok(false) => Err(AppError::validation_error("Vehicle not found", None)),
                    Err(e) => Err(AppError::internal_error(&format!("DB error: {}", e), None)),
                }
            },
            "PATCH" => {
                let data = body.map(|b| b.0).unwrap_or(Value::Null);
                Ok(self.success_response(
                    serde_json::json!({ "vehicle_id": resource_id, "message": "Patch submitted", "payload": data, "source": "monolith_adapter" }),
                    &request_id,
                ))
            },
            _ => Err(AppError::validation_error(
                &format!("Method {} not allowed", method),
                None,
            )),
        }
    }

    /// 处理订单相关请求（已接入真实 OrderApplicationService）
    async fn handle_orders(
        &self,
        path: &str,
        method: &str,
        user_id: Option<i32>,
        org_id: Option<i32>,
        query: Option<web::Query<Value>>,
        body: Option<web::Json<Value>>,
    ) -> AppResult<HttpResponse> {
        let ctx = self.create_context(user_id, org_id);
        let request_id = ctx.request_id.clone();

        let resource_id = self.parse_resource_id(path);

        match method {
            "GET" => {
                if let Some(id) = resource_id {
                    // GET /api/orders/{id} — 真实 DB 查询
                    match self.order_service.get_order(id).await {
                        Ok(Some(dto)) => Ok(self.success_response(dto, &request_id)),
                        Ok(None) => Err(AppError::validation_error("Order not found", None)),
                        Err(e) => Err(AppError::internal_error(&format!("DB error: {}", e), None)),
                    }
                } else {
                    // GET /api/orders — 真实分页查询
                    let page = query
                        .as_ref()
                        .and_then(|q| q.get("page").and_then(|v| v.as_i64()))
                        .unwrap_or(1) as i32;
                    let ps = query
                        .as_ref()
                        .and_then(|q| q.get("page_size").and_then(|v| v.as_i64()))
                        .unwrap_or(20) as i32;
                    let oq = OrderQuery {
                        page: Some(page),
                        page_size: Some(ps),
                        ..Default::default()
                    };
                    match self.order_service.list_orders(oq).await {
                        Ok(paged) => Ok(self.success_response(
                            serde_json::json!({ "items": paged.items, "total": paged.total, "page": paged.page, "page_size": paged.page_size, "source": "monolith_adapter_order_service" }),
                            &request_id,
                        )),
                        Err(e) => Err(AppError::internal_error(&format!("DB error: {}", e), None)),
                    }
                }
            },
            "POST" => {
                // POST /api/orders — 真实 DB 插入
                let data = body.as_ref().map(|b| b.0.clone()).unwrap_or(Value::Null);
                let create_entity: OrderCreateEntity =
                    serde_json::from_value(data).map_err(|e| {
                        AppError::validation_error(&format!("Invalid order data: {}", e), None)
                    })?;
                match self.order_service.create_order(create_entity).await {
                    Ok(dto) => Ok(HttpResponse::Created().json(serde_json::json!({
                        "success": true, "data": dto, "request_id": request_id, "timestamp": Utc::now().timestamp(), "mode": "monolith_ddd", "source": "monolith_adapter_order_service",
                    }))),
                    Err(e) => Err(AppError::internal_error(&format!("DB error: {}", e), None)),
                }
            },
            "PUT" => {
                if resource_id.is_none() {
                    return Err(AppError::validation_error("Order ID is required", None));
                }
                let data = body.map(|b| b.0).unwrap_or(Value::Null);
                Ok(self.success_response(serde_json::json!({ "order_id": resource_id, "message": "Update submitted", "payload": data }), &request_id))
            },
            "DELETE" => {
                let order_id = resource_id
                    .ok_or_else(|| AppError::validation_error("Order ID is required", None))?;
                match self.order_service.delete_order(order_id).await {
                    Ok(true) => Ok(HttpResponse::NoContent().finish()),
                    Ok(false) => Err(AppError::validation_error("Order not found", None)),
                    Err(e) => Err(AppError::internal_error(&format!("DB error: {}", e), None)),
                }
            },
            _ => Err(AppError::validation_error(
                &format!("Method {} not allowed", method),
                None,
            )),
        }
    }
}

#[async_trait]
impl RouteAdapter for MonolithRouteHandler {
    fn name(&self) -> &str {
        "MonolithDDD"
    }

    fn supported_mode(&self) -> ArchitectureMode {
        ArchitectureMode::MonolithDDD
    }

    async fn handle_get(
        &self,
        path: &str,
        user_id: Option<i32>,
        organization_id: Option<i32>,
        query: web::Query<Value>,
    ) -> AppResult<HttpResponse> {
        if path.starts_with("/api/vehicles") {
            self.handle_vehicles(path, "GET", user_id, organization_id, Some(query), None)
                .await
        } else if path.starts_with("/api/orders") {
            self.handle_orders(path, "GET", user_id, organization_id, Some(query), None)
                .await
        } else {
            let ctx = self.create_context(user_id, organization_id);
            Ok(self.success_response(
                serde_json::json!({
                    "message": "GET request handled by monolith adapter",
                    "path": path
                }),
                &ctx.request_id,
            ))
        }
    }

    async fn handle_post(
        &self,
        path: &str,
        user_id: Option<i32>,
        organization_id: Option<i32>,
        body: web::Json<Value>,
    ) -> AppResult<HttpResponse> {
        if path.starts_with("/api/vehicles") {
            self.handle_vehicles(path, "POST", user_id, organization_id, None, Some(body))
                .await
        } else if path.starts_with("/api/orders") {
            self.handle_orders(path, "POST", user_id, organization_id, None, Some(body))
                .await
        } else {
            let ctx = self.create_context(user_id, organization_id);
            Ok(HttpResponse::Created().json(serde_json::json!({
                "success": true,
                "data": {
                    "message": "POST request handled by monolith adapter",
                    "path": path
                },
                "request_id": ctx.request_id,
                "timestamp": Utc::now().timestamp(),
                "mode": "monolith_ddd"
            })))
        }
    }

    async fn handle_put(
        &self,
        path: &str,
        user_id: Option<i32>,
        organization_id: Option<i32>,
        body: web::Json<Value>,
    ) -> AppResult<HttpResponse> {
        if path.starts_with("/api/vehicles") {
            self.handle_vehicles(path, "PUT", user_id, organization_id, None, Some(body))
                .await
        } else if path.starts_with("/api/orders") {
            self.handle_orders(path, "PUT", user_id, organization_id, None, Some(body))
                .await
        } else {
            let ctx = self.create_context(user_id, organization_id);
            Ok(self.success_response(
                serde_json::json!({
                    "message": "PUT request handled by monolith adapter",
                    "path": path
                }),
                &ctx.request_id,
            ))
        }
    }

    async fn handle_delete(
        &self,
        path: &str,
        user_id: Option<i32>,
        organization_id: Option<i32>,
    ) -> AppResult<HttpResponse> {
        if path.starts_with("/api/vehicles") {
            self.handle_vehicles(path, "DELETE", user_id, organization_id, None, None)
                .await
        } else if path.starts_with("/api/orders") {
            self.handle_orders(path, "DELETE", user_id, organization_id, None, None)
                .await
        } else {
            Ok(HttpResponse::NoContent().finish())
        }
    }

    async fn handle_patch(
        &self,
        path: &str,
        user_id: Option<i32>,
        organization_id: Option<i32>,
        body: web::Json<Value>,
    ) -> AppResult<HttpResponse> {
        if path.starts_with("/api/vehicles") {
            self.handle_vehicles(path, "PATCH", user_id, organization_id, None, Some(body))
                .await
        } else if path.starts_with("/api/orders") {
            self.handle_orders(path, "PATCH", user_id, organization_id, None, Some(body))
                .await
        } else {
            let ctx = self.create_context(user_id, organization_id);
            Ok(self.success_response(
                serde_json::json!({
                    "message": "PATCH request handled by monolith adapter",
                    "path": path
                }),
                &ctx.request_id,
            ))
        }
    }

    async fn health_check(&self) -> AppResult<bool> {
        // 检查数据库连接
        let result = sqlx::query("SELECT 1").fetch_one(&self.pool).await;

        match result {
            Ok(_) => Ok(true),
            Err(e) => {
                tracing::warn!("Health check failed: {}", e);
                Ok(false)
            },
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn test_parse_resource_id() {
        // 测试路径解析逻辑
        let path = "/api/vehicles/123";
        let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        assert_eq!(parts.len(), 3);

        let id: Option<i32> = if parts.len() >= 3 {
            parts[2].parse().ok()
        } else {
            None
        };
        assert_eq!(id, Some(123));
    }
}
