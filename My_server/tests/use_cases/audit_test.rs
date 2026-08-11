//! 审计日志用例集成测试
//!
//! 使用 Mock Repository 测试 AuditUseCases 的完整 CRUD + 搜索路径。

use async_trait::async_trait;
use carptms::domain::entities::audit_log::{AuditLog, CreateAuditLog};
use carptms::domain::use_cases::audit::repository::AuditRepository;
use carptms::domain::use_cases::audit::service::{AuditSearchParams, AuditUseCases};
use chrono::{NaiveDateTime, Utc};
use std::sync::Arc;

// ── 测试辅助 ──

fn test_create_log(action: &str, resource: &str) -> CreateAuditLog {
    CreateAuditLog {
        user_id: Some(1),
        action_type: action.to_string(),
        resource_type: resource.to_string(),
        resource_id: Some(42),
        old_value: None,
        new_value: Some(serde_json::json!({"status": "active"})),
        ip_address: Some("127.0.0.1".to_string()),
        user_agent: Some("test-agent".to_string()),
    }
}

fn mock_log(id: i32, action: &str, resource: &str) -> AuditLog {
    AuditLog {
        id,
        user_id: Some(1),
        action_type: action.to_string(),
        resource_type: resource.to_string(),
        resource_id: Some(42),
        old_value: None,
        new_value: None,
        ip_address: Some("127.0.0.1".to_string()),
        user_agent: None,
        created_at: Utc::now().naive_utc(),
    }
}

// ── Mock Repository ──

struct MockAuditRepo {
    logs: Vec<AuditLog>,
}

#[async_trait]
impl AuditRepository for MockAuditRepo {
    async fn create(&self, log: CreateAuditLog) -> Result<AuditLog, anyhow::Error> {
        let new_id = self.logs.len() as i32 + 1;
        Ok(AuditLog {
            id: new_id,
            user_id: log.user_id,
            action_type: log.action_type,
            resource_type: log.resource_type,
            resource_id: log.resource_id,
            old_value: log.old_value,
            new_value: log.new_value,
            ip_address: log.ip_address,
            user_agent: log.user_agent,
            created_at: Utc::now().naive_utc(),
        })
    }

    async fn get_by_id(&self, id: i32) -> Result<Option<AuditLog>, anyhow::Error> {
        Ok(self.logs.iter().find(|l| l.id == id).cloned())
    }

    async fn get_all(&self, limit: i32, offset: i32) -> Result<Vec<AuditLog>, anyhow::Error> {
        let start = offset as usize;
        let end = (start + limit as usize).min(self.logs.len());
        if start >= self.logs.len() {
            return Ok(vec![]);
        }
        Ok(self.logs[start..end].to_vec())
    }

    async fn get_by_user_id(
        &self,
        user_id: i32,
        limit: i32,
        offset: i32,
    ) -> Result<Vec<AuditLog>, anyhow::Error> {
        let filtered: Vec<_> = self
            .logs
            .iter()
            .filter(|l| l.user_id == Some(user_id))
            .cloned()
            .collect();
        let start = offset as usize;
        let end = (start + limit as usize).min(filtered.len());
        if start >= filtered.len() {
            return Ok(vec![]);
        }
        Ok(filtered[start..end].to_vec())
    }

    async fn get_by_resource_type(
        &self,
        resource_type: &str,
        limit: i32,
        offset: i32,
    ) -> Result<Vec<AuditLog>, anyhow::Error> {
        let filtered: Vec<_> = self
            .logs
            .iter()
            .filter(|l| l.resource_type == resource_type)
            .cloned()
            .collect();
        let start = offset as usize;
        let end = (start + limit as usize).min(filtered.len());
        if start >= filtered.len() {
            return Ok(vec![]);
        }
        Ok(filtered[start..end].to_vec())
    }

    async fn search(
        &self,
        user_id: Option<i32>,
        action: Option<&str>,
        resource: Option<&str>,
        _start_time: Option<NaiveDateTime>,
        _end_time: Option<NaiveDateTime>,
        _page: i32,
        _page_size: i32,
    ) -> Result<Vec<AuditLog>, anyhow::Error> {
        let filtered: Vec<_> = self
            .logs
            .iter()
            .filter(|l| {
                if let Some(uid) = user_id {
                    if l.user_id != Some(uid) {
                        return false;
                    }
                }
                if let Some(a) = action {
                    if l.action_type != a {
                        return false;
                    }
                }
                if let Some(r) = resource {
                    if l.resource_type != r {
                        return false;
                    }
                }
                true
            })
            .cloned()
            .collect();
        Ok(filtered)
    }
}

// ── 测试用例 ──

