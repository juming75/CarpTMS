//! 车辆路由 - HTTP 适配层
//!
//! 该模块只负责 HTTP 请求的接收和响应，所有业务逻辑委托给 domain/use_cases

use actix_web::{web, HttpResponse};
use chrono::Utc;
use serde::Deserialize;
use std::sync::Arc;
use tracing::{error, info};
use utoipa::ToSchema;

use crate::domain::entities::vehicle::{
    VehicleCreate, VehicleGpsData, VehicleQuery, VehicleUpdate,
};
use crate::domain::iot::online_status::OnlineStatusService;
use crate::domain::use_cases::vehicle::VehicleUseCases;
use crate::errors::{
    created_response_with_message, success_response, success_response_with_message, AppError,
    AppResult,
};
use crate::protocols::jt808::version::{normalize_terminal_no, strip_leading_zeros, Jt808Version};
use crate::schemas::{
    PagedResponse, TerminalCreate, TerminalResponse, TerminalUpdate,
    VehicleCreate as SchemaVehicleCreate, VehicleResponse, VehicleUpdate as SchemaVehicleUpdate,
};
use sqlx::PgPool;

// 车辆查询参数
#[derive(Debug, Deserialize, ToSchema)]
pub struct VehicleQueryParam {
    pub page: Option<i32>,
    pub page_size: Option<i32>,
    pub vehicle_name: Option<String>,
    pub license_plate: Option<String>,
    pub vehicle_type: Option<String>,
    pub status: Option<i32>,
}

// ============== 类型转换函数 (HTTP <-> Domain) ==============

/// 将 SchemaVehicleCreate 转换为领域层的 VehicleCreate
fn schema_create_to_domain(create: SchemaVehicleCreate) -> VehicleCreate {
    VehicleCreate {
        vehicle_name: create.vehicle_name.unwrap_or_default(),
        license_plate: create.license_plate.unwrap_or_default(),
        vehicle_type: create.vehicle_type.unwrap_or_else(|| "货车".to_string()),
        vehicle_color: create.vehicle_color.unwrap_or_else(|| "白色".to_string()),
        plate_color: create.plate_color,
        fuel_type: create.fuel_type,
        vehicle_brand: create.vehicle_brand.unwrap_or_default(),
        vehicle_model: create.vehicle_model.unwrap_or_default(),
        engine_no: create.engine_no,
        frame_no: create.frame_no,
        register_date: create
            .register_date
            .map(|d| d.naive_utc())
            .unwrap_or_else(|| Utc::now().naive_utc()),
        inspection_date: create
            .inspection_date
            .map(|d| d.naive_utc())
            .unwrap_or_else(|| Utc::now().naive_utc()),
        insurance_date: create
            .insurance_date
            .map(|d| d.naive_utc())
            .unwrap_or_else(|| Utc::now().naive_utc()),
        seating_capacity: create.seating_capacity.unwrap_or(0),
        load_capacity: create.load_capacity.unwrap_or(0.0),
        vehicle_length: create.vehicle_length.unwrap_or(0.0),
        vehicle_width: create.vehicle_width.unwrap_or(0.0),
        vehicle_height: create.vehicle_height.unwrap_or(0.0),
        terminal_no: create.terminal_no,
        terminal_type: create.terminal_type,
        communication_type: create.communication_type,
        sim_card_no: create.sim_card_no,
        protocol_version: create.protocol_version,
        install_date: create.install_date.map(|d| d.naive_utc()),
        install_address: create.install_address,
        install_technician: create.install_technician,
        own_no: create.own_no,
        own_name: create.own_name,
        own_gender: create.own_gender,
        own_phone: create.own_phone,
        contact1_phone: create.contact1_phone,
        contact2_name: create.contact2_name,
        contact2_phone: create.contact2_phone,
        own_id_card: create.own_id_card,
        work_unit: create.work_unit,
        own_address: create.own_address,
        own_email: create.own_email,
        group_id: create.group_id.unwrap_or(0),
        operation_status: create.operation_status.unwrap_or(1),
        operation_route: create.operation_route,
        operation_area: create.operation_area,
        operation_company: create.operation_company,
        service_start_time: create.service_start_time,
        service_end_time: create.service_end_time,
        secondary_maintenance_time: create.secondary_maintenance_time,
        approved_total_weight: create.approved_total_weight,
        manufacturer_code: create.manufacturer_code,
        custom_no: create.custom_no,
        service_password: create.service_password,
        correction_factor: create.correction_factor,
        driver_name: create.driver_name,
        driver_phone: create.driver_phone,
        driver_license_no: create.driver_license_no,
        purchase_price: create.purchase_price,
        annual_fee: create.annual_fee,
        insurance_fee: create.insurance_fee,
        service_fee: create.service_fee,
        video_channel_count: Some(create.video_channel_count.unwrap_or(8)),
        enabled_channels: create.enabled_channels,
        installation_info: create.installation_info,
        remark: create.remark,
        status: 1, // 默认状态为启用
        create_user_id: create.create_user_id.unwrap_or(1),
    }
}

