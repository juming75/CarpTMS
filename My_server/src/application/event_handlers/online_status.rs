//! 在线状态事件处理器
//!
//! 监听 TerminalConnected / TerminalDisconnected 事件，
//! 通过 CQRS 写侧更新 vehicles 表的 online_status。

use std::sync::Arc;
use tracing::{error, info, warn};

use crate::domain::iot::events::IotDomainEvent;
use crate::domain::iot::models::OnlineStatus;
use crate::infrastructure::persistence::write_side::{WriteCommand, WriteSide};

/// 在线状态处理器 — 订阅连接/断开事件，更新 DB 在线状态
pub struct OnlineStatusHandler {
    write_side: Arc<WriteSide>,
}

impl OnlineStatusHandler {
    pub fn new(write_side: Arc<WriteSide>) -> Self {
        Self { write_side }
    }

    /// 运行事件消费循环 — 作为独立 tokio 任务启动
    pub async fn run(&self, mut events: tokio::sync::broadcast::Receiver<IotDomainEvent>) {
        info!("[OnlineStatusHandler] Started");
        loop {
            match events.recv().await {
                Ok(event) => self.handle_event(event).await,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                    warn!("[OnlineStatusHandler] Lagged {} events", n);
                    continue;
                },
                Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                    info!("[OnlineStatusHandler] Event bus closed, exiting");
                    break;
                },
            }
        }
    }

    async fn handle_event(&self, event: IotDomainEvent) {
        let result = match &event {
            IotDomainEvent::TerminalConnected { phone, .. } => {
                self.write_side
                    .send(WriteCommand::UpdateOnlineStatus {
                        phone: phone.clone(),
                        status: OnlineStatus::Online,
                    })
                    .await
            },
            IotDomainEvent::TerminalDisconnected { phone, .. } => {
                self.write_side
                    .send(WriteCommand::UpdateOnlineStatus {
                        phone: phone.clone(),
                        status: OnlineStatus::Offline,
                    })
                    .await
            },
            IotDomainEvent::TerminalAuthenticated { phone, .. } => {
                self.write_side
                    .send(WriteCommand::RegisterDevice {
                        phone: phone.clone(),
                    })
                    .await
            },
            // [P0修复] GPS 位置数据到达 → 标记车辆在线（双保险，防止 TerminalConnected 丢失导致离线）
            IotDomainEvent::LocationReceived { phone, .. } => {
                self.write_side
                    .send(WriteCommand::UpdateOnlineStatus {
                        phone: phone.clone(),
                        status: OnlineStatus::Online,
                    })
                    .await
            },
            IotDomainEvent::BatchLocationReceived { phone, .. } => {
                self.write_side
                    .send(WriteCommand::UpdateOnlineStatus {
                        phone: phone.clone(),
                        status: OnlineStatus::Online,
                    })
                    .await
            },
            _ => return,
        };

        if let Err(e) = result {
            error!(
                "[OnlineStatusHandler] Failed to send write command: {:?}",
                e
            );
        }
    }
}
