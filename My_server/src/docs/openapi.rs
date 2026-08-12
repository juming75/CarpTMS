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
        crate::health::handlers::pool_stats,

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

        // === API 域（api/*，报警/实时缓存/传感器/轨迹）===
        crate::api::alarms::get_alarms,
        crate::api::alarms::get_alarm_detail,
        crate::api::alarms::get_alarm_statistics,
        crate::api::alarms::handle_alarm,
        crate::api::alarms::ignore_alarm,
        crate::api::cache::get_device_location,
        crate::api::cache::get_device_status,
        crate::api::cache::get_sensor_data,
        crate::api::cache::clear_device_cache,
        crate::api::cache::get_cache_stats,
        crate::api::sensors::get_sensor_data,
        crate::api::sensors::get_sensor_statistics,
        crate::api::sensors::get_sensor_anomalies,
        crate::api::trajectory::get_trajectory,
        crate::api::trajectory::get_parking_records,
        crate::api::trajectory::get_no_shutdown_records,
        crate::api::trajectory::clear_trajectory_cache,
        crate::api::trajectory::export_trajectory,

        // === BFF 域（bff/routes.rs，车辆/设备管理）===
        crate::bff::routes::create_vehicle,
        crate::bff::routes::update_vehicle,
        crate::bff::routes::delete_vehicle,
        crate::bff::routes::create_device,
        crate::bff::routes::update_device,
        crate::bff::routes::delete_device,

        // === 统一调度（dispatch）===
        crate::dispatch::routes::get_devices,
        crate::dispatch::routes::get_groups,
        crate::dispatch::routes::send_command,
        crate::dispatch::routes::get_command_status,

        // === 边缘计算（edge）===
        crate::edge::routes::get_all_devices,
        crate::edge::routes::register_device,
        crate::edge::routes::update_device_status,
        crate::edge::routes::get_all_tasks,
        crate::edge::routes::submit_task,
        crate::edge::routes::get_task_status,
        crate::edge::routes::get_task_result,

        // === 静态资源（gateway）===
        crate::gateway::api_gateway::proxy_osm_tile,
        crate::gateway::api_gateway::serve_static_asset,
        crate::gateway::api_gateway::serve_favicon,
        crate::gateway::api_gateway::serve_favicon_ico,

        // === 本地地图文件服务（map_service）===
        crate::map_service::get_map_metadata,
        crate::map_service::download_map_file,

        // === 机器学习（ml）===
        crate::ml::routes::get_all_models,
        crate::ml::routes::get_model_info,
        crate::ml::routes::predict,
        crate::ml::routes::train,

        // === 协议管理（admin/admin_protocol）===
        crate::routes::admin::admin_protocol::get_protocol_status,
        crate::routes::admin::admin_protocol::get_video_health,
        crate::routes::admin::admin_protocol::get_jt1078_header_cache_stats,
        crate::routes::admin::admin_protocol::reset_jt1078_header_cache_stats,
        crate::routes::admin::admin_protocol::graceful_shutdown,
        crate::routes::admin::admin_protocol::restart_gateway,
        crate::routes::admin::admin_protocol::save_snapshot_manual,
        crate::routes::admin::admin_protocol::load_snapshot_manual,

        // === 清理车辆（clean_vehicles）===
        crate::routes::clean_vehicles::create_clean_vehicle,
        crate::routes::clean_vehicles::get_clean_vehicles,

        // === 设备事件与 JT808 指令（device）===
        crate::routes::device::events::get_events,
        crate::routes::device::jt808_command::send_command,
        crate::routes::device::jt808_command::send_batch_command,
        crate::routes::device::jt808_command::get_command_status,
        crate::routes::device::jt808_command::get_command_history,

        // === 作业管理（jobs）===
        crate::routes::jobs::get_jobs,

        // === 天地图代理（map/tianditu_proxy）===
        crate::routes::map::tianditu_proxy::tianditu_proxy,

        // === ONVIF/RTSP（media/onvif_rtsp）===
        crate::routes::media::onvif_rtsp::discover_onvif_devices,
        crate::routes::media::onvif_rtsp::get_device_info,
        crate::routes::media::onvif_rtsp::ptz_control,
        crate::routes::media::onvif_rtsp::rtsp_describe,

        // === 视频流管理（media/video）===
        crate::routes::media::video::list_streams,
        crate::routes::media::video::get_stream_info,
        crate::routes::media::video::play_stream,
        crate::routes::media::video::get_quality_stats,
        crate::routes::media::video::get_stream_metrics,
        crate::routes::media::video::diagnose_video,
        crate::routes::media::video::diagnose_streams,
        crate::routes::media::video::get_connected_devices,
        crate::routes::media::video::get_ip_mapping,
        crate::routes::media::video::playback_stream,
        crate::routes::media::video::control_playback,
        crate::routes::media::video::add_encryption_key,
        crate::routes::media::video::get_encryption_stats,
        crate::routes::media::video::activate_encryption_key,
        crate::routes::media::video::get_gcc_status,
        crate::routes::media::video::get_frame_drop_stats,
        crate::routes::media::video::get_multicore_info,
        crate::routes::media::video::debug_video_streams,

        // === WebRTC 信令（media/webrtc）===
        crate::routes::media::webrtc::webrtc_signaling_ws,

        // === 路由层运维端点（routes/mod.rs）===
        crate::routes::service_bus_status,
        crate::routes::service_bus_services,
        crate::routes::get_cache_stats,
        crate::routes::run_http_benchmark,
        crate::routes::run_jt1078_simulation,
        crate::gateway::websocket_server::websocket_index_route,

        // === 组织模板（organization/group_templates）===
        crate::routes::organization::group_templates::get_templates,
        crate::routes::organization::group_templates::create_template,
        crate::routes::organization::group_templates::get_template,
        crate::routes::organization::group_templates::update_template,
        crate::routes::organization::group_templates::delete_template,
        crate::routes::organization::group_templates::update_template_config,
        crate::routes::organization::group_templates::apply_template_to_orgs,

        // === 端口状态（port_status）===
        crate::routes::port_status::get_port_stats,
        crate::routes::port_status::get_port_health,

        // === 协议协商（protocol）===
        crate::routes::protocol::get_supported_versions,
        crate::routes::protocol::negotiate_protocol,
        crate::routes::protocol::allocate_port,
        crate::routes::protocol::get_extensions,
        crate::routes::protocol::protocol_version_detect,
        crate::routes::protocol::get_jt808_diagnostic_report,

        // === 扩展报表（reports_extended）===
        crate::routes::reports_extended::get_areas,
        crate::routes::reports_extended::get_area_statistics,
        crate::routes::reports_extended::get_speeding_report,
        crate::routes::reports_extended::get_overload_report,
        crate::routes::reports_extended::get_vehicle_operation_report,
        crate::routes::reports_extended::export_vehicle_operation_report,
        crate::routes::reports_extended::get_file_records,
        crate::routes::reports_extended::export_file_records,
        crate::routes::reports_extended::get_fuel_consumption_report,
        crate::routes::reports_extended::get_job_report_stub,
        crate::routes::reports_extended::get_loading_job_report,
        crate::routes::reports_extended::get_unloading_job_report,
        crate::routes::reports_extended::get_transport_job_report,
        crate::routes::reports_extended::get_fleet_job_report,

        // === 认证（security/auth）===
        crate::routes::security::auth::handlers::login,
        crate::routes::security::auth::handlers::refresh_token,
        crate::routes::security::auth::handlers::logout,
        crate::routes::security::auth::handlers::change_password,
        crate::routes::security::auth::handlers::get_current_user_by_token,
        crate::routes::security::auth::handlers::get_current_user,

        // === 安全 SIEM（security/security_siem）===
        crate::routes::security::security_siem::receive_elkeid_alert,
        crate::routes::security::security_siem::get_security_stats,

        // === 报警管理（system/alerts）===
        crate::routes::system::alerts::get_alert_stats,
        crate::routes::system::alerts::get_alerts,
        crate::routes::system::alerts::get_quick_process,
        crate::routes::system::alerts::get_alert_trend,
        crate::routes::system::alerts::get_alert_types,
        crate::routes::system::alerts::process_alert,
        crate::routes::system::alerts::batch_process,
        crate::routes::system::alerts::quick_process_by_type,

        // === 审计日志（system/audit）===
        crate::routes::system::audit::get_audit_logs,

        // === 仪表盘（system/dashboard）===
        crate::routes::system::dashboard::get_dashboard_stats,
        crate::routes::system::dashboard::get_dashboard_dynamics,
        crate::routes::system::dashboard::get_dashboard_tasks,

        // === 动态限流配置（system/dynamic_rate_config）===
        crate::routes::system::dynamic_rate_config::get_current_config,
        crate::routes::system::dynamic_rate_config::update_config,
        crate::routes::system::dynamic_rate_config::reset_config,

        // === 特性开关（system/feature_flags）===
        crate::routes::system::feature_flags::get_all_flags,
        crate::routes::system::feature_flags::get_flag,
        crate::routes::system::feature_flags::create_flag,
        crate::routes::system::feature_flags::update_flag,
        crate::routes::system::feature_flags::delete_flag,
        crate::routes::system::feature_flags::check_flag,

        // === 系统监控/切换（system/monitoring）===
        crate::routes::system::monitoring::get_system_status,
        crate::routes::system::monitoring::get_switching_history,
        crate::routes::system::monitoring::get_switching_recommendation,
        crate::routes::system::monitoring::manual_switch,

        // === SLI/SLO 状态（system/sli_status）===
        crate::routes::system::sli_status::get_sli_status,
        crate::routes::system::sli_status::get_error_budget,

        // === 统计分析（system/statistics）===
        crate::routes::system::statistics::get_dashboard_statistics,
        crate::routes::system::statistics::get_transport_statistics,
        crate::routes::system::statistics::get_vehicle_status_statistics,
        crate::routes::system::statistics::get_vehicle_type_statistics,
        crate::routes::system::statistics::get_vehicle_group_statistics,
        crate::routes::system::statistics::get_alarm_statistics,
        crate::routes::system::statistics::get_hourly_trend_statistics,
        crate::routes::system::statistics::get_sensor_trend_statistics,
        crate::routes::system::statistics::get_mileage_statistics,
        crate::routes::system::statistics::get_fuel_statistics,
        crate::routes::system::statistics::export_statistics,

        // === GPS 实时位置（transportation/gps）===
        crate::routes::transportation::gps::get_realtime_positions,

        // === 位置域（transportation/locations）===
        crate::routes::transportation::locations::get_fences,
        crate::routes::transportation::locations::create_fence,
        crate::routes::transportation::locations::update_fence,
        crate::routes::transportation::locations::delete_fence,
        crate::routes::transportation::locations::get_positions,
        crate::routes::transportation::locations::create_position,
        crate::routes::transportation::locations::update_position,
        crate::routes::transportation::locations::delete_position,
        crate::routes::transportation::locations::get_places,
        crate::routes::transportation::locations::create_place,
        crate::routes::transportation::locations::update_place,
        crate::routes::transportation::locations::delete_place,
        crate::routes::transportation::locations::get_routes,
        crate::routes::transportation::locations::create_route,
        crate::routes::transportation::locations::update_route,
        crate::routes::transportation::locations::delete_route,

        // === 排班（transportation/schedules）===
        crate::routes::transportation::schedules::get_schedules,
        crate::routes::transportation::schedules::create_schedule,
        crate::routes::transportation::schedules::update_schedule,
        crate::routes::transportation::schedules::delete_schedule,

        // === 轨迹跟踪与回放（transportation/tracking）===
        crate::routes::transportation::tracking::get_load_analysis,
        crate::routes::transportation::tracking::get_loading_positions,
        crate::routes::transportation::tracking::get_loading_trips,
        crate::routes::transportation::tracking::get_track_data,
        crate::routes::transportation::tracking::get_transport_jobs,
        crate::routes::transportation::tracking::get_alarm_events,
        crate::routes::transportation::tracking::get_playback,

        // === 车载终端绑定（transportation/vehicles）===
        crate::routes::transportation::vehicles::get_vehicle_terminals,
        crate::routes::transportation::vehicles::add_vehicle_terminal,
        crate::routes::transportation::vehicles::update_vehicle_terminal,
        crate::routes::transportation::vehicles::delete_vehicle_terminal,

        // === 自愈引擎（infrastructure/self_heal）===
        crate::infrastructure::self_heal::get_self_heal_status,
        crate::infrastructure::self_heal::update_self_heal_config,
        crate::infrastructure::self_heal::trigger_manual_recovery,
        crate::infrastructure::self_heal::get_watchdog_status,

        // === 视频分发（video/distributors）===
        crate::video::distributors::flv::play_flv,
        crate::video::distributors::flv::get_flv_stats,
        crate::video::distributors::hls::get_hls_playlist,
        crate::video::distributors::hls::get_hls_segment,
        crate::video::distributors::hls::get_hls_stats,
        crate::video::distributors::hls::get_hls_stream_info,
        crate::video::distributors::hls::start_history_playback,
        crate::video::distributors::hls::get_history_streams,
        crate::video::distributors::hls::stop_history_playback,
        crate::video::distributors::hls::get_recordings,
        crate::video::distributors::rtmp::get_rtmp_stats,

        // === JT1078 命令交互（video/jt1078/commands）===
        crate::video::jt1078::commands::request_realtime_av,
        crate::video::jt1078::commands::camera_capture,
        crate::video::jt1078::commands::query_resources,
        crate::video::jt1078::commands::stream_control,
        crate::video::jt1078::commands::start_audio_intercom,
        crate::video::jt1078::commands::stop_audio_intercom,
        crate::video::jt1078::commands::replay_av,
        crate::video::jt1078::commands::file_upload,
        crate::video::jt1078::commands::alarm_attachment_upload,
        crate::video::jt1078::commands::ptz_control,
        crate::video::jt1078::commands::list_fallback_status,
        crate::video::jt1078::commands::get_fallback_status,

        // === JT1078 设备管理（video/jt1078/device）===
        crate::video::jt1078::device::device_login,
        crate::video::jt1078::device::register_device,
        crate::video::jt1078::device::list_devices,
        crate::video::jt1078::device::get_device,
        crate::video::jt1078::device::device_heartbeat,
        crate::video::jt1078::device::query_stream_params,
        crate::video::jt1078::device::get_statistics,
        crate::video::jt1078::device::legacy_query_stream_params,

        // === 视频 WebSocket（video/ws_handler）===
        crate::video::ws_handler::video_ws_index_auth,

        // 注：routes::deployment / routes::disaster_recovery / blockchain / disaster_recovery 为 feature = "simulated"
        // 专用模拟端点，通过 SimulatedApiDoc 条件化合并（见本文件底部）。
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
            // API 域 schema
            crate::api::alarms::AlarmRecord,
            crate::api::alarms::AlarmStatistics,
            crate::api::alarms::HandleAlarmRequest,
            crate::api::sensors::SensorData,
            crate::api::sensors::SensorStatistics,
            crate::api::cache::LocationResponse,
            crate::api::cache::DeviceStatusResponse,
            crate::api::cache::SensorDataResponse,
            crate::services::trajectory::TrajectoryType,
        )
    ),
    tags(
        (name = "健康检查", description = "系统健康检查端点"),
        (name = "Terminal", description = "车载终端指令下发"),
        (name = "Map", description = "地图元数据服务"),
        (name = "orders", description = "订单管理"),
        (name = "BFF实时推送", description = "前端实时数据订阅"),
        (name = "报警", description = "报警查询/处理/统计"),
        (name = "传感器", description = "传感器数据查询与统计"),
        (name = "缓存", description = "设备实时数据缓存查询"),
        (name = "轨迹", description = "历史轨迹/停车记录/导出"),
        (name = "AI", description = "AI 服务（ML/自适应推理/Qwen）"),
        (name = "ML", description = "机器学习模型训练与预测"),
        (name = "BFF", description = "前端专用数据聚合层"),
        (name = "Dispatch", description = "统一调度（设备/分组/指令）"),
        (name = "Edge", description = "边缘计算设备与任务"),
        (name = "Static", description = "静态资源与瓦片代理"),
        (name = "Admin Protocol", description = "协议管理/网关运维（仅管理员）"),
        (name = "Vehicles", description = "车辆与车载终端管理"),
        (name = "Device", description = "设备事件"),
        (name = "JT808", description = "JT808 指令下发与状态"),
        (name = "JT1078", description = "JT1078 音视频命令/设备管理"),
        (name = "Jobs", description = "作业管理"),
        (name = "Media", description = "ONVIF/RTSP 设备发现与流接入"),
        (name = "Video", description = "视频流管理/回放/加密/QoS"),
        (name = "WebRTC", description = "WebRTC 信令 WebSocket"),
        (name = "WebSocket", description = "WebSocket 入口"),
        (name = "Streaming", description = "HTTP-FLV/HLS/RTMP 视频分发"),
        (name = "System", description = "系统运维（服务总线/端口/限流/设置）"),
        (name = "Cache", description = "增强缓存统计"),
        (name = "Benchmark", description = "基准测试（仅管理员）"),
        (name = "Organization", description = "组织分组模板"),
        (name = "Protocol", description = "协议版本协商/端口分配/诊断"),
        (name = "Reports", description = "扩展报表（超速/超载/运营/作业）"),
        (name = "Auth", description = "认证（登录/刷新/登出/改密）"),
        (name = "Security", description = "安全 SIEM 告警接入与统计"),
        (name = "Alerts", description = "报警处理/趋势/类型统计"),
        (name = "Audit", description = "审计日志"),
        (name = "Dashboard", description = "仪表盘统计/动态/任务"),
        (name = "Feature Flags", description = "特性开关管理"),
        (name = "Monitoring", description = "系统监控与架构切换"),
        (name = "SLI", description = "SLI/SLO 状态与错误预算"),
        (name = "Statistics", description = "统计分析（车辆/报警/里程/油耗）"),
        (name = "GPS", description = "GPS 实时位置"),
        (name = "Location", description = "围栏/位置点/地点/线路"),
        (name = "Schedules", description = "排班管理"),
        (name = "Tracking", description = "轨迹跟踪与回放"),
        (name = "SelfHeal", description = "自愈引擎状态与恢复"),
        (name = "Health", description = "健康检查与连接池"),
        (name = "OpenAPI", description = "开放平台对接"),
        (name = "Sync", description = "数据同步"),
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
                        .build(),
                ),
            )
        }
    }
}

