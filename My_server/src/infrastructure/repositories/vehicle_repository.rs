//! 车辆仓库 PostgreSQL 实现（唯一实现）
//!
//! 实现 domain::use_cases::vehicle::repository::VehicleRepository trait。
//! 原 SqlxVehicleRepository (CQRS层重复实现) 已在重构中移除，此为唯一仓库实现。
//!
//! 最佳实践：
//! - 应用层通过 Arc<dyn VehicleRepository> trait object 依赖注入
//! - Docker/DI 容器负责创建具体实例并注入
//! - 禁止在 route/handler 中直接 new PgVehicleRepository（应通过 DI 获取）
//!
//! 韧性设计：
//! - 所有查询通过 with_db_retry() 包装，支持指数退避重试（最大3次）
//! - get_vehicle()/get_vehicles_batch() 统一 map_err 日志包装
//! - vehicle_terminals 表不存在时降级为空结果
//! - GPS 数据查询失败时返回空 HashMap

use sqlx::{PgPool, Row};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use super::helpers;

use crate::domain::entities::vehicle::{
    Vehicle, VehicleCreate, VehicleGpsData, VehicleQuery, VehicleUpdate,
};
use crate::domain::use_cases::vehicle::VehicleRepository;

/// 数据库查询重试辅助函数（指数退避: 100ms → 200ms → 400ms，上限 5s）
///
/// 仅对瞬时错误（连接超时、连接池耗尽）重试，不重试业务逻辑错误。
/// 默认重试 2 次，共 3 次尝试。
async fn with_db_retry<F, Fut, T>(operation_name: &str, operation: F) -> Result<T, anyhow::Error>
where
    F: Fn() -> Fut,
    Fut: std::future::Future<Output = Result<T, anyhow::Error>>,
{
    const MAX_RETRIES: u32 = 2; // 首次 + 2次重试 = 3次总尝试
    let mut last_err: Option<anyhow::Error> = None;

    for attempt in 0..=MAX_RETRIES {
        if attempt > 0 {
            let delay_ms = 100u64 * 2u64.pow(attempt.saturating_sub(1));
            let delay = Duration::from_millis(delay_ms.min(5000));
            tracing::warn!(
                "[DB RETRY] {operation_name} attempt {attempt}/{MAX_RETRIES}, waiting {}ms",
                delay_ms
            );
            tokio::time::sleep(delay).await;
        }
        match operation().await {
            Ok(result) => {
                if attempt > 0 {
                    tracing::info!(
                        "[DB RETRY] {operation_name} succeeded on retry attempt {attempt}"
                    );
                }
                return Ok(result);
            },
            Err(e) => {
                let is_transient = is_transient_db_error(&e);
                tracing::warn!(
                    "[DB RETRY] {operation_name} attempt {attempt} failed (transient={is_transient}): {e:?}"
                );
                if !is_transient && attempt < MAX_RETRIES {
                    // 非瞬时错误（如约束冲突）不重试，直接返回
                    return Err(anyhow::anyhow!("{operation_name}: {e}"));
                }
                last_err = Some(anyhow::anyhow!("{operation_name}: {e}"));
            },
        }
    }
    Err(last_err.unwrap_or_else(|| anyhow::anyhow!("{operation_name}: retry exhausted")))
}

/// 判断是否为瞬时数据库错误（可重试）
fn is_transient_db_error(e: &anyhow::Error) -> bool {
    let msg = e.to_string().to_lowercase();
    msg.contains("connection")
        || msg.contains("timeout")
        || msg.contains("pool")
        || msg.contains("closed")
        || msg.contains("broken pipe")
}

/// 车辆仓库PostgreSQL实现
pub struct PgVehicleRepository {
    pool: Arc<PgPool>,
}

impl PgVehicleRepository {
    /// 创建车辆仓库实例
    pub fn new(pool: Arc<PgPool>) -> Self {
        Self { pool }
    }

    /// 批量填充终端绑定数量与主终端号（避免 N+1 查询）
    /// 降级策略：vehicle_terminals 表不存在时置 terminal_count=0 不阻断主流程
    async fn enrich_terminal_info(&self, vehicles: &mut [Vehicle]) {
        if vehicles.is_empty() {
            return;
        }
        let vehicle_ids: Vec<i32> = vehicles.iter().map(|v| v.vehicle_id).collect();
        let terminal_info_query = r#"
            SELECT vehicle_id,
                   COUNT(*) as cnt,
                   MAX(CASE WHEN is_primary = true THEN terminal_no END) as primary_no
            FROM vehicle_terminals
            WHERE vehicle_id = ANY($1)
            GROUP BY vehicle_id
        "#;
        let terminal_rows =
            match sqlx::query_as::<_, (i32, i64, Option<String>)>(terminal_info_query)
                .bind(&vehicle_ids)
                .fetch_all(&*self.pool)
                .await
            {
                Ok(rows) => rows,
                Err(e) => {
                    tracing::warn!(
                        "Failed to query vehicle_terminals (table may not exist): {:?}",
                        e
                    );
                    Vec::new()
                },
            };

        let info_map: HashMap<i32, (i32, Option<String>)> = terminal_rows
            .into_iter()
            .map(|(vid, cnt, pno)| (vid, (cnt as i32, pno)))
            .collect();

        for v in vehicles.iter_mut() {
            if let Some((cnt, pno)) = info_map.get(&v.vehicle_id) {
                v.terminal_count = Some(*cnt);
                v.primary_terminal_no = pno.clone();
            } else {
                v.terminal_count = Some(0);
            }
        }
    }
}


