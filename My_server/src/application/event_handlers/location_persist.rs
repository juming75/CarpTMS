//! 位置持久化事件处理器
//!
//! 监听 LocationReceived / BatchLocationReceived 事件，
//! 通过 CQRS 写侧批量写入 DB。

use std::sync::Arc;
use tracing::{debug, error, info, warn};

use crate::domain::iot::events::IotDomainEvent;
use crate::infrastructure::persistence::write_side::{WriteCommand, WriteSide};

/// 位置持久化处理器 — 订阅位置事件，批量写入 DB
pub struct LocationPersistHandler {
    write_side: Arc<WriteSide>,
}

impl LocationPersistHandler {
    pub fn new(write_side: Arc<WriteSide>) -> Self {
        Self { write_side }
    }

    /// 运行事件消费循环
    pub async fn run(&self, mut events: tokio::sync::broadcast::Receiver<IotDomainEvent>) {
        info!("[LocationPersistHandler] Started");
        loop {
            match events.recv().await {
                Ok(event) => self.handle_event(event).await,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                    warn!("[LocationPersistHandler] Lagged {} events", n);
                    continue;
                },
                Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                    info!("[LocationPersistHandler] Event bus closed, exiting");
                    break;
                },
            }
        }
    }

    async fn handle_event(&self, event: IotDomainEvent) {
        let result = match event {
            IotDomainEvent::LocationReceived { phone, location } => {
                self.write_side
                    .send(WriteCommand::PersistLocation { phone, location })
                    .await
            },
            IotDomainEvent::BatchLocationReceived { phone, locations } => {
                self.write_side
                    .send(WriteCommand::PersistBatchLocation { phone, locations })
                    .await
            },
            _ => return,
        };

        if let Err(e) = result {
            error!(
                "[LocationPersistHandler] Failed to enqueue location: {:?}",
                e
            );
        } else {
            debug!("[LocationPersistHandler] Location enqueued to write side");
        }
    }
}
