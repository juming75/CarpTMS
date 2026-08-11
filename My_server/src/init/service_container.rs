//! # 统一服务容器 (Service Container)
//!
//! ## 设计目标
//! 解决 ServerState 结构体 30+ 个 Arc 字段的"上帝对象"问题。
//!
//! ## 核心模式
//! 将服务按限界上下文(Bounded Context)分组，每个分组为一个子结构。
//! 单体模式下全部初始化，微服务模式下按分组建模为独立进程。
//!
//! ## 服务分组
//! ```
//! ServiceContainer
//! ├── core_services       — 认证/用户/角色/权限/组织
//! ├── transportation      — 车辆/司机/调度/车队
//! ├── cargo_services      — 订单/财务
//! ├── iot_services        — 设备/协议/车载通信
//! ├── monitoring_services — 监控/告警/审计/系统状态
//! ├── bff_layer           — BFF数据聚合/报表
//! ├── integration         — 视频/同步/标定/称重/AI
//! └── infrastructure      — DB连接池/Redis/WS/配置
//! ```

use std::sync::Arc;
use tokio_util::sync::CancellationToken;
use tracing::info;

use crate::gateway::websocket_manager::WebSocketManager;
use crate::init::finalize::InfraProducts;
use crate::services::reconnection::ReconnectionScheduler;

// ============================================================
// 服务分组结构 — 按限界上下文聚合
// ============================================================

/// 核心服务组：认证、用户、角色、部门、组织
#[derive(Clone)]
pub struct CoreServices {
    pub auth: Arc<crate::domain::use_cases::auth::AuthUseCases>,
    pub user: Arc<crate::application::services::user_service::UserServiceImpl>,
    pub role: Arc<crate::application::services::role_service::RoleApplicationService>,
    pub department: Arc<crate::domain::use_cases::department::DepartmentUseCases>,
    pub organization: Arc<crate::domain::use_cases::organization::OrganizationUseCases>,
    pub settings: Arc<crate::application::services::settings_service::SettingsApplicationService>,
    pub openapi_platform: Arc<crate::domain::use_cases::openapi_platform::OpenapiPlatformUseCases>,
}

/// 运输管理服务组：车辆、司机、车队、调度、统计、位置
#[derive(Clone)]
pub struct TransportationServices {
    pub vehicle: Arc<crate::domain::use_cases::vehicle::VehicleUseCases>,
    pub driver: Arc<crate::domain::use_cases::driver::DriverUseCases>,
    pub vehicle_group: Arc<crate::domain::use_cases::vehicle_group::VehicleGroupUseCases>,
    pub dispatch: Arc<crate::dispatch::UnifiedDispatchService>,
    pub statistic: Arc<crate::domain::use_cases::statistic::StatisticUseCases>,
    pub location: Arc<crate::application::services::location_service::LocationServiceImpl>,
}

/// 货运服务组：订单、财务
#[derive(Clone)]
pub struct CargoServices {
    pub order: Arc<crate::application::services::order_service::OrderApplicationService>,
    pub finance: Arc<dyn crate::application::services::finance_service::FinanceService>,
}

/// IoT 设备服务组：设备、JT808协议、车载通信 + Phase4-B1: CQRS 组件 + Phase4-B2: 会话管理器
#[derive(Clone)]
pub struct IotServices {
    pub device: Arc<crate::application::services::device_service::DeviceServiceImpl>,
    /// Phase4-B1: IoT CQRS 组件（事件总线、写侧、缓存、WS广播）
    pub cqrs: Option<Arc<crate::domain::iot::bootstrap::IotCqrsComponents>>,
    /// Phase4-B2: JT808 会话管理器
    pub jt808_session_manager: Option<Arc<crate::protocols::jt808::session::Jt808SessionManager>>,
    /// Phase6-B1: JT808 指令队列（显式创建 + 依赖注入，无全局单例）
    pub jt808_command_queue: Arc<crate::protocols::jt808::command::Jt808CommandQueue>,
    /// Phase6-B1: 指令重试引擎（从 OnceLock get_or_init 迁移到容器引用）
    pub command_retry_engine: Arc<crate::infrastructure::command_retry::CommandRetryEngine>,
}

