//! 一键诊断：网络抓包 Admin API
//!
//! 提供基于 tcpdump / WinDump 的远程抓包能力，支持：
//! - 在指定端口启动抓包，返回 capture_id
//! - 下载已抓取的 pcap 文件
//! - 停止并清理抓包任务（含 TTL 自动过期清理）
//!
//! # 认证
//! 所有端点需要 JWT Admin 角色认证（由 `/api` scope 的 JWT 中间件处理）。
//!
//! # 端点
//! ```text
//! POST   /api/admin/diagnostic/capture        — 启动抓包，返回 capture_id
//! GET    /api/admin/diagnostic/capture/{id}   — 下载 pcap 文件
//! DELETE /api/admin/diagnostic/capture/{id}   — 停止并清理抓包任务
//! ```
//!
//! # 部署注意
//! 抓包依赖 tcpdump（Linux）或 WinDump（Windows），且需要网络原始套接字权限：
//! - Linux 容器需 `--cap-add=NET_RAW`（或以 root 运行）
//! - Windows 需安装 WinPcap/Npcap 驱动

use std::path::PathBuf;
use std::time::Duration;

use actix_web::{web, HttpMessage, HttpRequest, HttpResponse};
use serde::{Deserialize, Serialize};
use tokio::process::Command;
use tracing::{info, warn};
use uuid::Uuid;

use crate::errors::{success_response_with_message, AppError, AppResult};
use crate::utils::jwt::Claims;

/// 默认抓包时长（秒）：未指定 duration_secs 时使用
const DEFAULT_CAPTURE_DURATION_SECS: u64 = 600;

/// 抓包停止后 pcap 文件保留时长（秒）：到期后自动删除文件与任务记录
const FILE_RETENTION_SECS: u64 = 3600;

/// 抓包任务记录
#[derive(Clone)]
struct CaptureTask {
    /// pcap 文件绝对路径
    file_path: PathBuf,
    /// 子进程 PID（用于停止）
    pid: u32,
    /// 启动时间戳（Unix 秒）
    started_at: i64,
    /// 文件过期时间戳（Unix 秒）：到期后自动清理
    expires_at: i64,
}

/// 全局抓包任务表（capture_id -> CaptureTask），进程级单例
static CAPTURES: once_cell::sync::Lazy<dashmap::DashMap<String, CaptureTask>> =
    once_cell::sync::Lazy::new(dashmap::DashMap::new);

/// 启动抓包请求参数
#[derive(Debug, Deserialize)]
pub struct CaptureRequest {
    /// 抓包目标端口
    pub port: u16,
    /// 抓包时长（秒），可选；默认 600 秒后自动停止
    pub duration_secs: Option<u64>,
    /// 网络接口名，可选；默认 any
    pub interface: Option<String>,
}

/// 启动抓包响应
#[derive(Debug, Serialize)]
pub struct CaptureStartResponse {
    /// 抓包任务 ID
    pub capture_id: String,
    /// pcap 文件路径
    pub file_path: String,
    /// 文件过期时间戳（Unix 秒）：到期后自动清理，请在此前下载
    pub expires_at: i64,
}

/// 校验当前请求者为管理员角色
fn require_admin(req: &HttpRequest) -> AppResult<()> {
    if let Some(claims) = req.extensions().get::<Claims>() {
        if claims.role == "admin" {
            return Ok(());
        }
        return Err(AppError::forbidden_error(
            "权限不足：需要管理员角色".to_string(),
        ));
    }
    Err(AppError::forbidden_error("无法获取认证信息".to_string()))
}

/// 检测可用的抓包工具：优先 tcpdump（Linux），回退 WinDump（Windows）
async fn detect_capture_tool() -> AppResult<&'static str> {
    if Command::new("tcpdump")
        .arg("--version")
        .output()
        .await
        .is_ok()
    {
        return Ok("tcpdump");
    }
    if Command::new("WinDump")
        .arg("--version")
        .output()
        .await
        .is_ok()
    {
        return Ok("WinDump");
    }
    Err(AppError::business_error(
        "未找到可用的抓包工具（tcpdump/WinDump）",
        Some("请安装 tcpdump（Linux）或 WinDump（Windows）"),
    ))
}

