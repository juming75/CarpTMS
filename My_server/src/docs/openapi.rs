//! / OpenAPI/Swagger文档配置
use utoipa::openapi::security::{HttpAuthScheme, HttpBuilder, SecurityScheme};
use utoipa::{Modify, OpenApi};
use utoipa_swagger_ui::SwaggerUi;

/// OpenAPI安全配置
#[derive(OpenApi)]
#[openapi(
    info(
        title = "CarpTMS API",
        description = r#"
# 交通运输管理系统API文档

## 概述
CarpTMS (Transportation Management System) 是一个功能完备的交通运输管理系统,
支持车辆监控、订单管理、称重数据采集、视频监控等多种功能。

## 认证
大部分API需要JWT Bearer Token认证。请在请求头中添加:
```
Authorization: Bearer <your_jwt_token>
```

## CSRF保护
所有非安全方法(POST/PUT/DELETE)需要提供CSRF Token:
- GET请求会设置 `csrf_token` Cookie
- 后续POST/PUT/DELETE请求需要在Header中添加 `X-CSRF-Token`

## 错误响应格式
所有错误响应统一格式:
```json
{
  "success": false,
  "error": "错误描述信息",
  "error_type": "错误类型"
}
```

## 成功响应格式
```json
{
  "success": true,
  "data": { ... }
}
```

## 分页
分页响应包含额外字段:
```json
{
  "success": true,
  "data": [...],
  "pagination": {
    "page": 1,
    "page_size": 20,
    "total": 100,
    "total_pages": 5
  }
}
```
"#,
        version = "1.0.0",
        contact(
            name = "CarpTMS Team",
            email = "support@carptms.com"
        ),
        license(
            name = "MIT",
            url = "https://opensource.org/licenses/MIT"
        )
    ),
    paths(
        // === 健康检查（health/handlers.rs）===
        crate::health::handlers::health_check,
        crate::health::handlers::readiness_check,
        crate::health::handlers::liveness_check,
        crate::health::handlers::metrics_endpoint,
        crate::health::handlers::enhanced_health_check,
        crate::health::handlers::health_history,
        crate::health::handlers::update_health_config,
        crate::health::handlers::get_health_config,

        // === 开放平台对接（admin）===
        crate::routes::admin::openapi_loading_points::get_loading_points,
        crate::routes::admin::openapi_platforms::get_openapi_platforms,
        crate::routes::admin::openapi_platforms::create_openapi_platform,
        crate::routes::admin::openapi_platforms::get_openapi_platform,
        crate::routes::admin::openapi_platforms::update_openapi_platform,
        crate::routes::admin::openapi_platforms::update_openapi_platform_status,
        crate::routes::admin::openapi_platforms::delete_openapi_platform,
        crate::routes::admin::openapi_platforms::push_data_to_platform,
        crate::routes::admin::openapi_platforms::push_data_to_all_platforms,
        crate::routes::admin::openapi_platforms::pull_data_from_endpoint,
        crate::routes::admin::openapi_platforms::test_platform_connection,
        crate::routes::admin::openapi_vehicles::get_openapi_vehicle,
        crate::routes::admin::openapi_vehicles::get_openapi_vehicle_track,
        crate::routes::admin::openapi_vehicles::get_openapi_online_vehicles,
        crate::routes::admin::openapi_vehicles::get_openapi_loading_report,

        // === 财务（cargo/finance）===
        crate::routes::cargo::finance::get_finance_costs,
        crate::routes::cargo::finance::create_finance_cost,
        crate::routes::cargo::finance::get_finance_cost,
        crate::routes::cargo::finance::update_finance_cost,
        crate::routes::cargo::finance::delete_finance_cost,
        crate::routes::cargo::finance::get_finance_invoices,
        crate::routes::cargo::finance::create_finance_invoice,
        crate::routes::cargo::finance::get_finance_invoice,
        crate::routes::cargo::finance::update_finance_invoice,
        crate::routes::cargo::finance::delete_finance_invoice,
        crate::routes::cargo::finance::get_finance_statistics,
        crate::routes::cargo::finance::export_finance_data,

        // === 订单（cargo/orders）===
        crate::routes::cargo::orders::get_orders,
        crate::routes::cargo::orders::get_order,
        crate::routes::cargo::orders::create_order,
        crate::routes::cargo::orders::update_order,
        crate::routes::cargo::orders::delete_order,
        crate::routes::cargo::orders::create_order_item,
        crate::routes::cargo::orders::update_order_item,
        crate::routes::cargo::orders::delete_order_item,
        crate::routes::cargo::orders::create_logistics_track,
        crate::routes::cargo::orders::update_logistics_track,
        crate::routes::cargo::orders::delete_logistics_track,
        crate::routes::cargo::orders::create_logistics_tracks_batch,
        crate::routes::cargo::orders::get_vehicle_tracks,

        // === 称重（cargo/weighing + weight_calibration）===
        crate::routes::cargo::weighing::get_weighing_data,
        crate::routes::cargo::weighing::create_weighing_data,
        crate::routes::cargo::weighing::get_weighing_history,
        crate::routes::cargo::weighing::get_weighing_data_by_id,
        crate::routes::cargo::weighing::update_weighing_data,
        crate::routes::cargo::weighing::delete_weighing_data,
        crate::routes::cargo::weight_calibration::get_calibrations,
        crate::routes::cargo::weight_calibration::create_calibration,
        crate::routes::cargo::weight_calibration::get_calibration,
        crate::routes::cargo::weight_calibration::update_calibration,
        crate::routes::cargo::weight_calibration::delete_calibration,
        crate::routes::cargo::weight_calibration::get_calibration_history,

        // === 设备（device/devices）===
        crate::routes::device::devices::get_devices,
        crate::routes::device::devices::create_device,
        crate::routes::device::devices::get_device,
        crate::routes::device::devices::update_device,
        crate::routes::device::devices::delete_device,
        crate::routes::device::devices::send_led_text,
        crate::routes::device::devices::send_load_params,
        crate::routes::device::devices::send_terminal_params,
        crate::routes::device::devices::send_gps_params,
        crate::routes::device::devices::send_comm_params,

        // === 地图（map/map_service）===
        crate::routes::map::map_service::get_map_metadata,

        // === 组织（organization）===
        crate::routes::organization::departments::get_departments,
        crate::routes::organization::departments::create_department,
        crate::routes::organization::departments::get_department,
        crate::routes::organization::departments::update_department,
        crate::routes::organization::departments::delete_department,
        crate::routes::organization::organizations::get_organizations,
        crate::routes::organization::organizations::create_organization,
        crate::routes::organization::organizations::get_organization,
        crate::routes::organization::organizations::update_organization,
        crate::routes::organization::organizations::update_organization_status,
        crate::routes::organization::organizations::delete_organization,
        crate::routes::organization::organization_settings::get_organization_settings,
        crate::routes::organization::organization_settings::update_organization_settings,
        crate::routes::organization::roles::get_roles,
        crate::routes::organization::roles::create_role,
        crate::routes::organization::roles::get_role,
        crate::routes::organization::roles::update_role,
        crate::routes::organization::roles::delete_role,
        crate::routes::organization::users::get_users,
        crate::routes::organization::users::create_user,
        crate::routes::organization::users::get_user,
        crate::routes::organization::users::update_user,
        crate::routes::organization::users::delete_user,
        crate::routes::organization::users::assign_user_permissions,

        // === 报表（reports）===
        crate::routes::reports::get_report_templates,
        crate::routes::reports::get_report_data,
        crate::routes::reports::generate_report,
        crate::routes::reports::export_report,
        crate::routes::reports::get_vehicle_history,
        crate::routes::reports::get_speed_filter,
        crate::routes::reports::get_parking_stats,
        crate::routes::reports::get_online_stats,
        crate::routes::reports::get_mileage_stats,
        crate::routes::reports::get_status_query,
        crate::routes::reports::get_alarm_records,
        crate::routes::reports::get_vehicle_info,
        crate::routes::reports::get_daily_event_report,
        crate::routes::reports::get_track_playback,
        crate::routes::reports::import_report,

        // === 数据同步（sync）===
        crate::routes::sync::execute_sync,
        crate::routes::sync::get_sync_status,
        crate::routes::sync::get_sync_history,
        crate::routes::sync::cancel_sync,
        crate::routes::sync::clean_sync_history,

        // === 系统（system）===
        crate::routes::system::services::get_services_status,
        crate::routes::system::services::start_service,
        crate::routes::system::services::stop_service,
        crate::routes::system::services::restart_service,
        crate::routes::system::settings::get_settings,
        crate::routes::system::settings::update_settings,
        crate::routes::system::settings::get_communication_settings,
        crate::routes::system::settings::update_communication_settings,
        crate::routes::system::settings::reset_settings,
        crate::routes::system::settings::get_org_config,
        crate::routes::system::settings::update_org_config,
        crate::routes::system::statistics::get_vehicle_statistics,
        crate::routes::system::statistics::get_device_statistics,
        crate::routes::system::statistics::get_weighing_statistics,
        crate::routes::system::statistics::get_safety_ranking,
        crate::routes::system::statistics::get_custom_statistics,
        crate::routes::system::system_monitor::get_system_status,
        crate::routes::system::system_monitor::get_processes,
        crate::routes::system::system_monitor::get_process_by_pid,
        crate::routes::system::system_monitor::get_system_load,
        crate::routes::system::system_monitor::get_memory_usage,

        // === 运输（transportation）===
        crate::routes::transportation::drivers::get_drivers,
        crate::routes::transportation::drivers::create_driver,
        crate::routes::transportation::drivers::get_driver,
        crate::routes::transportation::drivers::update_driver,
        crate::routes::transportation::drivers::delete_driver,
        crate::routes::transportation::vehicles::get_vehicles,
        crate::routes::transportation::vehicles::get_vehicle,
        crate::routes::transportation::vehicles::create_vehicle,
        crate::routes::transportation::vehicles::update_vehicle,
        crate::routes::transportation::vehicles::delete_vehicle,
        crate::routes::transportation::vehicle_groups::get_vehicle_groups,
        crate::routes::transportation::vehicle_groups::create_vehicle_group,
        crate::routes::transportation::vehicle_groups::get_vehicle_group,
        crate::routes::transportation::vehicle_groups::update_vehicle_group,
        crate::routes::transportation::vehicle_groups::delete_vehicle_group,
        crate::routes::transportation::vehicle_groups::get_vehicle_group_tree,

        // === BFF 实时推送 ===
        crate::bff::realtime::subscribe_vehicles,

        // 注：routes::deployment / routes::disaster_recovery 为 feature = "simulated"
        // 专用模拟端点，src/api/* 为未挂载的历史孤儿模块，均不纳入契约。
    ),
    components(
        schemas(
            // 通用响应信封
            crate::docs::ErrorResponse,
            crate::docs::PaginationInfo,
            crate::docs::HealthCheckResponse,
            crate::docs::ServiceStatus,
            crate::bff::models::ApiResponse<serde_json::Value>,
            crate::schemas::PagedResponse<serde_json::Value>,

            // 核心实体响应（前端 generate:api 类型锁定点）
            crate::schemas::VehicleResponse,
            crate::schemas::DriverResponse,
            crate::schemas::DeviceResponse,
            crate::schemas::UserResponse,
            crate::schemas::VehicleGroupResponse,

            // 组织域
            crate::domain::entities::department::DepartmentCreateRequest,
            crate::domain::entities::department::DepartmentUpdateRequest,
            crate::routes::organization::organizations::OrganizationUnitCreate,
            crate::routes::organization::organizations::OrganizationUnitUpdate,
            crate::application::services::role_service::RoleCreateRequest,
            crate::application::services::role_service::RoleUpdateRequest,
            crate::schemas::UserCreate,
            crate::schemas::UserUpdate,

            // 运输域
            crate::schemas::VehicleCreate,
            crate::schemas::VehicleUpdate,
            crate::schemas::VehicleGroupCreate,
            crate::schemas::VehicleGroupUpdate,
            crate::schemas::DriverCreate,
            crate::schemas::DriverUpdate,

            // 货物域（订单/财务/称重/标定）
            crate::domain::entities::order::OrderCreate,
            crate::domain::entities::order::OrderUpdate,
            crate::domain::entities::order::OrderItemCreate,
            crate::domain::entities::order::OrderItemUpdate,
            crate::schemas::LogisticsTrackCreate,
            crate::schemas::LogisticsTrackCreateBatch,
            crate::domain::entities::finance::FinanceCostCreate,
            crate::domain::entities::finance::FinanceCostUpdate,
            crate::domain::entities::finance::FinanceInvoiceCreate,
            crate::domain::entities::finance::FinanceInvoiceUpdate,
            crate::domain::entities::weighing_data::WeighingDataCreate,
            crate::schemas::CalibrationCreate,
            crate::schemas::CalibrationUpdate,

            // 设备域
            crate::schemas::DeviceCreate,
            crate::schemas::DeviceUpdate,
            crate::routes::device::devices::LedTextRequest,
            crate::routes::device::devices::LoadParamsRequest,
            crate::routes::device::devices::TerminalParamsRequest,
            crate::routes::device::devices::GpsParamsRequest,
            crate::routes::device::devices::CommParamsRequest,

            // 开放平台对接
            crate::domain::entities::openapi_platform::OpenapiPlatformCreateRequest,
            crate::domain::entities::openapi_platform::OpenapiPlatformUpdateRequest,
            crate::routes::admin::openapi_platforms::PushRequest,
            crate::services::platform_integration::PullRequest,

            // 系统域
            crate::application::services::settings_service::SystemSettings,
            crate::application::services::settings_service::CommunicationSettings,
            crate::schemas::ReportGenerateRequest,
            crate::schemas::SyncRequest,

            // 地图/BFF
            crate::routes::map::map_service::MapMetadataResponse,
            crate::routes::map::map_service::LayerInfo,
            crate::bff::realtime::SubscribeRequest,
        )
    ),
    tags(
        (name = "健康检查", description = "系统健康检查端点"),
        (name = "Terminal", description = "车载终端指令下发"),
        (name = "Map", description = "地图元数据服务"),
        (name = "orders", description = "订单管理"),
        (name = "BFF实时推送", description = "前端实时数据订阅"),
    )
)]
pub struct ApiDoc;

/// 修改OpenAPI文档以添加JWT认证
pub struct SecurityAddon;

impl Modify for SecurityAddon {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        if let Some(components) = openapi.components.as_mut() {
            components.add_security_scheme(
                "bearer_auth",
                SecurityScheme::Http(
                    HttpBuilder::new()
                        .scheme(HttpAuthScheme::Bearer)
                        .bearer_format("JWT")
                        .build()
                ),
            )
        }
    }
}

/// 配置Swagger UI
pub fn configure_swagger(cfg: &mut actix_web::web::ServiceConfig) {
    cfg.service(
        SwaggerUi::new("/swagger-ui/{_:.*}")
            .url("/api-docs/openapi.json", ApiDoc::openapi()),
    );
}
