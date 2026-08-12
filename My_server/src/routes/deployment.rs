//! Blue-Green Deployment API Routes
//!
//! 蓝绿部署 API 路由

use actix_multipart::Multipart;
use actix_web::{web, HttpResponse};
use base64::Engine;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use std::time::Duration;
use tracing::info;
use utoipa::ToSchema;

use crate::errors::{success_response_with_message, AppError, AppResult};
use crate::middleware::request_header::multipart_header_middleware;

/// 部署状态响应
#[derive(Debug, Serialize, ToSchema)]
pub struct DeploymentStatusResponse {
    pub current_environment: String,
    pub blue_status: EnvironmentStatus,
    pub green_status: EnvironmentStatus,
    pub canary_enabled: bool,
    pub canary_percentage: f32,
}

/// 环境状态
#[derive(Debug, Serialize, ToSchema)]
pub struct EnvironmentStatus {
    pub endpoint: String,
    pub status: String,
    pub health: String,
    pub traffic_percentage: f32,
    pub version: String,
}

/// 切换流量请求
#[derive(Debug, Deserialize, ToSchema)]
pub struct SwitchTrafficRequest {
    /// 目标环境: blue 或 green
    pub target_environment: String,
    /// 是否启用金丝雀发布
    #[serde(default)]
    pub canary: bool,
    /// 金丝雀流量百分比 (0-100)
    #[serde(default = "default_canary_percentage")]
    pub canary_percentage: f32,
}

fn default_canary_percentage() -> f32 {
    10.0
}

/// 回滚请求
#[derive(Debug, Deserialize, ToSchema)]
pub struct RollbackRequest {
    pub reason: Option<String>,
}

/// 健康检查响应（契约名 DeploymentHealthCheck，避免与 docs::HealthCheckResponse 重名）
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = DeploymentHealthCheck)]
pub struct HealthCheckResponse {
    pub environment: String,
    pub healthy: bool,
    pub response_time_ms: u64,
    pub status_code: u16,
    pub checked_at: String,
}

/// 获取部署状态
#[utoipa::path(
    get,
    path = "/api/deployment/status",
    responses(
        (status = 200, description = "部署状态获取成功", body = ApiResponse<DeploymentStatusResponse>)
    ),
    tag = "Deployment"
)]
pub async fn get_deployment_status() -> AppResult<HttpResponse> {
    // 从环境变量读取配置
    let blue_endpoint = std::env::var("DEPLOYMENT_BLUE_ENDPOINT")
        .unwrap_or_else(|_| "http://localhost:8082".to_string());
    let green_endpoint = std::env::var("DEPLOYMENT_GREEN_ENDPOINT")
        .unwrap_or_else(|_| "http://localhost:8083".to_string());
    let current_env =
        std::env::var("DEPLOYMENT_CURRENT_ENVIRONMENT").unwrap_or_else(|_| "blue".to_string());

    let response = DeploymentStatusResponse {
        current_environment: current_env.clone(),
        blue_status: EnvironmentStatus {
            endpoint: blue_endpoint,
            status: if current_env == "blue" {
                "live".to_string()
            } else {
                "standby".to_string()
            },
            health: "healthy".to_string(),
            traffic_percentage: if current_env == "blue" { 100.0 } else { 0.0 },
            version: env!("CARGO_PKG_VERSION").to_string(),
        },
        green_status: EnvironmentStatus {
            endpoint: green_endpoint,
            status: if current_env == "green" {
                "live".to_string()
            } else {
                "standby".to_string()
            },
            health: "healthy".to_string(),
            traffic_percentage: if current_env == "green" { 100.0 } else { 0.0 },
            version: env!("CARGO_PKG_VERSION").to_string(),
        },
        canary_enabled: false,
        canary_percentage: 0.0,
    };

    Ok(success_response_with_message("部署状态获取成功", response))
}