/// 终止指定 PID 的进程（跨平台）
async fn kill_process(pid: u32) {
    #[cfg(unix)]
    {
        let _ = Command::new("kill")
            .arg("-TERM")
            .arg(pid.to_string())
            .output()
            .await;
    }
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .arg("/PID")
            .arg(pid.to_string())
            .arg("/F")
            .output()
            .await;
    }
    let _ = pid;
}

/// POST /api/admin/diagnostic/capture
///
/// 在指定端口启动 tcpdump/WinDump 抓包，返回 capture_id
#[utoipa::path(
    post,
    path = "/api/admin/diagnostic/capture",
    tag = "Admin Diagnostic",
    responses(
        (status = 200, description = "抓包任务已启动"),
        (status = 403, description = "权限不足"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn start_capture(
    req: HttpRequest,
    body: web::Json<CaptureRequest>,
) -> AppResult<HttpResponse> {
    require_admin(&req)?;
    info!(
        "HTTP: POST /api/admin/diagnostic/capture port={} duration={:?} iface={:?}",
        body.port, body.duration_secs, body.interface
    );

    let tool = detect_capture_tool().await?;
    let capture_id = Uuid::new_v4().to_string();

    // 临时目录存放 pcap
    let tmp_dir = std::env::temp_dir().join("carptms_captures");
    std::fs::create_dir_all(&tmp_dir)
        .map_err(|e| AppError::internal_error("创建抓包临时目录失败", Some(&e.to_string())))?;
    let file_path = tmp_dir.join(format!("{}.pcap", capture_id));

    let now = chrono::Utc::now().timestamp();
    let duration = body.duration_secs.unwrap_or(DEFAULT_CAPTURE_DURATION_SECS);
    let expires_at = now + duration as i64 + FILE_RETENTION_SECS as i64;

    let interface = body
        .interface
        .clone()
        .unwrap_or_else(|| "any".to_string());

    // 构造抓包命令：tcpdump -i <iface> -w <file> port <port>
    let mut cmd = Command::new(tool);
    cmd.arg("-i")
        .arg(&interface)
        .arg("-w")
        .arg(&file_path)
        .arg(format!("port {}", body.port));

    // 后台启动抓包进程（不阻塞请求）
    let child = cmd
        .spawn()
        .map_err(|e| AppError::internal_error("启动抓包进程失败", Some(&e.to_string())))?;
    let pid = child
        .id()
        .ok_or_else(|| AppError::internal_error("无法获取抓包进程 PID", None))?;

    // 后台定时器：到 duration 停止抓包，再保留文件 FILE_RETENTION_SECS 后自动清理
    let cid = capture_id.clone();
    let kill_pid = pid;
    let cleanup_file = file_path.clone();
    tokio::spawn(async move {
        // 阶段1：抓包持续 duration 秒后停止进程（保留文件供下载）
        tokio::time::sleep(Duration::from_secs(duration)).await;
        kill_process(kill_pid).await;
        // 阶段2：文件保留期到期后清理任务记录与 pcap 文件
        tokio::time::sleep(Duration::from_secs(FILE_RETENTION_SECS)).await;
        if let Some((_, task)) = CAPTURES.remove(&cid) {
            let _ = std::fs::remove_file(&task.file_path);
        } else {
            // 任务已被 DELETE 提前清理，兜底删除可能残留的文件
            let _ = std::fs::remove_file(&cleanup_file);
        }
    });

    CAPTURES.insert(
        capture_id.clone(),
        CaptureTask {
            file_path: file_path.clone(),
            pid,
            started_at: now,
            expires_at,
        },
    );

    Ok(success_response_with_message(
        "抓包任务已启动",
        CaptureStartResponse {
            capture_id,
            file_path: file_path.to_string_lossy().to_string(),
            expires_at,
        },
    ))
}

/// GET /api/admin/diagnostic/capture/{id}
///
/// 下载指定 capture_id 的 pcap 文件
#[utoipa::path(
    get,
    path = "/api/admin/diagnostic/capture/{id}",
    tag = "Admin Diagnostic",
    responses(
        (status = 200, description = "返回 pcap 文件"),
        (status = 403, description = "权限不足"),
        (status = 404, description = "抓包任务不存在或已过期")
    )
)]
pub async fn download_capture(
    req: HttpRequest,
    path: web::Path<String>,
) -> AppResult<HttpResponse> {
    require_admin(&req)?;
    let capture_id = path.into_inner();
    info!(
        "HTTP: GET /api/admin/diagnostic/capture/{}",
        capture_id
    );

    let file_path = {
        let task = CAPTURES.get(&capture_id).ok_or_else(|| {
            AppError::business_error("抓包任务不存在或已过期", Some(&capture_id))
        })?;
        task.file_path.clone()
    };

    let bytes = std::fs::read(&file_path)
        .map_err(|e| AppError::business_error("读取 pcap 文件失败", Some(&e.to_string())))?;

    let filename = format!("{}.pcap", capture_id);
    Ok(HttpResponse::Ok()
        .content_type("application/vnd.tcpdump.pcap")
        .insert_header((
            "Content-Disposition",
            format!("attachment; filename=\"{}\"", filename),
        ))
        .body(bytes))
}

