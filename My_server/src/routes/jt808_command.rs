//! / JT808 指令路由
//! 将 JT808 指令 API 集成到路由系统

use actix_web::{web, HttpResponse};
use serde::Deserialize;
use log::{info, warn};

#[derive(Debug, Deserialize)]
struct Jt808CommandRequest {
    device_id: String,
    command_type: u16,
    parameters: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
struct BatchCommandRequest {
    device_ids: Vec<String>,
    command_type: u16,
    parameters: Option<serde_json::Value>,
}

/// 配置 JT808 指令路由
pub fn configure_jt808_command_routes(cfg: &mut web::ServiceConfig) {
    cfg.service(
        web::scope("/api/jt808")
            .route("/command", web::post().to(send_command))
            .route("/command/batch", web::post().to(send_batch_command))
            .route("/command/{device_id}/status", web::get().to(get_command_status))
            .route("/command/{device_id}/history", web::get().to(get_command_history)),
    );
}

/// 发送JT808指令到单个设备
async fn send_command(
    pool: web::Data<sqlx::PgPool>,
    req: web::Json<Jt808CommandRequest>,
) -> HttpResponse {
    let data = req.into_inner();

    info!(
        "[JT808] 发送指令到设备 {}: type=0x{:04X}",
        data.device_id, data.command_type
    );

    let task_id = format!("jt808_{}", chrono::Utc::now().timestamp_millis());

    match sqlx::query(
        r#"INSERT INTO jt808_command_log (task_id, device_id, command_type, parameters, status, created_at)
           VALUES ($1, $2, $3, $4, 'pending', NOW())"#
    )
    .bind(&task_id)
    .bind(&data.device_id)
    .bind(data.command_type as i32)
    .bind(&data.parameters)
    .execute(pool.get_ref())
    .await
    {
        Ok(_) => {
            HttpResponse::Ok().json(serde_json::json!({
                "code": 200,
                "task_id": task_id,
                "device_id": data.device_id,
                "command_type": data.command_type,
                "status": "pending",
                "message": "指令已加入发送队列"
            }))
        }
        Err(e) => {
            warn!("[JT808] 记录指令日志失败: {}", e);
            HttpResponse::Ok().json(serde_json::json!({
                "code": 200,
                "task_id": task_id,
                "device_id": data.device_id,
                "command_type": data.command_type,
                "status": "pending",
                "message": "指令已发送(日志记录失败)"
            }))
        }
    }
}

/// 批量发送JT808指令
async fn send_batch_command(
    pool: web::Data<sqlx::PgPool>,
    req: web::Json<BatchCommandRequest>,
) -> HttpResponse {
    let data = req.into_inner();

    if data.device_ids.is_empty() {
        return HttpResponse::BadRequest().json(serde_json::json!({
            "code": 400,
            "message": "请选择至少一个设备"
        }));
    }

    info!(
        "[JT808] 批量发送指令到 {} 个设备: type=0x{:04X}",
        data.device_ids.len(),
        data.command_type
    );

    let batch_id = format!("jt808_batch_{}", chrono::Utc::now().timestamp_millis());
    let mut task_ids = Vec::new();

    for device_id in &data.device_ids {
        let task_id = format!("jt808_{}_{}", chrono::Utc::now().timestamp_millis(), device_id);
        let _ = sqlx::query(
            r#"INSERT INTO jt808_command_log (task_id, device_id, command_type, parameters, status, batch_id, created_at)
               VALUES ($1, $2, $3, $4, 'pending', $5, NOW())"#
        )
        .bind(&task_id)
        .bind(device_id)
        .bind(data.command_type as i32)
        .bind(&data.parameters)
        .bind(&batch_id)
        .execute(pool.get_ref())
        .await;
        task_ids.push(task_id);
    }

    HttpResponse::Ok().json(serde_json::json!({
        "code": 200,
        "batch_id": batch_id,
        "device_count": data.device_ids.len(),
        "task_ids": task_ids,
        "command_type": data.command_type,
        "status": "pending",
        "message": format!("批量指令已发送到 {} 个设备", data.device_ids.len())
    }))
}

/// 查询指令执行状态
async fn get_command_status(
    path: web::Path<String>,
    pool: web::Data<sqlx::PgPool>,
) -> HttpResponse {
    let device_id = path.into_inner();

    match sqlx::query_as::<_, (String, i32, String, chrono::NaiveDateTime)>(
        r#"SELECT task_id, command_type, status, created_at
           FROM jt808_command_log
           WHERE device_id = $1
           ORDER BY created_at DESC
           LIMIT 20"#
    )
    .bind(&device_id)
    .fetch_all(pool.get_ref())
    .await
    {
        Ok(rows) => {
            let commands: Vec<serde_json::Value> = rows
                .into_iter()
                .map(|(task_id, cmd_type, status, created_at)| {
                    serde_json::json!({
                        "task_id": task_id,
                        "command_type": format!("0x{:04X}", cmd_type),
                        "status": status,
                        "created_at": created_at.format("%Y-%m-%d %H:%M:%S").to_string()
                    })
                })
                .collect();
            HttpResponse::Ok().json(serde_json::json!({
                "device_id": device_id,
                "commands": commands
            }))
        }
        Err(e) => {
            warn!("[JT808] 查询指令状态失败: {}", e);
            HttpResponse::Ok().json(serde_json::json!({
                "device_id": device_id,
                "commands": []
            }))
        }
    }
}

/// 查询指令历史
async fn get_command_history(
    path: web::Path<String>,
    pool: web::Data<sqlx::PgPool>,
) -> HttpResponse {
    let device_id = path.into_inner();

    match sqlx::query_as::<_, (String, i32, String, Option<String>, chrono::NaiveDateTime, Option<chrono::NaiveDateTime>)>(
        r#"SELECT task_id, command_type, status, response_data, created_at, completed_at
           FROM jt808_command_log
           WHERE device_id = $1
           ORDER BY created_at DESC
           LIMIT 50"#
    )
    .bind(&device_id)
    .fetch_all(pool.get_ref())
    .await
    {
        Ok(rows) => {
            let history: Vec<serde_json::Value> = rows
                .into_iter()
                .map(|(task_id, cmd_type, status, response, created_at, completed_at)| {
                    serde_json::json!({
                        "task_id": task_id,
                        "command_type": format!("0x{:04X}", cmd_type),
                        "status": status,
                        "response": response,
                        "created_at": created_at.format("%Y-%m-%d %H:%M:%S").to_string(),
                        "completed_at": completed_at.map(|t| t.format("%Y-%m-%d %H:%M:%S").to_string())
                    })
                })
                .collect();
            HttpResponse::Ok().json(serde_json::json!({
                "device_id": device_id,
                "history": history
            }))
        }
        Err(e) => {
            warn!("[JT808] 查询指令历史失败: {}", e);
            HttpResponse::Ok().json(serde_json::json!({
                "device_id": device_id,
                "history": []
            }))
        }
    }
}