/// 监控与运维服务组：告警、审计、系统监控、ML、区块链(模拟)
#[derive(Clone)]
pub struct MonitoringServices {
    pub alert: Arc<crate::application::services::alert_service::AlertApplicationService>,
    pub audit_log: Arc<crate::application::services::audit_log_service::AuditLogService>,
    pub audit_use_cases: Arc<crate::domain::use_cases::audit::AuditUseCases>,
    pub system_monitor:
        Arc<crate::application::services::system_monitor_service::SystemMonitorService>,
    pub ml: Arc<crate::ml::MachineLearningService>,
    pub ml_deployment: Arc<crate::ml::deployment::ModelDeploymentManager>,
    #[cfg(feature = "simulated")]
    pub blockchain: Arc<crate::blockchain::BlockchainService>,
}

/// BFF 层服务组：数据源聚合、车辆聚合、报表
#[derive(Clone)]
pub struct BffServices {
    pub datasource_manager: Arc<crate::bff::datasources::DataSourceManager>,
    pub vehicle_aggregator: Arc<crate::bff::services::VehicleAggregator>,
    pub report_service: Arc<crate::bff::reports::ReportService>,
    pub template_engine: Arc<crate::bff::templates::ReportTemplateEngine>,
}

/// 集成服务组：视频、同步、标定、称重 + Phase4-B3: 视频 OnceLock 迁移
#[derive(Clone)]
pub struct IntegrationServices {
    pub video: Arc<crate::video::VideoService>,
    pub sync: Arc<crate::domain::use_cases::sync::SyncUseCases>,
    pub calibration: Arc<crate::application::services::calibration_service::CalibrationServiceImpl>,
    pub weighing_data:
        Arc<crate::application::services::weighing_data_service::WeighingDataServiceImpl>,
    /// Phase4-B3: 视频流管理器（从 OnceLock 全局单例迁移到 DI 容器）
    pub video_stream_manager: Arc<crate::video::video_manager::VideoStreamManager>,
    /// Phase4-B3: 终端指纹店（从 OnceLock 全局单例迁移到 DI 容器）
    pub terminal_fingerprint: &'static crate::video::terminal_fingerprint::TerminalFingerprintStore,
}

/// 基础设施组：DB连接池、配置、WebSocket、Redis客户端
/// Phase 4.2: 添加 cancel_token / ws_manager / reconnect_scheduler（纳入 DI 容器统一管理）
#[derive(Clone)]
pub struct Infrastructure {
    /// 主库连接池（写操作）
    pub pool: sqlx::PgPool,
    /// 只读副本连接池（可选，P0 读写分离预留）
    pub read_pool: Option<sqlx::PgPool>,
    pub config: crate::config::unified::UnifiedConfig,
    pub ws_app_state: Arc<crate::gateway::websocket_server::WsAppState>,
    pub redis_client: Option<Arc<::redis::Client>>,
    /// P1: 统一安全管理器（认证/授权/加密，可选，初始化失败不影响启动）
    pub security_manager: Option<Arc<crate::platform::security::SecurityManager>>,
    /// P1: GPS 数据验证服务（坐标转换+时间同步）
    pub gps_verifier: Arc<crate::infrastructure::gps_verifier::GpsVerificationService>,
    /// P1: 灾备恢复管理器 (模拟实现，需 `simulated` feature)
    #[cfg(feature = "simulated")]
    pub disaster_recovery: Arc<crate::disaster_recovery::DisasterRecoveryManager>,
    /// 缓存管理器
    pub cache_manager: Arc<crate::cache::CacheManager>,
    /// 增强缓存管理器（带统计和预热功能）
    pub enhanced_cache: Arc<crate::cache::EnhancedCacheManager>,
    /// Phase 4.2 DI: 全局取消令牌（优雅关闭）
    pub cancel_token: CancellationToken,
    /// Phase 4.2 DI: WebSocket 连接管理器
    pub ws_manager: Arc<WebSocketManager>,
    /// Phase 4.2 DI: 设备重连调度器
    pub reconnect_scheduler: Arc<ReconnectionScheduler>,
}