/// 执行健康检查
#[utoipa::path(
    get,
    path = "/api/deployment/health/{environment}",
    responses(
        (status = 200, description = "健康检查完成", body = ApiResponse<HealthCheckResponse>)
    ),
    tag = "Deployment"
)]
pub async fn health_check(path: web::Path<String>) -> AppResult<HttpResponse> {
    let environment = path.into_inner();

    let endpoint = if environment == "blue" {
        std::env::var("DEPLOYMENT_BLUE_ENDPOINT")
            .unwrap_or_else(|_| "http://localhost:8082".to_string())
    } else {
        std::env::var("DEPLOYMENT_GREEN_ENDPOINT")
            .unwrap_or_else(|_| "http://localhost:8083".to_string())
    };

    // 执行健康检查
    let start = std::time::Instant::now();
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|e| AppError::internal_error(&format!("创建 HTTP 客户端失败: {}", e), None))?;

    let health_url = format!("{}/api/health", endpoint);

    let response = client.get(&health_url).send().await;

    let response_time_ms = start.elapsed().as_millis() as u64;

    let health_response = match response {
        Ok(resp) => HealthCheckResponse {
            environment: environment.clone(),
            healthy: resp.status().is_success(),
            response_time_ms,
            status_code: resp.status().as_u16(),
            checked_at: chrono::Utc::now().to_rfc3339(),
        },
        Err(_e) => HealthCheckResponse {
            environment: environment.clone(),
            healthy: false,
            response_time_ms,
            status_code: 0,
            checked_at: chrono::Utc::now().to_rfc3339(),
        },
    };

    Ok(success_response_with_message(
        "健康检查完成",
        health_response,
    ))
}

/// 切换流量
#[utoipa::path(
    post,
    path = "/api/deployment/switch",
    request_body = SwitchTrafficRequest,
    responses(
        (status = 200, description = "流量切换成功")
    ),
    tag = "Deployment"
)]
pub async fn switch_traffic(req: web::Json<SwitchTrafficRequest>) -> AppResult<HttpResponse> {
    let target = req.target_environment.to_lowercase();

    if target != "blue" && target != "green" {
        return Err(AppError::validation_error(
            "target_environment 必须是 'blue' 或 'green'",
            None,
        ));
    }

    // 获取目标环境端点
    let target_endpoint = if target == "blue" {
        std::env::var("DEPLOYMENT_BLUE_ENDPOINT")
            .unwrap_or_else(|_| "http://localhost:8082".to_string())
    } else {
        std::env::var("DEPLOYMENT_GREEN_ENDPOINT")
            .unwrap_or_else(|_| "http://localhost:8083".to_string())
    };

    // 执行健康检查
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|e| AppError::internal_error(&format!("创建 HTTP 客户端失败: {}", e), None))?;

    let health_url = format!("{}/api/health", target_endpoint);
    let health_response = client
        .get(&health_url)
        .send()
        .await
        .map_err(|e| AppError::internal_error(&format!("健康检查失败: {}", e), None))?;

    if !health_response.status().is_success() {
        return Err(AppError::internal_error(
            &format!("目标环境 {} 健康检查失败，无法切换流量", target),
            None,
        ));
    }

    // 更新环境变量（在实际生产中，这应该更新负载均衡器配置）
    std::env::set_var("DEPLOYMENT_CURRENT_ENVIRONMENT", &target);

    Ok(success_response_with_message(
        "流量切换成功",
        serde_json::json!({
            "previous_environment": if target == "blue" { "green" } else { "blue" },
            "current_environment": target,
            "switched_at": chrono::Utc::now().to_rfc3339(),
            "canary_enabled": req.canary,
            "canary_percentage": if req.canary { req.canary_percentage } else { 0.0 },
        }),
    ))
}

