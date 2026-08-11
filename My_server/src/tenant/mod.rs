//! 多租户数据隔离模块
//!
//! 提供租户上下文提取、数据隔离策略、租户感知查询构建器。
//!
//! ## 隔离模式
//!
//! - **SharedSchema** (默认): 共享数据库 + `tenant_id` 列过滤
//! - **SchemaPerTenant**: 每个租户独立 schema
//! - **DatabasePerTenant**: 每个租户独立数据库

pub mod context;
pub mod middleware;
pub mod query;
pub mod resolver;

pub use context::{TenantContext, TenantId};
pub use query::TenantScopedQuery;
pub use resolver::{TenantResolveStrategy, TenantResolver};