// ============================================================
// 统一服务容器
// ============================================================

/// 统一服务容器
///
/// 将原来散落在 ServerState 中的 30+ 个字段按限界上下文分组。
/// 这是从"上帝对象"到"服务总线"重构的第一步。
#[derive(Clone)]
pub struct ServiceContainer {
    pub infra: Infrastructure,
    pub core: CoreServices,
    pub transportation: TransportationServices,
    pub cargo: CargoServices,
    pub iot: IotServices,
    pub monitoring: MonitoringServices,
    pub bff: BffServices,
    pub integration: IntegrationServices,
    #[cfg(feature = "ai")]
    pub ai_state: Arc<crate::ai::routes::AiServiceState>,
}

impl ServiceContainer {
    /// Phase 4.2: 接受 InfraProducts（统一 DI 入口）
    pub async fn build(
        infra_products: InfraProducts,
        config: crate::config::unified::UnifiedConfig,
        redis_client: Option<Arc<::redis::Client>>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        info!("[ServiceContainer] Building service container...");
        let pool = infra_products.pool;
        let read_pool = infra_products.read_pool;
        // Phase4-B1: 提前提取 CQRS 组件引用（Arc clone，避免 partial move 问题）
        let iot_cqrs = infra_products.iot_cqrs.clone();
        // Phase4-B2: 提前提取 JT808 会话管理器引用
        let jt808_sm = infra_products.jt808_session_manager.clone();
        // Phase6-B1: 提前提取 JT808 指令队列引用（显式创建的唯一实例）
        let jt808_cmdq = infra_products.jt808_command_queue.clone();
        if read_pool.is_some() {
            info!("[ServiceContainer] Read/write split enabled (read pool configured)");
        }

        // --- 基础设施 ---
        let ws_app_state = Arc::new(crate::gateway::websocket_server::WsAppState::new());
        crate::gateway::websocket_server::init_global_ws_state(ws_app_state.clone());
        // P1: 创建统一安全管理器（容错，失败不影响启动）
        let security_manager = match crate::platform::config::ConfigManager::new().await {
            Ok(cfg) => {
                let cfg = Arc::new(cfg);
                match crate::platform::security::SecurityManager::new(cfg).await {
                    Ok(mgr) => Some(Arc::new(mgr)),
                    Err(e) => {
                        tracing::warn!("SecurityManager init failed: {}", e);
                        None
                    },
                }
            },
            Err(e) => {
                tracing::warn!("ConfigManager init failed: {}", e);
                None
            },
        };
        // P1: 创建 GPS 验证服务
        let gps_verifier =
            Arc::new(crate::infrastructure::gps_verifier::GpsVerificationService::new());
        // P1: 初始化灾备恢复管理器 (模拟实现，需 `simulated` feature)
        #[cfg(feature = "simulated")]
        let disaster_recovery = {
            let dr_config = crate::disaster_recovery::DisasterRecoveryConfig::default();
            let storage_backend = Arc::new(crate::disaster_recovery::LocalStorageBackend::new(
                dr_config.backup_storage_path.clone(),
            ));
            match crate::disaster_recovery::DisasterRecoveryManager::new(
                dr_config,
                storage_backend,
                "primary".to_string(),
                vec!["backup-1".to_string()],
            )
            .await
            {
                Ok(dr) => Arc::new(dr),
                Err(e) => {
                    tracing::warn!("DisasterRecoveryManager init failed: {}", e);
                    return Err(Box::new(e));
                },
            }
        };
        let cache_manager = match crate::cache::CacheManager::from_env().await {
            Ok(cache) => Arc::new(cache),
            Err(e) => {
                tracing::warn!(
                    "CacheManager from_env failed: {}, using default (memory-only)",
                    e
                );
                Arc::new(crate::cache::CacheManager::default())
            },
        };
        let enhanced_cache = Arc::new(crate::cache::EnhancedCacheManager::new(
            cache_manager.clone(),
        ));
        // Phase 4.2: 从 InfraProducts 提取 infra 级依赖
        let cancel_token = infra_products.cancel_token;
        let ws_manager = infra_products.ws_manager;
        let reconnect_scheduler = infra_products.reconnect_scheduler;

        let infra = Infrastructure {
            pool: pool.clone(),
            read_pool,
            config,
            ws_app_state,
            redis_client,
            security_manager,
            gps_verifier,
            #[cfg(feature = "simulated")]
            disaster_recovery,
            cache_manager,
            enhanced_cache,
            cancel_token,
            ws_manager,
            reconnect_scheduler,
        };

        // --- 核心服务 ---
        let core = build_core_services(pool.clone()).await?;
        info!("[ServiceContainer] Core services initialized");

        // --- 运输服务 ---
        let transportation = build_transportation_services(pool.clone()).await?;
        info!("[ServiceContainer] Transportation services initialized");

        // --- 货运服务 ---
        let cargo = build_cargo_services(pool.clone()).await?;
        info!("[ServiceContainer] Cargo services initialized");

        // --- IoT服务 ---
        let mut iot = build_iot_services(pool.clone(), jt808_cmdq).await?;
        // Phase4-B1: 将 CQRS 组件从 InfraProducts 注入 IotServices
        if let Some(cqrs) = iot_cqrs {
            iot = iot.with_cqrs(cqrs);
            info!("[ServiceContainer] IoT CQRS components wired into IotServices");
        }
        // Phase4-B2: 将 JT808 会话管理器注入 IotServices
        if let Some(sm) = jt808_sm {
            iot.jt808_session_manager = Some(sm);
            info!("[ServiceContainer] JT808 session manager wired into IotServices");
        }
        info!("[ServiceContainer] IoT services initialized");

        // --- 监控服务 ---
        let monitoring = build_monitoring_services(pool.clone()).await?;
        info!("[ServiceContainer] Monitoring services initialized");

        // --- BFF层 ---
        let bff = build_bff_services(pool.clone()).await?;
        info!("[ServiceContainer] BFF services initialized");

        // --- 集成服务 ---
        let integration = build_integration_services(pool.clone()).await?;
        info!("[ServiceContainer] Integration services initialized");

        #[cfg(feature = "ai")]
        let ai_state = build_ai_services()?;

        info!("[ServiceContainer] All services initialized successfully");

        Ok(Self {
            infra,
            core,
            transportation,
            cargo,
            iot,
            monitoring,
            bff,
            integration,
            #[cfg(feature = "ai")]
            ai_state,
        })
    }
}