/// 模拟部署/容灾端点契约（仅 feature = "simulated" 编译，通过 merge 合并进主文档）
#[cfg(feature = "simulated")]
#[derive(OpenApi)]
#[openapi(
    paths(
        // === 蓝绿部署模拟（routes/deployment.rs）===
        crate::routes::deployment::get_deployment_status,
        crate::routes::deployment::health_check,
        crate::routes::deployment::switch_traffic,
        crate::routes::deployment::rollback,
        crate::routes::deployment::upload_server_file,
        crate::routes::deployment::restart_server,
        crate::routes::deployment::upload_chunk,
        crate::routes::deployment::merge_chunks,
        crate::routes::deployment::cleanup_old_files,
        // === 容灾备份模拟（routes/disaster_recovery.rs）===
        crate::routes::disaster_recovery::get_dr_status,
        crate::routes::disaster_recovery::list_backups,
        crate::routes::disaster_recovery::create_backup,
        crate::routes::disaster_recovery::restore_backup,
        crate::routes::disaster_recovery::delete_backup,
        // === 区块链模拟（blockchain/routes.rs）===
        crate::blockchain::routes::get_all_transactions,
        crate::blockchain::routes::submit_transaction,
        crate::blockchain::routes::get_transaction,
        crate::blockchain::routes::verify_transaction,
        crate::blockchain::routes::verify_data,
        crate::blockchain::routes::connect,
        crate::blockchain::routes::disconnect,
        // === 容灾模块模拟（disaster_recovery/routes.rs）===
        crate::disaster_recovery::routes::get_status,
        crate::disaster_recovery::routes::get_backups,
        crate::disaster_recovery::routes::create_backup,
        crate::disaster_recovery::routes::get_backup,
        crate::disaster_recovery::routes::check_consistency,
        crate::disaster_recovery::routes::trigger_failover,
    ),
    components(
        schemas(
            crate::routes::deployment::DeploymentStatusResponse,
            crate::routes::deployment::EnvironmentStatus,
            crate::routes::deployment::SwitchTrafficRequest,
            crate::routes::deployment::RollbackRequest,
            crate::routes::deployment::HealthCheckResponse,
            crate::routes::deployment::ChunkUploadRequest,
            crate::routes::disaster_recovery::DRStatusResponse,
            crate::routes::disaster_recovery::BackupListResponse,
            crate::routes::disaster_recovery::BackupInfo,
            crate::routes::disaster_recovery::CreateBackupRequest,
            crate::routes::disaster_recovery::RestoreRequest,
        )
    ),
    tags(
        (name = "Deployment", description = "蓝绿部署模拟端点（simulated feature）"),
        (name = "Disaster Recovery", description = "容灾备份/恢复模拟端点（simulated feature）"),
        (name = "Blockchain", description = "区块链存证/验证模拟端点（simulated feature）"),
    )
)]
pub struct SimulatedApiDoc;

