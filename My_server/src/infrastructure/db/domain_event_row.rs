//! Phase 4.1: DomainEvent 数据库行映射
//! 从 domain::ddd 剥离 sqlx::FromRow，在此 infrastructure 层提供 sqlx 兼容的 Row 类型

use crate::domain::ddd::DomainEvent;

/// 数据库行类型（实现 sqlx::FromRow）
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct DomainEventRow {
    pub id: String,
    pub aggregate_type: String,
    pub aggregate_id: String,
    pub event_type: String,
    pub event_data: serde_json::Value,
    pub occurred_at: chrono::DateTime<chrono::Utc>,
    pub version: i32,
}

impl From<DomainEventRow> for DomainEvent {
    fn from(row: DomainEventRow) -> Self {
        Self {
            id: row.id,
            aggregate_type: row.aggregate_type,
            aggregate_id: row.aggregate_id,
            event_type: row.event_type,
            event_data: row.event_data,
            occurred_at: row.occurred_at,
            version: row.version,
        }
    }
}

impl From<DomainEvent> for DomainEventRow {
    fn from(event: DomainEvent) -> Self {
        Self {
            id: event.id,
            aggregate_type: event.aggregate_type,
            aggregate_id: event.aggregate_id,
            event_type: event.event_type,
            event_data: event.event_data,
            occurred_at: event.occurred_at,
            version: event.version,
        }
    }
}
