//! 灾备恢复路由
//! 提供灾备恢复服务的API接口

use crate::disaster_recovery::{
    BackupMetadata, BackupStatus, BackupType, DisasterRecoveryConfig, DisasterRecoveryManager,
};
use actix_web::{web, HttpResponse, Scope};
use serde::{Deserialize, Serialize};

/// 创建备份请求
#[derive(Debug, Deserialize, Serialize)]
pub struct CreateBackupRequest {
    pub backup_type: String,
    pub description: Option<String>,
}

/// 灾备状态响应
#[derive(Debug, Serialize)]
pub struct DisasterRecoveryStatus {
    pub is_initialized: bool,
    pub config: DisasterRecoveryConfig,
    pub backup_count: usize,
}

/// 配置灾备恢复路由
pub fn configure_disaster_recovery_routes() -> Scope {
    web::scope("/api/disaster-recovery")
        .route("/status", web::get().to(get_status))
        .route("/backups", web::get().to(get_backups))
        .route("/backups", web::post().to(create_backup))
        .route("/backups/{backup_id}", web::get().to(get_backup))
        .route("/consistency", web::get().to(check_consistency))
        .route("/failover", web::post().to(trigger_failover))
}

/// 获取灾备恢复状态
#[utoipa::path(
    get,
    path = "/api/v1/api/disaster-recovery/status",
    tag = "Disaster Recovery",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_status(dr_manager: web::Data<DisasterRecoveryManager>) -> HttpResponse {
    let backups = dr_manager.get_backups().await.unwrap_or_default();
    let status = DisasterRecoveryStatus {
        is_initialized: true,
        config: dr_manager.config.clone(),
        backup_count: backups.len(),
    };
    HttpResponse::Ok().json(status)
}

/// 获取备份列表
#[utoipa::path(
    get,
    path = "/api/v1/api/disaster-recovery/backups",
    tag = "Disaster Recovery",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_backups(dr_manager: web::Data<DisasterRecoveryManager>) -> HttpResponse {
    match dr_manager.get_backups().await {
        Ok(backups) => HttpResponse::Ok().json(backups),
        Err(e) => {
            HttpResponse::InternalServerError().json(serde_json::json!({"error": e.to_string()}))
        },
    }
}

/// 创建备份
#[utoipa::path(
    post,
    path = "/api/v1/api/disaster-recovery/backups",
    tag = "Disaster Recovery",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn create_backup(
    dr_manager: web::Data<DisasterRecoveryManager>,
    req: web::Json<CreateBackupRequest>,
) -> HttpResponse {
    let backup_id = format!("manual-{}", chrono::Utc::now().format("%Y%m%d-%H%M%S"));
    match dr_manager
        .backup_manager
        .create_full_backup(&backup_id)
        .await
    {
        Ok(_) => {
            let backup_type = match req.backup_type.as_str() {
                "incremental" => BackupType::Incremental,
                "differential" => BackupType::Differential,
                "snapshot" => BackupType::Snapshot,
                _ => BackupType::Full,
            };
            let backup = BackupMetadata {
                id: backup_id,
                backup_type,
                created_at: chrono::Utc::now(),
                size_bytes: 0,
                checksum: "".to_string(),
                compression_ratio: 0.0,
                encryption_key_id: None,
                parent_backup_id: None,
                database_version: "".to_string(),
                application_version: "".to_string(),
                backup_duration_seconds: 0,
                status: BackupStatus::Completed,
            };
            HttpResponse::Created().json(backup)
        },
        Err(e) => {
            HttpResponse::InternalServerError().json(serde_json::json!({"error": e.to_string()}))
        },
    }
}

/// 获取单个备份
#[utoipa::path(
    get,
    path = "/api/v1/api/disaster-recovery/backups/{backup_id}",
    tag = "Disaster Recovery",
    params(("backup_id" = String, Path, description = "备份ID")),
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_backup(
    dr_manager: web::Data<DisasterRecoveryManager>,
    backup_id: web::Path<String>,
) -> HttpResponse {
    match dr_manager.get_backups().await {
        Ok(backups) => {
            if let Some(backup) = backups.iter().find(|b| b.id == *backup_id) {
                HttpResponse::Ok().json(backup)
            } else {
                HttpResponse::NotFound().json(serde_json::json!({"error": "Backup not found"}))
            }
        },
        Err(e) => {
            HttpResponse::InternalServerError().json(serde_json::json!({"error": e.to_string()}))
        },
    }
}

/// 检查一致性
#[utoipa::path(
    get,
    path = "/api/v1/api/disaster-recovery/consistency",
    tag = "Disaster Recovery",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn check_consistency(dr_manager: web::Data<DisasterRecoveryManager>) -> HttpResponse {
    match dr_manager.check_consistency().await {
        Ok(result) => HttpResponse::Ok().json(result),
        Err(e) => {
            HttpResponse::InternalServerError().json(serde_json::json!({"error": e.to_string()}))
        },
    }
}

/// 触发故障转移
#[utoipa::path(
    post,
    path = "/api/v1/api/disaster-recovery/failover",
    tag = "Disaster Recovery",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn trigger_failover(dr_manager: web::Data<DisasterRecoveryManager>) -> HttpResponse {
    match dr_manager
        .trigger_failover("Manual failover".to_string())
        .await
    {
        Ok(_) => HttpResponse::Ok()
            .json(serde_json::json!({"message": "Failover triggered successfully"})),
        Err(e) => {
            HttpResponse::InternalServerError().json(serde_json::json!({"error": e.to_string()}))
        },
    }
}
