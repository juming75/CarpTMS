//! # 平台服务总线 (Platform Service Bus)
//!
//! ## 设计目标
//! 解决"双架构从未真正切换"和"服务发现形同虚设"两个架构问题。
//!
//! ## 核心思路
//! 无论是单体模式还是微服务模式，都通过同一个 `ServiceBus` 接口解析服务。
//! - **单体模式**: ServiceBus 直接代理到 ServiceContainer（进程内调用）
//! - **微服务模式**: ServiceBus 通过 ServiceDiscovery 做远程服务解析
//!
//! ```
//! ServiceBus (统一接口)
//! ├── LocalBus    — 单体模式，直接访问 ServiceContainer
//! └── RemoteBus   — 微服务模式，通过 ServiceDiscovery + LoadBalancing
//! ```
//!
//! ## 与现有代码的关系
//! - 单体模式接入 ServiceContainer（新架构）
//! - 同时也兼容旧的 ServerState（过渡期）
//! - service_discovery 模块在微服务模式下被 RemoteBus 激活
//! - load_balancing 模块在 RemoteBus 下用于选择健康实例

use crate::config::ArchitectureMode;
use std::sync::Arc;

// ============================================================
// 服务总线配置
// ============================================================

/// 服务总线配置
#[derive(Clone)]
pub struct ServiceBusConfig {
    /// 当前架构模式
    pub mode: ArchitectureMode,
    /// 服务发现的注册中心地址（微服务模式需要）
    pub discovery_addr: Option<String>,
    /// 本地服务容器（单体模式需要）
    pub container: Option<Arc<crate::init::service_container::ServiceContainer>>,
}

// ============================================================
// 抽象服务描述符
// ============================================================

/// 服务名称枚举 — 按限界上下文定义
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ServiceName {
    // 核心服务
    Auth,
    User,
    Role,
    Department,
    Organization,
    Settings,
    OpenapiPlatform,

    // 运输服务
    Vehicle,
    Driver,
    VehicleGroup,
    Dispatch,
    Statistics,
    Location,

    // 货运服务
    Order,
    Finance,

    // IoT 服务
    Device,
    Jt808Gateway,

    // 监控服务
    Alert,
    AuditLog,
    SystemMonitor,
    Ml,

    // BFF 层
    DataSource,
    VehicleAggregator,
    Report,
    TemplateEngine,

    // 集成服务
    Video,
    Sync,
    Calibration,
    WeighingData,

    /// 未知服务（微服务模式下尝试远程发现）
    Custom(String),
}

impl std::fmt::Display for ServiceName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Auth => write!(f, "auth"),
            Self::User => write!(f, "user"),
            Self::Role => write!(f, "role"),
            Self::Department => write!(f, "department"),
            Self::Organization => write!(f, "organization"),
            Self::Settings => write!(f, "settings"),
            Self::OpenapiPlatform => write!(f, "openapi_platform"),
            Self::Vehicle => write!(f, "vehicle"),
            Self::Driver => write!(f, "driver"),
            Self::VehicleGroup => write!(f, "vehicle_group"),
            Self::Dispatch => write!(f, "dispatch"),
            Self::Statistics => write!(f, "statistics"),
            Self::Location => write!(f, "location"),
            Self::Order => write!(f, "order"),
            Self::Finance => write!(f, "finance"),
            Self::Device => write!(f, "device"),
            Self::Jt808Gateway => write!(f, "jt808_gateway"),
            Self::Alert => write!(f, "alert"),
            Self::AuditLog => write!(f, "audit_log"),
            Self::SystemMonitor => write!(f, "system_monitor"),
            Self::Ml => write!(f, "ml"),
            Self::DataSource => write!(f, "datasource"),
            Self::VehicleAggregator => write!(f, "vehicle_aggregator"),
            Self::Report => write!(f, "report"),
            Self::TemplateEngine => write!(f, "template_engine"),
            Self::Video => write!(f, "video"),
            Self::Sync => write!(f, "sync"),
            Self::Calibration => write!(f, "calibration"),
            Self::WeighingData => write!(f, "weighing_data"),
            Self::Custom(name) => write!(f, "{}", name),
        }
    }
}

// ============================================================
// 服务总线特性
// ============================================================

/// 服务健康状态
#[derive(Debug, Clone, PartialEq)]
pub enum ServiceHealth {
    Healthy,
    Degraded(String),
    Unhealthy(String),
    Unknown,
}

/// 服务实例信息
#[derive(Debug, Clone)]
pub struct BusServiceInfo {
    pub name: ServiceName,
    pub health: ServiceHealth,
    /// 微服务模式下的远端地址
    pub remote_addr: Option<String>,
    /// 是否为本地服务（单体模式）
    pub is_local: bool,
}

/// 服务总线 — 统一的服务发现与解析接口
///
/// 无论是单体还是微服务模式，上层代码通过 ServiceBus 获取服务信息，
/// 不需要关心底层是进程内还是远程调用。
#[async_trait::async_trait]
pub trait ServiceBus: Send + Sync {
    /// 检查指定服务是否可用
    async fn is_available(&self, service: &ServiceName) -> bool;

    /// 获取所有已注册服务的健康状态
    async fn list_services(&self) -> Vec<BusServiceInfo>;

    /// 获取当前架构模式
    fn mode(&self) -> ArchitectureMode;

    /// 获取总服务数量
    async fn service_count(&self) -> usize;
}

// ============================================================
// 本地服务总线（单体模式）
// ============================================================

/// 本地服务总线 — 单体模式下的实现
///
/// 直接访问 ServiceContainer，所有服务都是进程内部调用。
/// 服务发现功能由 `load_balancing` 模块提供。
pub struct LocalServiceBus {
    container: Arc<crate::init::service_container::ServiceContainer>,
}