// ============================================================
// 各服务组的构建函数
// ============================================================

async fn build_core_services(
    pool: sqlx::PgPool,
) -> Result<CoreServices, Box<dyn std::error::Error>> {
    use crate::application::services::role_service::RoleApplicationService;
    use crate::application::services::settings_service::SettingsApplicationService;
    use crate::application::services::user_service::UserServiceImpl;
    use crate::domain::use_cases::auth::{AuthRepository, AuthUseCases};
    use crate::domain::use_cases::department::{DepartmentRepository, DepartmentUseCases};
    use crate::domain::use_cases::openapi_platform::{
        OpenapiPlatformRepository, OpenapiPlatformUseCases,
    };
    use crate::domain::use_cases::organization::{OrganizationRepository, OrganizationUseCases};
    use crate::domain::use_cases::user::{UserRepository, UserUseCases};
    use crate::infrastructure::repositories::auth_repository::AuthRepositoryImpl;
    use crate::infrastructure::repositories::department_repository::DepartmentRepositoryImpl;
    use crate::infrastructure::repositories::openapi_platform_repository::OpenapiPlatformRepositoryImpl;
    use crate::infrastructure::repositories::organization_repository::OrganizationRepositoryImpl;
    use crate::infrastructure::repositories::user_repository::PgUserRepository;

    let arc_pool = Arc::new(pool.clone());

    let auth_repo: Arc<dyn AuthRepository + Send + Sync> =
        Arc::new(AuthRepositoryImpl::new(arc_pool.clone()));
    let auth = Arc::new(AuthUseCases::new(auth_repo));

    let user_repo: Arc<dyn UserRepository + Send + Sync> =
        Arc::new(PgUserRepository::new(arc_pool.clone()));
    let user_use_cases = Arc::new(UserUseCases::new(user_repo));
    let user = Arc::new(UserServiceImpl::new(user_use_cases));

    let role = Arc::new(RoleApplicationService::new(pool.clone()));

    let dept_repo: Arc<dyn DepartmentRepository + Send + Sync> =
        Arc::new(DepartmentRepositoryImpl::new(arc_pool.clone()));
    let department = Arc::new(DepartmentUseCases::new(dept_repo));

    let org_repo: Arc<dyn OrganizationRepository + Send + Sync> =
        Arc::new(OrganizationRepositoryImpl::new(arc_pool.clone()));
    let organization = Arc::new(OrganizationUseCases::new(org_repo));

    let settings = Arc::new(SettingsApplicationService::new(pool.clone()));

    let platform_repo: Arc<dyn OpenapiPlatformRepository + Send + Sync> =
        Arc::new(OpenapiPlatformRepositoryImpl::new(arc_pool.clone()));
    let openapi_platform = Arc::new(OpenapiPlatformUseCases::new(platform_repo));

    Ok(CoreServices {
        auth,
        user,
        role,
        department,
        organization,
        settings,
        openapi_platform,
    })
}

