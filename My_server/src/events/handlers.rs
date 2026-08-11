//! /! 事件处理器实现

use tracing::{info, error, warn};
use async_trait::async_trait;
use super::{EventHandler, EventError};
use super::domain_events::*;

/// 车辆位置缓存处理器
pub struct VehicleLocationCacheHandler;

#[async_trait]
impl EventHandler<VehicleLocationUpdatedEvent> for VehicleLocationCacheHandler {
    async fn handle(&self, event: VehicleLocationUpdatedEvent) -> Result<(), EventError> {
        info!(
            "Updating location cache for vehicle {}: lat={}, lng={}, speed={}",
            event.vehicle_id, event.latitude, event.longitude, event.speed
        );

        let position = super::cqrs::VehiclePositionUpdate {
            vehicle_id: event.vehicle_id,
            latitude: event.latitude,
            longitude: event.longitude,
            speed: event.speed,
            direction: event.direction,
            altitude: event.altitude,
            timestamp: event.timestamp(),
        };

        if let Err(e) = super::cqrs::handle_vehicle_position_update(&position).await {
            error!("Failed to process vehicle position update: {}", e);
            return Err(EventError::Other(format!("Position update failed: {}", e)));
        }

        info!(
            "Location cache updated for vehicle {}",
            event.vehicle_id
        );
        Ok(())
    }

    fn name(&self) -> &str {
        "VehicleLocationCacheHandler"
    }
}

/// 订单状态通知处理器
pub struct OrderStatusNotificationHandler;

#[async_trait]
impl EventHandler<OrderStatusChangedEvent> for OrderStatusNotificationHandler {
    async fn handle(&self, event: OrderStatusChangedEvent) -> Result<(), EventError> {
        info!(
            "Order {} status changed: {} -> {}",
            event.order_id, event.old_status, event.new_status
        );

        match event.new_status.as_str() {
            "dispatched" | "in_transit" => {
                info!("Order {}: sending dispatch notification", event.order_id);
            }
            "delivered" | "completed" => {
                info!("Order {}: sending completion notification", event.order_id);
            }
            "cancelled" => {
                warn!("Order {}: sending cancellation notification", event.order_id);
            }
            _ => {
                info!("Order {}: status transition logged", event.order_id);
            }
        }

        let audit = super::cqrs::OrderStatusChangeRecord {
            order_id: event.order_id,
            old_status: event.old_status,
            new_status: event.new_status,
            timestamp: event.timestamp(),
        };
        super::cqrs::record_order_status_change(&audit).await;

        Ok(())
    }

    fn name(&self) -> &str {
        "OrderStatusNotificationHandler"
    }
}

/// 设备状态监控处理器
pub struct DeviceMonitoringHandler;

#[async_trait]
impl EventHandler<DeviceOnlineEvent> for DeviceMonitoringHandler {
    async fn handle(&self, event: DeviceOnlineEvent) -> Result<(), EventError> {
        info!(
            "Device {} ({}) is online at {}",
            event.terminal_no, event.device_type, event.ip_address
        );

        let health = super::cqrs::DeviceHealthCheck {
            terminal_no: event.terminal_no.clone(),
            device_type: event.device_type.clone(),
            ip_address: event.ip_address.clone(),
            status: "online".to_string(),
            timestamp: event.timestamp(),
        };
        super::cqrs::update_device_health(&health).await;

        info!("Device {} online status processed", event.terminal_no);
        Ok(())
    }

    fn name(&self) -> &str {
        "DeviceMonitoringHandler"
    }
}

#[async_trait]
impl EventHandler<DeviceOfflineEvent> for DeviceMonitoringHandler {
    async fn handle(&self, event: DeviceOfflineEvent) -> Result<(), EventError> {
        info!(
            "Device {} ({}) is offline: {}",
            event.terminal_no, event.device_type, event.reason
        );

        let health = super::cqrs::DeviceHealthCheck {
            terminal_no: event.terminal_no.clone(),
            device_type: event.device_type.clone(),
            ip_address: String::new(),
            status: "offline".to_string(),
            timestamp: event.timestamp(),
        };
        super::cqrs::update_device_health(&health).await;

        let duration_threshold = 300;
        if event.reason.contains("timeout") {
            warn!(
                "Device {} has been offline for over {}s, generating alert",
                event.terminal_no, duration_threshold
            );
            super::cqrs::trigger_device_offline_alert(
                &event.terminal_no,
                &event.device_type,
                &event.reason,
            )
            .await;
        }

        Ok(())
    }