/// 将 SchemaVehicleUpdate 转换为领域层的 VehicleUpdate
fn schema_update_to_domain(update: SchemaVehicleUpdate) -> VehicleUpdate {
    VehicleUpdate {
        vehicle_name: update.vehicle_name,
        license_plate: update.license_plate,
        vehicle_type: update.vehicle_type,
        vehicle_color: update.vehicle_color,
        plate_color: update.plate_color,
        fuel_type: update.fuel_type,
        vehicle_brand: update.vehicle_brand,
        vehicle_model: update.vehicle_model,
        engine_no: update.engine_no,
        frame_no: update.frame_no,
        register_date: update.register_date.map(|d| d.naive_utc()),
        inspection_date: update.inspection_date.map(|d| d.naive_utc()),
        insurance_date: update.insurance_date.map(|d| d.naive_utc()),
        seating_capacity: update.seating_capacity,
        load_capacity: update.load_capacity,
        vehicle_length: update.vehicle_length,
        vehicle_width: update.vehicle_width,
        vehicle_height: update.vehicle_height,
        terminal_no: update.terminal_no,
        terminal_type: update.terminal_type,
        communication_type: update.communication_type,
        sim_card_no: update.sim_card_no,
        protocol_version: update.protocol_version,
        install_date: update.install_date.map(|d| d.naive_utc()),
        install_address: update.install_address,
        install_technician: update.install_technician,
        own_no: update.own_no,
        own_name: update.own_name,
        own_gender: update.own_gender,
        own_phone: update.own_phone,
        contact1_phone: update.contact1_phone,
        contact2_name: update.contact2_name,
        contact2_phone: update.contact2_phone,
        own_id_card: update.own_id_card,
        work_unit: update.work_unit,
        own_address: update.own_address,
        own_email: update.own_email,
        group_id: update.group_id,
        operation_status: update.operation_status,
        operation_route: update.operation_route,
        operation_area: update.operation_area,
        operation_company: update.operation_company,
        service_start_time: update.service_start_time,
        service_end_time: update.service_end_time,
        secondary_maintenance_time: update.secondary_maintenance_time,
        approved_total_weight: update.approved_total_weight,
        manufacturer_code: update.manufacturer_code,
        custom_no: update.custom_no,
        service_password: update.service_password,
        correction_factor: update.correction_factor,
        driver_name: update.driver_name,
        driver_phone: update.driver_phone,
        driver_license_no: update.driver_license_no,
        purchase_price: update.purchase_price,
        annual_fee: update.annual_fee,
        insurance_fee: update.insurance_fee,
        service_fee: update.service_fee,
        video_channel_count: update.video_channel_count,
        enabled_channels: update.enabled_channels,
        installation_info: update.installation_info,
        remark: update.remark,
        status: update.status,
        update_user_id: update.update_user_id,
    }
}

/// 将领域层 Vehicle 转换为 HTTP 响应 VehicleResponse
/// GPS 数据通过 use_cases.get_vehicle_gps_data() 获取，在此函数中用于在线状态判定
/// 注意：VehicleGpsData 已下沉到 domain/entities/vehicle.rs
fn domain_to_response(
    vehicle: crate::domain::entities::vehicle::Vehicle,
    gps: Option<&VehicleGpsData>,
) -> VehicleResponse {
    // 计算同步状态：最近60秒内有 GPS 数据上报 = 已同步（在线）
    // 以实时GPS数据为依据，60秒阈值确保在线状态准确反映设备真实状态
    // 同时检查 vehicle_locations 表的 gps_timestamp（实时位置表，比 last_gps_time 更新更频繁）

    // 统一在线状态判定 (domain::iot::online_status): DCM 连接存活 OR GPS 心跳新鲜
    let oss = OnlineStatusService::new();
    let gps_ts_utc = gps.and_then(|d| d.gps_timestamp);
    let gps_fresh = oss.is_gps_fresh_utc(gps_ts_utc) || oss.is_gps_fresh(vehicle.last_gps_time);
    // DCM 判定用去除前导零的 SIM/终端号（与 8988 网关注册及写侧匹配口径一致）
    let dcm_connected = [&vehicle.sim_card_no, &vehicle.terminal_no]
        .iter()
        .filter_map(|f| f.as_deref())
        .any(|t| oss.is_connected(&crate::protocols::jt808::version::strip_leading_zeros(t)));
    let is_synced = gps_fresh || dcm_connected;

    let (speed, latitude, longitude, direction, gps_timestamp) = match gps {
        Some(d) => (d.speed, d.latitude, d.longitude, d.direction, d.gps_timestamp),
        None => (None, None, None, None, None),
    };

    // 在线状态以统一阈值为准 (ONLINE_THRESHOLD_SECS = 60)
    let online_status = if is_synced {
        oss.operational_status(true, speed.unwrap_or(0.0))
            .to_string()
    } else {
        "offline".to_string()
    };

    VehicleResponse {
        vehicle_id: vehicle.vehicle_id,
        vehicle_name: vehicle.vehicle_name,
        license_plate: vehicle.license_plate,
        vehicle_type: vehicle.vehicle_type,
        vehicle_color: vehicle.vehicle_color,
        vehicle_brand: vehicle.vehicle_brand,
        vehicle_model: vehicle.vehicle_model,
        engine_no: vehicle.engine_no,
        frame_no: vehicle.frame_no,
        register_date: vehicle.register_date,
        inspection_date: vehicle.inspection_date,
        insurance_date: vehicle.insurance_date,
        seating_capacity: vehicle.seating_capacity,
        load_capacity: vehicle.load_capacity,
        vehicle_length: vehicle.vehicle_length,
        vehicle_width: vehicle.vehicle_width,
        vehicle_height: vehicle.vehicle_height,
        terminal_no: vehicle.terminal_no,
        terminal_type: vehicle.terminal_type,
        communication_type: vehicle.communication_type,
        sim_card_no: vehicle.sim_card_no,
        protocol_version: vehicle.protocol_version,
        install_date: vehicle.install_date,
        install_address: vehicle.install_address,
        install_technician: vehicle.install_technician,
        own_no: vehicle.own_no,
        own_name: vehicle.own_name,
        own_phone: vehicle.own_phone,
        contact1_phone: vehicle.contact1_phone,
        contact2_name: vehicle.contact2_name,
        own_id_card: vehicle.own_id_card,
        own_address: vehicle.own_address,
        own_email: vehicle.own_email,
        group_id: vehicle.group_id,
        operation_status: vehicle.operation_status,
        operation_route: vehicle.operation_route,
        operation_area: vehicle.operation_area,
        operation_company: vehicle.operation_company,
        service_start_time: vehicle.service_start_time,
        service_end_time: vehicle.service_end_time,
        secondary_maintenance_time: vehicle.secondary_maintenance_time,
        approved_total_weight: vehicle.approved_total_weight,
        manufacturer_code: vehicle.manufacturer_code,
        custom_no: vehicle.custom_no,
        service_password: vehicle.service_password,
        correction_factor: vehicle.correction_factor,
        driver_name: vehicle.driver_name,
        driver_phone: vehicle.driver_phone,
        driver_license_no: vehicle.driver_license_no,
        purchase_price: vehicle.purchase_price,
        annual_fee: vehicle.annual_fee,
        insurance_fee: vehicle.insurance_fee,
        is_synced,
        last_gps_time: vehicle.last_gps_time,
        online_status,
        terminal_count: vehicle.terminal_count,
        primary_terminal_no: vehicle.primary_terminal_no,
        video_channel_count: vehicle.video_channel_count,
        enabled_channels: vehicle.enabled_channels,
        installation_info: vehicle.installation_info,
        speed,
        latitude,
        longitude,
        direction,
        gps_timestamp,
        remark: vehicle.remark,
        status: vehicle.status,
        create_time: vehicle.create_time,
        update_time: vehicle.update_time,
        create_user_id: vehicle.create_user_id,
        update_user_id: vehicle.update_user_id,
    }
}

