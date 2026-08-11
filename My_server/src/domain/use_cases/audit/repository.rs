//! 审计日志仓库接口 (Domain Layer)

use crate::domain::entities::audit_log::{AuditLog, CreateAuditLog};

/// 审计日志仓库接口 — 定义审计数据的持久化契约
#[async_trait::async_trait]
pub trait AuditRepository: Send + Sync {
    /// 创建审计日志
    async fn create(&self, log: CreateAuditLog) -> Result<AuditLog, anyhow::Error>;

    /// 按 ID 查询
    async fn get_by_id(&self, id: i32) -> Result<Option<AuditLog>, anyhow::Error>;

    /// 分页查询全部（按时间倒序）
    async fn get_all(&self, limit: i32, offset: i32) -> Result<Vec<AuditLog>, anyhow::Error>;

    /// 按用户 ID 查询
    async fn get_by_user_id(
        &self,
        user_id: i32,
        limit: i32,
        offset: i32,
    ) -> Result<Vec<AuditLog>, anyhow::Error>;

    /// 按资源类型查询
    async fn get_by_resource_type(
        &self,
        resource_type: &str,
        limit: i32,
        offset: i32,
    ) -> Result<Vec<AuditLog>, anyhow::Error>;

    /// 高级搜索（支持多条件 + 分页）
    async fn search(
        &self,
        user_id: Option<i32>,
        action: Option<&str>,
        resource: Option<&str>,
        start_time: Option<chrono::NaiveDateTime>,
        end_time: Option<chrono::NaiveDateTime>,
        page: i32,
        page_size: i32,
    ) -> Result<Vec<AuditLog>, anyhow::Error>;
}