/// 执行回滚
#[utoipa::path(
    post,
    path = "/api/deployment/rollback",
    request_body = RollbackRequest,
    responses(
        (status = 200, description = "回滚成功")
    ),
    tag = "Deployment"
)]
pub async fn rollback(req: web::Json<RollbackRequest>) -> AppResult<HttpResponse> {
    let current =
        std::env::var("DEPLOYMENT_CURRENT_ENVIRONMENT").unwrap_or_else(|_| "blue".to_string());

    let target = if current == "blue" { "green" } else { "blue" };

    // 获取目标环境端点
    let target_endpoint = if target == "blue" {
        std::env::var("DEPLOYMENT_BLUE_ENDPOINT")
            .unwrap_or_else(|_| "http://localhost:8082".to_string())
    } else {
        std::env::var("DEPLOYMENT_GREEN_ENDPOINT")
            .unwrap_or_else(|_| "http://localhost:8083".to_string())
    };

    // 执行健康检查
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|e| AppError::internal_error(&format!("创建 HTTP 客户端失败: {}", e), None))?;

    let health_url = format!("{}/api/health", target_endpoint);
    let health_response = client
        .get(&health_url)
        .send()
        .await
        .map_err(|e| AppError::internal_error(&format!("健康检查失败: {}", e), None))?;

    if !health_response.status().is_success() {
        return Err(AppError::internal_error(
            &format!("回滚目标环境 {} 健康检查失败", target),
            None,
        ));
    }

    // 更新环境变量
    std::env::set_var("DEPLOYMENT_CURRENT_ENVIRONMENT", target);

    Ok(success_response_with_message(
        "回滚成功",
        serde_json::json!({
            "rolled_back_from": current,
            "rolled_back_to": target,
            "rolled_back_at": chrono::Utc::now().to_rfc3339(),
            "reason": req.reason,
        }),
    ))
}

/// 上传服务文件
#[utoipa::path(
    post,
    path = "/api/deployment/upload",
    responses(
        (status = 200, description = "文件上传成功")
    ),
    tag = "Deployment"
)]
pub async fn upload_server_file(mut payload: Multipart) -> AppResult<HttpResponse> {
    let mut file_path: Option<String> = None;
    let mut file_size: u64 = 0;

    while let Some(item) = payload.next().await {
        let mut field =
            item.map_err(|e| AppError::internal_error(&format!("读取上传文件失败: {}", e), None))?;
        let content_disposition = field.content_disposition();
        let filename = content_disposition
            .and_then(|cd| cd.get_filename())
            .map(|f| f.to_string());

        if let Some(_name) = filename {
            let dest_path = "C:\\carptms\\carptms_server_new.exe".to_string();
            let dest = Path::new(&dest_path);

            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)
                    .map_err(|e| AppError::internal_error(&format!("创建目录失败: {}", e), None))?;
            }

            let mut file = fs::File::create(&dest_path)
                .map_err(|e| AppError::internal_error(&format!("创建文件失败: {}", e), None))?;

            while let Some(chunk) = field.next().await {
                let data = chunk.map_err(|e| {
                    AppError::internal_error(&format!("读取文件块失败: {}", e), None)
                })?;
                file_size += data.len() as u64;
                use std::io::Write;
                file.write_all(&data)
                    .map_err(|e| AppError::internal_error(&format!("写入文件失败: {}", e), None))?;
            }

            file_path = Some(dest_path);
        }
    }

    if let Some(path) = file_path {
        Ok(success_response_with_message(
            "文件上传成功",
            serde_json::json!({
                "path": path,
                "size": file_size,
                "uploaded_at": chrono::Utc::now().to_rfc3339(),
            }),
        ))
    } else {
        Err(AppError::internal_error("未找到上传的文件", None))
    }
}

/// 部署根目录（与实际部署路径一致）
const DEPLOY_DIR: &str = "D:\\CarpTMS\\My_server";

