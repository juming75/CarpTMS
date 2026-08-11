//! 报警事件处理器
//!
//! 监听 AlarmTriggered / RouteDeviated 事件，
//! 执行报警日志记录和统计。
//!
//! WebSocket 实时推送由 `WebSocketPushHandler` 统一负责，
//! AlarmHandler 专注于报警业务逻辑（日志、统计、持久化）。

use tracing::{error, info, warn};

use crate::domain::iot::events::IotDomainEvent;

/// 报警处理器 — 订阅报警事件，处理报警业务逻辑并持久化到 DB
pub struct AlarmHandler {
    pool: sqlx::PgPool,
}

impl AlarmHandler {
    pub fn new(pool: sqlx::PgPool) -> Self {
        Self { pool }
    }

    /// 运行事件消费循环
    pub async fn run(&self, mut events: tokio::sync::broadcast::Receiver<IotDomainEvent>) {
        info!("[AlarmHandler] Started");
        loop {
            match events.recv().await {
                Ok(event) => self.handle_event(event).await,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                    warn!("[AlarmHandler] Lagged {} events", n);
                    continue;
                },
                Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                    info!("[AlarmHandler] Event bus closed, exiting");
                    break;
                },
            }
        }
    }

    async fn handle_event(&self, event: IotDomainEvent) {
        match event {
            IotDomainEvent::AlarmTriggered {
                phone,
                alarm_flag,
                location,
            } => {
                warn!(
                    "[AlarmHandler] Alarm triggered: phone={}, flag=0x{:08X}, lat={}, lng={}",
                    phone, alarm_flag, location.latitude, location.longitude
                );
                // [可靠性] 持久化报警事件到 DB
                if let Err(e) = sqlx::query(
                    "INSERT INTO alarm_logs (phone, event_type, alarm_flag, latitude, longitude) VALUES ($1, $2, $3, $4, $5)"
                )
                    .bind(&phone)
                    .bind("alarm_triggered")
                    .bind(alarm_flag as i64)
                    .bind(location.latitude)
                    .bind(location.longitude)
                    .execute(&self.pool)
                    .await
                {
                    error!("[AlarmHandler] Failed to persist alarm log: {}", e);
                }
            },
            IotDomainEvent::RouteDeviated {
                phone,
                vehicle_id,
                distance_meters,
                threshold_meters,
            } => {
                warn!(
                    "[AlarmHandler] Route deviated: phone={}, vehicle_id={}, distance={:.1}m, threshold={:.1}m",
                    phone, vehicle_id, distance_meters, threshold_meters
                );
                // [可靠性] 持久化路径偏离事件到 DB
                if let Err(e) = sqlx::query(
                    "INSERT INTO alarm_logs (phone, event_type, vehicle_id, distance_meters, threshold_meters) VALUES ($1, $2, $3, $4, $5)"
                )
                    .bind(&phone)
                    .bind("route_deviated")
                    .bind(vehicle_id)
                    .bind(distance_meters)
                    .bind(threshold_meters)
                    .execute(&self.pool)
                    .await
                {
                    error!("[AlarmHandler] Failed to persist route deviation log: {}", e);
                }
            },
            _ => {},
        }
    }
}