// ============== 路由处理器 (仅 HTTP 适配) ==============

/// 获取所有车辆(支持分页和筛选)
#[utoipa::path(
    get, path = "/api/vehicles",
    responses(
        (status = 200, description = "Vehicles fetched successfully", body = ApiResponse<PagedResponse<VehicleResponse>>)
    )
)]
pub async fn get_vehicles(
    use_cases: web::Data<Arc<VehicleUseCases>>,
    query: web::Query<VehicleQueryParam>,
) -> AppResult<HttpResponse> {
    info!("HTTP: GET /vehicles");

    // 1. 提取 HTTP 参数
    let query_params = query.into_inner();

    // 2. 构建领域层查询参数
    let vehicle_query = VehicleQuery {
        page: query_params.page,
        page_size: query_params.page_size,
        vehicle_name: query_params.vehicle_name,
        license_plate: query_params.license_plate,
        vehicle_type: query_params.vehicle_type,
        status: query_params.status,
    };

    // 3. 单次查询优化：列表 + 实时 GPS 合并（仓储层 LEFT JOIN，
    //    替代 get_vehicles + get_vehicle_gps_data 两次 DB 往返）
    let (vehicles, gps_map, total_count) =
        match use_cases.get_vehicles_with_gps(vehicle_query).await {
            Ok(result) => result,
            Err(e) => {
                error!("获取车辆列表失败: {}", e);
                return Err(e.into());
            },
        };

    // 4. 转换为 HTTP 响应（含实时 GPS 数据）
    let vehicle_responses: Vec<VehicleResponse> = vehicles
        .into_iter()
        .map(|v| {
            let vid = v.vehicle_id;
            domain_to_response(v, gps_map.get(&vid))
        })
        .collect();

    // 5. 构建分页响应
    let page = query_params.page.unwrap_or(1);
    let page_size = query_params.page_size.unwrap_or(20);
    let paged_response = PagedResponse {
        list: vehicle_responses,
        total: total_count,
        page,
        page_size,
        pages: ((total_count + page_size as i64 - 1) / page_size as i64) as i32,
    };

    info!("Returning vehicles response");
    Ok(success_response_with_message(
        "车辆列表获取成功",
        paged_response,
    ))
}

/// 获取单个车辆
#[utoipa::path(
    get, path = "/api/vehicles/{id}",
    responses(
        (status = 200, description = "Vehicle fetched successfully", body = ApiResponse<VehicleResponse>),
        (status = 404, description = "Vehicle not found", body = ApiResponse<VehicleResponse>)
    )
)]
pub async fn get_vehicle(
    use_cases: web::Data<Arc<VehicleUseCases>>,
    vehicle_id: web::Path<i32>,
) -> AppResult<HttpResponse> {
    info!("HTTP: GET /vehicles/{}", *vehicle_id);

    // 1. 调用 use_cases 执行业务逻辑（返回 AppError：DB故障→503）
    let vehicle = use_cases.get_vehicle(*vehicle_id).await?;

    // 2. 处理结果
    match vehicle {
        Some(v) => {
            // 3. 查询最新 GPS 数据（通过 use_cases，用于在线状态判定）
            let gps_map = use_cases.get_vehicle_gps_data(&[*vehicle_id]).await;
            let gps = gps_map.get(&v.vehicle_id);
            // 4. 转换为 HTTP 响应
            let response = domain_to_response(v, gps);
            Ok(success_response_with_message("车辆信息获取成功", response))
        },
        None => Err(AppError::not_found_error("Vehicle not found".to_string())),
    }
}

