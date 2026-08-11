use crate::domain::entities::audit_log::{AuditLog, CreateAuditLog};
use crate::domain::use_cases::audit::AuditRepository;
use crate::infrastructure::repositories::audit_log_repository::AuditLogRepository;
use anyhow::Result;
use chrono::Utc;
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, RwLock};

pub struct AuditLogService {
    repository: AuditLogRepository,
    suspicious_patterns: Arc<RwLock<HashSet<String>>>,
    rate_limit_tracker: Arc<RwLock<HashMap<String, RateLimitEntry>>>,
}

#[derive(Debug, Clone)]
struct RateLimitEntry {
    count: u32,
    _first_access: chrono::DateTime<Utc>,
    last_access: chrono::DateTime<Utc>,
}

impl AuditLogService {
    pub fn new(repository: AuditLogRepository) -> Self {
        Self {
            repository,
            suspicious_patterns: Arc::new(RwLock::new(HashSet::new())),
            rate_limit_tracker: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    pub async fn create_log(&self, log: CreateAuditLog) -> Result<AuditLog> {
        self.detect_suspicious_activity(&log);
        self.track_access_rate(&log);
        self.repository.create(log).await
    }

    pub async fn get_log_by_id(&self, id: i32) -> Result<Option<AuditLog>> {
        self.repository.get_by_id(id).await
    }

    pub async fn get_all_logs(&self, limit: i32, offset: i32) -> Result<Vec<AuditLog>> {
        self.repository.get_all(limit, offset).await
    }

    pub async fn get_logs_by_user_id(
        &self,
        user_id: i32,
        limit: i32,
        offset: i32,
    ) -> Result<Vec<AuditLog>> {
        self.repository.get_by_user_id(user_id, limit, offset).await
    }

    pub async fn get_logs_by_resource_type(
        &self,
        resource_type: &str,
        limit: i32,
        offset: i32,
    ) -> Result<Vec<AuditLog>> {
        self.repository
            .get_by_resource_type(resource_type, limit, offset)
            .await
    }

    pub async fn get_security_summary(&self) -> Result<SecuritySummary> {
        let recent_logs = self.repository.get_all(1000, 0).await?;
        let mut summary = SecuritySummary::default();
        let now = Utc::now();

        for log in recent_logs {
            summary.total_events += 1;

            if log.action_type == "LOGIN" {
                summary.login_attempts += 1;
                if log
                    .new_value
                    .as_ref()
                    .is_some_and(|v| v.get("success").is_some_and(|s| s == false))
                {
                    summary.failed_logins += 1;
                }
            }

            if log.action_type == "UPDATE" || log.action_type == "DELETE" {
                summary.modification_events += 1;
            }

            let log_time = log.created_at.and_utc();
            let age = now.signed_duration_since(log_time);
            if age.num_minutes() < 5 {
                summary.recent_events += 1;
            }
        }

        Ok(summary)
    }

    pub async fn detect_anomalies(&self) -> Result<Vec<AnomalyDetection>> {
        let logs = self.repository.get_all(5000, 0).await?;
        let mut anomalies = Vec::new();

        let mut ip_counts: HashMap<String, u32> = HashMap::new();
        let mut user_failures: HashMap<i32, u32> = HashMap::new();

        for log in &logs {
            if let Some(ip) = &log.ip_address {
                *ip_counts.entry(ip.clone()).or_insert(0) += 1;
            }

            if let Some(user_id) = log.user_id {
                if log
                    .new_value
                    .as_ref()
                    .is_some_and(|v| v.get("success").is_some_and(|s| s == false))
                {
                    *user_failures.entry(user_id).or_insert(0) += 1;
                }
            }
        }

        for (ip, count) in ip_counts {
            if count > 100 {
                anomalies.push(AnomalyDetection {
                    anomaly_type: "IP_THROTTLING".to_string(),
                    description: format!("IP {} has made {} requests, potential DDoS", ip, count),
                    severity: "HIGH".to_string(),
                    affected_ip: Some(ip),
                    affected_user_id: None,
                    suggestion: "Consider blocking this IP or implementing rate limiting"
                        .to_string(),
                });
            }
        }

        for (user_id, failures) in user_failures {
            if failures > 5 {
                anomalies.push(AnomalyDetection {
                    anomaly_type: "BRUTE_FORCE".to_string(),
                    description: format!("User {} has {} failed login attempts", user_id, failures),
                    severity: "MEDIUM".to_string(),
                    affected_ip: None,
                    affected_user_id: Some(user_id),
                    suggestion: "Consider locking the account temporarily".to_string(),
                });
            }
        }

        Ok(anomalies)
    }

    fn detect_suspicious_activity(&self, log: &CreateAuditLog) {
        if let Some(ip) = &log.ip_address {
            if ip.starts_with("10.") || ip.starts_with("172.16.") || ip.starts_with("192.168.") {
                return;
            }

            let patterns = ["admin", "root", "test"];
            if let Some(resource_id) = log.resource_id {
                let rid = resource_id.to_string();
                for pattern in patterns {
                    if rid.to_lowercase().contains(pattern) {
                        match self.suspicious_patterns.write() {
                            Ok(mut set) => {
                                set.insert(format!("{}:{}", ip, pattern));
                            },
                            Err(e) => tracing::warn!("suspicious_patterns lock poisoned: {:?}", e),
                        }
                    }
                }
            }
        }
    }

    fn track_access_rate(&self, log: &CreateAuditLog) {
        let key = log
            .ip_address
            .clone()
            .unwrap_or_else(|| "unknown".to_string());
        let now = Utc::now();

        match self.rate_limit_tracker.write() {
            Ok(mut tracker) => {
                let entry = tracker.entry(key).or_insert(RateLimitEntry {
                    count: 0,
                    _first_access: now,
                    last_access: now,
                });
                entry.count += 1;
                entry.last_access = now;
            },
            Err(e) => {
                tracing::warn!("rate_limit_tracker lock poisoned: {:?}", e);
            },
        }
    }

    pub async fn log_settings_change(
        &self,
        user_id: Option<i32>,
        setting_type: &str,
        old_value: Option<serde_json::Value>,
        new_value: Option<serde_json::Value>,
        ip_address: Option<String>,
        user_agent: Option<String>,
    ) -> Result<AuditLog> {
        let log = CreateAuditLog {
            user_id,
            action_type: "UPDATE".to_string(),
            resource_type: format!("SETTING_{}", setting_type.to_uppercase()),
            resource_id: None,
            old_value,
            new_value,
            ip_address,
            user_agent,
        };

        self.create_log(log).await
    }

    pub async fn log_login(
        &self,
        user_id: Option<i32>,
        _username: Option<String>,
        success: bool,
        ip_address: Option<String>,
        user_agent: Option<String>,
    ) -> Result<AuditLog> {
        let log = CreateAuditLog {
            user_id,
            action_type: "LOGIN".to_string(),
            resource_type: "USER".to_string(),
            resource_id: None,
            old_value: None,
            new_value: Some(json!({ "success": success })),
            ip_address,
            user_agent,
        };

        self.create_log(log).await
    }

    pub async fn log_data_access(
        &self,
        user_id: Option<i32>,
        resource_type: &str,
        resource_id: Option<i32>,
        ip_address: Option<String>,
        user_agent: Option<String>,
    ) -> Result<AuditLog> {
        let log = CreateAuditLog {
            user_id,
            action_type: "ACCESS".to_string(),
            resource_type: resource_type.to_string(),
            resource_id,
            old_value: None,
            new_value: None,
            ip_address,
            user_agent,
        };

        self.create_log(log).await
    }

    pub async fn log_permission_change(
        &self,
        user_id: Option<i32>,
        target_user_id: i32,
        permission: &str,
        old_value: Option<bool>,
        new_value: Option<bool>,
        ip_address: Option<String>,
        user_agent: Option<String>,
    ) -> Result<AuditLog> {
        let log = CreateAuditLog {
            user_id,
            action_type: "PERMISSION_CHANGE".to_string(),
            resource_type: "PERMISSION".to_string(),
            resource_id: Some(target_user_id),
            old_value: old_value.map(|v| json!({ "permission": permission, "value": v })),
            new_value: new_value.map(|v| json!({ "permission": permission, "value": v })),
            ip_address,
            user_agent,
        };

        self.create_log(log).await
    }

    pub async fn log_data_export(
        &self,
        user_id: Option<i32>,
        export_type: &str,
        record_count: u32,
        ip_address: Option<String>,
        user_agent: Option<String>,
    ) -> Result<AuditLog> {
        let log = CreateAuditLog {
            user_id,
            action_type: "EXPORT".to_string(),
            resource_type: format!("EXPORT_{}", export_type.to_uppercase()),
            resource_id: None,
            old_value: None,
            new_value: Some(json!({ "record_count": record_count })),
            ip_address,
            user_agent,
        };

        self.create_log(log).await
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
pub struct SecuritySummary {
    pub total_events: u64,
    pub login_attempts: u64,
    pub failed_logins: u64,
    pub modification_events: u64,
    pub recent_events: u64,
    pub suspicious_activities: u64,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AnomalyDetection {
    pub anomaly_type: String,
    pub description: String,
    pub severity: String,
    pub affected_ip: Option<String>,
    pub affected_user_id: Option<i32>,
    pub suggestion: String,
}