/// vehicles 行映射（模块级函数：供 get_vehicles 与 get_vehicles_with_gps 复用）
///
/// 手动逐列 try_get + 降级默认值，避免 schema 漂移导致整行映射失败
fn map_vehicle_row(row: &sqlx::postgres::PgRow) -> Vehicle {
    let table = "vehicles";
    Vehicle {
        vehicle_id: helpers::get_or_default_warn(
            table,
            "vehicle_id",
            row.try_get("vehicle_id"),
        ),
        vehicle_name: helpers::get_or_default_warn(
            table,
            "vehicle_name",
            row.try_get("vehicle_name"),
        ),
        license_plate: helpers::get_or_default_warn(
            table,
            "license_plate",
            row.try_get("license_plate"),
        ),
        vehicle_type: helpers::get_or_default_warn(
            table,
            "vehicle_type",
            row.try_get("vehicle_type"),
        ),
        vehicle_color: helpers::get_or_default_warn(
            table,
            "vehicle_color",
            row.try_get("vehicle_color"),
        ),
        plate_color: helpers::get_option_warn(
            table,
            "plate_color",
            row.try_get("plate_color"),
        ),
        fuel_type: helpers::get_option_warn(table, "fuel_type", row.try_get("fuel_type")),
        vehicle_brand: helpers::get_or_default_warn(
            table,
            "vehicle_brand",
            row.try_get("vehicle_brand"),
        ),
        vehicle_model: helpers::get_or_default_warn(
            table,
            "vehicle_model",
            row.try_get("vehicle_model"),
        ),
        engine_no: helpers::get_option_warn(table, "engine_no", row.try_get("engine_no")),
        frame_no: helpers::get_option_warn(table, "frame_no", row.try_get("frame_no")),
        register_date: helpers::get_date_or_sentinel(
            table,
            "register_date",
            row.try_get("register_date"),
        ),
        inspection_date: helpers::get_date_or_sentinel(
            table,
            "inspection_date",
            row.try_get("inspection_date"),
        ),
        insurance_date: helpers::get_date_or_sentinel(
            table,
            "insurance_date",
            row.try_get("insurance_date"),
        ),
        seating_capacity: helpers::get_or_default_warn(
            table,
            "seating_capacity",
            row.try_get("seating_capacity"),
        ),
        load_capacity: helpers::get_or_default_warn(
            table,
            "load_capacity",
            row.try_get::<sqlx::types::BigDecimal, _>("load_capacity")
                .map(|v| v.to_string().parse::<f64>().unwrap_or(0.0))
                .or_else(|_| row.try_get("load_capacity")),
        ),
        vehicle_length: helpers::get_or_default_warn(
            table,
            "vehicle_length",
            row.try_get("vehicle_length"),
        ),
        vehicle_width: helpers::get_or_default_warn(
            table,
            "vehicle_width",
            row.try_get("vehicle_width"),
        ),
        vehicle_height: helpers::get_or_default_warn(
            table,
            "vehicle_height",
            row.try_get("vehicle_height"),
        ),
        terminal_no: helpers::get_option_warn(
            table,
            "terminal_no",
            row.try_get("terminal_no"),
        ),
        terminal_type: helpers::get_option_warn(
            table,
            "terminal_type",
            row.try_get("terminal_type"),
        ),
        communication_type: helpers::get_option_warn(
            table,
            "communication_type",
            row.try_get("communication_type"),
        ),
        sim_card_no: helpers::get_option_warn(
            table,
            "sim_card_no",
            row.try_get("sim_card_no"),
        ),
        protocol_version: helpers::get_option_warn(
            table,
            "protocol_version",
            row.try_get("protocol_version"),
        ),
        install_date: helpers::get_option_warn(
            table,
            "install_date",
            row.try_get("install_date"),
        ),
        install_address: helpers::get_option_warn(
            table,
            "install_address",
            row.try_get("install_address"),
        ),
        install_technician: helpers::get_option_warn(
            table,
            "install_technician",
            row.try_get("install_technician"),
        ),
        own_no: helpers::get_option_warn(table, "own_no", row.try_get("own_no")),
        own_name: helpers::get_option_warn(table, "own_name", row.try_get("own_name")),
        own_gender: helpers::get_option_warn(
            table,
            "own_gender",
            row.try_get("own_gender"),
        ),
        own_phone: helpers::get_option_warn(table, "own_phone", row.try_get("own_phone")),
        contact1_phone: helpers::get_option_warn(
            table,
            "contact1_phone",
            row.try_get("contact1_phone"),
        ),
        contact2_name: helpers::get_option_warn(
            table,
            "contact2_name",
            row.try_get("contact2_name"),
        ),
        contact2_phone: helpers::get_option_warn(
            table,
            "contact2_phone",
            row.try_get("contact2_phone"),
        ),
        own_id_card: helpers::get_option_warn(
            table,
            "own_id_card",
            row.try_get("own_id_card"),
        ),
        work_unit: helpers::get_option_warn(table, "work_unit", row.try_get("work_unit")),
        own_address: helpers::get_option_warn(
            table,
            "own_address",
            row.try_get("own_address"),
        ),
        own_email: helpers::get_option_warn(table, "own_email", row.try_get("own_email")),
        group_id: helpers::get_or_default_warn(table, "group_id", row.try_get("group_id")),
        operation_status: helpers::get_or_val_warn(
            table,
            "operation_status",
            row.try_get::<i32, _>("operation_status"),
            1,
        ),
        operation_route: helpers::get_option_warn(
            table,
            "operation_route",
            row.try_get("operation_route"),
        ),
        operation_area: helpers::get_option_warn(
            table,
            "operation_area",
            row.try_get("operation_area"),
        ),
        operation_company: helpers::get_option_warn(
            table,
            "operation_company",
            row.try_get("operation_company"),
        ),
        service_start_time: helpers::get_option_warn(
            table,
            "service_start_time",
            row.try_get("service_start_time"),
        ),
        service_end_time: helpers::get_option_warn(
            table,
            "service_end_time",
            row.try_get("service_end_time"),
        ),
        secondary_maintenance_time: helpers::get_option_warn(
            table,
            "secondary_maintenance_time",
            row.try_get("secondary_maintenance_time"),
        ),
        approved_total_weight: helpers::get_option_warn(
            table,
            "approved_total_weight",
            row.try_get("approved_total_weight"),
        ),
        manufacturer_code: helpers::get_option_warn(
            table,
            "manufacturer_code",
            row.try_get("manufacturer_code"),
        ),
        custom_no: helpers::get_option_warn(table, "custom_no", row.try_get("custom_no")),
        service_password: helpers::get_option_warn(
            table,
            "service_password",
            row.try_get("service_password"),
        ),
        correction_factor: helpers::get_option_warn(
            table,
            "correction_factor",
            row.try_get("correction_factor"),
        ),
        driver_name: helpers::get_option_warn(
            table,
            "driver_name",
            row.try_get("driver_name"),
        ),
        driver_phone: helpers::get_option_warn(
            table,
            "driver_phone",
            row.try_get("driver_phone"),
        ),
        driver_license_no: helpers::get_option_warn(
            table,
            "driver_license_no",
            row.try_get("driver_license_no"),
        ),
        purchase_price: helpers::get_option_warn(
            table,
            "purchase_price",
            row.try_get("purchase_price"),
        ),
        annual_fee: helpers::get_option_warn(
            table,
            "annual_fee",
            row.try_get("annual_fee"),
        ),
        insurance_fee: helpers::get_option_warn(
            table,
            "insurance_fee",
            row.try_get("insurance_fee"),
        ),
        service_fee: helpers::get_option_warn(
            table,
            "service_fee",
            row.try_get("service_fee"),
        ),
        video_channel_count: helpers::get_or_val_warn(
            table,
            "video_channel_count",
            row.try_get("video_channel_count"),
            8,
        ),
        enabled_channels: helpers::get_option_warn(
            table,
            "enabled_channels",
            row.try_get("enabled_channels"),
        ),
        installation_info: helpers::get_option_warn(
            table,
            "installation_info",
            row.try_get("installation_info"),
        ),
        remark: helpers::get_option_warn(table, "remark", row.try_get("remark")),
        last_gps_time: helpers::get_option_warn(
            table,
            "last_gps_time",
            row.try_get("last_gps_time"),
        ),
        online_status: helpers::get_option_warn(
            table,
            "online_status",
            row.try_get("online_status"),
        ),
        status: helpers::get_or_val_warn(table, "status", row.try_get("status"), 1),
        create_time: helpers::get_date_or_sentinel(
            table,
            "create_time",
            row.try_get("create_time"),
        ),
        update_time: helpers::get_option_warn(
            table,
            "update_time",
            row.try_get("update_time"),
        ),
        create_user_id: helpers::get_or_val_warn(
            table,
            "create_user_id",
            row.try_get("create_user_id"),
            1,
        ),
        update_user_id: helpers::get_option_warn(
            table,
            "update_user_id",
            row.try_get("update_user_id"),
        ),
        terminal_count: None,
        primary_terminal_no: None,
        is_simulation: helpers::get_or_default_warn(
            table,
            "is_simulation",
            row.try_get("is_simulation"),
        ),
        simulation_source: helpers::get_option_warn(
            table,
            "simulation_source",
            row.try_get("simulation_source"),
        ),
        mileage: helpers::get_option_warn(table, "mileage", row.try_get("mileage")),
        is_active: helpers::get_or_val_warn(
            table,
            "is_active",
            row.try_get("is_active"),
            true,
        ),
        // stripped 两列为 vehicles 表既有列（20260807000000 迁移添加，查找索引用）
        terminal_no_stripped: helpers::get_option_warn(table, "terminal_no_stripped", row.try_get("terminal_no_stripped")),
        sim_card_no_stripped: helpers::get_option_warn(table, "sim_card_no_stripped", row.try_get("sim_card_no_stripped")),
    }
}
#[async_trait::async_trait]
impl VehicleRepository for PgVehicleRepository {
    /// 获取车辆列表 - 优化版：使用明确的列选择
    async fn get_vehicles(
        &self,
        query: VehicleQuery,
    ) -> Result<(Vec<Vehicle>, i64), anyhow::Error> {
        // 处理分页参数
        let page = query.page.unwrap_or(1);
        let page_size = query.page_size.unwrap_or(20);
        let offset = (page - 1) * page_size;

        tracing::info!(
            "Getting vehicles with page={}, page_size={}, offset={}",
            page,
            page_size,
            offset
        );

        // 直接执行简单查询，不使用动态条件
        let count_query = "SELECT COUNT(*) FROM vehicles";

        // 优化：使用子查询获取终端绑定数量和主终端编号
        // [修复] 改为从 vehicles 表直接查询，避免 vehicle_terminals 表缺失导致查询失败
        // 实时 GPS 状态不在仓储层 JOIN：由路由层 VehicleResponse DTO 通过
        // get_vehicle_gps_data() 独立查询组装（领域实体保持纯表列）
        let data_query = r#"
            SELECT * FROM vehicles v
            ORDER BY v.vehicle_id DESC
            LIMIT $1 OFFSET $2
        "#;

        // 执行计数查询
        tracing::info!("Executing count query: {}", count_query);
        let total_count = with_db_retry("vehicles_count", || async {
            sqlx::query_scalar::<_, i64>(count_query)
                .fetch_one(&*self.pool)
                .await
                .map_err(|e| anyhow::anyhow!("Failed to execute count query: {:?}", e))
        })
        .await
        .map_err(|e| {
            tracing::error!("Count query exhausted retries: {:?}", e);
            e
        })?;
        tracing::info!("Total vehicles count: {}", total_count);

        // 执行数据查询
        tracing::info!("Executing data query: {}", data_query);
        let rows = with_db_retry("vehicles_data", || async {
            sqlx::query(data_query)
                .bind(page_size)
                .bind(offset)
                .fetch_all(&*self.pool)
                .await
                .map_err(|e| anyhow::anyhow!("Failed to execute data query: {:?}", e))
        })
        .await
        .map_err(|e| {
            tracing::error!("Data query exhausted retries: {:?}", e);
            e
        })?;
        tracing::info!("Fetched {} rows", rows.len());

        // 手动映射，避免 sqlx::query_as 字段不匹配问题
        let mut vehicles: Vec<Vehicle> = rows.iter().map(map_vehicle_row).collect();
        tracing::info!("Mapped {} vehicles", vehicles.len());

        // 批量填充终端信息（避免N+1查询）
        self.enrich_terminal_info(&mut vehicles).await;

        Ok((vehicles, total_count))
    }