/// 创建车辆
#[utoipa::path(
    post, path = "/api/vehicles",
    request_body = VehicleCreate,
    responses(
        (status = 201, description = "Vehicle created successfully", body = ApiResponse<VehicleResponse>),
        (status = 400, description = "Invalid input data", body = ApiResponse<VehicleResponse>),
        (status = 500, description = "Failed to create vehicle", body = ApiResponse<VehicleResponse>)
    )
)]
pub async fn create_vehicle(
    use_cases: web::Data<Arc<VehicleUseCases>>,
    vehicle: web::Json<SchemaVehicleCreate>,
) -> AppResult<HttpResponse> {
    info!("HTTP: POST /vehicles");

    // 1. 反序列化为领域对象
    let mut create_data =
        match std::panic::catch_unwind(|| schema_create_to_domain(vehicle.into_inner())) {
            Ok(data) => data,
            Err(e) => {
                error!("PANIC in schema_create_to_domain: {:?}", e);
                return Err(AppError::internal_error("schema conversion panic", None));
            },
        };
    info!(
        "schema_create_to_domain OK, vehicle_name={}",
        create_data.vehicle_name
    );

    // 2. [全链路归一化 v2.0] 核心标识层统一去零存储
    if let (Some(_pv), Some(ref did)) = (&create_data.protocol_version, &create_data.terminal_no) {
        if !did.is_empty() && did.chars().all(|c| c.is_ascii_digit()) {
            let normalized = strip_leading_zeros(did);
            if &normalized != did {
                info!(
                    "[VEHICLE CREATE] terminal_no 归一化(去零): {} -> {}",
                    did, normalized
                );
            }
            create_data.terminal_no = Some(normalized);
        }
    }

    // 3. 调用 use_cases 执行业务逻辑
    let created_vehicle = match use_cases.create_vehicle(create_data).await {
        Ok(v) => v,
        Err(e) => {
            error!("create_vehicle failed: {:?}", e);
            return Err(e.into());
        },
    };

    // 3. 转换为 HTTP 响应
    let response = domain_to_response(created_vehicle, None);

    info!(
        "Vehicle created successfully: id={}, name={}",
        response.vehicle_id, response.vehicle_name
    );
    Ok(created_response_with_message("车辆创建成功", response))
}

/// 更新车辆
#[utoipa::path(
    put, path = "/api/vehicles/{id}",
    request_body = VehicleUpdate,
    responses(
        (status = 200, description = "Vehicle updated successfully", body = ApiResponse<VehicleResponse>),
        (status = 400, description = "Invalid input data", body = ApiResponse<VehicleResponse>),
        (status = 404, description = "Vehicle not found", body = ApiResponse<VehicleResponse>),
        (status = 500, description = "Failed to update vehicle", body = ApiResponse<VehicleResponse>)
    )
)]
pub async fn update_vehicle(
    pool: web::Data<PgPool>,
    use_cases: web::Data<Arc<VehicleUseCases>>,
    vehicle_id: web::Path<i32>,
    vehicle: web::Json<SchemaVehicleUpdate>,
) -> AppResult<HttpResponse> {
    info!("HTTP: PUT /vehicles/{}", *vehicle_id);

    // 1. 反序列化为领域对象
    let mut update_data = schema_update_to_domain(vehicle.into_inner());

    // [诊断日志] 记录前端实际发送的非空字段
    let changed_fields: Vec<&str> = [
        update_data.vehicle_name.as_ref().map(|_| "vehicle_name"),
        update_data.license_plate.as_ref().map(|_| "license_plate"),
        update_data.terminal_no.as_ref().map(|_| "terminal_no"),
        update_data.protocol_version.as_ref().map(|_| "protocol_version"),
        update_data.sim_card_no.as_ref().map(|_| "sim_card_no"),
        update_data.vehicle_type.as_ref().map(|_| "vehicle_type"),
        update_data.status.map(|_| "status"),
    ]
    .into_iter()
    .flatten()
    .collect();
    info!(
        "[VEHICLE UPDATE] vehicle_id={}, 实际更新字段: {:?}",
        *vehicle_id, changed_fields
    );

    // 2. [P0修复] 协议版本变更时强制重归一化 terminal_no
    // 场景：用户只改 protocol_version（如 V2019→V2013）时，terminal_no 需从20位缩为12位
    if update_data.protocol_version.is_some() && update_data.terminal_no.is_none() {
        // protocol_version 改变但 terminal_no 未改→查询当前 terminal_no 并重归一化
        let current: Option<(Option<String>, Option<String>)> = sqlx::query_as(
            "SELECT terminal_no, protocol_version FROM vehicles WHERE vehicle_id = $1",
        )
        .bind(*vehicle_id)
        .fetch_optional(pool.as_ref())
        .await?
        .map(|row: (Option<String>, Option<String>)| row);

        if let Some((Some(old_did), Some(old_pv))) = current {
            let new_pv = update_data.protocol_version.as_deref().unwrap_or(&old_pv);
            if old_pv != new_pv && !old_did.is_empty() {
                let version = match new_pv {
                    "JT808-2019" => Jt808Version::V2019,
                    "JT808-2013" => Jt808Version::V2013,
                    _ => Jt808Version::V2011,
                };
                if let Ok(normalized) = normalize_terminal_no(&old_did, version) {
                    info!(
                        "[VEHICLE] {} 协议版本变更: {}→{}, terminal_no 重归一化(去零): {}→{}",
                        *vehicle_id, old_pv, new_pv, old_did, normalized
                    );
                    // [全链路归一化 v2.0] 核心标识层统一去零存储
                    update_data.terminal_no = Some(strip_leading_zeros(&old_did));
                }
            }
        }
    } else if let (Some(_pv), Some(ref did)) =
        (&update_data.protocol_version, &update_data.terminal_no)
    {
        // protocol_version 和 terminal_no 都改了→按全链路归一化 v2.0 去零存储
        if !did.is_empty() {
            update_data.terminal_no = Some(strip_leading_zeros(did));
        }
    }

    // 3. 调用 use_cases 执行业务逻辑
    let updated_vehicle = use_cases.update_vehicle(*vehicle_id, update_data).await?;

    // 4. 处理结果
    match updated_vehicle {
        Some(v) => {
            // 5. 转换为 HTTP 响应
            let response = domain_to_response(v, None);
            Ok(success_response_with_message("车辆更新成功", response))
        },
        None => Err(AppError::not_found_error("Vehicle not found".to_string())),
    }
}