/// 替换服务文件并重启
#[utoipa::path(
    post,
    path = "/api/deployment/restart",
    responses(
        (status = 200, description = "重启成功")
    ),
    tag = "Deployment"
)]
pub async fn restart_server() -> AppResult<HttpResponse> {
    let old_path = format!("{}\\carptms_server.exe", DEPLOY_DIR);
    let new_path = format!("{}\\carptms_server_new.exe", DEPLOY_DIR);
    let backup_path = format!("{}\\carptms_server_backup.exe", DEPLOY_DIR);

    if !Path::new(&new_path).exists() {
        return Err(AppError::internal_error("未找到新上传的文件", None));
    }

    // 1. 杀死旧进程
    info!("[DEPLOYMENT] Killing old carptms_server process...");
    let _ = std::process::Command::new("taskkill")
        .args(["/F", "/IM", "carptms_server.exe"])
        .output();

    // 等待进程退出
    tokio::time::sleep(Duration::from_secs(2)).await;

    // 2. 备份旧文件
    if Path::new(&old_path).exists() {
        fs::rename(&old_path, &backup_path)
            .map_err(|e| AppError::internal_error(&format!("备份旧文件失败: {}", e), None))?;
    }

    // 3. 替换新文件
    fs::rename(&new_path, &old_path)
        .map_err(|e| AppError::internal_error(&format!("替换文件失败: {}", e), None))?;

    // 4. 启动新进程
    info!("[DEPLOYMENT] Starting new carptms_server process...");
    let cmd_str = format!("start /B {} --release", old_path);
    let _ = std::process::Command::new("cmd")
        .args(["/C", &cmd_str])
        .spawn();

    Ok(success_response_with_message(
        "服务重启成功",
        serde_json::json!({
            "status": "success",
            "message": "服务已重启，请等待几秒后访问",
        }),
    ))
}

/// 分块上传请求
#[derive(Debug, Deserialize, ToSchema)]
pub struct ChunkUploadRequest {
    pub filename: String,
    pub chunk_index: u32,
    pub total_chunks: u32,
    pub chunk_data_base64: String,
}

/// 分块上传
#[utoipa::path(
    post,
    path = "/api/deployment/upload-chunk",
    request_body = ChunkUploadRequest,
    responses(
        (status = 200, description = "分块上传成功")
    ),
    tag = "Deployment"
)]
pub async fn upload_chunk(data: web::Json<ChunkUploadRequest>) -> AppResult<HttpResponse> {
    let upload_dir = format!("{}\\upload_temp", DEPLOY_DIR);
    fs::create_dir_all(&upload_dir)
        .map_err(|e| AppError::internal_error(&format!("创建上传目录失败: {}", e), None))?;

    let chunk_data = base64::engine::general_purpose::STANDARD
        .decode(&data.chunk_data_base64)
        .map_err(|e| AppError::internal_error(&format!("解码base64失败: {}", e), None))?;

    let chunk_path = format!("{}\\{}.part{}", upload_dir, data.filename, data.chunk_index);
    fs::write(&chunk_path, &chunk_data)
        .map_err(|e| AppError::internal_error(&format!("写入分块失败: {}", e), None))?;

    info!(
        "[DEPLOYMENT] Chunk uploaded: {} (part {}/{})",
        data.filename, data.chunk_index, data.total_chunks
    );

    Ok(success_response_with_message(
        "分块上传成功",
        serde_json::json!({
            "filename": data.filename,
            "chunk_index": data.chunk_index,
            "total_chunks": data.total_chunks,
            "chunk_size": chunk_data.len(),
        }),
    ))
}