/// DELETE /api/admin/diagnostic/capture/{id}
///
/// 停止抓包进程并清理任务记录与 pcap 文件
#[utoipa::path(
    delete,
    path = "/api/admin/diagnostic/capture/{id}",
    tag = "Admin Diagnostic",
    responses(
        (status = 200, description = "已停止并清理"),
        (status = 403, description = "权限不足"),
        (status = 404, description = "抓包任务不存在或已过期")
    )
)]
pub async fn stop_capture(
    req: HttpRequest,
    path: web::Path<String>,
) -> AppResult<HttpResponse> {
    require_admin(&req)?;
    let capture_id = path.into_inner();
    info!(
        "HTTP: DELETE /api/admin/diagnostic/capture/{}",
        capture_id
    );

    let (_, task) = CAPTURES.remove(&capture_id).ok_or_else(|| {
        AppError::business_error("抓包任务不存在或已过期", Some(&capture_id))
    })?;

    // 终止抓包进程（可能已因 TTL 停止，忽略错误）
    kill_process(task.pid).await;
    // 清理 pcap 文件
    if let Err(e) = std::fs::remove_file(&task.file_path) {
        warn!("清理 pcap 文件失败: {}", e);
    }

    Ok(success_response_with_message(
        "抓包任务已停止并清理",
        serde_json::json!({ "capture_id": capture_id }),
    ))
}

/// 周期清理过期抓包任务（主线程后台任务，每 60 秒扫描一次）
///
/// 作为任务自身定时器的兜底回收：当抓包进程被外部 kill -9、服务长时间运行或
/// 定时器异常终止时，确保过期的任务记录与 pcap 文件最终被回收，避免磁盘泄漏。
/// 同时激活 `CaptureTask.expires_at`（过期判定）与 `started_at`（存活时长日志）。
pub fn spawn_capture_cleanup_task() {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(60));
        // 跳过首次立即触发，与常规周期保持一致
        interval.tick().await;
        loop {
            interval.tick().await;
            let now = chrono::Utc::now().timestamp();
            let expired: Vec<String> = CAPTURES
                .iter()
                .filter(|entry| entry.value().expires_at <= now)
                .map(|entry| entry.key().clone())
                .collect();
            for capture_id in expired {
                if let Some((_, task)) = CAPTURES.remove(&capture_id) {
                    let lifetime_secs = (now - task.started_at).max(0);
                    warn!(
                        "[Diagnostic] 抓包任务过期清理: capture_id={} 存活={}s 文件={}",
                        capture_id,
                        lifetime_secs,
                        task.file_path.display()
                    );
                    kill_process(task.pid).await;
                    if let Err(e) = std::fs::remove_file(&task.file_path) {
                        warn!("清理过期 pcap 文件失败: {}", e);
                    }
                }
            }
        }
    });
}

/// 配置诊断路由（挂载于 `/api` scope 下，已受 JWT 中间件保护）
pub fn configure_diagnostic_routes(cfg: &mut web::ServiceConfig) {
    cfg.service(
        web::scope("/admin/diagnostic")
            .route("/capture", web::post().to(start_capture))
            .route("/capture/{id}", web::get().to(download_capture))
            .route("/capture/{id}", web::delete().to(stop_capture)),
    );
}