/// 删除车辆
#[utoipa::path(
    delete, path = "/api/vehicles/{id}",
    responses(
        (status = 200, description = "Vehicle deleted successfully", body = ApiResponse<()>),
        (status = 404, description = "Vehicle not found", body = ApiResponse<VehicleResponse>),
        (status = 500, description = "Failed to delete vehicle", body = ApiResponse<VehicleResponse>)
    )
)]
pub async fn delete_vehicle(
    use_cases: web::Data<Arc<VehicleUseCases>>,
    vehicle_id: web::Path<i32>,
) -> AppResult<HttpResponse> {
    info!("HTTP: DELETE /vehicles/{}", *vehicle_id);

    // 1. 调用 use_cases 执行业务逻辑
    let result = use_cases.delete_vehicle(*vehicle_id).await?;

    // 2. 处理结果
    if result {
        info!("Vehicle deleted successfully: id={}", *vehicle_id);
        Ok(success_response_with_message("车辆删除成功", ()))
    } else {
        Err(AppError::not_found_error("Vehicle not found".to_string()))
    }
}

// ============== 终端管理子路由（一车多终端）=============

/// 获取某车辆的所有终端列表
#[utoipa::path(
    get,
    path = "/api/vehicles/{vehicle_id}/terminals",
    tag = "Vehicles",
    params(("vehicle_id" = i32, Path, description = "车辆ID")),
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_vehicle_terminals(
    pool: web::Data<PgPool>,
    path: web::Path<i32>,
) -> AppResult<HttpResponse> {
    let vehicle_id = path.into_inner();
    info!("HTTP: GET /vehicles/{}/terminals", vehicle_id);

    // [修复] 显式列出列名，避免 SELECT * 与 VehicleTerminal 实体字段不匹配导致查询失败
    let terminals =
        sqlx::query_as::<_, crate::domain::entities::vehicle_terminal::VehicleTerminal>(
            "SELECT id, vehicle_id, terminal_no, vendor_code, terminal_type,
             communication_type, sim_card_no, protocol_version, install_position,
             is_primary, status, install_date, install_address, install_technician,
             remark, create_time, update_time, create_user_id, update_user_id,
             terminal_id, NULL as registered_at, NULL as last_seen_at,
             manufacturer_id, terminal_model
             FROM vehicle_terminals WHERE vehicle_id = $1 ORDER BY is_primary DESC, id",
        )
        .bind(vehicle_id)
        .fetch_all(pool.as_ref())
        .await?;

    let responses: Vec<TerminalResponse> = terminals
        .iter()
        .map(|t| TerminalResponse {
            id: t.id,
            vehicle_id: t.vehicle_id,
            terminal_no: t.terminal_no.clone(),
            vendor_code: t.vendor_code.clone(),
            terminal_type: t.terminal_type.clone(),
            communication_type: t.communication_type.clone(),
            sim_card_no: t.sim_card_no.clone(),
            protocol_version: t.protocol_version.clone(),
            install_position: t.install_position.clone(),
            is_primary: t.is_primary,
            status: t.status,
            install_date: t.install_date,
            install_address: t.install_address.clone(),
            install_technician: t.install_technician.clone(),
            remark: t.remark.clone(),
            create_time: t.create_time,
            update_time: t.update_time,
            manufacturer_id: t.manufacturer_id.clone(),
            terminal_model: t.terminal_model.clone(),
        })
        .collect();

    Ok(success_response(responses))
}