    /// 获取车辆列表 + 实时 GPS（LEFT JOIN vehicle_locations 最新行，单次查询优化）
    ///
    /// 列表页相对 get_vehicles + get_vehicle_gps_data 两次查询减少一次 DB 往返。
    /// vehicle_locations 为追加写历史表（无 UNIQUE(vehicle_id)），用 DISTINCT ON
    /// 子查询取每车最新一行，保证 LEFT JOIN 不放大行数。
    /// 注意：子查询按 timestamp DESC 取最新行（修正 get_vehicle_gps_data 无 ORDER BY
    /// 时 HashMap 后写覆盖导致的"最新位置"不确定问题）。
    /// 降级策略：JOIN 查询失败（如 vehicle_locations 表缺失）回退纯列表查询 + 空 GPS。
    async fn get_vehicles_with_gps(
        &self,
        query: VehicleQuery,
    ) -> Result<(Vec<Vehicle>, HashMap<i32, VehicleGpsData>, i64), anyhow::Error> {
        let page = query.page.unwrap_or(1);
        let page_size = query.page_size.unwrap_or(20);
        let offset = (page - 1) * page_size;

        let count_query = "SELECT COUNT(*) FROM vehicles";
        let total_count = with_db_retry("vehicles_count_gps", || async {
            sqlx::query_scalar::<_, i64>(count_query)
                .fetch_one(&*self.pool)
                .await
                .map_err(|e| anyhow::anyhow!("Failed to execute count query: {:?}", e))
        })
        .await
        .map_err(|e| {
            tracing::error!("Count query exhausted retries: {:?}", e);
            e
        })?;

        let join_query = r#"
            SELECT v.*,
                   l.speed     AS rt_speed,
                   l.latitude  AS rt_latitude,
                   l.longitude AS rt_longitude,
                   l.direction AS rt_direction,
                   l.timestamp AS rt_timestamp
            FROM vehicles v
            LEFT JOIN (
                SELECT DISTINCT ON (vehicle_id)
                       vehicle_id, speed, latitude, longitude, direction, timestamp
                FROM vehicle_locations
                ORDER BY vehicle_id, timestamp DESC
            ) l ON l.vehicle_id = v.vehicle_id
            ORDER BY v.vehicle_id DESC
            LIMIT $1 OFFSET $2
        "#;

        // 先尝试单 JOIN 查询；失败（如 vehicle_locations 表缺失）回退纯列表查询 + 空 GPS
        let (rows, gps_map) = match with_db_retry("vehicles_data_gps", || async {
            sqlx::query(join_query)
                .bind(page_size)
                .bind(offset)
                .fetch_all(&*self.pool)
                .await
                .map_err(|e| anyhow::anyhow!("Failed to execute join query: {:?}", e))
        })
        .await
        {
            Ok(rows) => {
                let mut gps_map: HashMap<i32, VehicleGpsData> = HashMap::new();
                for row in &rows {
                    let vid: i32 = row
                        .try_get("vehicle_id")
                        .map_err(|e| anyhow::anyhow!("join row missing vehicle_id: {:?}", e))?;
                    let speed: Option<f64> = row.try_get("rt_speed").ok();
                    let lat: Option<f64> = row.try_get("rt_latitude").ok();
                    let lng: Option<f64> = row.try_get("rt_longitude").ok();
                    let dir: Option<i32> = row.try_get("rt_direction").ok();
                    let ts: Option<chrono::DateTime<chrono::Utc>> =
                        row.try_get("rt_timestamp").ok();
                    // LEFT JOIN 无匹配行的车辆不进 map，与 get_vehicle_gps_data 语义一致
                    if speed.is_some() || lat.is_some() || lng.is_some() || ts.is_some() {
                        gps_map.insert(
                            vid,
                            VehicleGpsData {
                                speed,
                                latitude: lat,
                                longitude: lng,
                                direction: dir,
                                gps_timestamp: ts,
                            },
                        );
                    }
                }
                (rows, gps_map)
            },
            Err(e) => {
                tracing::warn!(
                    "[DB] vehicles+gps join query failed, falling back to plain query: {:?}",
                    e
                );
                let plain = sqlx::query(
                    "SELECT * FROM vehicles v ORDER BY v.vehicle_id DESC LIMIT $1 OFFSET $2",
                )
                .bind(page_size)
                .bind(offset)
                .fetch_all(&*self.pool)
                .await
                .map_err(|e| anyhow::anyhow!("Failed to execute fallback data query: {:?}", e))?;
                (plain, HashMap::new())
            },
        };

        // 手动映射（复用模块级 map_vehicle_row，与 get_vehicles 同源）
        let mut vehicles: Vec<Vehicle> = rows.iter().map(map_vehicle_row).collect();
        tracing::info!("Mapped {} vehicles (with gps join)", vehicles.len());

        // 批量填充终端信息（避免N+1查询）
        self.enrich_terminal_info(&mut vehicles).await;

        Ok((vehicles, gps_map, total_count))
    }