async fn build_transportation_services(
    pool: sqlx::PgPool,
) -> Result<TransportationServices, Box<dyn std::error::Error>> {
    use crate::application::services::location_service::LocationServiceImpl;
    use crate::domain::use_cases::driver::{DriverRepository, DriverUseCases};
    use crate::domain::use_cases::statistic::{StatisticRepository, StatisticUseCases};
    use crate::domain::use_cases::vehicle::{VehicleRepository, VehicleUseCases};
    use crate::domain::use_cases::vehicle_group::VehicleGroupRepository;
    use crate::domain::use_cases::vehicle_group::VehicleGroupUseCases;
    use crate::infrastructure::repositories::driver_repository::PgDriverRepository;
    use crate::infrastructure::repositories::location_repository::PgLocationRepository;
    use crate::infrastructure::repositories::statistic_repository::StatisticRepositoryImpl;
    use crate::infrastructure::repositories::vehicle_group_repository::PgVehicleGroupRepository;
    use crate::infrastructure::repositories::vehicle_repository::PgVehicleRepository;

    let arc_pool = Arc::new(pool.clone());

    let vehicle_repo: Arc<dyn VehicleRepository + Send + Sync> =
        Arc::new(PgVehicleRepository::new(arc_pool.clone()));
    let vehicle = Arc::new(VehicleUseCases::new(vehicle_repo));

    let driver_repo: Arc<dyn DriverRepository + Send + Sync> =
        Arc::new(PgDriverRepository::new(arc_pool.clone()));
    let driver = Arc::new(DriverUseCases::new(driver_repo));

    let vg_repo: Arc<dyn VehicleGroupRepository + Send + Sync> =
        Arc::new(PgVehicleGroupRepository::new(arc_pool.clone()));
    let vehicle_group = Arc::new(VehicleGroupUseCases::new(vg_repo));

    let dispatch = Arc::new(crate::dispatch::UnifiedDispatchService::new(pool.clone()));

    let stat_repo: Arc<dyn StatisticRepository + Send + Sync> =
        Arc::new(StatisticRepositoryImpl::new(arc_pool.clone()));
    let statistic = Arc::new(StatisticUseCases::new(stat_repo));

    let loc_repo = Arc::new(PgLocationRepository::new(arc_pool.clone()));
    let location = Arc::new(LocationServiceImpl::new(loc_repo));

    Ok(TransportationServices {
        vehicle,
        driver,
        vehicle_group,
        dispatch,
        statistic,
        location,
    })
}

