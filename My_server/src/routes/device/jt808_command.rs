//! JT808 指令路由
//! 将 JT808 指令 API 集成到路由系统，通过 8988 端口 TCP 连接下发到终端

use actix_web::{web, HttpResponse};
use serde::Deserialize;
use std::sync::atomic::{AtomicU16, Ordering};
use tracing::{info, warn};

use crate::device_connection::DeviceConnectionManager;
use crate::protocols::jt808::{encode_jt808_frame, Jt808CommandBuilder};

/// 全局流水号计数器
static FLOW_NO_COUNTER: AtomicU16 = AtomicU16::new(1);

fn next_flow_no() -> u16 {
    FLOW_NO_COUNTER.fetch_add(1, Ordering::Relaxed)
}

#[derive(Debug, Deserialize)]
pub struct Jt808CommandRequest {
    terminal_no: String,
    command_type: serde_json::Value, // 支持字符串("position_query")或数字(0x8201)
    parameters: Option<serde_json::Value>,
}

/// 将字符串命令类型映射为 JT808 消息 ID
fn map_command_type(val: &serde_json::Value) -> Option<u16> {
    match val {
        serde_json::Value::String(s) => match s.as_str() {
            "position_query" => Some(0x8201),
            "text_message" | "message" => Some(0x8300),
            "param_set" | "set_params" => Some(0x8103),
            "query_params" | "param_query_all" => Some(0x8104),
            "query_params_specific" | "param_query" => Some(0x8106),
            "take_photo" | "photo" => Some(0x8801),
            "video_stream" | "stream" => Some(0x9101),
            "voice_call" | "talk" => Some(0x8900),
            _ => None,
        },
        serde_json::Value::Number(n) => n.as_u64().map(|v| v as u16),
        _ => None,
    }
}

#[derive(Debug, Deserialize)]
pub struct BatchCommandRequest {
    terminal_nos: Vec<String>,
    command_type: u16,
    parameters: Option<serde_json::Value>,
}

/// 配置 JT808 指令路由
pub fn configure_jt808_command_routes(cfg: &mut web::ServiceConfig) {
    cfg.service(
        web::scope("/jt808")
            .route("/command", web::post().to(send_command))
            .route("/command/batch", web::post().to(send_batch_command))
            .route(
                "/command/{terminal_no}/status",
                web::get().to(get_command_status),
            )
            .route(
                "/command/{terminal_no}/history",
                web::get().to(get_command_history),
            ),
    );
}