    fn name(&self) -> &str {
        "DeviceMonitoringHandler"
    }
}

/// 警报处理器
pub struct AlertHandler;

#[async_trait]
impl EventHandler<AlertEvent> for AlertHandler {
    async fn handle(&self, event: AlertEvent) -> Result<(), EventError> {
        error!(
            "Alert [{}]: {} - {} ({})",
            event.alert_type, event.severity, event.message, event.entity_id
        );

        let alert_record = super::cqrs::AlertRecord {
            alert_type: event.alert_type.clone(),
            severity: event.severity.clone(),
            message: event.message.clone(),
            entity_type: event.entity_type.clone(),
            entity_id: event.entity_id.clone(),
            timestamp: event.timestamp(),
        };
        super::cqrs::persist_alert_record(&alert_record).await;

        match event.severity.as_str() {
            "critical" => {
                error!("CRITICAL alert triggered for {}: {}", event.entity_id, event.message);
                super::cqrs::escalate_critical_alert(&alert_record).await;
            }
            "warning" => {
                warn!("Warning alert for {}: {}", event.entity_id, event.message);
            }
            "info" => {
                info!("Info alert for {}: {}", event.entity_id, event.message);
            }
            _ => {
                info!("Alert logged for {}: {}", event.entity_id, event.message);
            }
        }

        Ok(())
    }

    fn name(&self) -> &str {
        "AlertHandler"
    }
}

/// 称重数据处理器
pub struct WeighingDataHandler;

#[async_trait]
impl EventHandler<WeighingDataReceivedEvent> for WeighingDataHandler {
    async fn handle(&self, event: WeighingDataReceivedEvent) -> Result<(), EventError> {
        info!(
            "Received weighing data: {} {} (vehicle: {:?})",
            event.weight, event.unit, event.vehicle_id
        );

        if event.weight < 0.0 {
            warn!("Invalid weighing data: negative weight {}", event.weight);
            return Err(EventError::Other("Invalid weighing data: negative weight".into()));
        }

        let record = super::cqrs::WeighingRecord {
            weighing_id: event.weighing_id,
            vehicle_id: event.vehicle_id,
            weight: event.weight,
            unit: event.unit.clone(),
            timestamp: event.timestamp(),
        };
        super::cqrs::process_weighing_record(&record).await;

        if let Some(vehicle_id) = event.vehicle_id {
            info!("Weighing data processed for vehicle {}: {} {}",
                vehicle_id, event.weight, event.unit);
        }

        Ok(())
    }

    fn name(&self) -> &str {
        "WeighingDataHandler"
    }
}

/// 同步完成处理器
pub struct SyncCompletedHandler;

#[async_trait]
impl EventHandler<SyncCompletedEvent> for SyncCompletedHandler {
    async fn handle(&self, event: SyncCompletedEvent) -> Result<(), EventError> {
        info!(
            "Sync completed: {} - {} records in {}ms",
            event.sync_type, event.records_synced, event.duration_ms
        );

        let metrics = super::cqrs::SyncMetrics {
            sync_type: event.sync_type.clone(),
            records_synced: event.records_synced,
            duration_ms: event.duration_ms,
            timestamp: event.timestamp(),
        };
        super::cqrs::record_sync_metrics(&metrics).await;

        if event.duration_ms > 30000 {
            warn!(
                "Slow sync detected for {}: {}ms ({} records)",
                event.sync_type, event.duration_ms, event.records_synced
            );
        }

        if event.records_synced == 0 {
            info!("Sync {} completed with zero records", event.sync_type);
        }

        Ok(())
    }

    fn name(&self) -> &str {
        "SyncCompletedHandler"
    }
}