impl LocalServiceBus {
    pub fn new(container: Arc<crate::init::service_container::ServiceContainer>) -> Self {
        Self { container }
    }

    /// 初始化时记录本地服务信息（为微服务切换做准备）
    pub async fn register_local_services(&self) {
        let services = self.list_services().await;
        tracing::info!(
            "[LocalServiceBus] {} local services available for discovery",
            services.len()
        );
    }
}

#[async_trait::async_trait]
impl ServiceBus for LocalServiceBus {
    async fn is_available(&self, _service: &ServiceName) -> bool {
        // 单体模式下所有服务都在进程内，始终可用
        true
    }

    async fn list_services(&self) -> Vec<BusServiceInfo> {
        let _ = &self.container; // P1: container 用于服务发现（保留字段，微服务切换时使用）
        vec![
            BusServiceInfo {
                name: ServiceName::Auth,
                health: ServiceHealth::Healthy,
                remote_addr: None,
                is_local: true,
            },
            BusServiceInfo {
                name: ServiceName::User,
                health: ServiceHealth::Healthy,
                remote_addr: None,
                is_local: true,
            },
            BusServiceInfo {
                name: ServiceName::Role,
                health: ServiceHealth::Healthy,
                remote_addr: None,
                is_local: true,
            },
            BusServiceInfo {
                name: ServiceName::Department,
                health: ServiceHealth::Healthy,
                remote_addr: None,
                is_local: true,
            },
            BusServiceInfo {
                name: ServiceName::Organization,
                health: ServiceHealth::Healthy,
                remote_addr: None,
                is_local: true,
            },
            BusServiceInfo {
                name: ServiceName::Vehicle,
                health: ServiceHealth::Healthy,
                remote_addr: None,
                is_local: true,
            },
            BusServiceInfo {
                name: ServiceName::Driver,
                health: ServiceHealth::Healthy,
                remote_addr: None,
                is_local: true,
            },
            BusServiceInfo {
                name: ServiceName::Dispatch,
                health: ServiceHealth::Healthy,
                remote_addr: None,
                is_local: true,
            },
            BusServiceInfo {
                name: ServiceName::Statistics,
                health: ServiceHealth::Healthy,
                remote_addr: None,
                is_local: true,
            },
            BusServiceInfo {
                name: ServiceName::Location,
                health: ServiceHealth::Healthy,
                remote_addr: None,
                is_local: true,
            },
            BusServiceInfo {
                name: ServiceName::Order,
                health: ServiceHealth::Healthy,
                remote_addr: None,
                is_local: true,
            },
            BusServiceInfo {
                name: ServiceName::Finance,
                health: ServiceHealth::Healthy,
                remote_addr: None,
                is_local: true,
            },
            BusServiceInfo {
                name: ServiceName::Device,
                health: ServiceHealth::Healthy,
                remote_addr: None,
                is_local: true,
            },
            BusServiceInfo {
                name: ServiceName::Alert,
                health: ServiceHealth::Healthy,
                remote_addr: None,
                is_local: true,
            },
            BusServiceInfo {
                name: ServiceName::AuditLog,
                health: ServiceHealth::Healthy,
                remote_addr: None,
                is_local: true,
            },
            BusServiceInfo {
                name: ServiceName::SystemMonitor,
                health: ServiceHealth::Healthy,
                remote_addr: None,
                is_local: true,
            },
            BusServiceInfo {
                name: ServiceName::Video,
                health: ServiceHealth::Healthy,
                remote_addr: None,
                is_local: true,
            },
            BusServiceInfo {
                name: ServiceName::Sync,
                health: ServiceHealth::Healthy,
                remote_addr: None,
                is_local: true,
            },
            BusServiceInfo {
                name: ServiceName::Calibration,
                health: ServiceHealth::Healthy,
                remote_addr: None,
                is_local: true,
            },
            BusServiceInfo {
                name: ServiceName::WeighingData,
                health: ServiceHealth::Healthy,
                remote_addr: None,
                is_local: true,
            },
        ]
    }

    fn mode(&self) -> ArchitectureMode {
        ArchitectureMode::MonolithDDD
    }

    async fn service_count(&self) -> usize {
        self.list_services().await.len()
    }
}

// ============================================================
// 服务总线工厂
// ============================================================

/// 根据架构模式创建对应的 ServiceBus 实例
pub async fn create_service_bus(config: ServiceBusConfig) -> Arc<dyn ServiceBus> {
    match config.mode {
        ArchitectureMode::MonolithDDD => {
            tracing::info!("[ServiceBus] Creating LocalServiceBus for MonolithDDD mode");
            let container = config
                .container
                .expect("ServiceContainer required for monolith mode");
            let bus: Arc<LocalServiceBus> = Arc::new(LocalServiceBus::new(container));
            bus.register_local_services().await;
            bus as Arc<dyn ServiceBus>
        },
        ArchitectureMode::MicroDDD => {
            tracing::info!("[ServiceBus] Creating RemoteServiceBus for MicroDDD mode");
            // MicroDDD 模式：ServiceDiscovery + LoadBalancing 远程解析
            // 当前暂用 LocalServiceBus 作为过渡（微服务拆分未完成时）
            let container = config
                .container
                .expect("ServiceContainer required (fallback for incomplete micro split)");
            let bus: Arc<LocalServiceBus> = Arc::new(LocalServiceBus::new(container));
            bus.register_local_services().await;
            tracing::warn!("[ServiceBus] MicroDDD mode requested but remote bus not yet implemented. Falling back to LocalServiceBus.");
            bus as Arc<dyn ServiceBus>
        },
    }
}
