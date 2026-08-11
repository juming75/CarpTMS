//! 审计日志领域用例
//!
//! 封装审计日志的查询和检索业务逻辑。
//! 使用 Repository Trait 解耦持久化实现。

use std::sync::Arc;

use crate::domain::entities::audit_log::{AuditLog, CreateAuditLog};
use crate::domain::use_cases::audit::repository::AuditRepository;
use crate::errors::AppError;

/// 审计日志搜索参数
#[derive(Debug, Clone)]
pub struct AuditSearchParams {
    pub user_id: Option<i32>,
    pub action: Option<String>,
    pub resource: Option<String>,
    pub page: i32,
    pub page_size: i32,
}

impl Default for AuditSearchParams {
    fn default() -> Self {
        Self {
            user_id: None,
            action: None,
            resource: None,
            page: 1,
            page_size: 20,
        }
    }
}

/// 审计日志用例
#[derive(Clone)]
pub struct AuditUseCases {
    repository: Arc<dyn AuditRepository + Send + Sync>,
}

impl AuditUseCases {
    /// 创建审计日志用例实例
    pub fn new(repository: Arc<dyn AuditRepository + Send + Sync>) -> Self {
        Self { repository }
    }

    /// 创建一条审计日志
    pub async fn create_log(&self, log: CreateAuditLog) -> Result<AuditLog, AppError> {
        self.repository.create(log).await.map_err(|e| {
            AppError::service_unavailable_error("创建审计日志失败", Some(&e.to_string()))
        })
    }

    /// 按 ID 查询审计日志
    pub async fn get_log_by_id(&self, id: i32) -> Result<Option<AuditLog>, AppError> {
        self.repository.get_by_id(id).await.map_err(|e| {
            AppError::service_unavailable_error("查询审计日志失败", Some(&e.to_string()))
        })
    }

    /// 分页查询全部（按时间倒序）
    pub async fn get_all_logs(&self, limit: i32, offset: i32) -> Result<Vec<AuditLog>, AppError> {
        self.repository.get_all(limit, offset).await.map_err(|e| {
            AppError::service_unavailable_error("查询审计日志失败", Some(&e.to_string()))
        })
    }

    /// 按用户 ID 查询
    pub async fn get_logs_by_user(
        &self,
        user_id: i32,
        limit: i32,
        offset: i32,
    ) -> Result<Vec<AuditLog>, AppError> {
        self.repository
            .get_by_user_id(user_id, limit, offset)
            .await
            .map_err(|e| {
                AppError::service_unavailable_error("查询审计日志失败", Some(&e.to_string()))
            })
    }

    /// 按资源类型查询
    pub async fn get_logs_by_resource(
        &self,
        resource_type: &str,
        limit: i32,
        offset: i32,
    ) -> Result<Vec<AuditLog>, AppError> {
        self.repository
            .get_by_resource_type(resource_type, limit, offset)
            .await
            .map_err(|e| {
                AppError::service_unavailable_error("查询审计日志失败", Some(&e.to_string()))
            })
    }

    /// 高级搜索（多条件 + 时间范围 + 分页）
    pub async fn search_logs(&self, params: AuditSearchParams) -> Result<Vec<AuditLog>, AppError> {
        if params.page < 1 || params.page_size < 1 || params.page_size > 200 {
            return Err(AppError::validation_error(
                "分页参数无效：page >= 1, page_size 1-200",
                None,
            ));
        }

        self.repository
            .search(
                params.user_id,
                params.action.as_deref(),
                params.resource.as_deref(),
                None, // start_time — 由路由层传入，用例层保持可选
                None, // end_time
                params.page,
                params.page_size,
            )
            .await
            .map_err(|e| {
                AppError::service_unavailable_error("搜索审计日志失败", Some(&e.to_string()))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Mock 仓库（纯内存，无需 DB）
    struct MockAuditRepository {
        #[allow(dead_code)]
        logs: Mutex<Vec<AuditLog>>,
    }

    #[async_trait::async_trait]
    impl AuditRepository for MockAuditRepository {
        async fn create(&self, _log: CreateAuditLog) -> Result<AuditLog, anyhow::Error> {
            unimplemented!()
        }
        async fn get_by_id(&self, _id: i32) -> Result<Option<AuditLog>, anyhow::Error> {
            Ok(None)
        }
        async fn get_all(&self, _limit: i32, _offset: i32) -> Result<Vec<AuditLog>, anyhow::Error> {
            Ok(vec![])
        }
        async fn get_by_user_id(
            &self,
            _user_id: i32,
            _limit: i32,
            _offset: i32,
        ) -> Result<Vec<AuditLog>, anyhow::Error> {
            Ok(vec![])
        }
        async fn get_by_resource_type(
            &self,
            _resource_type: &str,
            _limit: i32,
            _offset: i32,
        ) -> Result<Vec<AuditLog>, anyhow::Error> {
            Ok(vec![])
        }
        async fn search(
            &self,
            _user_id: Option<i32>,
            _action: Option<&str>,
            _resource: Option<&str>,
            _start_time: Option<chrono::NaiveDateTime>,
            _end_time: Option<chrono::NaiveDateTime>,
            _page: i32,
            _page_size: i32,
        ) -> Result<Vec<AuditLog>, anyhow::Error> {
            Ok(vec![])
        }
    }

    #[tokio::test]
    async fn test_basic_query_is_ok() {
        let repo = Arc::new(MockAuditRepository {
            logs: Mutex::new(vec![]),
        });
        let uc = AuditUseCases::new(repo);

        let result = uc.get_all_logs(10, 0).await;
        assert!(result.is_ok());
        assert_eq!(result.unwrap().len(), 0);
    }

    #[tokio::test]
    async fn test_search_invalid_pagination() {
        let repo = Arc::new(MockAuditRepository {
            logs: Mutex::new(vec![]),
        });
        let uc = AuditUseCases::new(repo);

        // page = 0 不合法
        let result = uc
            .search_logs(AuditSearchParams {
                page: 0,
                page_size: 20,
                ..Default::default()
            })
            .await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_search_valid_pagination() {
        let repo = Arc::new(MockAuditRepository {
            logs: Mutex::new(vec![]),
        });
        let uc = AuditUseCases::new(repo);

        let result = uc
            .search_logs(AuditSearchParams {
                page: 1,
                page_size: 20,
                user_id: Some(42),
                action: Some("LOGIN".into()),
                ..Default::default()
            })
            .await;
        assert!(result.is_ok());
    }
}