/// AI 域契约（feature = "ai"：ai/routes.rs ML/自适应/Qwen + ml 域 AI wrapper）
/// paths! 宏内不支持逐条 #[cfg]，故整体拆为独立文档由 merged_openapi 合并
#[cfg(feature = "ai")]
#[derive(OpenApi)]
#[openapi(
    paths(
        crate::ai::routes::model_info,
        crate::ai::routes::status,
        crate::ai::routes::resources,
        crate::ai::routes::inference,
        crate::ai::routes::capability,
        crate::ai::routes::qs,
        crate::ai::routes::qi,
        crate::ai::routes::qr,
        crate::ai::routes::qca,
        crate::ai::routes::qcc,
        crate::ai::routes::qlm,
        crate::ai::routes::qva,
        crate::ai::routes::qfc,
        crate::ai::routes::qcq,
        crate::ml::routes::ai_get_all_models,
        crate::ml::routes::ai_predict,
        crate::ml::routes::ai_train,
    )
)]
pub struct AiApiDoc;

/// 合并主契约与 simulated 端点契约（未启用 feature 时仅返回主契约）
pub fn merged_openapi() -> utoipa::openapi::OpenApi {
    #[cfg_attr(not(any(feature = "simulated", feature = "ai")), allow(unused_mut))]
    let mut doc = ApiDoc::openapi();
    #[cfg(feature = "simulated")]
    doc.merge(SimulatedApiDoc::openapi());
    #[cfg(feature = "ai")]
    doc.merge(AiApiDoc::openapi());
    doc
}

/// 配置Swagger UI
pub fn configure_swagger(cfg: &mut actix_web::web::ServiceConfig) {
    cfg.service(
        SwaggerUi::new("/swagger-ui/{_:.*}").url("/api-docs/openapi.json", merged_openapi()),
    );
}
