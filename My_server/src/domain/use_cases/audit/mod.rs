//! 审计日志领域用例
//!
//! ## DDD 四层架构
//! Entity (domain/entities/audit_log.rs) → Repository Trait (repository.rs) → UseCases (service.rs)

pub mod repository;
pub mod service;

pub use repository::AuditRepository;
pub use service::{AuditSearchParams, AuditUseCases};