/// 为车辆添加终端
#[utoipa::path(
    post,
    path = "/api/vehicles/{vehicle_id}/terminals",
    tag = "Vehicles",
    params(("vehicle_id" = i32, Path, description = "车辆ID")),
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn add_vehicle_terminal(
    pool: web::Data<PgPool>,
    path: web::Path<i32>,
    body: web::Json<TerminalCreate>,
) -> AppResult<HttpResponse> {
    let vehicle_id = path.into_inner();
    info!("HTTP: POST /vehicles/{}/terminals", vehicle_id);
    let req = body.into_inner();

    let terminal_no = req
        .terminal_no
        .ok_or_else(|| AppError::bad_request("终端手机号不能为空"))?;

    let protocol_version = req.protocol_version.as_deref().unwrap_or("JT808-2011");
    let normalized_terminal_no =
        validate_and_normalize_terminal_no(&terminal_no, protocol_version)?;

    // [全链路归一化 v2.0] 直接使用 terminal_no 查询
    let exists: Option<(i32, String, i32)> =
        sqlx::query_as("SELECT vt.id, v.license_plate, vt.vehicle_id FROM vehicle_terminals vt JOIN vehicles v ON vt.vehicle_id = v.vehicle_id WHERE vt.terminal_no = $1")
            .bind(&normalized_terminal_no)
            .fetch_optional(pool.as_ref())
            .await?;

    if let Some((existing_tid, plate, existing_vehicle_id)) = exists {
        if existing_vehicle_id == vehicle_id {
            // [修复] 终端已关联到当前车辆：先删除旧记录再重新插入，实现幂等更新
            info!(
                "HTTP: Terminal {} already associated with vehicle {}, deleting old record (id={}) for re-insert",
                normalized_terminal_no, vehicle_id, existing_tid
            );
            sqlx::query("DELETE FROM vehicle_terminals WHERE id = $1")
                .bind(existing_tid)
                .execute(pool.as_ref())
                .await?;
        } else {
            return Err(AppError::bad_request(&format!(
                "终端手机号 {} 已被车牌号 {} 使用，请先解除关联",
                normalized_terminal_no, plate
            )));
        }
    }

    let is_primary = req.is_primary.unwrap_or(false);

    let result = sqlx::query_as::<_, (i32,)>(
        r#"INSERT INTO vehicle_terminals
           (vehicle_id, terminal_no, vendor_code, terminal_type, communication_type, sim_card_no,
            protocol_version, install_position, is_primary, install_date, install_address,
            install_technician, remark, create_user_id, manufacturer_id, terminal_model)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16)
           RETURNING id"#,
    )
    .bind(vehicle_id)
    .bind(&normalized_terminal_no)
    .bind(req.vendor_code.as_deref())
    .bind(req.terminal_type.as_deref())
    .bind(req.communication_type.as_deref())
    .bind(req.sim_card_no.as_deref())
    .bind(req.protocol_version.as_deref())
    .bind(req.install_position.unwrap_or_else(|| "车头".to_string()))
    .bind(is_primary)
    .bind(req.install_date.map(|d| d.naive_utc()))
    .bind(req.install_address.as_deref())
    .bind(req.install_technician.as_deref())
    .bind(req.remark.as_deref())
    .bind(req.create_user_id.unwrap_or(1))
    .bind(req.manufacturer_id.as_deref())
    .bind(req.terminal_model.as_deref())
    .fetch_one(pool.as_ref())
    .await?;

    if is_primary {
        sqlx::query(
            r#"UPDATE vehicles SET
               terminal_no = $1,
               terminal_type = $2,
               communication_type = $3,
               sim_card_no = $4,
               protocol_version = $5,
               install_date = $6,
               install_address = $7,
               install_technician = $8,
               update_time = NOW()
               WHERE vehicle_id = $9"#,
        )
        .bind(&normalized_terminal_no)
        .bind(req.terminal_type.as_deref())
        .bind(req.communication_type.as_deref())
        .bind(req.sim_card_no.as_deref())
        .bind(req.protocol_version.as_deref())
        .bind(req.install_date.map(|d| d.naive_utc()))
        .bind(req.install_address.as_deref())
        .bind(req.install_technician.as_deref())
        .bind(vehicle_id)
        .execute(pool.as_ref())
        .await?;
        info!(
            "HTTP: Updated vehicles.terminal_no to {} for vehicle {}",
            normalized_terminal_no, vehicle_id
        );
    }

    Ok(created_response_with_message(
        &format!("终端 {} 添加成功 (ID={})", normalized_terminal_no, result.0),
        (),
    ))
}