async fn build_cargo_services(
    pool: sqlx::PgPool,
) -> Result<CargoServices, Box<dyn std::error::Error>> {
    use crate::application::services::finance_service::{FinanceService, FinanceServiceImpl};
    use crate::application::services::order_service::OrderApplicationService;
    use crate::domain::use_cases::finance::FinanceRepository;
    use crate::infrastructure::repositories::finance_repository::FinanceRepositoryImpl;

    let arc_pool = Arc::new(pool.clone());

    let order = Arc::new(OrderApplicationService::new(pool.clone()));

    let finance_repo: Arc<dyn FinanceRepository + Send + Sync> =
        Arc::new(FinanceRepositoryImpl::new(arc_pool));
    let finance: Arc<dyn FinanceService> = Arc::new(FinanceServiceImpl::new(finance_repo));

    Ok(CargoServices { order, finance })
}

async fn build_iot_services(
    pool: sqlx::PgPool,
    jt808_command_queue: Arc<crate::protocols::jt808::command::Jt808CommandQueue>,
) -> Result<IotServices, Box<dyn std::error::Error>> {
    use crate::application::services::device_service::DeviceServiceImpl;
    use crate::domain::use_cases::device::{DeviceRepository, DeviceUseCases};
    use crate::infrastructure::repositories::device_repository::PgDeviceRepository;

    let arc_pool = Arc::new(pool);

    let device_repo: Arc<dyn DeviceRepository + Send + Sync> =
        Arc::new(PgDeviceRepository::new(arc_pool));
    let device_use_cases = Arc::new(DeviceUseCases::new(device_repo));
    let device = Arc::new(DeviceServiceImpl::new(device_use_cases));

    Ok(IotServices {
        device,
        cqrs: None,
        jt808_session_manager: None,
        jt808_command_queue,
        command_retry_engine: crate::infrastructure::command_retry::CommandRetryEngine::global(),
    })
}

impl IotServices {
    /// Phase4-B1: 设置 CQRS 组件（在 init_iot_cqrs 之后调用）
    pub fn with_cqrs(
        mut self,
        components: Arc<crate::domain::iot::bootstrap::IotCqrsComponents>,
    ) -> Self {
        self.cqrs = Some(components);
        self
    }
}

async fn build_monitoring_services(
    pool: sqlx::PgPool,
) -> Result<MonitoringServices, Box<dyn std::error::Error>> {
    use crate::application::services::alert_service::AlertApplicationService;
    use crate::application::services::audit_log_service::AuditLogService;
    use crate::application::services::system_monitor_service::{
        SystemMonitorConfig, SystemMonitorService,
    };

    let alert = Arc::new(AlertApplicationService::new(pool.clone()));

    let audit_repo =
        crate::infrastructure::repositories::audit_log_repository::AuditLogRepository::new(
            Arc::new(pool.clone()),
        );
    let audit_use_cases = {
        let repo: Arc<dyn crate::domain::use_cases::audit::AuditRepository + Send + Sync> =
            Arc::new(
                crate::infrastructure::repositories::audit_log_repository::AuditLogRepository::new(
                    Arc::new(pool.clone()),
                ),
            );
        Arc::new(crate::domain::use_cases::audit::AuditUseCases::new(repo))
    };
    let audit_log = Arc::new(AuditLogService::new(audit_repo));

    let sys_monitor = Arc::new(SystemMonitorService::new(SystemMonitorConfig {
        check_interval: 10,
        max_processes: 100,
        enable_details: true,
    }));
    sys_monitor.start();

    let ml = Arc::new(crate::ml::MachineLearningService::new());
    let ml_deployment = Arc::new(crate::ml::deployment::ModelDeploymentManager::new());

    #[cfg(feature = "simulated")]
    let blockchain = {
        let bc = Arc::new(crate::blockchain::BlockchainService::new(
            crate::blockchain::NetworkConfig {
                network_name: "carptms-network".to_string(),
                channel_name: "carptms-channel".to_string(),
                chaincode_name: "carptms-chaincode".to_string(),
                organization_name: "carptms-org".to_string(),
                cert_path: "./certs/cert.pem".to_string(),
                key_path: "./certs/key.pem".to_string(),
                peer_addresses: vec!["localhost:7051".to_string()],
                orderer_address: "localhost:7050".to_string(),
            },
        ));
        if let Err(e) = bc.connect().await {
            tracing::warn!("Blockchain service connect failed: {}", e);
        }
        bc
    };

    Ok(MonitoringServices {
        alert,
        audit_log,
        audit_use_cases,
        system_monitor: sys_monitor,
        ml,
        ml_deployment,
        #[cfg(feature = "simulated")]
        blockchain,
    })
}