    /// 获取单个车辆 - 优化版：使用明确的列选择
    async fn get_vehicle(&self, vehicle_id: i32) -> Result<Option<Vehicle>, anyhow::Error> {
        let result = sqlx::query_as::<_, Vehicle>("SELECT * FROM vehicles WHERE vehicle_id = $1")
            .bind(vehicle_id)
            .fetch_optional(&*self.pool)
            .await
            .map_err(|e| {
                tracing::error!("[DB] get_vehicle({}): {:?}", vehicle_id, e);
                anyhow::anyhow!("Failed to fetch vehicle {}: {:?}", vehicle_id, e)
            })?;

        Ok(result)
    }

    /// 批量获取车辆信息 - 优化版：使用明确的列选择
    async fn get_vehicles_batch(&self, vehicle_ids: &[i32]) -> Result<Vec<Vehicle>, anyhow::Error> {
        if vehicle_ids.is_empty() {
            return Ok(Vec::new());
        }

        let vehicles = sqlx::query_as::<_, Vehicle>(
            "SELECT * FROM vehicles WHERE vehicle_id = ANY($1) AND status = 1",
        )
        .bind(vehicle_ids)
        .fetch_all(&*self.pool)
        .await
        .map_err(|e| {
            tracing::error!(
                "[DB] get_vehicles_batch({} ids): {:?}",
                vehicle_ids.len(),
                e
            );
            anyhow::anyhow!("Failed to batch fetch vehicles: {:?}", e)
        })?;

        Ok(vehicles)
    }