#[tokio::test]
async fn test_create_audit_log() {
    let repo = Arc::new(MockAuditRepo { logs: vec![] });
    let uc = AuditUseCases::new(repo);

    let log = test_create_log("CREATE", "vehicle");
    let result = uc.create_log(log).await;
    assert!(result.is_ok());
    let created = result.unwrap();
    assert_eq!(created.id, 1);
    assert_eq!(created.action_type, "CREATE");
    assert_eq!(created.resource_type, "vehicle");
}

#[tokio::test]
async fn test_get_all_logs() {
    let repo = Arc::new(MockAuditRepo {
        logs: vec![
            mock_log(1, "CREATE", "vehicle"),
            mock_log(2, "UPDATE", "order"),
            mock_log(3, "DELETE", "device"),
        ],
    });
    let uc = AuditUseCases::new(repo);

    let all = uc.get_all_logs(10, 0).await.unwrap();
    assert_eq!(all.len(), 3);

    // 分页
    let page = uc.get_all_logs(2, 0).await.unwrap();
    assert_eq!(page.len(), 2);

    let page2 = uc.get_all_logs(2, 2).await.unwrap();
    assert_eq!(page2.len(), 1);
}

#[tokio::test]
async fn test_get_log_by_id() {
    let repo = Arc::new(MockAuditRepo {
        logs: vec![mock_log(1, "LOGIN", "auth")],
    });
    let uc = AuditUseCases::new(repo);

    let found = uc.get_log_by_id(1).await.unwrap();
    assert!(found.is_some());
    assert_eq!(found.unwrap().action_type, "LOGIN");

    let not_found = uc.get_log_by_id(999).await.unwrap();
    assert!(not_found.is_none());
}

#[tokio::test]
async fn test_get_logs_by_user() {
    let mut logs = vec![mock_log(1, "CREATE", "vehicle")];
    logs.push({
        let mut l = mock_log(2, "UPDATE", "order");
        l.user_id = Some(2);
        l
    });
    logs.push(mock_log(3, "DELETE", "device"));

    let repo = Arc::new(MockAuditRepo { logs });
    let uc = AuditUseCases::new(repo);

    let user1_logs = uc.get_logs_by_user(1, 10, 0).await.unwrap();
    assert_eq!(user1_logs.len(), 2); // log 1 and 3 have user_id=1

    let user2_logs = uc.get_logs_by_user(2, 10, 0).await.unwrap();
    assert_eq!(user2_logs.len(), 1);
}

#[tokio::test]
async fn test_get_logs_by_resource() {
    let repo = Arc::new(MockAuditRepo {
        logs: vec![
            mock_log(1, "CREATE", "vehicle"),
            mock_log(2, "UPDATE", "vehicle"),
            mock_log(3, "DELETE", "order"),
        ],
    });
    let uc = AuditUseCases::new(repo);

    let vehicle_logs = uc.get_logs_by_resource("vehicle", 10, 0).await.unwrap();
    assert_eq!(vehicle_logs.len(), 2);

    let order_logs = uc.get_logs_by_resource("order", 10, 0).await.unwrap();
    assert_eq!(order_logs.len(), 1);
}

#[tokio::test]
async fn test_search_logs_with_filters() {
    let repo = Arc::new(MockAuditRepo {
        logs: vec![
            mock_log(1, "CREATE", "vehicle"),
            mock_log(2, "UPDATE", "order"),
            mock_log(3, "CREATE", "order"),
        ],
    });
    let uc = AuditUseCases::new(repo);

    // 按 action 搜索
    let params = AuditSearchParams {
        action: Some("CREATE".to_string()),
        ..Default::default()
    };
    let results = uc.search_logs(params).await.unwrap();
    assert_eq!(results.len(), 2);

    // 按 resource 搜索
    let params = AuditSearchParams {
        resource: Some("order".to_string()),
        ..Default::default()
    };
    let results = uc.search_logs(params).await.unwrap();
    assert_eq!(results.len(), 2);

    // 组合条件
    let params = AuditSearchParams {
        action: Some("CREATE".to_string()),
        resource: Some("order".to_string()),
        ..Default::default()
    };
    let results = uc.search_logs(params).await.unwrap();
    assert_eq!(results.len(), 1);
}

#[tokio::test]
async fn test_search_logs_invalid_pagination() {
    let repo = Arc::new(MockAuditRepo { logs: vec![] });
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

    // page_size = 0 不合法
    let result = uc
        .search_logs(AuditSearchParams {
            page: 1,
            page_size: 0,
            ..Default::default()
        })
        .await;
    assert!(result.is_err());

    // page_size > 200 不合法
    let result = uc
        .search_logs(AuditSearchParams {
            page: 1,
            page_size: 201,
            ..Default::default()
        })
        .await;
    assert!(result.is_err());
}
