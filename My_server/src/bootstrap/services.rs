//! /! 应用服务初始化模块
//!
//! 负责创建和配置所有应用服务

use std::sync::Arc;
use tracing::{debug, error, info, warn};

use crate::domain::use_cases::auth::{AuthRepository, AuthUseCases};
use crate::domain::use_cases::driver::{DriverRepository, DriverUseCases};
use crate::domain::use_cases::vehicle::{VehicleRepository, VehicleUseCases};
use crate::infrastructure::repositories::auth_repository::AuthRepositoryImpl;
use crate::infrastructure::repositories::driver_repository::PgDriverRepository;
use crate::infrastructure::repositories::vehicle_repository::PgVehicleRepository;
use crate::{alert, bff, central, gateway, video};

/// 应用状态,包含所有需要共享的服务
#[derive(Clone)]
pub struct ApplicationState {
    /// 数据库连接池
    pub pool: Arc<sqlx::PgPool>,
    /// BFF数据源管理器
    pub datasource_manager: Arc<bff::datasources::DataSourceManager>,
    /// BFF车辆聚合服务
    pub vehicle_aggregator: Arc<bff::services::VehicleAggregator>,
    /// BFF报表服务
    pub report_service: Arc<bff::reports::ReportService>,
    /// BFF报表模板引擎
    pub template_engine: Arc<bff::templates::ReportTemplateEngine>,
    /// 视频服务
    pub video_service: Arc<video::VideoService>,
    /// WebSocket应用状态
    pub ws_app_state: Arc<gateway::websocket_server::WsAppState>,
    /// 车辆缓存服务
    pub vehicle_cache: Arc<crate::cache::VehicleCache>,
    /// 司机服务
    pub driver_service: Arc<DriverUseCases>,
    /// 认证服务（登录、Token管理等）
    pub auth_service: Arc<AuthUseCases>,
    /// 车辆服务（车辆CRUD、查询等）
    pub vehicle_service: Arc<VehicleUseCases>,
    /// FLV 流发布管理器
    pub flv_manager: Arc<video::FlvStreamManager>,
    /// HLS 流管理器
    pub hls_manager: Arc<video::HlsStreamManager>,
    /// RTMP 流管理器（v2.1: 接入主流程）
    pub rtmp_manager: Arc<video::RtmpStreamManager>,
    /// Phase 1 (P0): 视频流鉴权令牌管理器
    pub token_manager: Arc<video::TokenManager>,
    /// Phase 2 (P1): 视频加密器
    pub video_encryptor: Arc<video::VideoEncryptor>,
}

