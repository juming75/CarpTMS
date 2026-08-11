//! 监控服务启动器
//! 内存监控 + 资源告警

use std::sync::Arc;
use std::time::Duration;
use tracing::info;

use crate::performance::{
    MemoryLimitService, MemoryManager, MemoryMonitorConfig, ResourceAlertConfig,
    ResourceAlertService,
};

/// 内存监控服务
pub(crate) fn init_memory_monitor() {
    let sys = sysinfo::System::new_all();
    let total_memory = sys.total_memory();
    let memory_limit = total_memory * 80 / 100;
    let memory_manager = Arc::new(MemoryManager::new(memory_limit as usize));
    let config = MemoryMonitorConfig {
        warning_threshold: 80.0,
        critical_threshold: 90.0,
        check_interval: Duration::from_secs(30),
        memory_limit: Some(memory_limit),
        enable_memory_limit: true,
        history_retention: Duration::from_secs(24 * 60 * 60),
        alert_cooldown: Duration::from_secs(5 * 60),
    };
    let service = Arc::new(MemoryLimitService::new(config, Some(memory_manager)));
    service.start();
    info!(
        "Memory monitoring service started (system total: {} GB, limit: {:.1} GB)",
        total_memory as f64 / (1024.0 * 1024.0 * 1024.0),
        memory_limit as f64 / (1024.0 * 1024.0 * 1024.0)
    );
}

/// 资源告警服务
pub(crate) async fn init_resource_alert() {
    let service = Arc::new(ResourceAlertService::new(ResourceAlertConfig::default()));
    service.start().await;
    info!("Resource alert service started");
}