/// 合并分块并解压
#[utoipa::path(
    post,
    path = "/api/deployment/merge-chunks",
    responses(
        (status = 200, description = "合并成功")
    ),
    tag = "Deployment"
)]
pub async fn merge_chunks(data: web::Json<serde_json::Value>) -> AppResult<HttpResponse> {
    let filename = data
        .get("filename")
        .and_then(|v| v.as_str())
        .unwrap_or("carptms_server.zip");
    let total_chunks = data
        .get("total_chunks")
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as u32;

    let upload_dir = format!("{}\\upload_temp", DEPLOY_DIR);
    let dest_path = format!("{}\\carptms_server_new.exe", DEPLOY_DIR);
    let zip_path = format!("{}\\{}", upload_dir, filename);

    let mut dest_file = fs::File::create(&zip_path)
        .map_err(|e| AppError::internal_error(&format!("创建目标文件失败: {}", e), None))?;

    for i in 0..total_chunks {
        let chunk_path = format!("{}\\{}.part{}", upload_dir, filename, i);
        if !Path::new(&chunk_path).exists() {
            return Err(AppError::internal_error(
                &format!("缺少分块文件: {}", chunk_path),
                None,
            ));
        }
        let chunk_data = fs::read(&chunk_path)
            .map_err(|e| AppError::internal_error(&format!("读取分块失败: {}", e), None))?;
        use std::io::Write;
        dest_file
            .write_all(&chunk_data)
            .map_err(|e| AppError::internal_error(&format!("写入文件失败: {}", e), None))?;
        fs::remove_file(&chunk_path).ok();
    }

    info!(
        "[DEPLOYMENT] File merged: {} ({} chunks)",
        zip_path, total_chunks
    );

    // 如果不是 zip 文件，直接复制到目标位置
    if !filename.ends_with(".zip") {
        fs::copy(&zip_path, &dest_path)
            .map_err(|e| AppError::internal_error(&format!("复制文件失败: {}", e), None))?;
        info!("[DEPLOYMENT] Copied to: {}", dest_path);

        fs::remove_file(&zip_path).ok();
        fs::remove_dir_all(upload_dir).ok();

        return Ok(success_response_with_message(
            "文件合并成功",
            serde_json::json!({
                "filename": filename,
                "dest_path": dest_path,
            }),
        ));
    }

    if filename.ends_with(".zip") {
        let temp_dir = format!("{}\\extracted", upload_dir);
        fs::create_dir_all(&temp_dir).ok();
        let mut file = fs::File::open(&zip_path)
            .map_err(|e| AppError::internal_error(&format!("打开压缩文件失败: {}", e), None))?;
        let mut archive = zip::ZipArchive::new(&mut file)
            .map_err(|e| AppError::internal_error(&format!("读取压缩文件失败: {}", e), None))?;

        for i in 0..archive.len() {
            let mut entry = archive
                .by_index(i)
                .map_err(|e| AppError::internal_error(&format!("读取压缩条目失败: {}", e), None))?;
            let outpath = Path::new(&temp_dir).join(entry.name());
            if (*entry.name()).ends_with('/') {
                fs::create_dir_all(&outpath).ok();
            } else {
                if let Some(p) = outpath.parent() {
                    fs::create_dir_all(p).ok();
                }
                let mut outfile = fs::File::create(&outpath).map_err(|e| {
                    AppError::internal_error(&format!("创建解压文件失败: {}", e), None)
                })?;
                std::io::copy(&mut entry, &mut outfile)
                    .map_err(|e| AppError::internal_error(&format!("解压文件失败: {}", e), None))?;
            }
        }

        // 检查是否为前端文件（包含 index.html 和 assets 目录）
        let index_path = Path::new(&temp_dir).join("index.html");
        let assets_path = Path::new(&temp_dir).join("assets");

        if index_path.exists() && assets_path.exists() {
            // 前端文件：解压到 frontend_static 目录
            let frontend_dir = format!("{}\\frontend_static", DEPLOY_DIR);

            // 备份旧前端文件
            let backup_dir = format!("{}\\frontend_static_old", DEPLOY_DIR);
            if Path::new(&frontend_dir).exists() {
                fs::rename(&frontend_dir, &backup_dir).map_err(|e| {
                    AppError::internal_error(&format!("备份旧前端文件失败: {}", e), None)
                })?;
            }

            // 创建新目录并复制文件
            fs::create_dir_all(&frontend_dir).ok();

            // 复制所有文件
            fn copy_dir(source: &Path, dest: &Path) -> Result<(), std::io::Error> {
                if source.is_dir() {
                    fs::create_dir_all(dest)?;
                    for entry in fs::read_dir(source)? {
                        let entry = entry?;
                        let path = entry.path();
                        let dest_path = dest.join(entry.file_name());
                        if path.is_dir() {
                            copy_dir(&path, &dest_path)?;
                        } else {
                            fs::copy(&path, &dest_path)?;
                        }
                    }
                } else {
                    fs::copy(source, dest)?;
                }
                Ok(())
            }

            copy_dir(Path::new(&temp_dir), Path::new(&frontend_dir))
                .map_err(|e| AppError::internal_error(&format!("复制前端文件失败: {}", e), None))?;

            info!("[DEPLOYMENT] Frontend deployed to: {}", frontend_dir);
        } else {
            // 服务端文件：查找 exe
            let exe_path = Path::new(&temp_dir).join("carptms_server.exe");
            if exe_path.exists() {
                fs::copy(&exe_path, &dest_path).map_err(|e| {
                    AppError::internal_error(&format!("复制exe文件失败: {}", e), None)
                })?;
                info!("[DEPLOYMENT] Extracted and copied to: {}", dest_path);
            } else {
                return Err(AppError::internal_error(
                    "压缩包中未找到carptms_server.exe或前端文件",
                    None,
                ));
            }
        }
        fs::remove_dir_all(&temp_dir).ok();
    }

    fs::remove_file(&zip_path).ok();
    fs::remove_dir_all(upload_dir).ok();

    Ok(success_response_with_message(
        "文件合并并解压成功",
        serde_json::json!({
            "filename": filename,
            "dest_path": dest_path,
        }),
    ))
}