async fn build_bff_services(pool: sqlx::PgPool) -> Result<BffServices, Box<dyn std::error::Error>> {
    let arc_pool = Arc::new(pool.clone());

    let datasource_manager = Arc::new(crate::bff::datasources::DataSourceManager::new(
        arc_pool.clone(),
        None,
        true,
    ));

    let vehicle_aggregator = Arc::new(crate::bff::services::VehicleAggregator::new(
        datasource_manager.clone(),
        arc_pool.clone(),
        None,
    ));

    let report_service = Arc::new(crate::bff::reports::ReportService::new(arc_pool));

    let template_engine = Arc::new(
        crate::bff::templates::ReportTemplateEngine::new("")
            .map_err(|e| format!("Failed to initialize template engine: {}", e))?,
    );

    Ok(BffServices {
        datasource_manager,
        vehicle_aggregator,
        report_service,
        template_engine,
    })
}

async fn build_integration_services(
    pool: sqlx::PgPool,
) -> Result<IntegrationServices, Box<dyn std::error::Error>> {
    use crate::domain::repositories::sync::SyncRepository;
    use crate::domain::repositories::SqlxSyncRepository;
    use crate::domain::use_cases::sync::SyncUseCases;

    // 视频服务
    let video = match crate::init::services::start_video_service().await {
        Ok(svc) => {
            // 注入数据库连接池，使SIP Server可以查询vehicles表自动注册设备
            svc.set_db_pool(pool.clone()).await;
            svc
        },
        Err(e) => {
            tracing::warn!("Video service init failed: {}. Using disabled fallback.", e);
            Arc::new(
                crate::video::VideoService::new(crate::video::VideoConfig {
                    enabled: false,
                    ..Default::default()
                })
                .map_err(|e| format!("Video fallback failed: {}", e))?,
            )
        },
    };

    // 同步服务
    let sync_repo: Arc<dyn SyncRepository + Send + Sync> =
        Arc::new(SqlxSyncRepository::new(pool.clone()));
    let sync = Arc::new(SyncUseCases::new(sync_repo));

    // 标定服务
    let calibration_repo =
        crate::infrastructure::repositories::calibration_repository::PgCalibrationRepository::new(
            pool.clone(),
        );
    let calibration = Arc::new(
        crate::application::services::calibration_service::CalibrationServiceImpl::new(
            calibration_repo,
        ),
    );

    // 称重数据服务
    let weighing_data_repo = Arc::new(
        crate::infrastructure::repositories::weighing_data_repository::PgWeighingDataRepository::new(
            Arc::new(pool.clone()),
        ),
    );
    let event_logger = Arc::new(crate::domain::event_logger::DomainEventLogger::new());
    let weighing_data = Arc::new(
        crate::application::services::weighing_data_service::WeighingDataServiceImpl::new(
            weighing_data_repo,
            event_logger,
        ),
    );

    // Phase4-B3: 从全局 OnceLock 获取单例，纳入 DI 容器统一管理
    let video_stream_manager = crate::video::video_manager::VideoStreamManager::global();
    let terminal_fingerprint =
        crate::video::terminal_fingerprint::TerminalFingerprintStore::global();

    Ok(IntegrationServices {
        video,
        sync,
        calibration,
        weighing_data,
        video_stream_manager,
        terminal_fingerprint,
    })
}

#[cfg(feature = "ai")]
fn build_ai_services() -> Result<Arc<crate::ai::routes::AiServiceState>, Box<dyn std::error::Error>>
{
    use crate::ai::qwen3_5::gguf_loader::Qwen3_5GGufLoader;
    use crate::ai::qwen3_5::pipeline::Qwen3_5Pipeline;
    use std::sync::Mutex;

    Qwen3_5GGufLoader::register();
    let pipeline = Qwen3_5Pipeline::new();
    Ok(Arc::new(crate::ai::routes::AiServiceState {
        pipeline: Arc::new(Mutex::new(pipeline)),
    }))
}