impl ApplicationState {
    /// 创建新的应用状态
    pub async fn new(
        pool: Arc<sqlx::PgPool>,
        _central_config: &central::config::CentralConfig,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        // 初始化BFF层数据源管理器
        let redis_connection = crate::redis::get_redis_connection().await.cloned();
        let datasource_manager = Arc::new(bff::datasources::DataSourceManager::new(
            pool.clone(),
            redis_connection, // 使用Redis连接
            true,             // 启用旧服务器TCP连接
        ));

        // 初始化BFF车辆聚合服务
        let vehicle_aggregator = Arc::new(bff::services::VehicleAggregator::new(
            datasource_manager.clone(),
            pool.clone(),
            None,
        ));

        // 初始化BFF报表服务
        let report_service = Arc::new(bff::reports::ReportService::new(pool.clone()));

        // 初始化BFF报表模板引擎
        let template_engine = Arc::new(
            bff::templates::ReportTemplateEngine::new("")
                .map_err(|e| format!("Failed to initialize template engine: {}", e))?,
        );

        // 初始化视频服务
        let video_service = Self::init_video_service()?;

        // 初始化 FLV 流管理器（HTTP-FLV 输出）
        let flv_manager = video::distributors::create_flv_manager();
        info!("FLV stream manager created");

        // 初始化 HLS 流管理器（HLS 输出）
        let hls_manager = video::distributors::create_hls_manager(Default::default());

        // 初始化 RTMP 流管理器（RTMP 输出 — v2.1 接入主流程）
        let rtmp_manager =
            video::distributors::create_rtmp_manager(video::RtmpServerConfig::default());
        info!("RTMP stream manager created");

        // 初始化车辆缓存服务
        let vehicle_cache = Arc::new(crate::cache::VehicleCache::default());

        // 初始化WebSocket应用状态
        let ws_app_state = Arc::new(gateway::websocket_server::WsAppState::new());

        // 初始化司机服务
        let driver_repository: Arc<dyn DriverRepository + Send + Sync> =
            Arc::new(PgDriverRepository::new(pool.clone()));
        let driver_service = Arc::new(DriverUseCases::new(driver_repository));

        // 初始化认证服务
        let auth_repository: Arc<dyn AuthRepository + Send + Sync> =
            Arc::new(AuthRepositoryImpl::new(pool.clone()));
        let auth_service = Arc::new(AuthUseCases::new(auth_repository));

        // 初始化视频流鉴权令牌管理器（Phase 1 P0）
        let token_manager = video::stream_auth::create_token_manager(3600);
        info!("Stream auth token manager created (TTL=3600s)");

        // 初始化视频加密器（Phase 2 P1）
        let video_encryptor = video::video_encryption::create_video_encryptor();
        info!("Video encryptor created (AES-256-GCM)");

        // 初始化车辆服务
        let vehicle_repository: Arc<dyn VehicleRepository + Send + Sync> =
            Arc::new(PgVehicleRepository::new(pool.clone()));
        let vehicle_service = Arc::new(VehicleUseCases::new(vehicle_repository));

        // 启动缓存预热任务
        let preheat_pool = pool.clone();
        let preheat_cache = vehicle_cache.clone();
        tokio::spawn(async move {
            let _ = preheat_cache
                .preheat_vehicles(&preheat_pool, &[1, 2, 3])
                .await;
        });

        // 启动数据库连接池健康检查任务
        let health_pool = pool.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(60));
            loop {
                interval.tick().await;
                match sqlx::query("SELECT 1").execute(health_pool.as_ref()).await {
                    Ok(_) => {
                        debug!("[DB Health] Check passed");
                    },
                    Err(e) => {
                        error!("[DB Health] Check failed: {}", e);
                    },
                }
            }
        });

        Ok(ApplicationState {
            pool,
            datasource_manager,
            vehicle_aggregator,
            report_service,
            template_engine,
            video_service,
            ws_app_state,
            vehicle_cache,
            driver_service,
            auth_service,
            vehicle_service,
            flv_manager,
            hls_manager,
            rtmp_manager,
            token_manager,
            video_encryptor,
        })
    }

    /// 初始化视频服务
    fn init_video_service() -> Result<Arc<video::VideoService>, Box<dyn std::error::Error>> {
        let video_service_result = video::VideoService::from_env();
        match video_service_result {
            Ok(service) => {
                let service: Arc<video::VideoService> = Arc::new(service);
                let service_clone = service.clone();

                tokio::spawn(async move {
                    if let Err(e) = service_clone.start().await {
                        error!("Failed to start video service: {}", e);
                    }
                });

                info!("Video service initialized successfully");
                Ok(service)
            },
            Err(e) => {
                warn!(
                    "Failed to initialize video service: {}. Video features will be disabled.",
                    e
                );
                // 创建一个禁用的视频服务
                match video::VideoService::new(video::VideoConfig {
                    enabled: false,
                    ..Default::default()
                }) {
                    Ok(service) => Ok(Arc::new(service)),
                    Err(create_err) => {
                        error!(
                            "Failed to create disabled video service: {}. Video service unavailable.",
                            create_err
                        );
                        Err(format!("Video service creation failed: {}", create_err).into())
                    },
                }
            },
        }
    }

    /// 启动后台服务
    pub fn start_background_services(&self, _central_config: &central::config::CentralConfig) {
        use std::sync::atomic::AtomicBool;
        use std::sync::Arc;

        // P0 修复: 创建 shutdown 信号供后台监控任务优雅退出
        let monitor_shutdown = Arc::new(AtomicBool::new(false));

        // 启动数据库连接池监控
        let monitor_pool = self.pool.clone();
        let s1 = monitor_shutdown.clone();
        tokio::spawn(async move {
            crate::metrics::monitor_db_pool(&monitor_pool, s1).await;
        });

        // 启动业务指标监控
        let business_pool = self.pool.clone();
        let s2 = monitor_shutdown.clone();
        tokio::spawn(async move {
            crate::metrics::monitor_business_metrics(&business_pool, s2).await;
        });

        // 启动告警服务
        let alert_pool = self.pool.clone();
        tokio::spawn(async move {
            let alert_service =
                alert::AlertService::new(alert_pool, central::config::MonitorConfig::default());
            alert_service.start().await;
        });

        // 启动诊断抓包过期清理任务（每 60 秒扫描 CAPTURES，回收过期任务与 pcap 文件）
        crate::routes::admin::diagnostic::spawn_capture_cleanup_task();
    }
}
