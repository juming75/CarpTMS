//! Phase 4.2: 统一 DI 容器 — AppContainer
//!
//! AppContainer 聚合所有基础设施和服务依赖，作为 actix-web 的 AppData 注入，
//! 替代全局 OnceLock / Lazy 静态变量。路由 handler 通过 extractor 获取所需服务。
//!
//! ## 使用方式
//! ```ignore
//! // 路由 handler 中提取容器
//! async fn my_handler(container: web::Data<AppContainer>) -> impl Responder {
//!     let pool = &container.service.infra.pool;
//!     let auth = &container.service.core.auth;
//!     // ... 使用服务
//! }
//! ```

use std::sync::Arc;

use crate::background::BackgroundTaskManager;
#[cfg(feature = "simulated")]
use crate::deployment::BlueGreenDeploymentManager;
use crate::edge::EdgeComputingService;
use crate::errors::CircuitBreaker;
use crate::infrastructure::monitoring::MonitoringManager;
use crate::init::service_container::ServiceContainer;
use crate::sensors::SensorDataAggregator;
use ::redis::Client as RedisClient;

/// 统一 DI 容器：聚合所有依赖
#[derive(Clone)]
pub struct AppContainer {
    /// 服务容器（8 个分组 + 3 个 infra 依赖）
    pub service: Arc<ServiceContainer>,
    /// Redis 客户端
    pub redis: Arc<RedisClient>,
    /// 熔断器
    pub circuit_breaker: Arc<CircuitBreaker>,
    /// 监控管理器
    pub monitoring: Arc<MonitoringManager>,
    /// 边缘计算
    pub edge: Arc<EdgeComputingService>,
    /// 蓝绿部署管理器 (模拟实现，需 `simulated` feature)
    #[cfg(feature = "simulated")]
    pub deployment: Arc<BlueGreenDeploymentManager>,
    /// 传感器聚合器
    pub sensor: Arc<SensorDataAggregator>,
    /// 后台任务管理器
    pub background: Arc<BackgroundTaskManager>,
}

impl AppContainer {
    /// Phase 4.2: 从 init 流程构建 AppContainer
    pub fn new(
        service: Arc<ServiceContainer>,
        redis: Arc<RedisClient>,
        circuit_breaker: Arc<CircuitBreaker>,
        monitoring: Arc<MonitoringManager>,
        edge: Arc<EdgeComputingService>,
        #[cfg(feature = "simulated")] deployment: Arc<BlueGreenDeploymentManager>,
        sensor: Arc<SensorDataAggregator>,
        background: Arc<BackgroundTaskManager>,
    ) -> Self {
        Self {
            service,
            redis,
            circuit_breaker,
            monitoring,
            edge,
            #[cfg(feature = "simulated")]
            deployment,
            sensor,
            background,
        }
    }

    /// 便捷：获取 WebSocket 管理器
    pub fn ws_manager(&self) -> &Arc<crate::gateway::websocket_manager::WebSocketManager> {
        &self.service.infra.ws_manager
    }

    /// 便捷：获取取消令牌
    pub fn cancel_token(&self) -> &tokio_util::sync::CancellationToken {
        &self.service.infra.cancel_token
    }
}