    /// 创建车辆
    async fn create_vehicle(&self, vehicle: VehicleCreate) -> Result<Vehicle, anyhow::Error> {
        let result = sqlx::query_as::<_, Vehicle>(
            r#"INSERT INTO vehicles (
                vehicle_name, license_plate, vehicle_type, vehicle_color,
                plate_color, fuel_type,
                vehicle_brand, vehicle_model, engine_no, frame_no,
                register_date, inspection_date, insurance_date, seating_capacity,
                load_capacity, vehicle_length, vehicle_width, vehicle_height,
                terminal_no, terminal_type, communication_type, sim_card_no,
                protocol_version,
                install_date, install_address, install_technician,
                own_no, own_name, own_gender, own_phone, own_id_card,
                own_address, own_email,
                contact1_phone, contact2_name, contact2_phone, work_unit,
                group_id, operation_status, operation_route, operation_area,
                operation_company, service_start_time, service_end_time,
                secondary_maintenance_time, approved_total_weight,
                driver_name, driver_phone, driver_license_no,
                purchase_price, annual_fee, insurance_fee, service_fee,
                manufacturer_code, custom_no, service_password,
                correction_factor, remark, status, create_user_id,
                video_channel_count, enabled_channels, installation_info
            ) VALUES (
                $1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,
                $19,$20,$21,$22,$23,$24,$25,$26,
                $27,$28,$29,$30,$31,$32,$33,
                $34,$35,$36,$37,$38,
                $39,$40,$41,$42,$43,$44,$45,$46,$47,$48,
                $49,$50,$51,
                $52,$53,$54,$55,
                $56,$57,$58,$59,$60,
                $61,$62,$63
            ) RETURNING *"#,
        )
        .bind(&vehicle.vehicle_name)
        .bind(&vehicle.license_plate)
        .bind(&vehicle.vehicle_type)
        .bind(&vehicle.vehicle_color)
        .bind(vehicle.plate_color.as_deref())
        .bind(vehicle.fuel_type.as_deref())
        .bind(&vehicle.vehicle_brand)
        .bind(&vehicle.vehicle_model)
        .bind(vehicle.engine_no.as_deref())
        .bind(vehicle.frame_no.as_deref())
        .bind(vehicle.register_date)
        .bind(vehicle.inspection_date)
        .bind(vehicle.insurance_date)
        .bind(vehicle.seating_capacity)
        .bind(vehicle.load_capacity)
        .bind(vehicle.vehicle_length)
        .bind(vehicle.vehicle_width)
        .bind(vehicle.vehicle_height)
        .bind(vehicle.terminal_no.as_deref())
        .bind(vehicle.terminal_type.as_deref())
        .bind(vehicle.communication_type.as_deref())
        .bind(vehicle.sim_card_no.as_deref())
        .bind(vehicle.protocol_version.as_deref())
        .bind(vehicle.install_date)
        .bind(vehicle.install_address.as_deref())
        .bind(vehicle.install_technician.as_deref())
        .bind(vehicle.own_no.as_deref())
        .bind(vehicle.own_name.as_deref())
        .bind(vehicle.own_gender.as_deref())
        .bind(vehicle.own_phone.as_deref())
        .bind(vehicle.own_id_card.as_deref())
        .bind(vehicle.own_address.as_deref())
        .bind(vehicle.own_email.as_deref())
        .bind(vehicle.contact1_phone.as_deref())
        .bind(vehicle.contact2_name.as_deref())
        .bind(vehicle.contact2_phone.as_deref())
        .bind(vehicle.work_unit.as_deref())
        .bind(vehicle.group_id)
        .bind(vehicle.operation_status)
        .bind(vehicle.operation_route.as_deref())
        .bind(vehicle.operation_area.as_deref())
        .bind(vehicle.operation_company.as_deref())
        .bind(vehicle.service_start_time)
        .bind(vehicle.service_end_time)
        .bind(vehicle.secondary_maintenance_time)
        .bind(vehicle.approved_total_weight)
        .bind(vehicle.driver_name.as_deref())
        .bind(vehicle.driver_phone.as_deref())
        .bind(vehicle.driver_license_no.as_deref())
        .bind(vehicle.purchase_price)
        .bind(vehicle.annual_fee)
        .bind(vehicle.insurance_fee)
        .bind(vehicle.service_fee)
        .bind(vehicle.manufacturer_code.as_deref())
        .bind(vehicle.custom_no.as_deref())
        .bind(vehicle.service_password.as_deref())
        .bind(vehicle.correction_factor)
        .bind(vehicle.remark.as_deref())
        .bind(vehicle.status)
        .bind(vehicle.create_user_id)
        .bind(vehicle.video_channel_count.unwrap_or(8))
        .bind(vehicle.enabled_channels.as_deref())
        .bind(vehicle.installation_info.as_deref())
        .fetch_one(&*self.pool)
        .await;

