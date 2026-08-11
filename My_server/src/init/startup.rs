//! 服务器启动编排模块
//!
//! 将 main.rs 中分散的初始化步骤（步骤5-14）集中管理，
//! 使 main.rs 保持简洁，专注于早期启动和优雅关闭。

use ::redis::Client as RedisClient;
use std::sync::Arc;
use tracing::info;

use crate::config::ArchitectureMode;
use crate::infrastructure::monitoring::{default_switching_config, MonitoringManager};
use crate::init::service_container::ServiceContainer;
use crate::init::AppConfig;

/// 启动编排结果
pub struct StartupServices {
    pub monitoring_manager: Arc<MonitoringManager>,
    pub service_container: Arc<ServiceContainer>,
    pub edge_service: Arc<crate::edge::EdgeComputingService>,
    #[cfg(feature = "simulated")]
    pub deployment_manager: Arc<crate::deployment::BlueGreenDeploymentManager>,
    pub sensor_aggregator: Arc<crate::sensors::SensorDataAggregator>,
    pub background_tasks: Arc<crate::background::BackgroundTaskManager>,
}

/// 执行所有初始化步骤（步骤5-14）
///
/// # 参数
/// - `app_config` - 应用配置（包含数据库连接池）
/// - `redis_client` - Redis 客户端
///
/// # 返回值
/// - `Ok(StartupServices)` - 所有服务初始化成功
/// - `Err(std::io::Error)` - 初始化失败
pub async fn run(
    app_config: &AppConfig,
    redis_client: &Arc<RedisClient>,
) -> std::io::Result<StartupServices> {
    // ===== P0: 等待旧端口释放（Windows TIME_WAIT 防止端口冲突）=====
    info!("⏳ Waiting for old ports to be released (Windows TIME_WAIT protection)...");
    let critical_ports = vec![
        8082u16, 8988u16, 9788u16, 9789u16, 9808u16, 9809u16, 1883u16, 5060u16, 10000u16,
    ];
    for port in &critical_ports {
        crate::utils::socket_helper::wait_for_port_free(*port, 15);
    }
    info!("✅ All critical ports are free, proceeding with startup");

    let pool = app_config.pool.clone();

    // ===== 步骤5：初始化智能监控和自动切换系统 =====
    let initial_mode = ArchitectureMode::MonolithDDD;
    let switching_config = default_switching_config();
    let pool_for_monitor = (*pool).clone();

    let monitoring_manager = Arc::new(MonitoringManager::new(
        Some(pool_for_monitor),
        initial_mode,
        Some(switching_config),
    ));
    monitoring_manager.start().await;
    info!("Smart monitoring system started (auto-switching enabled)");

    // ===== 步骤6：初始化自愈引擎 =====
    crate::infrastructure::self_heal::SelfHealEngine::init(None);
    info!("Self-heal engine initialized");

    // ===== 步骤7：检查JWT密钥配置 =====
    crate::utils::jwt::check_jwt_secret()
        .map_err(|e| std::io::Error::other(format!("JWT configuration error: {}", e)))?;

    // Phase 4.2: 提前创建 cancel_token，传入 finalize_infrastructure
    let cancel_token = tokio_util::sync::CancellationToken::new();

    // ===== 步骤8：基础设施初始化（DB/Redis/迁移/辅助服务器） =====
    let infra_products =
        crate::init::finalize::finalize_infrastructure(app_config, redis_client, cancel_token)
            .await
            .map_err(|e| {
                std::io::Error::other(format!("Failed to initialize infrastructure: {}", e))
            })?;

    // 8.1 SERVER_HOST 启动时配置检查
    crate::video::jt1078::commands::check_server_host_on_startup();

    // ===== 步骤9：构建 ServiceContainer（8 个服务分组 + 3 个 infra 依赖） =====
    let service_container = Arc::new(
        ServiceContainer::build(
            infra_products,
            crate::config::unified::manager::get_config(),
            Some(redis_client.clone()),
        )
        .await
        .map_err(|e| std::io::Error::other(format!("Failed to build ServiceContainer: {}", e)))?,
    );
    if service_container.infra.read_pool.is_some() {
        info!("ServiceContainer built (8 service groups, read/write split active)");
    } else {
        info!("ServiceContainer built (8 service groups)");
    }

    // ===== P1: 初始化服务注册表 (load_balancing 模块提供) =====
    info!("ServiceRegistry available via load_balancing module");

    // ===== P1: 初始化蓝绿部署管理器 (模拟实现，需 `simulated` feature) =====
    #[cfg(feature = "simulated")]
    let deployment_manager = {
        let deployment_config = crate::deployment::DeploymentConfig::default();
        let deployment_lb = std::sync::Arc::new(crate::deployment::SimpleLoadBalancer::new());
        let deployment_hc = crate::deployment::HttpHealthChecker::new()
            .map_err(|e| std::io::Error::other(format!("Deployment health checker: {}", e)))?;
        std::sync::Arc::new(
            crate::deployment::BlueGreenDeploymentManager::new(
                deployment_config,
                deployment_lb,
                std::sync::Arc::new(deployment_hc),
            )
            .await
            .map_err(|e| std::io::Error::other(format!("Deployment manager init: {}", e)))?,
        )
    };
    #[cfg(feature = "simulated")]
    info!("Blue-green deployment manager initialized (canary ready)");

    // ===== P1: 微服务定义已加载 =====
    let _ms_config = crate::microservices::weighing::WeighingMicroserviceConfig::default();
    info!("Microservice definitions loaded (weighing: api/stats/batch)");

    // ===== P2: 初始化后台任务管理器 =====
    let bg_config = crate::performance::ThreadPoolManagerConfig::default();
    let background_tasks =
        std::sync::Arc::new(crate::background::BackgroundTaskManager::new(bg_config));
    info!("BackgroundTaskManager initialized (workers for: dataset/report/sync/transcode)");

    // ===== P2: 初始化边缘计算服务 =====
    let edge_service = std::sync::Arc::new(crate::edge::EdgeComputingService::new());
    info!("EdgeComputingService initialized (vehicle/roadside/gateway/sensor nodes)");

    // ===== P2: 初始化传感器数据聚合器 =====
    let sensors_pool = std::sync::Arc::new(service_container.infra.pool.clone());
    let sensor_aggregator = std::sync::Arc::new(crate::sensors::SensorDataAggregator::new(
        sensors_pool,
        std::time::Duration::from_secs(30),
    ));
    if let Err(e) = sensor_aggregator.start_auto_aggregation().await {
        tracing::warn!("SensorDataAggregator auto-aggregation start failed: {}", e);
    }
    info!("SensorDataAggregator initialized (30s aggregation interval, auto-aggregation active)");

    // ===== P2: 服务网格已移除 (service_mesh/service_discovery 已删除) =====
    info!("Service mesh removed; load_balancing module retained for service discovery");

    // ===== P2: DDD Shared Kernel + MessageQueue traits =====
    info!("Shared Kernel + MessageQueue traits active");

    // ===== P2-16: 缓存预热（异步，不阻塞启动） =====
    let warmup_pool = service_container.infra.pool.clone();
    tokio::spawn(async move {
        crate::infrastructure::cache_warmup::warmup_cache(&warmup_pool, &Default::default()).await;
    });

    // ===== 步骤10：初始化平台服务总线 =====
    let service_bus = crate::platform::service_bus::create_service_bus(
        crate::platform::service_bus::ServiceBusConfig {
            mode: initial_mode,
            discovery_addr: None,
            container: Some(service_container.clone()),
        },
    )
    .await;
    info!(
        "Platform ServiceBus initialized (mode: {:?})",
        service_bus.mode()
    );

    // ===== 步骤11：获取智能推荐的架构模式 =====
    let _recommended_mode = monitoring_manager.get_recommended_mode().await;
    info!("Recommended architecture mode: {:?}", _recommended_mode);

    // ===== P1: Bootstrap 架构启动器 =====
    let _bootstrap = crate::bootstrap::create_bootstrap(initial_mode);
    info!("ArchitectureBootstrap ready (mode: {:?})", initial_mode);

    // ===== 步骤12：HTTPS 强制检查 =====
    let is_production = std::env::var("APP_ENV").unwrap_or_default() == "production"
        || std::env::var("PRODUCTION_MODE").unwrap_or_default() == "true";
    if is_production && !service_container.infra.config.security.enable_https {
        tracing::error!(
            "PRODUCTION FATAL: HTTPS is disabled (security.enable_https=false). \
             Set TLS_ENABLED=true and configure tls_cert_path/tls_key_path in config."
        );
        return Err(std::io::Error::other(
            "HTTPS must be enabled in production mode",
        ));
    }

    if !service_container.infra.config.security.enable_https {
        tracing::warn!(
            "HTTPS is disabled. This is acceptable for development but NOT for production. \
             Set ENABLE_TLS=true to enable."
        );
    }

    // ===== 步骤13：启动 API Gateway =====
    let server_addr = std::env::var("BIND_ADDRESS")
        .ok()
        .filter(|v| !v.is_empty())
        .map(|addr| {
            // P2: 防御性修复 - 如果 BIND_ADDRESS 缺少端口号，自动追加
            if addr.contains(':') {
                addr
            } else {
                format!("{}:{}", addr, service_container.infra.config.server.port)
            }
        })
        .unwrap_or_else(|| {
            format!(
                "{}:{}",
                service_container.infra.config.server.host,
                service_container.infra.config.server.port
            )
        });
    info!("Starting API Gateway at http://{}", server_addr);

    let circuit_breaker = Arc::new(crate::errors::CircuitBreaker::with_defaults("api-gateway"));
    let gateway_config = crate::gateway::api_gateway::ApiGatewayConfig {
        address: server_addr,
        service_container: service_container.clone(),
        redis_client: redis_client.clone(),
        circuit_breaker,
        monitoring_manager: monitoring_manager.clone(),
        edge_service: edge_service.clone(),
        #[cfg(feature = "simulated")]
        deployment_manager: deployment_manager.clone(),
        sensor_aggregator: sensor_aggregator.clone(),
        background_tasks: background_tasks.clone(),
    };
    crate::gateway::api_gateway::ApiGateway::new(gateway_config)
        .start_graceful()
        .await?;

    // ===== P0: 启动健康验证 — 确保所有关键端口绑定成功 =====
    // 如果端口失败，服务仍可继续运行，但记录严重警告
    // 这可以防止"部分端口静默失败"的低级错误反复出现
    info!("🔍 Verifying critical port health after startup...");
    match crate::utils::socket_helper::verify_critical_ports_bound() {
        Ok(bound) => {
            info!(
                "✅ All {} critical ports are healthy and accepting connections",
                bound.len()
            );
        },
        Err(unbound) => {
            tracing::error!(
                "⚠️  {}/{} critical ports failed health check: {:?}. \
                Service is running in DEGRADED state. Restart recommended.",
                unbound.len(),
                crate::utils::socket_helper::CRITICAL_PORTS.len(),
                unbound
            );
        },
    }

    // ===== P0: 启动端口看门狗 — 后台监控端口健康 =====
    // 每 60 秒检查一次端口，即使端口在运行时静默失败也能被检测到
    crate::utils::socket_helper::start_port_watchdog();
    info!("🐕 Port health watchdog started (60s interval)");

    Ok(StartupServices {
        monitoring_manager,
        service_container,
        edge_service,
        #[cfg(feature = "simulated")]
        deployment_manager,
        sensor_aggregator,
        background_tasks,
    })
}