/// 删除旧部署文件
#[utoipa::path(
    post,
    path = "/api/deployment/cleanup",
    responses(
        (status = 200, description = "清理成功")
    ),
    tag = "Deployment"
)]
pub async fn cleanup_old_files() -> AppResult<HttpResponse> {
    let cleanup_paths = vec![
        "C:\\carptms\\carptms_server_backup.exe",
        "C:\\carptms\\upload_temp",
        "D:\\CarpTMS\\My_server\\frontend_static_old",
    ];

    let mut cleaned = Vec::new();
    let mut errors = Vec::new();

    for path in cleanup_paths {
        if Path::new(path).exists() {
            if Path::new(path).is_dir() {
                if let Err(e) = fs::remove_dir_all(path) {
                    errors.push(format!("{}: {}", path, e));
                } else {
                    cleaned.push(path);
                }
            } else {
                if let Err(e) = fs::remove_file(path) {
                    errors.push(format!("{}: {}", path, e));
                } else {
                    cleaned.push(path);
                }
            }
        }
    }

    Ok(success_response_with_message(
        "清理完成",
        serde_json::json!({
            "cleaned": cleaned,
            "errors": errors,
        }),
    ))
}

/// 配置部署路由
pub fn configure_deployment_routes(cfg: &mut web::ServiceConfig) {
    cfg.service(
        web::scope("/deployment")
            .route("/status", web::get().to(get_deployment_status))
            .route("/health/{environment}", web::get().to(health_check))
            .route("/switch", web::post().to(switch_traffic))
            .route("/rollback", web::post().to(rollback))
            .route("/restart", web::post().to(restart_server))
            .route("/upload-chunk", web::post().to(upload_chunk))
            .route("/merge-chunks", web::post().to(merge_chunks))
            .route("/cleanup", web::post().to(cleanup_old_files)),
    );
    cfg.service(
        web::scope("/deployment")
            .wrap(multipart_header_middleware())
            .route("/upload", web::post().to(upload_server_file)),
    );
}