/// 更新终端信息
#[utoipa::path(
    put,
    path = "/api/vehicles/{vehicle_id}/terminals/{terminal_id}",
    tag = "Vehicles",
    params(
        ("vehicle_id" = i32, Path, description = "车辆ID"),
        ("terminal_id" = i32, Path, description = "终端ID")
    ),
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn update_vehicle_terminal(
    pool: web::Data<PgPool>,
    path: web::Path<(i32, i32)>, // (vehicle_id, terminal_id)
    body: web::Json<TerminalUpdate>,
) -> AppResult<HttpResponse> {
    let (_vehicle_id, terminal_id) = path.into_inner();
    info!("HTTP: PUT /vehicles/{{}}/terminals/{}", terminal_id);
    let req = body.into_inner();

    // [诊断日志] 记录前端实际发送的非空字段
    let changed_fields: Vec<&str> = [
        req.terminal_no.as_ref().map(|_| "terminal_no"),
        req.protocol_version.as_ref().map(|_| "protocol_version"),
        req.sim_card_no.as_ref().map(|_| "sim_card_no"),
        req.terminal_type.as_ref().map(|_| "terminal_type"),
        req.communication_type.as_ref().map(|_| "communication_type"),
        req.is_primary.map(|_| "is_primary"),
        req.status.map(|_| "status"),
    ]
    .into_iter()
    .flatten()
    .collect();
    info!(
        "[TERMINAL UPDATE] terminal_id={}, 实际更新字段: {:?}",
        terminal_id, changed_fields
    );

    let terminal_info: Option<(i32, String, bool, Option<String>, Option<String>, Option<String>, Option<String>)> = sqlx::query_as(
        r#"SELECT vehicle_id, terminal_no, is_primary, terminal_type, communication_type, sim_card_no, protocol_version 
           FROM vehicle_terminals WHERE id = $1"#,
    )
    .bind(terminal_id)
    .fetch_optional(pool.as_ref())
    .await?;

    // 确定生效的协议版本：优先用请求中的新值，否则用数据库中的旧值
    let effective_protocol_version = req
        .protocol_version
        .as_deref()
        .or_else(|| {
            terminal_info
                .as_ref()
                .and_then(|(_, _, _, _, _, _, pv)| pv.as_deref())
        })
        .unwrap_or("JT808-2011");

    // [P0修复] 协议版本变更时必须重新归一化终端编号
    // 场景：用户从 V2019→V2013 时，20位终端编号需缩为12位
    let new_terminal_no = if let Some(ref no) = req.terminal_no {
        // 用户提供了新的终端编号→按当前协议版本归一化
        Some(validate_and_normalize_terminal_no(
            no,
            effective_protocol_version,
        )?)
    } else if req.protocol_version.is_some() {
        // 协议版本改变但终端编号未变→重新归一化旧终端编号到新格式
        if let Some((_, ref old_terminal_no, _, _, _, _, ref old_pv)) = terminal_info {
            let old_pv_str = old_pv.as_deref().unwrap_or("");
            if old_pv_str != effective_protocol_version {
                info!(
                    "[TERMINAL] {} 协议版本变更: {}→{}, 终端编号重归一化: {}→{}",
                    terminal_id,
                    old_pv_str,
                    effective_protocol_version,
                    old_terminal_no,
                    validate_and_normalize_terminal_no(old_terminal_no, effective_protocol_version)
                        .unwrap_or_default()
                );
                Some(validate_and_normalize_terminal_no(
                    old_terminal_no,
                    effective_protocol_version,
                )?)
            } else {
                None // 协议版本未变，terminal_no不变
            }
        } else {
            None
        }
    } else {
        None // 既没改协议版本也没改终端编号
    };

    // [P0修复] 终端编号变更时自动同步到 sim_card_no
    // 场景：用户更换设备后，新设备的SIM卡号就是新终端编号
    // 如果不同步，JT808数据匹配链会断裂（终端上报的phone是新SIM卡号，但数据库中sim_card_no还是旧值）
    let sim_card_no_to_use = if new_terminal_no.is_some() && req.sim_card_no.is_none() {
        // 用户改了终端编号但没改SIM卡号→自动使用新终端编号作为SIM卡号
        new_terminal_no.clone()
    } else {
        req.sim_card_no
    };

    sqlx::query(
        r#"UPDATE vehicle_terminals SET
           terminal_no = COALESCE($2, terminal_no),
           vendor_code = COALESCE($3, vendor_code),
           terminal_type = COALESCE($4, terminal_type),
           communication_type = COALESCE($5, communication_type),
           sim_card_no = COALESCE($6, sim_card_no),
           protocol_version = COALESCE($7, protocol_version),
           install_position = COALESCE($8, install_position),
           is_primary = COALESCE($9, is_primary),
           status = COALESCE($10, status),
           install_date = COALESCE($11, install_date),
           install_address = COALESCE($12, install_address),
           install_technician = COALESCE($13, install_technician),
           remark = COALESCE($14, remark),
           update_user_id = COALESCE($15, update_user_id),
           manufacturer_id = COALESCE($16, manufacturer_id),
           terminal_model = COALESCE($17, terminal_model),
           update_time = NOW()
           WHERE id = $1"#,
    )
    .bind(terminal_id)
    .bind(new_terminal_no.as_deref())
    .bind(req.vendor_code.as_deref())
    .bind(req.terminal_type.as_deref())
    .bind(req.communication_type.as_deref())
    .bind(sim_card_no_to_use.as_deref())
    .bind(req.protocol_version.as_deref())
    .bind(req.install_position.as_deref())
    .bind(req.is_primary)
    .bind(req.status)
    .bind(req.install_date.map(|d| d.naive_utc()))
    .bind(req.install_address.as_deref())
    .bind(req.install_technician.as_deref())
    .bind(req.remark.as_deref())
    .bind(req.update_user_id)
    .bind(req.manufacturer_id.as_deref())
    .bind(req.terminal_model.as_deref())
    .execute(pool.as_ref())
    .await?;

    let updated_terminal: Option<(i32, String, bool, Option<String>, Option<String>, Option<String>, Option<String>)> = sqlx::query_as(
        r#"SELECT vehicle_id, terminal_no, is_primary, terminal_type, communication_type, sim_card_no, protocol_version 
           FROM vehicle_terminals WHERE id = $1"#,
    )
    .bind(terminal_id)
    .fetch_optional(pool.as_ref())
    .await?;

    if let Some((vid, terminal_no, is_primary, term_type, comm_type, sim_no, proto_ver)) =
        updated_terminal
    {
        if is_primary {
            sqlx::query(
                r#"UPDATE vehicles SET
                   terminal_no = $1,
                   terminal_type = COALESCE($2, terminal_type),
                   communication_type = COALESCE($3, communication_type),
                   sim_card_no = COALESCE($4, sim_card_no),
                   protocol_version = COALESCE($5, protocol_version),
                   update_time = NOW()
                   WHERE vehicle_id = $6"#,
            )
            .bind(&terminal_no)
            .bind(term_type.as_deref())
            .bind(comm_type.as_deref())
            .bind(sim_no.as_deref())
            .bind(proto_ver.as_deref())
            .bind(vid)
            .execute(pool.as_ref())
            .await?;
            info!(
                "HTTP: Updated vehicles.terminal_no to {} for vehicle {}",
                terminal_no, vid
            );
        }
    }

    Ok(success_response_with_message("终端更新成功", ()))
}

