//! IoT CQRS 启动引导 — 初始化事件总线、写侧、事件处理器
//!
//! 在服务启动流程中调用 `init_iot_cqrs()` 完成所有 IoT CQRS 组件的初始化。
//! 初始化后可通过全局访问器 `event_bus()` 获取事件总线引用。
//!
//! ## Phase4-B1: DI 迁移
//! 将原来 5 个独立 OnceCell 合并为单一 `IotCqrsComponents` 结构体，
//! 同时纳入 `ServiceContainer.iot` 分组，为后续完全 DI 化做准备。

use once_cell::sync::OnceCell;
use std::sync::Arc;
use tokio::sync::Mutex as TokioMutex;
use tracing::{error, info, warn};

use crate::application::event_handlers::alarm::AlarmHandler;
use crate::application::event_handlers::location_persist::LocationPersistHandler;
use crate::application::event_handlers::online_status::OnlineStatusHandler;
use crate::application::event_handlers::websocket_push::{WebSocketPushHandler, WsEventPayload};
use crate::domain::iot::events::IotEventBus;
use crate::infrastructure::persistence::phone_vehicle_cache::PhoneVehicleCache;
use crate::infrastructure::persistence::write_side::WriteSide;

// ============================================================
// Phase4-B1: 合并为单一组件结构体
// ============================================================

/// IoT CQRS 组件集合 — 聚合事件总线、写侧、缓存和 WS 广播
///
/// 替代原来的 5 个独立 OnceCell 全局变量，
/// 作为 ServiceContainer.iot 的一部分统一管理。
#[derive(Clone)]
pub struct IotCqrsComponents {
    pub event_bus: Arc<IotEventBus>,
    pub write_side: Arc<WriteSide>,
    pub phone_vehicle_cache: Arc<PhoneVehicleCache>,
    pub ws_broadcast_tx: tokio::sync::broadcast::Sender<WsEventPayload>,
    /// WriteSide 后台任务 handle — 用于优雅关闭时等待 flush 完成
    write_handle: Arc<TokioMutex<Option<tokio::task::JoinHandle<()>>>>,
}

// ============================================================
// 全局访问器（deprecated 兼容层）
// ============================================================

/// Phase4-B1: 单一 OnceCell 替代原来的 5 个
static CQRS_COMPONENTS: OnceCell<IotCqrsComponents> = OnceCell::new();

/// 获取全局事件总线 (必须先调用 init_iot_cqrs)
pub fn event_bus() -> Arc<IotEventBus> {
    CQRS_COMPONENTS
        .get()
        .expect("IoT CQRS not initialized. Call init_iot_cqrs() first.")
        .event_bus
        .clone()
}

/// 获取全局写侧 (必须先调用 init_iot_cqrs)
pub fn write_side() -> Arc<WriteSide> {
    CQRS_COMPONENTS
        .get()
        .expect("IoT CQRS not initialized. Call init_iot_cqrs() first.")
        .write_side
        .clone()
}

/// 获取全局 phone→vehicle 缓存
pub fn phone_vehicle_cache() -> Arc<PhoneVehicleCache> {
    CQRS_COMPONENTS
        .get()
        .expect("IoT CQRS not initialized.")
        .phone_vehicle_cache
        .clone()
}

/// 尝试获取事件总线 (未初始化时返回 None，不 panic)
pub fn try_event_bus() -> Option<Arc<IotEventBus>> {
    CQRS_COMPONENTS.get().map(|c| c.event_bus.clone())
}

/// 获取完整的 CQRS 组件引用（Phase4-B1 新增）
pub fn cqrs_components() -> Option<&'static IotCqrsComponents> {
    CQRS_COMPONENTS.get()
}

// ============================================================
// 初始化
// ============================================================