/// 根据命令类型构建命令体
fn build_command_body(command_type: u16, params: &Option<serde_json::Value>) -> Vec<u8> {
    let flow_no = next_flow_no();

    match command_type {
        0x8201 => {
            // 位置信息查询
            Jt808CommandBuilder::build_query_location(flow_no)
        },
        0x8300 => {
            // 文本信息下发
            let text = params
                .as_ref()
                .and_then(|p| p.get("text"))
                .and_then(|v| v.as_str())
                .unwrap_or("系统消息");
            let flags = params
                .as_ref()
                .and_then(|p| p.get("flags"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as u8;
            Jt808CommandBuilder::build_send_text(flow_no, text, flags)
        },
        0x8103 => {
            // 设置终端参数
            let param_map = params
                .as_ref()
                .and_then(|p| p.as_object())
                .map(|obj| {
                    obj.iter()
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect::<std::collections::HashMap<String, serde_json::Value>>()
                })
                .unwrap_or_default();
            Jt808CommandBuilder::build_set_params(flow_no, &param_map)
        },
        0x8104 => {
            // 查询终端参数（全部）— 空消息体
            Vec::new()
        },
        0x8106 => {
            // 查询指定终端参数 — body: [参数总数n(1)] + [参数ID列表(4*n)]
            let param_ids: Vec<u32> = params
                .as_ref()
                .and_then(|p| p.get("param_ids"))
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| {
                            // 支持数字(0x0075=117)或字符串("0x0075"/"117")
                            v.as_u64().map(|x| x as u32).or_else(|| {
                                v.as_str().and_then(|s| {
                                    let s = s.trim();
                                    if let Some(hex) =
                                        s.strip_prefix("0x").or_else(|| s.strip_prefix("0X"))
                                    {
                                        u32::from_str_radix(hex, 16).ok()
                                    } else {
                                        s.parse::<u32>().ok()
                                    }
                                })
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            let mut body = vec![param_ids.len() as u8];
            for id in &param_ids {
                body.extend_from_slice(&id.to_be_bytes());
            }
            info!(
                "[JT808-CMD] 0x8106 查询指定参数: ids={:?} body_len={}",
                param_ids
                    .iter()
                    .map(|i| format!("0x{:04X}", i))
                    .collect::<Vec<_>>(),
                body.len()
            );
            body
        },
        0x8801 => {
            // 摄像头立即拍摄 (JT/T 808 国标 0x8801，7 字节消息体)
            let mut p = crate::protocols::jt808::TakePhotoParams::default();
            if let Some(obj) = params.as_ref().and_then(|p| p.as_object()) {
                if let Some(v) = obj.get("channel").and_then(|v| v.as_u64()) {
                    p.channel_id = v as u8;
                }
                if let Some(v) = obj.get("save").and_then(|v| v.as_bool()) {
                    p.save = v;
                }
                if let Some(v) = obj.get("resolution").and_then(|v| v.as_u64()) {
                    p.resolution = v as u8;
                }
                if let Some(v) = obj.get("quality").and_then(|v| v.as_u64()) {
                    p.quality = v as u8;
                }
                if let Some(v) = obj.get("lighting").and_then(|v| v.as_bool()) {
                    p.lighting = v;
                }
                if let Some(v) = obj.get("high_contrast").and_then(|v| v.as_bool()) {
                    p.high_contrast = v;
                }
                if let Some(v) = obj.get("brightness").and_then(|v| v.as_u64()) {
                    p.brightness = v as u8;
                }
                if let Some(v) = obj.get("contrast").and_then(|v| v.as_u64()) {
                    p.contrast = v as u8;
                }
                if let Some(v) = obj.get("saturation").and_then(|v| v.as_u64()) {
                    p.saturation = v as u8;
                }
                if let Some(v) = obj.get("chroma").and_then(|v| v.as_u64()) {
                    p.chroma = v as u8;
                }
            }
            Jt808CommandBuilder::build_take_photo(&p)
        },
        _ => {
            // 未知命令类型，构建通用应答体
            let mut body = vec![0u8; 2];
            body[0..2].copy_from_slice(&flow_no.to_be_bytes());
            body
        },
    }
}

/// 发送 JT808 指令到设备（通过 8988 端口 TCP 连接）
fn send_to_device(
    terminal_no: &str,
    command_type: u16,
    body: &[u8],
    cmd_name: &str,
) -> Result<(), String> {
    let flow_no = next_flow_no();
    // [通用版本解析] 使用 DCM 自动检测设备版本，兼容 V2011/V2013/V2019
    let version = DeviceConnectionManager::global().resolve_device_version(terminal_no, None);

    let frame = encode_jt808_frame(terminal_no, flow_no, command_type, body, version)
        .map_err(|e| format!("编码 JT808 帧失败: {:?}", e))?;

    tracing::info!(
        "[JT808-CMD] 发送 {} 指令: device={} msg_id=0x{:04X} frame_len={}",
        cmd_name,
        terminal_no,
        command_type,
        frame.len()
    );

    DeviceConnectionManager::global()
        .send_to(terminal_no, frame)
        .map_err(|e| format!("发送失败: {}", e))?;

    // [IoT-CQRS] 指令已发送事件
    if let Some(bus) = crate::domain::iot::bootstrap::try_event_bus() {
        bus.publish(crate::domain::iot::events::IotDomainEvent::CommandSent {
            phone: terminal_no.to_string(),
            cmd_id: command_type,
            flow_no,
        });
    }

    Ok(())
}

/// 发送JT808指令到单个设备
#[utoipa::path(
    post,
    path = "/api/jt808/command",
    tag = "JT808",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn send_command(
    pool: web::Data<sqlx::PgPool>,
    req: web::Json<Jt808CommandRequest>,
) -> HttpResponse {
    let data = req.into_inner();

    // 解析 command_type：支持字符串("position_query")或数字(0x8201)
    let command_type = match map_command_type(&data.command_type) {
        Some(ct) => ct,
        None => {
            warn!("[JT808] 无效的指令类型: {:?}", data.command_type);
            return HttpResponse::BadRequest().json(serde_json::json!({
                "error": "无效的指令类型",
                "detail": format!("不支持: {:?}，可用: position_query(0x8201), text_message(0x8300), param_set(0x8103), take_photo(0x8801), video_stream(0x9101), voice_call(0x8900)", data.command_type),
            }));
        },
    };

    // 解析 terminal_no：支持 terminal_no 或 license_plate
    let terminal_no = resolve_terminal_no(pool.get_ref(), &data.terminal_no).await;

    info!(
        "[JT808] 发送指令到设备 {} (原始输入={}): type=0x{:04X}",
        terminal_no, data.terminal_no, command_type
    );

    let task_id = format!("jt808_{}", chrono::Utc::now().timestamp_millis());

    // 构建命令体
    let cmd_body = build_command_body(command_type, &data.parameters);

    // 通过 8988 端口下发到终端
    let send_result = send_to_device(&terminal_no, command_type, &cmd_body, "jt808");

    // 记录日志到数据库
    let status = if send_result.is_ok() {
        "sent"
    } else {
        "failed"
    };
    if let Err(e) = sqlx::query(
        r#"INSERT INTO jt808_command_log (task_id, device_id, command_type, parameters, status, created_at)
           VALUES ($1, $2, $3, $4, $5, NOW())"#
    )
    .bind(&task_id)
    .bind(&terminal_no)
    .bind(command_type as i32)
    .bind(&data.parameters)
    .bind(status)
    .execute(pool.get_ref())
    .await
    {
        warn!("JT808 命令日志写入失败: device={}, task={}, error={}", terminal_no, task_id, e);
    }

    match send_result {
        Ok(()) => HttpResponse::Ok().json(serde_json::json!({
            "code": 200,
            "task_id": task_id,
            "terminal_no": terminal_no,
            "command_type": command_type,
            "status": "sent",
            "message": "指令已下发到终端"
        })),
        Err(e) => {
            warn!("[JT808] 指令下发失败: {}", e);
            HttpResponse::Ok().json(serde_json::json!({
                "code": 200,
                "task_id": task_id,
                "terminal_no": terminal_no,
                "command_type": command_type,
                "status": "failed",
                "message": format!("指令下发失败: {}", e)
            }))
        },
    }
}

/// 批量发送JT808指令
#[utoipa::path(
    post,
    path = "/api/jt808/command/batch",
    tag = "JT808",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn send_batch_command(
    pool: web::Data<sqlx::PgPool>,
    req: web::Json<BatchCommandRequest>,
) -> HttpResponse {
    let data = req.into_inner();

    if data.terminal_nos.is_empty() {
        return HttpResponse::BadRequest().json(serde_json::json!({
            "code": 400,
            "message": "请选择至少一个设备"
        }));
    }

    info!(
        "[JT808] 批量发送指令到 {} 个设备: type=0x{:04X}",
        data.terminal_nos.len(),
        data.command_type
    );

    let batch_id = format!("jt808_batch_{}", chrono::Utc::now().timestamp_millis());
    let cmd_body = build_command_body(data.command_type, &data.parameters);
    let mut task_ids = Vec::new();
    let mut success_count = 0;
    let mut fail_count = 0;

    for terminal_no in &data.terminal_nos {
        let task_id = format!(
            "jt808_{}_{}",
            chrono::Utc::now().timestamp_millis(),
            terminal_no
        );

        // 通过 8988 端口下发到终端
        let send_result = send_to_device(terminal_no, data.command_type, &cmd_body, "jt808_batch");

        let status = if send_result.is_ok() {
            success_count += 1;
            "sent"
        } else {
            fail_count += 1;
            "failed"
        };

        if let Err(e) = sqlx::query(
            r#"INSERT INTO jt808_command_log (task_id, device_id, command_type, parameters, status, batch_id, created_at)
               VALUES ($1, $2, $3, $4, $5, $6, NOW())"#
        )
        .bind(&task_id)
        .bind(terminal_no)
        .bind(data.command_type as i32)
        .bind(&data.parameters)
        .bind(status)
        .bind(&batch_id)
        .execute(pool.get_ref())
        .await
        {
            warn!("[JT808] 命令日志写入失败 task_id={} terminal_no={}: {}", task_id, terminal_no, e);
        }

        task_ids.push(task_id);
    }

    HttpResponse::Ok().json(serde_json::json!({
        "code": 200,
        "batch_id": batch_id,
        "device_count": data.terminal_nos.len(),
        "success_count": success_count,
        "fail_count": fail_count,
        "task_ids": task_ids,
        "command_type": data.command_type,
        "status": "completed",
        "message": format!("批量指令已下发: 成功 {} 个, 失败 {} 个", success_count, fail_count)
    }))
}

/// 查询指令执行状态
#[utoipa::path(
    get,
    path = "/api/jt808/command/{terminal_no}/status",
    tag = "JT808",
    params(("terminal_no" = String, Path, description = "终端编号")),
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_command_status(
    path: web::Path<String>,
    pool: web::Data<sqlx::PgPool>,
) -> HttpResponse {
    let terminal_no = path.into_inner();

    match sqlx::query_as::<_, (String, i32, String, chrono::NaiveDateTime)>(
        r#"SELECT task_id, command_type, status, created_at
           FROM jt808_command_log
           WHERE device_id = $1
           ORDER BY created_at DESC
           LIMIT 20"#,
    )
    .bind(&terminal_no)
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
                "terminal_no": terminal_no,
                "commands": commands
            }))
        },
        Err(e) => {
            warn!("[JT808] 查询指令状态失败: {}", e);
            HttpResponse::Ok().json(serde_json::json!({
                "terminal_no": terminal_no,
                "commands": []
            }))
        },
    }
}

