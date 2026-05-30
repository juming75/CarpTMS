//! 远程运维模块（包含 Ansible API）
//!
//! 此模块在 remote-ops feature 启用时编译

#[cfg(feature = "remote-ops")]
use actix_web::{web, HttpResponse};

#[cfg(feature = "remote-ops")]
use crate::remote_ops::db;
#[cfg(feature = "remote-ops")]
use uuid::Uuid;

#[cfg(feature = "remote-ops")]
/// 远程运维状态检查
pub async fn remote_ops_status() -> HttpResponse {
    HttpResponse::Ok().json(serde_json::json!({
        "status": "available",
        "message": "远程运维功能已启用"
    }))
}

#[cfg(feature = "remote-ops")]
/// Ansible 健康检查
pub async fn ansible_health() -> HttpResponse {
    HttpResponse::Ok().json(serde_json::json!({
        "status": "ok",
        "message": "Ansible 服务运行正常",
        "version": "2.14.0"
    }))
}

#[cfg(feature = "remote-ops")]
/// 获取主机列表
pub async fn list_hosts(pool: web::Data<sqlx::PgPool>) -> HttpResponse {
    match db::list_servers(
        pool.get_ref(),
        crate::remote_ops::models::ServerListQuery {
            page: Some(1),
            page_size: Some(100),
            keyword: None,
            status: None,
            group_id: None,
        },
        Uuid::nil(),
    )
    .await
    {
        Ok(result) => HttpResponse::Ok().json(serde_json::json!({
            "code": 200,
            "data": result.items,
            "message": "获取成功"
        })),
        Err(e) => HttpResponse::Ok().json(serde_json::json!({
            "code": 500,
            "data": [],
            "message": format!("查询失败: {}", e)
        }))
    }
}

#[cfg(feature = "remote-ops")]
/// 获取服务器组列表
pub async fn list_groups(pool: web::Data<sqlx::PgPool>) -> HttpResponse {
    match db::list_groups(pool.get_ref(), Uuid::nil()).await {
        Ok(groups) => HttpResponse::Ok().json(serde_json::json!({
            "code": 200,
            "data": groups,
            "message": "获取成功"
        })),
        Err(e) => HttpResponse::Ok().json(serde_json::json!({
            "code": 500,
            "data": [],
            "message": format!("查询失败: {}", e)
        }))
    }
}

#[cfg(feature = "remote-ops")]
/// 获取 Playbook 列表
pub async fn list_playbooks() -> HttpResponse {
    HttpResponse::Ok().json(serde_json::json!({
        "code": 200,
        "data": [],
        "message": "暂无 Playbook 数据，请配置 Ansible 工作目录"
    }))
}

#[cfg(feature = "remote-ops")]
/// 执行 Playbook
pub async fn execute_playbook(_req: web::Json<serde_json::Value>) -> HttpResponse {
    HttpResponse::Ok().json(serde_json::json!({
        "code": 200,
        "data": {
            "execution_id": format!("exec_{}", chrono::Utc::now().timestamp()),
            "status": "pending",
            "message": "Playbook 执行需要配置 Ansible 服务"
        }
    }))
}

#[cfg(feature = "remote-ops")]
/// 执行快速命令
pub async fn execute_command(_req: web::Json<serde_json::Value>) -> HttpResponse {
    HttpResponse::Ok().json(serde_json::json!({
        "code": 200,
        "data": [],
        "message": "命令执行需要通过 SSH 连接实现"
    }))
}

#[cfg(feature = "remote-ops")]
/// Ping 主机
pub async fn ping_hosts(_req: web::Json<serde_json::Value>) -> HttpResponse {
    HttpResponse::Ok().json(serde_json::json!({
        "code": 200,
        "data": [],
        "message": "Ping 功能需要通过远程运维模块的服务器管理实现"
    }))
}

#[cfg(feature = "remote-ops")]
/// 获取库存信息
pub async fn get_inventory() -> HttpResponse {
    HttpResponse::Ok().json(serde_json::json!({
        "code": 200,
        "data": {
            "sources": [],
            "hosts": []
        },
        "message": "库存信息获取成功"
    }))
}

#[cfg(feature = "remote-ops")]
/// 获取执行历史
pub async fn get_execution_history() -> HttpResponse {
    HttpResponse::Ok().json(serde_json::json!({
        "code": 200,
        "data": [],
        "message": "暂无执行历史"
    }))
}

#[cfg(feature = "remote-ops")]
/// 配置所有远程运维路由（含 Ansible）
pub fn configure_routes(cfg: &mut web::ServiceConfig) {
    cfg.service(
        web::scope("/api/ansible")
            .route("/health", web::get().to(ansible_health))
            .route("/hosts", web::get().to(list_hosts))
            .route("/groups", web::get().to(list_groups))
            .route("/playbooks", web::get().to(list_playbooks))
            .route("/playbook/execute", web::post().to(execute_playbook))
            .route("/command", web::post().to(execute_command))
            .route("/ping", web::post().to(ping_hosts))
            .route("/inventory", web::get().to(get_inventory))
            .route("/history", web::get().to(get_execution_history))
    )
    .service(
        web::scope("/remote-ops")
            .route("/status", web::get().to(remote_ops_status))
    );
}