/// 初始化 IoT CQRS 架构
///
/// 应在 `start_all_services()` 之后、协议处理器启动之前调用。
/// 初始化以下内容:
/// 1. PhoneVehicleCache (带预热)
/// 2. WriteSide (后台批量写入任务)
/// 3. IotEventBus (领域事件广播)
/// 4. 事件处理器 (OnlineStatus, LocationPersist, Alarm, WebSocket)
///
/// ## Phase4-B1
/// 返回 `IotCqrsComponents` 的克隆，供 ServiceContainer 使用。
/// 同时设置全局 OnceCell 保持向后兼容。
pub async fn init_iot_cqrs(pool: &sqlx::PgPool) -> IotCqrsComponents {
    info!("[IoT-CQRS] Initializing...");

    // 1. PhoneVehicleCache
    let cache = Arc::new(PhoneVehicleCache::new(pool.clone(), 300)); // TTL 5分钟
    info!("[IoT-CQRS] PhoneVehicleCache created (ttl=300s)");

    // 预热缓存 (异步，不阻塞启动)
    let cache_clone = cache.clone();
    tokio::spawn(async move {
        match cache_clone.warm_up().await {
            Ok(()) => info!(
                "[IoT-CQRS] PhoneVehicleCache warmed up: {} mappings loaded",
                cache_clone.len()
            ),
            Err(e) => error!("[IoT-CQRS] PhoneVehicleCache warm_up failed: {:?}", e),
        }
    });

    // 2. EventBus (先于 WriteSide 创建，因为 WriteSide 需要发布领域事件)
    let event_bus = Arc::new(IotEventBus::new(8192));
    info!("[IoT-CQRS] EventBus created (capacity=8192)");

    // 3. WriteSide (后台批量写入, 持有 event_bus 引用)
    let (write_side, write_handle) =
        WriteSide::new(pool.clone(), cache.clone(), Some(event_bus.clone()));
    let write_side = Arc::new(write_side);
    info!("[IoT-CQRS] WriteSide worker started (adaptive batch)");

    // 4. WebSocket 广播通道
    let (ws_tx, _ws_rx) = tokio::sync::broadcast::channel::<WsEventPayload>(4096);
    info!("[IoT-CQRS] WebSocket broadcast channel created");

    // 5. 组装组件
    let components = IotCqrsComponents {
        event_bus: event_bus.clone(),
        write_side: write_side.clone(),
        phone_vehicle_cache: cache.clone(),
        ws_broadcast_tx: ws_tx.clone(),
        write_handle: Arc::new(TokioMutex::new(Some(write_handle))),
    };

    // 6. 设置全局 OnceCell（向后兼容）
    let _ = CQRS_COMPONENTS.set(components.clone());

    // 7. 事件处理器 — 每个订阅 EventBus 并在独立 tokio 任务中运行

    // 7a. OnlineStatusHandler
    let os_handler = OnlineStatusHandler::new(write_side.clone());
    let os_rx = event_bus.subscribe();
    tokio::spawn(async move {
        os_handler.run(os_rx).await;
    });
    info!("[IoT-CQRS] OnlineStatusHandler started");

    // 7b. LocationPersistHandler
    let lp_handler = LocationPersistHandler::new(write_side.clone());
    let lp_rx = event_bus.subscribe();
    tokio::spawn(async move {
        lp_handler.run(lp_rx).await;
    });
    info!("[IoT-CQRS] LocationPersistHandler started");

    // 7c. AlarmHandler (报警业务逻辑，WS 推送由 WebSocketPushHandler 统一负责)
    let alarm_handler = AlarmHandler::new(pool.clone());
    let alarm_rx = event_bus.subscribe();
    tokio::spawn(async move {
        alarm_handler.run(alarm_rx).await;
    });
    info!("[IoT-CQRS] AlarmHandler started");

    // 7d. WebSocketPushHandler
    let ws_handler = WebSocketPushHandler::new(ws_tx);
    let ws_rx = event_bus.subscribe();
    tokio::spawn(async move {
        ws_handler.run(ws_rx).await;
    });
    info!("[IoT-CQRS] WebSocketPushHandler started");

    info!("[IoT-CQRS] ✅ All components initialized successfully");
    components
}

// ============================================================
// 优雅关闭 — WriteSide flush + worker 等待
// ============================================================

/// 优雅关闭 WriteSide: 发送关闭信号 → worker 排空队列 → 等待退出
pub async fn shutdown_write_side() {
    if let Some(components) = CQRS_COMPONENTS.get() {
        // 1. 发送关闭信号
        components.write_side.shutdown();

        // 2. 等待 worker 任务完成 (最多 5 秒)
        let handle = {
            let mut guard = components.write_handle.lock().await;
            guard.take()
        };
        if let Some(h) = handle {
            info!("[IoT-CQRS] Waiting for WriteSide worker to flush...");
            match tokio::time::timeout(std::time::Duration::from_secs(5), h).await {
                Ok(Ok(())) => info!("[IoT-CQRS] WriteSide worker exited cleanly"),
                Ok(Err(e)) => warn!("[IoT-CQRS] WriteSide worker panicked: {:?}", e),
                Err(_) => warn!("[IoT-CQRS] WriteSide worker flush timed out (5s)"),
            }
        }
    }
}