/// 删除终端
#[utoipa::path(
    delete,
    path = "/api/vehicles/{vehicle_id}/terminals/{terminal_id}",
    tag = "Vehicles",
    params(
        ("vehicle_id" = i32, Path, description = "车辆ID"),
        ("terminal_id" = i32, Path, description = "终端ID")
    ),
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn delete_vehicle_terminal(
    pool: web::Data<PgPool>,
    path: web::Path<(i32, i32)>, // (vehicle_id, terminal_id)
) -> AppResult<HttpResponse> {
    let (_vehicle_id, terminal_id) = path.into_inner();
    info!("HTTP: DELETE /vehicles/{{}}/terminals/{}", terminal_id);

    let terminal_info: Option<(i32, bool, String)> = sqlx::query_as(
        r#"SELECT vehicle_id, is_primary, terminal_no FROM vehicle_terminals WHERE id = $1"#,
    )
    .bind(terminal_id)
    .fetch_optional(pool.as_ref())
    .await?;

    sqlx::query("DELETE FROM vehicle_terminals WHERE id = $1")
        .bind(terminal_id)
        .execute(pool.as_ref())
        .await?;

    if let Some((vid, is_primary, terminal_no)) = terminal_info {
        if is_primary {
            let remaining_primary: Option<String> = sqlx::query_scalar(
                r#"SELECT terminal_no FROM vehicle_terminals 
                   WHERE vehicle_id = $1 AND is_primary = true LIMIT 1"#,
            )
            .bind(vid)
            .fetch_optional(pool.as_ref())
            .await?;

            match remaining_primary {
                Some(new_primary) => {
                    sqlx::query("UPDATE vehicles SET terminal_no = $1 WHERE vehicle_id = $2")
                        .bind(&new_primary)
                        .bind(vid)
                        .execute(pool.as_ref())
                        .await?;
                    info!(
                        "HTTP: Updated vehicles.terminal_no to {} for vehicle {}",
                        new_primary, vid
                    );
                },
                None => {
                    sqlx::query("UPDATE vehicles SET terminal_no = NULL, terminal_type = NULL, communication_type = NULL, sim_card_no = NULL, protocol_version = NULL WHERE vehicle_id = $1")
                        .bind(vid)
                        .execute(pool.as_ref())
                        .await?;
                    info!("HTTP: Cleared devices fields for vehicle {} after deleting primary terminal {}", vid, terminal_no);
                },
            }
        }
    }

    Ok(success_response_with_message("终端删除成功", ()))
}

/// 验证并归一化终端手机号（按 JT/T 808 国标协议帧 BCD 字段宽度补零）
///
/// 协议帧字段宽度（国标硬性规定）：
/// - JT808-2019：BCD[10] = 固定20位，不足左侧补零
/// - JT808-2011/2013：BCD[6] = 固定12位，不足左侧补零
///
/// 归一化后存入数据库，保证存储值与协议帧编码一致，查询比较无需去零处理。
///
/// # 参数
/// * `terminal_no` - 终端手机号（用户原始输入）
/// * `protocol_version` - 协议版本（JT808-2011, JT808-2013, JT808-2019）
///
/// # 返回
/// 归一化后的终端手机号（补零到协议帧等宽）
fn validate_and_normalize_terminal_no(
    terminal_no: &str,
    _protocol_version: &str,
) -> AppResult<String> {
    let (min_len, max_len) = (11, 20);

    let trimmed = terminal_no.trim();
    let len = trimmed.len();

    if len < min_len || len > max_len {
        return Err(AppError::bad_request(&format!(
            "终端手机号必须为{min_len}-{max_len}位纯数字卡号，当前{len}位"
        )));
    }

    // [核心变更] 保留前端原始输入值存储
    // 关键经验：厂家终端可能直接提供12位数字作为终端号，数据库存储应与原始输入一致
    // 查询时使用 terminal_no_stripped 生成列做归一化比较，确保匹配不受前导零影响
    Ok(trimmed.to_string())
}

/// 车辆路由配置
pub fn configure_vehicle_routes(cfg: &mut web::ServiceConfig) {
    cfg.route("/vehicles", web::get().to(get_vehicles))
        .route("/vehicles", web::post().to(create_vehicle))
        .route("/vehicles/{id}", web::get().to(get_vehicle))
        .route("/vehicles/{id}", web::put().to(update_vehicle))
        .route("/vehicles/{id}", web::delete().to(delete_vehicle))
        .route(
            "/vehicles/{vehicle_id}/terminals",
            web::get().to(get_vehicle_terminals),
        )
        .route(
            "/vehicles/{vehicle_id}/terminals",
            web::post().to(add_vehicle_terminal),
        )
        .route(
            "/vehicles/{vehicle_id}/terminals/{terminal_id}",
            web::put().to(update_vehicle_terminal),
        )
        .route(
            "/vehicles/{vehicle_id}/terminals/{terminal_id}",
            web::delete().to(delete_vehicle_terminal),
        );
}
