//! 服务器基础设施初始化模块
//!
//! ## v1.5 重构 (2026-07-03)
//! - 协议处理器 → `protocol_handlers/` (jt808, mqtt, jt1078, gb28181, lorawan)
//! - 服务器启动器 → `server_starters/` (auxiliary, monitoring)
//! - `broadcast_to_ws` → `gateway::websocket_manager` (统一WS入口)
//! - 全局静态 → `registry` (统一注册表 + CancellationToken)
//! - finalize.rs 仅保留编排器 + 共享工具函数

use std::sync::Arc;
use tokio_util::sync::CancellationToken;
use tracing::info;
use tracing::warn;

use crate::gateway::websocket_manager::WebSocketManager;
use crate::init::AppConfig;
use crate::services::reconnection::{
    classify_priority_from_type, ReconnectPriority, ReconnectionScheduler,
};
use ::redis::Client as RedisClient;

// Phase 4.2: 统一的基础设施产品，由 ServiceContainer 拥有
pub struct InfraProducts {
    pub pool: sqlx::PgPool,
    pub read_pool: Option<sqlx::PgPool>,
    pub cancel_token: CancellationToken,
    pub ws_manager: Arc<WebSocketManager>,
    pub reconnect_scheduler: Arc<ReconnectionScheduler>,
    /// Phase4-B1: IoT CQRS 组件（从 init_iot_cqrs 返回，传入 ServiceContainer）
    pub iot_cqrs: Option<Arc<crate::domain::iot::bootstrap::IotCqrsComponents>>,
    /// Phase4-B2: JT808 会话管理器（从 start_jt808_gateway 返回，传入 ServiceContainer）
    pub jt808_session_manager: Option<Arc<crate::protocols::jt808::session::Jt808SessionManager>>,
    /// Phase6-B1: JT808 指令队列（显式创建唯一实例，注入网关与 ServiceContainer，无全局单例）
    pub jt808_command_queue: Arc<crate::protocols::jt808::command::Jt808CommandQueue>,
}

// ============================================================
// P2: 设备注册后自动分类重连优先级
// ============================================================

/// 查询 vehicle_type 字段，根据危险品/冷链等关键字判定 Priority 或 Normal
pub(crate) async fn auto_classify_device(terminal_no: &str) {
    use crate::protocols::jt808::version::strip_leading_zeros;
    let dcm_key = strip_leading_zeros(terminal_no);
    if dcm_key.is_empty() {
        return;
    }

    let vehicle_type: Option<String> = {
        let pool = crate::database::read_write_pool::get_read_write_pool();
        sqlx::query_scalar::<_, String>(
            "SELECT vehicle_type FROM vehicles WHERE license_plate = $1 OR terminal_no = $2 LIMIT 1",
        )
        .bind(&dcm_key)
        .bind(&dcm_key)
        .fetch_optional(pool.read_pool())
        .await
        .ok()
        .flatten()
    };

    let priority = match &vehicle_type {
        Some(vt) => classify_priority_from_type(vt),
        None => ReconnectPriority::Normal,
    };

    ReconnectionScheduler::global()
        .set_device_priority(&dcm_key, priority)
        .await;
    info!(
        "[CLASSIFY] device={} vehicle_type={:?} → priority={:?}",
        dcm_key, vehicle_type, priority
    );
    // [Future] 重连优先级数据库字段添加后写入 vehicles.reconnect_priority
}

// ============================================================
// 编排器：finalize_infrastructure
// ============================================================