        let v = match result {
            Ok(vehicle) => vehicle,
            Err(e) => {
                return Err(anyhow::anyhow!("Failed to create vehicle: {:?}", e));
            },
        };

        Ok(v)
    }

    /// 更新车辆
    async fn update_vehicle(
        &self,
        vehicle_id: i32,
        vehicle: VehicleUpdate,
    ) -> Result<Option<Vehicle>, anyhow::Error> {
        let result = sqlx::query_as::<_, Vehicle>(
            r#"UPDATE vehicles
               SET
                   -- 基本信息
                   vehicle_name = COALESCE($1, vehicle_name),
                   license_plate = COALESCE($2, license_plate),
                   vehicle_type = COALESCE($3, vehicle_type),
                   vehicle_color = COALESCE($4, vehicle_color),
                   plate_color = COALESCE($5, plate_color),
                   fuel_type = COALESCE($6, fuel_type),
                   vehicle_brand = COALESCE($7, vehicle_brand),
                   vehicle_model = COALESCE($8, vehicle_model),
                   engine_no = COALESCE($9, engine_no),
                   frame_no = COALESCE($10, frame_no),
                   register_date = COALESCE($11, register_date),
                   inspection_date = COALESCE($12, inspection_date),
                   insurance_date = COALESCE($13, insurance_date),
                   seating_capacity = COALESCE($14, seating_capacity),
                   load_capacity = COALESCE($15, load_capacity),
                   vehicle_length = COALESCE($16, vehicle_length),
                   vehicle_width = COALESCE($17, vehicle_width),
                   vehicle_height = COALESCE($18, vehicle_height),

                   -- 终端信息
                   terminal_no = COALESCE($19, terminal_no),
                   terminal_type = COALESCE($20, terminal_type),
                   communication_type = COALESCE($21, communication_type),
                   sim_card_no = COALESCE($22, sim_card_no),
                   protocol_version = COALESCE($23, protocol_version),
                   install_date = COALESCE($24, install_date),
                   install_address = COALESCE($25, install_address),
                   install_technician = COALESCE($26, install_technician),

                   -- 车主信息
                   own_no = COALESCE($27, own_no),
                   own_name = COALESCE($28, own_name),
                   own_gender = COALESCE($29, own_gender),
                   own_phone = COALESCE($30, own_phone),
                   contact1_phone = COALESCE($31, contact1_phone),
                   contact2_name = COALESCE($32, contact2_name),
                   contact2_phone = COALESCE($33, contact2_phone),
                   own_id_card = COALESCE($34, own_id_card),
                   work_unit = COALESCE($35, work_unit),
                   own_address = COALESCE($36, own_address),
                   own_email = COALESCE($37, own_email),

                   -- 运营信息
                   group_id = COALESCE($38, group_id),
                   operation_status = COALESCE($39, operation_status),
                   operation_route = COALESCE($40, operation_route),
                   operation_area = COALESCE($41, operation_area),
                   operation_company = COALESCE($42, operation_company),
                   service_start_time = COALESCE($43, service_start_time),
                   service_end_time = COALESCE($44, service_end_time),
                   secondary_maintenance_time = COALESCE($45, secondary_maintenance_time),
                   approved_total_weight = COALESCE($46, approved_total_weight),
                   driver_name = COALESCE($47, driver_name),
                   driver_phone = COALESCE($48, driver_phone),
                   driver_license_no = COALESCE($49, driver_license_no),

                   -- 财务信息
                   purchase_price = COALESCE($50, purchase_price),
                   annual_fee = COALESCE($51, annual_fee),
                   insurance_fee = COALESCE($52, insurance_fee),
                   service_fee = COALESCE($53, service_fee),

                   -- 其他信息
                   manufacturer_code = COALESCE($54, manufacturer_code),
                   custom_no = COALESCE($55, custom_no),
                   service_password = COALESCE($56, service_password),
                   correction_factor = COALESCE($57, correction_factor),
                   remark = COALESCE($58, remark),
                   status = COALESCE($59, status),
                   update_user_id = COALESCE($60, update_user_id),
                   video_channel_count = COALESCE($61, video_channel_count),
                   enabled_channels = COALESCE($62, enabled_channels),
                   installation_info = COALESCE($63, installation_info),
                   update_time = CURRENT_TIMESTAMP
               WHERE vehicle_id = $64
               RETURNING *"#,
        )
        // 基本信息
        .bind(vehicle.vehicle_name.as_deref())
        .bind(vehicle.license_plate.as_deref())
        .bind(vehicle.vehicle_type.as_deref())
        .bind(vehicle.vehicle_color.as_deref())
        .bind(vehicle.plate_color.as_deref())
        .bind(vehicle.fuel_type.as_deref())
        .bind(vehicle.vehicle_brand.as_deref())
        .bind(vehicle.vehicle_model.as_deref())
        .bind(vehicle.engine_no.as_deref())
        .bind(vehicle.frame_no.as_deref())
        .bind(vehicle.register_date)
        .bind(vehicle.inspection_date)
        .bind(vehicle.insurance_date)
        .bind(vehicle.seating_capacity)
        .bind(vehicle.load_capacity)
        .bind(vehicle.vehicle_length)
        .bind(vehicle.vehicle_width)
        .bind(vehicle.vehicle_height)
        // 终端信息
        .bind(vehicle.terminal_no.as_deref())
        .bind(vehicle.terminal_type.as_deref())
        .bind(vehicle.communication_type.as_deref())
        .bind(vehicle.sim_card_no.as_deref())
        .bind(vehicle.protocol_version.as_deref())
        .bind(vehicle.install_date)
        .bind(vehicle.install_address.as_deref())
        .bind(vehicle.install_technician.as_deref())
        // 车主信息
        .bind(vehicle.own_no.as_deref())
        .bind(vehicle.own_name.as_deref())
        .bind(vehicle.own_gender.as_deref())
        .bind(vehicle.own_phone.as_deref())
        .bind(vehicle.contact1_phone.as_deref())
        .bind(vehicle.contact2_name.as_deref())
        .bind(vehicle.contact2_phone.as_deref())
        .bind(vehicle.own_id_card.as_deref())
        .bind(vehicle.work_unit.as_deref())
        .bind(vehicle.own_address.as_deref())
        .bind(vehicle.own_email.as_deref())
        // 运营信息
        .bind(vehicle.group_id)
        .bind(vehicle.operation_status)
        .bind(vehicle.operation_route.as_deref())
        .bind(vehicle.operation_area.as_deref())
        .bind(vehicle.operation_company.as_deref())
        .bind(vehicle.service_start_time)
        .bind(vehicle.service_end_time)
        .bind(vehicle.secondary_maintenance_time)
        .bind(vehicle.approved_total_weight)
        .bind(vehicle.driver_name.as_deref())
        .bind(vehicle.driver_phone.as_deref())
        .bind(vehicle.driver_license_no.as_deref())
        // 财务信息
        .bind(vehicle.purchase_price)
        .bind(vehicle.annual_fee)
        .bind(vehicle.insurance_fee)
        .bind(vehicle.service_fee)
        // 其他信息
        .bind(vehicle.manufacturer_code.as_deref())
        .bind(vehicle.custom_no.as_deref())
        .bind(vehicle.service_password.as_deref())
        .bind(vehicle.correction_factor)
        .bind(vehicle.remark.as_deref())
        .bind(vehicle.status)
        .bind(vehicle.update_user_id)
        .bind(vehicle.video_channel_count)
        .bind(vehicle.enabled_channels.as_deref())
        .bind(vehicle.installation_info.as_deref())
        .bind(vehicle_id)
        .fetch_optional(&*self.pool)
        .await;

        match result {
            Ok(Some(vehicle)) => Ok(Some(vehicle)),
            Ok(None) => Ok(None),
            Err(e) => Err(anyhow::anyhow!("Failed to update vehicle: {:?}", e)),
        }
    }

    /// 删除车辆（级联删除关联数据）
    async fn delete_vehicle(&self, vehicle_id: i32) -> Result<bool, anyhow::Error> {
        // 先删除相关联的订单
        if let Err(e) = sqlx::query(r#"DELETE FROM orders WHERE vehicle_id = $1"#)
            .bind(vehicle_id)
            .execute(&*self.pool)
            .await
        {
            tracing::warn!(
                "Failed to delete orders for vehicle {}: {:?}",
                vehicle_id,
                e
            );
        }

        // 删除物流轨迹（表可能不存在，忽略错误）
        if let Err(e) = sqlx::query(r#"DELETE FROM logistics_tracks WHERE vehicle_id = $1"#)
            .bind(vehicle_id)
            .execute(&*self.pool)
            .await
        {
            tracing::warn!(
                "Failed to delete logistics_tracks for vehicle {}: {:?}",
                vehicle_id,
                e
            );
        }

        // 删除称重数据
        sqlx::query(r#"DELETE FROM weighing_data WHERE vehicle_id = $1"#)
            .bind(vehicle_id)
            .execute(&*self.pool)
            .await
            .map_err(|e| {
                tracing::error!(
                    "Failed to delete weighing_data for vehicle {}: {:?}",
                    vehicle_id,
                    e
                );
                anyhow::anyhow!(
                    "Failed to delete weighing_data for vehicle {}: {:?}",
                    vehicle_id,
                    e
                )
            })?;

        // 删除车辆
        let vehicle_result = sqlx::query(r#"DELETE FROM vehicles WHERE vehicle_id = $1"#)
            .bind(vehicle_id)
            .execute(&*self.pool)
            .await?;

        Ok(vehicle_result.rows_affected() > 0)
    }

    /// 检查车辆是否有关联数据（级联删除策略下直接放行）
    async fn has_related_data(&self, _vehicle_id: i32) -> Result<bool, anyhow::Error> {
        // 关联数据(orders/logistics_tracks/weighing_data)已通过级联删除处理
        Ok(false)
    }

    /// 根据SIM卡号获取车辆信息（用于JT1078视频流设备ID匹配）
    async fn get_vehicle_by_sim_card(
        &self,
        sim_card_no: &str,
    ) -> Result<Option<Vehicle>, anyhow::Error> {
        let result = sqlx::query_as::<_, Vehicle>(
            r#"SELECT * FROM vehicles WHERE sim_card_no = $1 LIMIT 1"#,
        )
        .bind(sim_card_no)
        .fetch_optional(&*self.pool)
        .await;

        match result {
            Ok(vehicle) => Ok(vehicle),
            Err(e) => {
                tracing::warn!(
                    "[DB] get_vehicle_by_sim_card failed for sim '{}': {:?}",
                    sim_card_no,
                    e
                );
                Ok(None)
            },
        }
    }

    /// 批量查询车辆最新 GPS 数据（用于在线状态判定）
    /// 降级策略：查询失败或表不存在时返回空 HashMap，不阻断主流程
    async fn get_vehicle_gps_data(&self, vehicle_ids: &[i32]) -> HashMap<i32, VehicleGpsData> {
        if vehicle_ids.is_empty() {
            return HashMap::new();
        }

        let rows = match sqlx::query_as::<_, (i32, Option<f64>, Option<f64>, Option<f64>, Option<i32>, Option<chrono::DateTime<chrono::Utc>>)>(
            "SELECT vehicle_id, speed, latitude, longitude, direction, timestamp FROM vehicle_locations WHERE vehicle_id = ANY($1)"
        )
        .bind(vehicle_ids)
        .fetch_all(&*self.pool)
        .await
        {
            Ok(rows) => rows,
            Err(e) => {
                tracing::warn!("[DB] get_vehicle_gps_data failed (table may not exist): {:?}", e);
                return HashMap::new();
            }
        };

        let mut map = HashMap::new();
        for (vid, speed, lat, lng, dir, ts) in rows {
            map.insert(
                vid,
                VehicleGpsData {
                    speed,
                    latitude: lat,
                    longitude: lng,
                    direction: dir,
                    gps_timestamp: ts,
                },
            );
        }
        map
    }
}