/// 查询指令历史
#[utoipa::path(
    get,
    path = "/api/jt808/command/{terminal_no}/history",
    tag = "JT808",
    params(("terminal_no" = String, Path, description = "终端编号")),
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_command_history(
    path: web::Path<String>,
    pool: web::Data<sqlx::PgPool>,
) -> HttpResponse {
    let terminal_no = path.into_inner();

    match sqlx::query_as::<
        _,
        (
            String,
            i32,
            String,
            Option<String>,
            chrono::NaiveDateTime,
            Option<chrono::NaiveDateTime>,
        ),
    >(
        r#"SELECT task_id, command_type, status, response_data, created_at, completed_at
           FROM jt808_command_log
           WHERE device_id = $1
           ORDER BY created_at DESC
           LIMIT 50"#,
    )
    .bind(&terminal_no)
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
                "terminal_no": terminal_no,
                "history": history
            }))
        },
        Err(e) => {
            warn!("[JT808] 查询指令历史失败: {}", e);
            HttpResponse::Ok().json(serde_json::json!({
                "terminal_no": terminal_no,
                "history": []
            }))
        },
    }
}

/// 解析设备标识：支持 terminal_no、license_plate（车牌号）或 vehicle_id
async fn resolve_terminal_no(pool: &sqlx::PgPool, input: &str) -> String {
    // 已经是纯数字 terminal_no
    if input.chars().all(|c| c.is_ascii_digit()) && input.len() > 7 {
        return input.to_string();
    }

    // 尝试作为车牌号查询
    let phone_result: Result<Option<String>, _> = sqlx::query_scalar(
        "SELECT vt.terminal_no FROM vehicle_terminals vt
         JOIN vehicles v ON vt.vehicle_id = v.vehicle_id
         WHERE v.license_plate = $1 AND vt.is_primary = true
         LIMIT 1",
    )
    .bind(input)
    .fetch_optional(pool)
    .await;

    if let Ok(Some(p)) = phone_result {
        return p;
    }

    // 尝试作为 vehicle_id 查询
    if let Ok(vid) = input.parse::<i32>() {
        let phone_vid: Result<Option<String>, _> = sqlx::query_scalar(
            "SELECT vt.terminal_no FROM vehicle_terminals vt WHERE vt.vehicle_id = $1 AND vt.is_primary = true LIMIT 1"
        )
        .bind(vid)
        .fetch_optional(pool)
        .await;

        if let Ok(Some(p)) = phone_vid {
            return p;
        }
    }

    // 都无法解析，返回原始输入（可能 DCM 能处理）
    warn!("[JT808-CMD] 无法解析设备标识: {}, 使用原始值", input);
    input.to_string()
}