/// 初始化基础设施（DB迁移、Redis、辅助服务器、WS、监控）
///
/// ## Phase 4.2 DI 容器重构
/// - cancel_token 由 startup.rs 提前创建并传入（不再在 finalize 内部创建）
/// - ws_manager + reconnect_scheduler 通过 InfraProducts 返回（纳入 ServiceContainer 统一管理）
/// - 所有 spawn 任务接收 cancel_token，支持 SIGINT/SIGTERM 优雅关闭
pub async fn finalize_infrastructure(
    app_config: &AppConfig,
    redis_client: &Arc<RedisClient>,
    cancel_token: CancellationToken,
) -> Result<InfraProducts, Box<dyn std::error::Error>> {
    let pool = (*app_config.pool).clone();

    // 0. 注册取消令牌到全局 registry（向后兼容，Phase 4.2: 同时用 ServiceContainer）
    crate::init::registry::set_cancel_token(cancel_token.clone());
    info!("Cancellation token initialized");

    // 1. 检查数据库连接
    info!("Checking database connection...");
    match sqlx::query("SELECT 1").execute(&pool).await {
        Ok(_) => info!("Database connection successful"),
        Err(e) => warn!(
            "Database connection failed: {:?}, continuing without database",
            e
        ),
    }

    // 2. 初始化全局读写分离连接池
    crate::database::read_write_pool::init_read_write_pool(&pool, app_config.read_pool.as_deref());
    info!("Global read-write pool initialized with main application pool");

    // 3. 执行数据库迁移（幂等安全）
    if let Err(e) = crate::database::migration::run_migrations(&pool).await {
        warn!("数据库迁移执行不完整 ({}), 服务继续以现有 Schema 运行", e);
    }

    // 4. 启动后台服务
    crate::init::start_all_services(app_config, redis_client).await;

    // 4.5 IoT CQRS 架构初始化 (EventBus + WriteSide + 事件处理器)
    // Phase4-B1: 捕获返回值，通过 InfraProducts 传入 ServiceContainer
    info!("[FINALIZE] Initializing IoT CQRS architecture...");
    let iot_cqrs_components = crate::domain::iot::bootstrap::init_iot_cqrs(&pool).await;
    info!("[FINALIZE] IoT CQRS architecture initialized");

    // 5. 启动辅助服务器（先清理残留端口）
    info!("[FINALIZE] Starting cleanup_stale_ports...");
    tokio::task::spawn_blocking(move || {
        cleanup_stale_ports(&[5060, 9788, 9808, 9809, 8988, 1883, 1700, 8081, 8084]);
    })
    .await
    .map_err(|e| {
        Box::new(std::io::Error::other(format!(
            "spawn_blocking cleanup_stale_ports: {}",
            e
        )))
    })?;
    info!("[FINALIZE] cleanup_stale_ports completed");

    // ── 协议处理器 (Phase 1) ──
    info!("[FINALIZE] Starting GB28181 SIP server on port 5060...");
    crate::init::protocol_handlers::gb28181::start_gb28181_sip_server(pool.clone());
    info!("[FINALIZE] GB28181 SIP server started");

    // [8988统一网关] 9788/9789独立服务默认关闭，视频流统一走8988（JT808网关帧头自动分流）
    // 仅当 .env 显式设置 JT1078_ENABLED=true 时才启动独立服务
    info!("[FINALIZE] JT1078 video server: 由 config.jt1078.enabled 控制（默认关闭，统一走8988）");
    crate::video::jt1078::start_jt1078_video_server();

    info!("[FINALIZE] Starting GB28181 RTP server...");
    crate::init::protocol_handlers::gb28181::start_gb28181_rtp_server();
    info!("[FINALIZE] GB28181 RTP server started");

    // ── 辅助服务器 (Phase 2) ──
    info!("[FINALIZE] Starting auxiliary servers...");
    crate::init::server_starters::start_client_api_server();
    crate::init::server_starters::start_truck_scale_server(pool.clone());
    info!("[FINALIZE] Auxiliary servers started");

    // ── LoRaWAN ──
    info!("[FINALIZE] Starting LoRaWAN gateway...");
    crate::init::protocol_handlers::lorawan::start_lorawan_gateway(pool.clone());
    info!("[FINALIZE] LoRaWAN gateway started");

    // ── P0: 显式初始化 IoT 全局单例（Phase6-B1: Jt808CommandQueue 改为显式创建 + 依赖注入）──
    info!("[FINALIZE] Initializing eager IoT singletons (DeviceConnectionManager, CommandRetryEngine)...");
    let _dcm = crate::device_connection::DeviceConnectionManager::global();
    let _retry = crate::infrastructure::command_retry::CommandRetryEngine::global();
    let jt808_cmd_queue = Arc::new(crate::protocols::jt808::command::Jt808CommandQueue::new());
    info!("[FINALIZE] IoT singletons initialized (Jt808CommandQueue created via DI)");

    // ── P0: 加载连接快照 ──
    info!("[FINALIZE] Loading connection snapshot...");
    crate::services::connection_snapshot::load_snapshot().await;
    info!("[FINALIZE] Connection snapshot loaded");

    // ── P0修复: 服务器重启时重置所有车辆在线状态为offline ──
    // 终端连接随服务器重启断开，数据库中残留的 online 状态需清理
    info!("[FINALIZE] Resetting stale online status (server restart)...");
    match sqlx::query("UPDATE vehicles SET online_status = 'offline' WHERE online_status = 'online'")
        .execute(&pool)
        .await
    {
        Ok(result) => info!(
            "[FINALIZE] Reset {} vehicles from online→offline (server restart cleanup)",
            result.rows_affected()
        ),
        Err(e) => warn!("[FINALIZE] Failed to reset online status: {}", e),
    }

    // ── JT808 + MQTT 网关（最后启动，作为主入口）──
    info!("[FINALIZE] Starting JT808 gateway on 0.0.0.0:8988...");
    let jt808_sm =
        crate::init::protocol_handlers::jt808::start_jt808_gateway(jt808_cmd_queue.clone());
    info!("[FINALIZE] JT808 gateway started");

    info!("[FINALIZE] Starting MQTT broker...");
    crate::init::protocol_handlers::mqtt::start_mqtt_broker(pool.clone());
    info!("[FINALIZE] MQTT broker started");

    // 6. 初始化 Redis（BFF 缓存层）
    if let Err(e) = crate::redis::init_redis().await {
        warn!(
            "Redis initialization failed, BFF cache will be disabled: {}",
            e
        );
    } else {
        info!("Redis connection pool initialized for BFF cache layer");
    }

    // 7. 内存监控（生产环境）
    if !cfg!(debug_assertions) {
        crate::init::server_starters::init_memory_monitor();
        let _ = crate::init::server_starters::init_resource_alert().await;
    }

    // 8. WebSocket 连接管理器（v1.5: 统一注册到 gateway 模块 + CancellationToken）
    // Phase 4.2: ws_manager 纳入 ServiceContainer 统一管理，不再仅依赖全局 OnceLock
    let ws_manager = Arc::new(crate::gateway::websocket_manager::WebSocketManager::new(
        crate::gateway::websocket_manager::WebSocketManagerConfig::default(),
    ));
    ws_manager.start(cancel_token.clone());
    // 同时注册到全局 OnceLock（向后兼容，Phase 4.3 废弃）
    crate::gateway::websocket_manager::set_global_ws_manager(ws_manager.clone());

    // 9. 启动设备重连调度器（v1.5: CancellationToken 优雅关闭）
    let reconnect_scheduler = Arc::new(ReconnectionScheduler::new());
    let reconnect_scheduler_clone = reconnect_scheduler.clone();
    let reconnect_token = cancel_token.clone();
    tokio::spawn(async move {
        tokio::select! {
            _ = reconnect_token.cancelled() => {
                info!("Reconnection scheduler received shutdown signal");
            }
            _ = reconnect_scheduler_clone.run() => {}
        }
    });
    info!("Reconnection scheduler started");

    // 10. P0: 连接快照定期保存（v1.5: CancellationToken）
    crate::services::connection_snapshot::start_periodic_snapshot();
    info!("Connection snapshot periodic saver started");

    // 11. P0: 视频健康监控（v1.5: CancellationToken）
    crate::video::health_monitor::start_health_monitor(Arc::new(
        std::sync::atomic::AtomicBool::new(false),
    ));
    info!("Video health monitor started");

    // 12. OpenAPI 数据推送定时任务（v1.5: CancellationToken）
    let openapi_scheduler =
        crate::infrastructure::database::openapi_scheduler::OpenapiPushScheduler::new(pool.clone());
    openapi_scheduler.start().await;

    // Phase 4.2: 返回统一 InfraProducts，由 ServiceContainer 拥有
    info!("Infrastructure initialization complete");
    Ok(InfraProducts {
        pool,
        read_pool: app_config.read_pool.as_ref().map(|p| p.as_ref().clone()),
        cancel_token,
        ws_manager,
        reconnect_scheduler,
        iot_cqrs: Some(Arc::new(iot_cqrs_components)),
        jt808_session_manager: Some(jt808_sm),
        jt808_command_queue: jt808_cmd_queue,
    })
}

// ============================================================
// P1: 启动前端口清理（防止残留进程导致 AddrInUse）
// ============================================================

fn cleanup_stale_ports(ports: &[u16]) {
    let netstat = match std::process::Command::new("netstat")
        .args(["-ano"])
        .output()
    {
        Ok(o) => String::from_utf8_lossy(&o.stdout).to_string(),
        Err(_) => return,
    };
    for port in ports {
        for line in netstat.lines() {
            if line.contains(&format!(":{}", port)) && line.contains("LISTENING") {
                if let Some(pid_str) = line.split_whitespace().last() {
                    if let Ok(pid) = pid_str.parse::<u32>() {
                        if pid != std::process::id() {
                            warn!("Killing stale process PID={} occupying port {}", pid, port);
                            let _ = std::process::Command::new("taskkill")
                                .args(["/f", "/pid", &pid.to_string()])
                                .output();
                        }
                    }
                }
            }
        }
    }
    // 等待端口释放
    std::thread::sleep(std::time::Duration::from_secs(2));
}
