//! Platform Layer - Core platform services and abstractions
//!
//! This module provides unified platform-level services including:
//! - Configuration management
//! - Caching abstractions
//! - Security services
//! - Protocol management
//! - Event handling
//! - Multi-client coordination
//! - Hierarchical alert system
//! - Driving behavior scoring
//! - Secure transport (HTTPS/WSS)
//! - Alert push notifications
//! - Connection diagnostic
//! - Data sync verification
//! - High availability architecture
//! - Automated testing support
//! - Service Bus (统一服务发现，单体和微服务模式)

pub mod alert_push;
pub mod automated_testing;
pub mod cache;
pub mod config;
pub mod connection_diagnostic;
pub mod data_sync_verification;
pub mod driving_behavior_scorer;
pub mod hierarchical_alert;
pub mod high_availability;
pub mod multi_client;
pub mod protocols;
pub mod protocols_extended;
pub mod secure_transport;
pub mod security;
pub mod service_bus;

pub use alert_push::{
    create_alert_push_manager, AlertChannel, AlertPushConfig, AlertPushManager, PushStats,
};
pub use automated_testing::{
    create_test_manager, create_test_manager_with_config, PerformanceTestResult, TestConfig,
    TestManager, TestResult, TestSuite,
};
pub use cache::{CacheConfig, CacheError, CacheManager, CacheProvider};
pub use config::{ConfigError, ConfigManager, ConfigProvider};
pub use connection_diagnostic::{
    create_connection_diagnostic_manager, create_connection_diagnostic_manager_with_config,
    ConnectionDiagnosticManager, DeviceDiagnosticReport, DiagnosticCheck, DiagnosticConfig,
    DiagnosticStatus,
};
pub use data_sync_verification::{
    create_data_sync_manager, gcj02_to_wgs84, haversine_distance, wgs84_to_gcj02, CoordinateConfig,
    CoordinateSystem, DataSyncManager, GpsPosition, SyncStatus, SyncVerificationResult,
};
pub use driving_behavior_scorer::{
    create_driving_behavior_scorer, DrivingBehaviorScorer, DrivingEvent, DrivingScoreRecord,
    ScoreGrade,
};
pub use hierarchical_alert::{
    create_hierarchical_alert_manager, AlertLevel, AlertRule, AlertType, HierarchicalAlertManager,
};
pub use high_availability::{
    create_cluster_manager, create_cluster_manager_with_config, ClusterConfig, ClusterManager,
    ClusterNode, ClusterStats, LoadBalanceStrategy, NodeRole, NodeStatus,
};
pub use multi_client::{
    create_multi_client_coordinator, ClientType, Enterprise, MultiClientCoordinator, UserInfo,
};
pub use protocols::{ProtocolError, ProtocolManager, ProtocolParser};
pub use protocols_extended::{ExtendedProtocolError, ExtendedProtocolManager};
pub use secure_transport::{
    create_production_secure_config, create_secure_transport_config, HttpsServerConfig,
    SecureTransportConfig, TlsConfig, TlsVersion, WssConfig,
};
pub use security::{SecurityConfig, SecurityError, SecurityManager};

use std::sync::Arc;
use thiserror::Error;

/// Unified platform error type
#[derive(Error, Debug)]
pub enum PlatformError {
    #[error("Cache error: {0}")]
    Cache(#[from] CacheError),

    #[error("Configuration error: {0}")]
    Config(#[from] ConfigError),

    #[error("Security error: {0}")]
    Security(#[from] SecurityError),

    #[error("Protocol error: {0}")]
    Protocol(#[from] ProtocolError),

    #[error("Extended protocol error: {0}")]
    ExtendedProtocol(#[from] ExtendedProtocolError),

    #[error("Platform initialization error: {0}")]
    Initialization(String),
}

/// Platform context that holds all platform services
pub struct PlatformContext {
    pub cache: Arc<CacheManager>,
    pub config: Arc<ConfigManager>,
    pub security: Arc<SecurityManager>,
    pub protocols: Arc<ProtocolManager>,
    pub extended_protocols: Arc<ExtendedProtocolManager>,
}

impl PlatformContext {
    /// Create a new platform context with all services initialized
    pub async fn new() -> Result<Self, PlatformError> {
        // Initialize configuration first
        let config = Arc::new(ConfigManager::new().await?);

        // Initialize other services with configuration
        let cache = Arc::new(CacheManager::new(config.clone()).await?);
        let security = Arc::new(SecurityManager::new(config.clone()).await?);
        let protocols = Arc::new(ProtocolManager::new(config.clone()).await?);
        let extended_protocols = Arc::new(ExtendedProtocolManager::new(config.clone()).await?);

        Ok(Self {
            cache,
            config,
            security,
            protocols,
            extended_protocols,
        })
    }
}
