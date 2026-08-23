use actix_web::{web, HttpResponse};
use chrono::{TimeZone, Utc};
use tracing::{info, warn};
use validator::Validate;

use crate::application::services::device_service::{DeviceService, DeviceServiceImpl};
use crate::domain::entities::device::{
    DeviceCreate as DomainDeviceCreate, DeviceQuery as DomainDeviceQuery,
    DeviceUpdate as DomainDeviceUpdate,
};
use crate::errors::{created_response, success_response, AppError, AppResult};
use crate::redis::{del_cache_pattern, get_cache, set_cache};
use crate::schemas::{DeviceCreate, DeviceQuery, DeviceResponse, DeviceUpdate, PagedResponse};
use crate::utils::log_cache_error;
use std::sync::Arc;

use crate::device_connection::DeviceConnectionManager;
use crate::protocols::jt808::{encode_jt808_frame, Jt808CommandBuilder, Jt808CommandId};
use sqlx::{PgPool, Row};

// 获取设备列表(支持分页和筛选)
#[utoipa::path(
    path = "/api/devices",
    get,
    responses(
        (status = 200, description = "Devices fetched successfully", body = ApiResponse<PagedResponse<DeviceResponse>>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn get_devices(
    device_service: web::Data<Arc<DeviceServiceImpl>>,
    query: web::Query<DeviceQuery>,
) -> AppResult<HttpResponse> {
    let page = query.0.page.unwrap_or(1);
    let page_size = query.0.page_size.unwrap_or(20);

    // 生成缓存键
    let cache_key = format!(
        "devices:list:device_id_{}:device_name_{}:device_type_{}:status_{}:manufacturer_{}:page_{}:size_{}",
        query.0.device_id.as_deref().unwrap_or(""),
        query.0.device_name.as_deref().unwrap_or(""),
        query.0.device_type.as_deref().unwrap_or(""),
        query.0.status.map(|s| s.to_string()).unwrap_or_default(),
        query.0.manufacturer.as_deref().unwrap_or(""),
        page,
        page_size
    );

    // 尝试从缓存获取
    if let Ok(Some(cached_response)) = get_cache::<PagedResponse<DeviceResponse>>(&cache_key).await
    {
        return Ok(success_response(Some(cached_response)));
    }

    // 转换为领域查询对象
    let domain_query = DomainDeviceQuery {
        page: Some(page),
        page_size: Some(page_size),
        device_id: query.0.device_id.clone(),
        device_name: query.0.device_name.clone(),
        device_type: query.0.device_type.clone(),
        manufacturer: query.0.manufacturer.clone(),
        status: query.0.status,
    };

    // 调用服务获取设备列表
    let (devices, total) = device_service.get_devices(domain_query).await?;

    // 转换为响应格式
    let device_responses: Vec<DeviceResponse> = devices
        .into_iter()
        .map(|device| DeviceResponse {
            device_id: device.device_id.to_string(),
            device_name: device.device_name,
            device_type: device.device_type,
            device_model: device.device_model,
            manufacturer: device.manufacturer,
            serial_number: device.serial_number,
            communication_type: device.communication_type,
            sim_card_no: device.sim_card_no,
            protocol_version: device.protocol_version,
            ip_address: device.ip_address,
            port: device.port,
            mac_address: device.mac_address,
            install_date: device.install_date.map(|t| Utc.from_utc_datetime(&t)),
            install_address: device.install_address,
            install_technician: device.install_technician,
            // 视频设备专用字段
            video_protocol: None,
            channel_count: None,
            main_resolution: None,
            sub_resolution: None,
            frame_rate: None,
            bitrate: None,
            video_username: None,
            video_password: None,
            ptz_capable: None,
            audio_support: None,
            camera_direction: None,
            storage_days: None,
            network_type: None,
            device_lng: None,
            device_lat: None,
            location_name: None,
            status: device.status,
            remark: device.remark,
            create_time: Utc.from_utc_datetime(&device.create_time),
            update_time: device.update_time.map(|t| Utc.from_utc_datetime(&t)),
            create_user_id: device.create_user_id,
            update_user_id: device.update_user_id,
        })
        .collect();

    // 计算总页数
    let pages = if total % page_size as i64 == 0 {
        total / page_size as i64
    } else {
        total / page_size as i64 + 1
    };

    // 构建分页响应
    let paged_response = PagedResponse {
        list: device_responses,
        total,
        page,
        page_size,
        pages: pages as i32,
    };

    // 缓存结果,过期时间30分钟
    log_cache_error(
        set_cache(&cache_key, &paged_response, 1800).await,
        "set devices list cache",
    );

    Ok(success_response(Some(paged_response)))
}

// 创建设备
#[utoipa::path(
    path = "/api/devices",
    post,
    request_body = DeviceCreate,
    responses(
        (status = 201, description = "Device created successfully", body = ApiResponse<DeviceResponse>),
        (status = 400, description = "Invalid request parameters", body = ApiResponse<()>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn create_device(
    device_service: web::Data<Arc<DeviceServiceImpl>>,
    device: web::Json<DeviceCreate>,
) -> AppResult<HttpResponse> {
    let device_id = device.0.device_id.clone();
    info!("Creating device: {}", device_id);

    // 验证请求数据
    device.validate()?;

    // 转换为领域创建对象
    let domain_device_create = DomainDeviceCreate {
        device_id: device.0.device_id,
        device_name: device.0.device_name,
        device_type: device.0.device_type,
        device_model: device.0.device_model,
        manufacturer: device.0.manufacturer,
        serial_number: device.0.serial_number,
        communication_type: device.0.communication_type,
        sim_card_no: device.0.sim_card_no,
        protocol_version: device.0.protocol_version,
        ip_address: device.0.ip_address,
        port: device.0.port,
        mac_address: device.0.mac_address,
        install_date: device.0.install_date,
        install_address: device.0.install_address,
        install_technician: device.0.install_technician,
        status: device.0.status,
        remark: device.0.remark,
        // 视频设备专用字段
        video_protocol: device.0.video_protocol,
        channel_count: device.0.channel_count,
        main_resolution: device.0.main_resolution,
        sub_resolution: device.0.sub_resolution,
        frame_rate: device.0.frame_rate,
        bitrate: device.0.bitrate,
        video_username: device.0.video_username,
        video_password: device.0.video_password,
        ptz_capable: device.0.ptz_capable,
        audio_support: device.0.audio_support,
        camera_direction: device.0.camera_direction,
        storage_days: device.0.storage_days,
        network_type: device.0.network_type,
        device_lng: device.0.device_lng,
        device_lat: device.0.device_lat,
        location_name: device.0.location_name,
        create_user_id: device.0.create_user_id,
    };

    // 调用服务创建设备
    let created_device = device_service.create_device(domain_device_create).await?;

    // 转换为响应格式
    let response = DeviceResponse {
        device_id: created_device.device_id.to_string(),
        device_name: created_device.device_name,
        device_type: created_device.device_type,
        device_model: created_device.device_model,
        manufacturer: created_device.manufacturer,
        serial_number: created_device.serial_number,
        communication_type: created_device.communication_type,
        sim_card_no: created_device.sim_card_no,
        protocol_version: created_device.protocol_version,
        ip_address: created_device.ip_address,
        port: created_device.port,
        mac_address: created_device.mac_address,
        install_date: created_device
            .install_date
            .map(|t| Utc.from_utc_datetime(&t)),
        install_address: created_device.install_address,
        install_technician: created_device.install_technician,
        // 视频设备专用字段
        video_protocol: created_device.video_protocol,
        channel_count: created_device.channel_count,
        main_resolution: created_device.main_resolution,
        sub_resolution: created_device.sub_resolution,
        frame_rate: created_device.frame_rate,
        bitrate: created_device.bitrate,
        video_username: created_device.video_username,
        video_password: created_device.video_password,
        ptz_capable: created_device.ptz_capable,
        audio_support: created_device.audio_support,
        camera_direction: created_device.camera_direction,
        storage_days: created_device.storage_days,
        network_type: created_device.network_type,
        device_lng: created_device.device_lng,
        device_lat: created_device.device_lat,
        location_name: created_device.location_name,
        status: created_device.status,
        remark: created_device.remark,
        create_time: Utc.from_utc_datetime(&created_device.create_time),
        update_time: created_device
            .update_time
            .map(|t| Utc.from_utc_datetime(&t)),
        create_user_id: created_device.create_user_id,
        update_user_id: created_device.update_user_id,
    };

    // 清理相关缓存
    log_cache_error(
        del_cache_pattern("device:*:*").await,
        "del device cache on create",
    );
    log_cache_error(
        del_cache_pattern("devices:list:*").await,
        "del devices list cache on create",
    );
    log_cache_error(
        del_cache_pattern("statistics:devices").await,
        "del statistics cache on create",
    );

    info!("Device created successfully: {}", device_id);
    Ok(created_response(Some(response)))
}

// 获取设备详情
#[utoipa::path(
    path = "/api/devices/{device_id}",
    get,
    responses(
        (status = 200, description = "Device fetched successfully", body = ApiResponse<DeviceResponse>),
        (status = 404, description = "Device not found", body = ApiResponse<()>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn get_device(
    device_service: web::Data<Arc<DeviceServiceImpl>>,
    device_id: web::Path<String>,
) -> AppResult<HttpResponse> {
    let device_id = device_id.into_inner();

    // 尝试从缓存获取
    let cache_key = format!("device:{}:details", device_id);
    if let Ok(Some(cached_response)) = get_cache::<DeviceResponse>(&cache_key).await {
        return Ok(success_response(Some(cached_response)));
    }

    // 调用服务获取设备
    let device = device_service.get_device(&device_id).await?;

    match device {
        Some(device) => {
            let response = DeviceResponse {
                device_id: device.device_id.to_string(),
                device_name: device.device_name,
                device_type: device.device_type,
                device_model: device.device_model,
                manufacturer: device.manufacturer,
                serial_number: device.serial_number,
                communication_type: device.communication_type,
                sim_card_no: device.sim_card_no,
                protocol_version: device.protocol_version,
                ip_address: device.ip_address,
                port: device.port,
                mac_address: device.mac_address,
                install_date: device.install_date.map(|t| Utc.from_utc_datetime(&t)),
                install_address: device.install_address,
                install_technician: device.install_technician,
                // 视频设备专用字段
                video_protocol: device.video_protocol.clone(),
                channel_count: device.channel_count,
                main_resolution: device.main_resolution.clone(),
                sub_resolution: device.sub_resolution.clone(),
                frame_rate: device.frame_rate,
                bitrate: device.bitrate,
                video_username: device.video_username.clone(),
                video_password: device.video_password.clone(),
                ptz_capable: device.ptz_capable,
                audio_support: device.audio_support,
                camera_direction: device.camera_direction.clone(),
                storage_days: device.storage_days,
                network_type: device.network_type.clone(),
                device_lng: device.device_lng,
                device_lat: device.device_lat,
                location_name: device.location_name.clone(),
                status: device.status,
                remark: device.remark,
                create_time: Utc.from_utc_datetime(&device.create_time),
                update_time: device.update_time.map(|t| Utc.from_utc_datetime(&t)),
                create_user_id: device.create_user_id,
                update_user_id: device.update_user_id,
            };

            // 缓存结果,过期时间30分钟
            log_cache_error(
                set_cache(&cache_key, &response, 1800).await,
                "set device detail cache",
            );

            Ok(success_response(Some(response)))
        },
        None => {
            warn!("Device not found: {}", device_id);
            Err(AppError::not_found_error("Device not found".to_string()))
        },
    }
}

// 更新设备
#[utoipa::path(
    path = "/api/devices/{device_id}",
    put,
    request_body = DeviceUpdate,
    responses(
        (status = 200, description = "Device updated successfully", body = ApiResponse<DeviceResponse>),
        (status = 400, description = "Invalid request parameters", body = ApiResponse<()>),
        (status = 404, description = "Device not found", body = ApiResponse<()>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn update_device(
    device_service: web::Data<Arc<DeviceServiceImpl>>,
    device_id: web::Path<String>,
    device: web::Json<DeviceUpdate>,
) -> AppResult<HttpResponse> {
    let device_id = device_id.into_inner();

    // 转换为领域更新对象
    let domain_device_update = DomainDeviceUpdate {
        device_name: device.0.device_name,
        device_type: device.0.device_type,
        device_model: device.0.device_model,
        manufacturer: device.0.manufacturer,
        serial_number: device.0.serial_number,
        communication_type: device.0.communication_type,
        sim_card_no: device.0.sim_card_no,
        protocol_version: device.0.protocol_version,
        ip_address: device.0.ip_address,
        port: device.0.port,
        mac_address: device.0.mac_address,
        install_date: device.0.install_date,
        install_address: device.0.install_address,
        install_technician: device.0.install_technician,
        status: device.0.status,
        remark: device.0.remark,
        // 视频设备专用字段
        video_protocol: device.0.video_protocol,
        channel_count: device.0.channel_count,
        main_resolution: device.0.main_resolution,
        sub_resolution: device.0.sub_resolution,
        frame_rate: device.0.frame_rate,
        bitrate: device.0.bitrate,
        video_username: device.0.video_username,
        video_password: device.0.video_password,
        ptz_capable: device.0.ptz_capable,
        audio_support: device.0.audio_support,
        camera_direction: device.0.camera_direction,
        storage_days: device.0.storage_days,
        network_type: device.0.network_type,
        device_lng: device.0.device_lng,
        device_lat: device.0.device_lat,
        location_name: device.0.location_name,
        update_user_id: device.0.update_user_id,
    };

    // 调用服务更新设备
    let updated_device = device_service
        .update_device(&device_id, domain_device_update)
        .await?;

    match updated_device {
        Some(device) => {
            // 转换为响应格式
            let response = DeviceResponse {
                device_id: device.device_id.to_string(),
                device_name: device.device_name,
                device_type: device.device_type,
                device_model: device.device_model,
                manufacturer: device.manufacturer,
                serial_number: device.serial_number,
                communication_type: device.communication_type,
                sim_card_no: device.sim_card_no,
                protocol_version: device.protocol_version,
                ip_address: device.ip_address,
                port: device.port,
                mac_address: device.mac_address,
                install_date: device.install_date.map(|t| Utc.from_utc_datetime(&t)),
                install_address: device.install_address,
                install_technician: device.install_technician,
                // 视频设备专用字段
                video_protocol: device.video_protocol.clone(),
                channel_count: device.channel_count,
                main_resolution: device.main_resolution.clone(),
                sub_resolution: device.sub_resolution.clone(),
                frame_rate: device.frame_rate,
                bitrate: device.bitrate,
                video_username: device.video_username.clone(),
                video_password: device.video_password.clone(),
                ptz_capable: device.ptz_capable,
                audio_support: device.audio_support,
                camera_direction: device.camera_direction.clone(),
                storage_days: device.storage_days,
                network_type: device.network_type.clone(),
                device_lng: device.device_lng,
                device_lat: device.device_lat,
                location_name: device.location_name.clone(),
                status: device.status,
                remark: device.remark,
                create_time: Utc.from_utc_datetime(&device.create_time),
                update_time: device.update_time.map(|t| Utc.from_utc_datetime(&t)),
                create_user_id: device.create_user_id,
                update_user_id: device.update_user_id,
            };

            // 清理相关缓存
            log_cache_error(
                del_cache_pattern("device:*:*").await,
                "del device cache on update",
            );
            log_cache_error(
                del_cache_pattern("devices:list:*").await,
                "del devices list cache on update",
            );
            log_cache_error(
                del_cache_pattern("statistics:devices").await,
                "del statistics cache on update",
            );

            info!("Device updated successfully: {}", device_id);
            Ok(success_response(Some(response)))
        },
        None => {
            warn!("Device not found for update: {}", device_id);
            Err(AppError::not_found_error("Device not found".to_string()))
        },
    }
}

// 删除设备
#[utoipa::path(
    path = "/api/devices/{device_id}",
    delete,
    responses(
        (status = 200, description = "Device deleted successfully", body = ApiResponse<()>),
        (status = 400, description = "Cannot delete device in use by vehicles", body = ApiResponse<()>),
        (status = 404, description = "Device not found", body = ApiResponse<()>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn delete_device(
    device_service: web::Data<Arc<DeviceServiceImpl>>,
    device_id: web::Path<String>,
) -> AppResult<HttpResponse> {
    let device_id = device_id.into_inner();

    // 调用服务删除设备
    let deleted = device_service.delete_device(&device_id).await?;

    if deleted {
        // 清理相关缓存
        log_cache_error(
            del_cache_pattern("device:*:*").await,
            "del device cache on delete",
        );
        log_cache_error(
            del_cache_pattern("devices:list:*").await,
            "del devices list cache on delete",
        );
        log_cache_error(
            del_cache_pattern("statistics:devices").await,
            "del statistics cache on delete",
        );

        info!("Device deleted successfully: {}", device_id);
        Ok(success_response(()))
    } else {
        warn!("Device not found for deletion: {}", device_id);
        Err(AppError::not_found_error("Device not found".to_string()))
    }
}

// 配置设备路由
pub fn configure_devices_routes(cfg: &mut web::ServiceConfig) {
    use crate::application::services::device_service::DeviceServiceImpl;

    cfg.route(
        "/devices",
        web::get()
            .to::<_, (web::Data<Arc<DeviceServiceImpl>>, web::Query<DeviceQuery>)>(get_devices),
    )
    .route(
        "/devices",
        web::post()
            .to::<_, (web::Data<Arc<DeviceServiceImpl>>, web::Json<DeviceCreate>)>(create_device),
    )
    .route(
        "/devices/{device_id}",
        web::get().to::<_, (web::Data<Arc<DeviceServiceImpl>>, web::Path<String>)>(get_device),
    )
    .route(
        "/devices/{device_id}",
        web::put().to::<_, (
            web::Data<Arc<DeviceServiceImpl>>,
            web::Path<String>,
            web::Json<DeviceUpdate>,
        )>(update_device),
    )
    .route(
        "/devices/{device_id}",
        web::delete()
            .to::<_, (web::Data<Arc<DeviceServiceImpl>>, web::Path<String>)>(delete_device),
    )
    // ========== 终端参数配置路由 ==========
    // LED文本发送
    .route(
        "/devices/terminal/led",
        web::post().to::<_, (web::Data<PgPool>, web::Json<LedTextRequest>)>(send_led_text)
    )
    // 载重参数下发
    .route(
        "/devices/terminal/load-params",
        web::post().to::<_, (web::Data<PgPool>, web::Json<LoadParamsRequest>)>(send_load_params)
    )
    // 终端基本参数下发
    .route(
        "/devices/terminal/params",
        web::post().to::<_, (web::Data<PgPool>, web::Json<TerminalParamsRequest>)>(send_terminal_params)
    )
    // GPS参数下发
    .route(
        "/devices/terminal/gps-params",
        web::post().to::<_, (web::Data<PgPool>, web::Json<GpsParamsRequest>)>(send_gps_params)
    )
    // 通信参数下发
    .route(
        "/devices/terminal/comm-params",
        web::post().to::<_, (web::Data<PgPool>, web::Json<CommParamsRequest>)>(send_comm_params)
    );
}

// ==================== 终端参数配置API实现 ====================

use serde::{Deserialize, Serialize};

async fn get_terminal_nos_from_vehicles(
    pool: &PgPool,
    vehicle_ids: &[String],
) -> Vec<(String, String)> {
    let mut results = Vec::new();
    for vehicle_id in vehicle_ids {
        match vehicle_id.parse::<i32>() {
            Ok(vid) => {
                if let Ok(rows) = sqlx::query(
                    "SELECT vt.terminal_no, vt.protocol_version 
                     FROM vehicle_terminals vt 
                     WHERE vt.vehicle_id = $1 AND vt.is_primary = true 
                     LIMIT 1",
                )
                .bind(vid)
                .fetch_all(pool)
                .await
                {
                    if let Some(row) = rows.first() {
                        let terminal_no: String = row.get("terminal_no");
                        results.push((vehicle_id.clone(), terminal_no));
                    } else {
                        warn!("[Terminal] 车辆 {} 没有绑定主终端", vehicle_id);
                    }
                }
            },
            Err(e) => {
                warn!("[Terminal] 车辆ID格式错误: {} - {}", vehicle_id, e);
            },
        }
    }
    results
}

async fn send_jt808_command(
    terminal_no: &str,
    command_type: Jt808CommandId,
    body: &[u8],
    cmd_name: &str,
) -> Result<(), String> {
    let flow_no = ((Utc::now().timestamp_millis() & 0xFFFF) as u16).max(1);
    // [通用版本解析] 使用 DCM 自动检测设备版本，兼容 V2011/V2013/V2019
    let version = DeviceConnectionManager::global().resolve_device_version(terminal_no, None);

    let frame = encode_jt808_frame(terminal_no, flow_no, command_type as u16, body, version)
        .map_err(|e| format!("编码 JT808 帧失败: {:?}", e))?;

    info!(
        "[JT808-CMD] 发送 {} 指令: terminal={} msg_id=0x{:04X} frame_len={}",
        cmd_name,
        terminal_no,
        command_type as u16,
        frame.len()
    );

    DeviceConnectionManager::global()
        .send_to(terminal_no, frame)
        .map_err(|e| format!("发送失败: {}", e))
}

/// LED文本发送请求体
#[derive(Debug, Deserialize, Clone, utoipa::ToSchema)]
pub struct LedTextRequest {
    pub vehicle_ids: Vec<String>,
    pub box_number: u32,
    pub port: i32,
    pub content: String,
    #[serde(default)]
    pub display_mode: Option<String>,
}

/// 载重参数请求体
#[derive(Debug, Deserialize, Clone, utoipa::ToSchema)]
pub struct LoadParamsRequest {
    pub vehicle_ids: Vec<String>,
    pub calibration_coefficient: f64,
    pub empty_weight: f64,
    pub full_load_weight: f64,
    pub overload_threshold: f64,
    pub sampling_interval: u32,
    pub filter_factor: f64,
}

/// 终端参数请求体
#[derive(Debug, Deserialize, Clone, utoipa::ToSchema)]
pub struct TerminalParamsRequest {
    pub vehicle_ids: Vec<String>,
    pub heartbeat_interval: u32,
    pub tcp_timeout: u32,
    pub location_interval: u32,
    pub sleep_interval: u32,
    pub speed_threshold: u32,
    pub fatigue_threshold: f64,
}

/// GPS参数请求体
#[derive(Debug, Deserialize, Clone, utoipa::ToSchema)]
pub struct GpsParamsRequest {
    pub vehicle_ids: Vec<String>,
    pub position_mode: String,
    pub altitude_offset: i32,
    pub min_satellites: u32,
    pub pdop_threshold: f64,
}

/// 通信参数请求体
#[derive(Debug, Deserialize, Clone, utoipa::ToSchema)]
pub struct CommParamsRequest {
    pub vehicle_ids: Vec<String>,
    pub primary_server_ip: String,
    pub primary_server_port: u16,
    pub backup_server_ip: Option<String>,
    pub backup_server_port: Option<u16>,
    pub apn_name: Option<String>,
    pub apn_username: Option<String>,
    pub apn_password: Option<String>,
}

/// 通用响应结构
#[derive(Debug, Serialize)]
struct TerminalCommandResponse {
    code: i32,
    message: String,
    data: serde_json::Value,
}

/// 发送LED文本
///
/// # 功能说明
/// 向指定车辆发送LED显示文本消息。
///
/// # 参数说明
/// - `vehicle_ids`: 目标车辆ID列表
/// - `box_number`: 信箱号（0-999）
/// - `port`: LED地址（0或1）
/// - `content`: 显示文本内容（1-50字符）
/// - `display_mode`: 显示模式（static/scroll/flash）
#[utoipa::path(
    post,
    path = "/api/devices/terminal/led",
    request_body = LedTextRequest,
    responses(
        (status = 200, description = "LED文本发送成功"),
        (status = 400, description = "参数错误")
    ),
    tag = "Terminal"
)]
pub async fn send_led_text(
    pool: web::Data<PgPool>,
    req: web::Json<LedTextRequest>,
) -> AppResult<HttpResponse> {
    let data = req.into_inner();

    // 验证必填字段
    if data.vehicle_ids.is_empty() {
        return Err(AppError::bad_request("请选择至少一辆车"));
    }
    if data.content.is_empty() || data.content.len() > 50 {
        return Err(AppError::bad_request("文本内容长度必须在1-50个字符之间"));
    }
    if data.box_number > 999 {
        return Err(AppError::bad_request("信箱号必须在0-999之间"));
    }

    info!(
        "[Terminal] 发送LED文本到 {} 辆车: content={}, mode={:?}",
        data.vehicle_ids.len(),
        data.content,
        data.display_mode
    );

    let terminal_nos = get_terminal_nos_from_vehicles(pool.get_ref(), &data.vehicle_ids).await;

    let mut send_results = Vec::new();
    let display_mode_str = data.display_mode.as_deref().unwrap_or("static");
    let flags: u8 = match display_mode_str {
        "scroll" => 0x01,
        "blink" => 0x02,
        _ => 0x00,
    };

    let text_body = Jt808CommandBuilder::build_send_text(1, &data.content, flags);

    for (vehicle_id, terminal_no) in terminal_nos {
        match send_jt808_command(
            &terminal_no,
            Jt808CommandId::SendText,
            &text_body,
            "LED文本",
        )
        .await
        {
            Ok(()) => {
                send_results.push(serde_json::json!({
                    "vehicle_id": vehicle_id,
                    "terminal_no": terminal_no,
                    "status": "sent"
                }));
            },
            Err(e) => {
                warn!(
                    "[Terminal] JT808 LED文本发送失败: vehicle_id={}, terminal_no={}, error={}",
                    vehicle_id, terminal_no, e
                );
                send_results.push(serde_json::json!({
                    "vehicle_id": vehicle_id,
                    "terminal_no": terminal_no,
                    "status": "failed",
                    "error": e
                }));
            },
        }
    }

    let success_count = send_results
        .iter()
        .filter(|r| r.get("status").map(|s| s == "sent").unwrap_or(false))
        .count();

    let response = TerminalCommandResponse {
        code: 200,
        message: format!(
            "LED文本已下发到 {} 辆车 (成功: {})",
            data.vehicle_ids.len(),
            success_count
        ),
        data: serde_json::json!({
            "task_id": format!("led_{}", Utc::now().timestamp()),
            "vehicle_count": data.vehicle_ids.len(),
            "success_count": success_count,
            "content": data.content,
            "display_mode": data.display_mode.unwrap_or_else(|| "static".to_string()),
            "results": send_results,
            "status": if success_count == data.vehicle_ids.len() { "success" } else { "partial" }
        }),
    };

    Ok(HttpResponse::Ok().json(response))
}

/// 下发载重参数
///
/// # 功能说明
/// 设置车辆的载重相关参数，包括标定系数、空车重量等。
#[utoipa::path(
    post,
    path = "/api/devices/terminal/load-params",
    request_body = LoadParamsRequest,
    responses(
        (status = 200, description = "载重参数下发成功")
    ),
    tag = "Terminal"
)]
pub async fn send_load_params(
    pool: web::Data<PgPool>,
    req: web::Json<LoadParamsRequest>,
) -> AppResult<HttpResponse> {
    let data = req.into_inner();

    if data.vehicle_ids.is_empty() {
        return Err(AppError::bad_request("请选择至少一辆车"));
    }

    // 验证参数范围
    if data.calibration_coefficient <= 0.0 || data.calibration_coefficient > 99999.0 {
        return Err(AppError::bad_request("标定系数必须在0-99999之间"));
    }

    info!(
        "[Terminal] 下发载重参数到 {} 辆车: coefficient={:.2}, empty={:.2}",
        data.vehicle_ids.len(),
        data.calibration_coefficient,
        data.empty_weight
    );

    let terminal_nos = get_terminal_nos_from_vehicles(pool.get_ref(), &data.vehicle_ids).await;

    let mut param_results = Vec::new();
    let mut params_map = std::collections::HashMap::new();
    params_map.insert(
        "calibration_coefficient".to_string(),
        serde_json::json!(data.calibration_coefficient),
    );
    params_map.insert(
        "empty_weight".to_string(),
        serde_json::json!(data.empty_weight),
    );
    params_map.insert(
        "full_load_weight".to_string(),
        serde_json::json!(data.full_load_weight),
    );
    params_map.insert(
        "overload_threshold".to_string(),
        serde_json::json!(data.overload_threshold),
    );
    params_map.insert(
        "sampling_interval".to_string(),
        serde_json::json!(data.sampling_interval),
    );
    params_map.insert(
        "filter_factor".to_string(),
        serde_json::json!(data.filter_factor),
    );

    let param_body = Jt808CommandBuilder::build_set_params(1, &params_map);

    for (vehicle_id, terminal_no) in terminal_nos {
        match send_jt808_command(
            &terminal_no,
            Jt808CommandId::SetParams,
            &param_body,
            "载重参数",
        )
        .await
        {
            Ok(()) => {
                param_results.push(serde_json::json!({
                    "vehicle_id": vehicle_id,
                    "terminal_no": terminal_no,
                    "status": "sent"
                }));
            },
            Err(e) => {
                warn!(
                    "[Terminal] JT808 载重参数发送失败: vehicle_id={}, terminal_no={}, error={}",
                    vehicle_id, terminal_no, e
                );
                param_results.push(serde_json::json!({
                    "vehicle_id": vehicle_id,
                    "terminal_no": terminal_no,
                    "status": "failed",
                    "error": e
                }));
            },
        }
    }

    let param_success_count = param_results
        .iter()
        .filter(|r| r.get("status").map(|s| s == "sent").unwrap_or(false))
        .count();

    let response = TerminalCommandResponse {
        code: 200,
        message: format!(
            "载重参数已下发到 {} 辆车 (成功: {})",
            data.vehicle_ids.len(),
            param_success_count
        ),
        data: serde_json::json!({
            "task_id": format!("load_{}", Utc::now().timestamp()),
            "vehicle_count": data.vehicle_ids.len(),
            "success_count": param_success_count,
            "calibration_coefficient": data.calibration_coefficient,
            "empty_weight": data.empty_weight,
            "full_load_weight": data.full_load_weight,
            "overload_threshold": data.overload_threshold,
            "sampling_interval": data.sampling_interval,
            "filter_factor": data.filter_factor,
            "results": param_results,
            "status": if param_success_count == data.vehicle_ids.len() { "success" } else { "partial" }
        }),
    };

    Ok(HttpResponse::Ok().json(response))
}

/// 下发终端基本参数
///
/// # 功能说明
/// 设置终端的基本运行参数，包括心跳、超时、定位间隔等。
#[utoipa::path(
    post,
    path = "/api/devices/terminal/params",
    request_body = TerminalParamsRequest,
    responses(
        (status = 200, description = "终端参数下发成功")
    ),
    tag = "Terminal"
)]
pub async fn send_terminal_params(
    pool: web::Data<PgPool>,
    req: web::Json<TerminalParamsRequest>,
) -> AppResult<HttpResponse> {
    let data = req.into_inner();

    if data.vehicle_ids.is_empty() {
        return Err(AppError::bad_request("请选择至少一辆车"));
    }

    // 验证参数范围
    if data.heartbeat_interval < 10 || data.heartbeat_interval > 300 {
        return Err(AppError::bad_request("心跳间隔必须在10-300秒之间"));
    }

    info!(
        "[Terminal] 下发终端参数到 {} 辆车: heartbeat={}s, location={}s",
        data.vehicle_ids.len(),
        data.heartbeat_interval,
        data.location_interval
    );

    let terminal_nos = get_terminal_nos_from_vehicles(pool.get_ref(), &data.vehicle_ids).await;

    let mut param_results = Vec::new();
    let mut params_map = std::collections::HashMap::new();
    params_map.insert(
        "heartbeat_interval".to_string(),
        serde_json::json!(data.heartbeat_interval),
    );
    params_map.insert(
        "tcp_timeout".to_string(),
        serde_json::json!(data.tcp_timeout),
    );
    params_map.insert(
        "report_interval".to_string(),
        serde_json::json!(data.location_interval),
    );
    params_map.insert(
        "sleep_interval".to_string(),
        serde_json::json!(data.sleep_interval),
    );
    params_map.insert(
        "speed_threshold".to_string(),
        serde_json::json!(data.speed_threshold),
    );

    let param_body = Jt808CommandBuilder::build_set_params(1, &params_map);

    for (vehicle_id, terminal_no) in terminal_nos {
        match send_jt808_command(
            &terminal_no,
            Jt808CommandId::SetParams,
            &param_body,
            "终端参数",
        )
        .await
        {
            Ok(()) => {
                param_results.push(serde_json::json!({
                    "vehicle_id": vehicle_id,
                    "terminal_no": terminal_no,
                    "status": "sent"
                }));
            },
            Err(e) => {
                warn!(
                    "[Terminal] JT808 终端参数发送失败: vehicle_id={}, terminal_no={}, error={}",
                    vehicle_id, terminal_no, e
                );
                param_results.push(serde_json::json!({
                    "vehicle_id": vehicle_id,
                    "terminal_no": terminal_no,
                    "status": "failed",
                    "error": e
                }));
            },
        }
    }

    let param_success_count = param_results
        .iter()
        .filter(|r| r.get("status").map(|s| s == "sent").unwrap_or(false))
        .count();

    let response = TerminalCommandResponse {
        code: 200,
        message: format!(
            "终端参数已下发到 {} 辆车 (成功: {})",
            data.vehicle_ids.len(),
            param_success_count
        ),
        data: serde_json::json!({
            "task_id": format!("term_{}", Utc::now().timestamp()),
            "vehicle_count": data.vehicle_ids.len(),
            "success_count": param_success_count,
            "heartbeat_interval": data.heartbeat_interval,
            "tcp_timeout": data.tcp_timeout,
            "location_interval": data.location_interval,
            "sleep_interval": data.sleep_interval,
            "speed_threshold": data.speed_threshold,
            "fatigue_threshold": data.fatigue_threshold,
            "results": param_results,
            "status": if param_success_count == data.vehicle_ids.len() { "success" } else { "partial" }
        }),
    };

    Ok(HttpResponse::Ok().json(response))
}

/// 下发GPS参数
///
/// # 功能说明
/// 设置GPS定位相关参数，包括定位模式、卫星数要求等。
#[utoipa::path(
    post,
    path = "/api/devices/terminal/gps-params",
    request_body = GpsParamsRequest,
    responses(
        (status = 200, description = "GPS参数下发成功")
    ),
    tag = "Terminal"
)]
pub async fn send_gps_params(
    pool: web::Data<PgPool>,
    req: web::Json<GpsParamsRequest>,
) -> AppResult<HttpResponse> {
    let data = req.into_inner();

    if data.vehicle_ids.is_empty() {
        return Err(AppError::bad_request("请选择至少一辆车"));
    }

    // 验证定位模式
    let valid_modes = ["gps", "beidou", "hybrid"];
    if !valid_modes.contains(&data.position_mode.as_str()) {
        return Err(AppError::bad_request(
            "定位模式必须是 gps/beidou/hybrid 之一",
        ));
    }

    info!(
        "[Terminal] 下发GPS参数到 {} 辆车: mode={}, min_satellites={}",
        data.vehicle_ids.len(),
        data.position_mode,
        data.min_satellites
    );

    let terminal_nos = get_terminal_nos_from_vehicles(pool.get_ref(), &data.vehicle_ids).await;

    let mut param_results = Vec::new();
    let mut params_map = std::collections::HashMap::new();
    params_map.insert(
        "position_mode".to_string(),
        serde_json::json!(data.position_mode),
    );
    params_map.insert(
        "min_satellites".to_string(),
        serde_json::json!(data.min_satellites),
    );
    params_map.insert(
        "pdop_threshold".to_string(),
        serde_json::json!(data.pdop_threshold),
    );

    let param_body = Jt808CommandBuilder::build_set_params(1, &params_map);

    for (vehicle_id, terminal_no) in terminal_nos {
        match send_jt808_command(
            &terminal_no,
            Jt808CommandId::SetParams,
            &param_body,
            "GPS参数",
        )
        .await
        {
            Ok(()) => {
                param_results.push(serde_json::json!({
                    "vehicle_id": vehicle_id,
                    "terminal_no": terminal_no,
                    "status": "sent"
                }));
            },
            Err(e) => {
                warn!(
                    "[Terminal] JT808 GPS参数发送失败: vehicle_id={}, terminal_no={}, error={}",
                    vehicle_id, terminal_no, e
                );
                param_results.push(serde_json::json!({
                    "vehicle_id": vehicle_id,
                    "terminal_no": terminal_no,
                    "status": "failed",
                    "error": e
                }));
            },
        }
    }

    let param_success_count = param_results
        .iter()
        .filter(|r| r.get("status").map(|s| s == "sent").unwrap_or(false))
        .count();

    let response = TerminalCommandResponse {
        code: 200,
        message: format!(
            "GPS参数已下发到 {} 辆车 (成功: {})",
            data.vehicle_ids.len(),
            param_success_count
        ),
        data: serde_json::json!({
            "task_id": format!("gps_{}", Utc::now().timestamp()),
            "vehicle_count": data.vehicle_ids.len(),
            "success_count": param_success_count,
            "position_mode": data.position_mode,
            "altitude_offset": data.altitude_offset,
            "min_satellites": data.min_satellites,
            "pdop_threshold": data.pdop_threshold,
            "results": param_results,
            "status": if param_success_count == data.vehicle_ids.len() { "success" } else { "partial" }
        }),
    };

    Ok(HttpResponse::Ok().json(response))
}

/// 下发通信参数
///
/// ⚠️ **危险操作**：修改通信参数可能导致终端离线！
///
/// # 功能说明
/// 设置终端的通信服务器参数和APN配置。
#[utoipa::path(
    post,
    path = "/api/devices/terminal/comm-params",
    request_body = CommParamsRequest,
    responses(
        (status = 200, description = "通信参数下发成功")
    ),
    tag = "Terminal"
)]
pub async fn send_comm_params(
    pool: web::Data<PgPool>,
    req: web::Json<CommParamsRequest>,
) -> AppResult<HttpResponse> {
    let data = req.into_inner();

    if data.vehicle_ids.is_empty() {
        return Err(AppError::bad_request("请选择至少一辆车"));
    }

    // 必填字段验证
    if data.primary_server_ip.is_empty() {
        return Err(AppError::bad_request("主服务器IP不能为空"));
    }

    // 端口范围验证
    if data.primary_server_port == 0 {
        return Err(AppError::bad_request("主服务器端口无效"));
    }

    warn!(
        "[Terminal] ⚠️ 危险操作：下发通信参数到 {} 辆车！可能导致终端离线！server={}:{}",
        data.vehicle_ids.len(),
        data.primary_server_ip,
        data.primary_server_port
    );

    let terminal_nos = get_terminal_nos_from_vehicles(pool.get_ref(), &data.vehicle_ids).await;

    let mut param_results = Vec::new();
    let mut params_map = std::collections::HashMap::new();
    params_map.insert(
        "server_ip".to_string(),
        serde_json::json!(data.primary_server_ip),
    );
    params_map.insert(
        "server_port".to_string(),
        serde_json::json!(data.primary_server_port),
    );
    params_map.insert("apn".to_string(), serde_json::json!(data.apn_name));

    let param_body = Jt808CommandBuilder::build_set_params(1, &params_map);

    for (vehicle_id, terminal_no) in terminal_nos {
        match send_jt808_command(
            &terminal_no,
            Jt808CommandId::SetParams,
            &param_body,
            "通信参数",
        )
        .await
        {
            Ok(()) => {
                param_results.push(serde_json::json!({
                    "vehicle_id": vehicle_id,
                    "terminal_no": terminal_no,
                    "status": "sent"
                }));
            },
            Err(e) => {
                warn!(
                    "[Terminal] JT808 通信参数发送失败: vehicle_id={}, terminal_no={}, error={}",
                    vehicle_id, terminal_no, e
                );
                param_results.push(serde_json::json!({
                    "vehicle_id": vehicle_id,
                    "terminal_no": terminal_no,
                    "status": "failed",
                    "error": e
                }));
            },
        }
    }

    let param_success_count = param_results
        .iter()
        .filter(|r| r.get("status").map(|s| s == "sent").unwrap_or(false))
        .count();

    let response = TerminalCommandResponse {
        code: 200,
        message: format!(
            "⚠️ 通信参数已下发到 {} 辆车 (成功: {})，终端可能需要重新连接！",
            data.vehicle_ids.len(),
            param_success_count
        ),
        data: serde_json::json!({
            "task_id": format!("comm_{}", Utc::now().timestamp()),
            "vehicle_count": data.vehicle_ids.len(),
            "success_count": param_success_count,
            "primary_server_ip": data.primary_server_ip,
            "primary_server_port": data.primary_server_port,
            "backup_server_ip": data.backup_server_ip,
            "backup_server_port": data.backup_server_port,
            "apn_name": data.apn_name,
            "has_apn_credentials": data.apn_username.is_some() && data.apn_password.is_some(),
            "results": param_results,
            "status": if param_success_count == data.vehicle_ids.len() { "success" } else { "partial" },
            "warning": "终端可能需要重新连接才能生效"
        }),
    };

    Ok(HttpResponse::Ok().json(response))
}
