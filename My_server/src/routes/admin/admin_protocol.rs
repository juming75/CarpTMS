//! 协议网关管理 Admin API
//!
//! 提供协议服务器的运行时管理接口，支持：
//! - 状态查询：连接数、会话数、视频帧率、丢包率
//! - 优雅关闭：保存连接快照 → 关闭监听 → 通知设备
//! - 热重启：重新启动协议 gateway 线程（不需重启 HTTP API）
//!
//! # 认证
//! 所有端点需要 JWT Admin 角色认证（由中间件层处理）
//!
//! # 端点
//! ```
//! GET  /api/admin/protocol/status           — 完整协议状态
//! GET  /api/admin/protocol/video/health     — 视频健康报告
//! GET  /api/admin/protocol/cache/header-stats  — JT1078 HeaderLayoutCache 命中率统计
//! POST /api/admin/protocol/cache/header-stats/reset  — 重置 JT1078 缓存计数器
//! POST /api/admin/protocol/graceful-shutdown — 优雅关闭协议服务
//! POST /api/admin/protocol/restart           — 重启协议网关
//! POST /api/admin/protocol/snapshot/save     — 手动保存连接快照
//! POST /api/admin/protocol/snapshot/load     — 手动加载连接快照
//! ```

use actix_web::{web, HttpResponse};
use serde::Serialize;
use tracing::{info, warn};

use crate::errors::{success_response_with_message, AppResult};

// ============================================================
// 状态查询端点
// ============================================================

/// 协议网关完整状态
#[derive(Debug, Serialize)]
pub struct ProtocolStatus {
    /// JT808 TCP 连接数
    pub tcp_connected_devices: usize,
    /// JT808 已注册设备列表
    pub registered_devices: Vec<String>,
    /// 待重连设备列表
    pub pending_reconnects: Vec<ReconnectInfo>,
    /// 视频流统计
    pub video: VideoStatus,
    /// 当前版本
    pub gateway_version: &'static str,
}

#[derive(Debug, Serialize)]
pub struct ReconnectInfo {
    pub terminal_no: String,
    pub phase: usize,
    pub total_attempts: u32,
}

#[derive(Debug, Serialize)]
pub struct VideoStatus {
    pub active_streams: usize,
    pub total_subscribers: usize,
    pub total_frames: u64,
    pub total_bytes: u64,
    pub streams: Vec<String>,
}

/// GET /api/admin/protocol/status
///
/// 返回 JT808/JT1078 完整运行状态
#[utoipa::path(
    get,
    path = "/api/v1/admin/protocol/status",
    tag = "Admin Protocol",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_protocol_status() -> AppResult<HttpResponse> {
    info!("HTTP: GET /api/admin/protocol/status");

    let dcm = crate::device_connection::DeviceConnectionManager::global();
    let connected = dcm.connected_devices();
    let pending = crate::services::reconnection::ReconnectionScheduler::global()
        .get_pending_devices()
        .await;

    // 视频状态
    let hub = crate::video::media_hub::MediaHub::global();
    let hub_stats = hub.get_stats().await;

    let status = ProtocolStatus {
        tcp_connected_devices: connected.len(),
        registered_devices: connected,
        pending_reconnects: pending
            .into_iter()
            .map(|(id, _addr, phase, attempts)| ReconnectInfo {
                terminal_no: id,
                phase,
                total_attempts: attempts,
            })
            .collect(),
        video: VideoStatus {
            active_streams: hub_stats.active_streams,
            total_subscribers: hub_stats.total_subscribers,
            total_frames: hub_stats.total_frames,
            total_bytes: hub_stats.total_bytes,
            streams: hub.list_active_streams().await,
        },
        gateway_version: "v3.0-p1",
    };

    Ok(success_response_with_message("协议状态查询成功", status))
}

/// GET /api/admin/protocol/video/health
///
/// 返回最新一轮视频健康检查报告
#[utoipa::path(
    get,
    path = "/api/v1/admin/protocol/video/health",
    tag = "Admin Protocol",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_video_health() -> AppResult<HttpResponse> {
    info!("HTTP: GET /api/admin/protocol/video/health");

    let report = crate::video::health_monitor::run_health_check().await;

    Ok(success_response_with_message("视频健康检查完成", report))
}

// ============================================================
// JT1078 HeaderLayoutCache 命中率统计端点
// ============================================================

/// GET /api/admin/protocol/cache/header-stats
///
/// 返回 JT1078 帧头布局缓存 (HeaderLayoutCache) 的运行时统计，
/// 包括总调用次数、命中/未命中数、写入数、各类失效原因、命中率等，
/// 用于判断高并发下缓存是否达到预期命中率（目标：连续流≥99%）。
#[utoipa::path(
    get,
    path = "/api/v1/admin/protocol/cache/header-stats",
    tag = "Admin Protocol",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_jt1078_header_cache_stats() -> AppResult<HttpResponse> {
    info!("HTTP: GET /api/admin/protocol/cache/header-stats");
    let stats = crate::protocols::jt1078::get_header_cache_stats();
    let summary_text = stats.summary();
    let payload = serde_json::json!({
        "stats": stats,
        "summary": summary_text,
        "cache_key_note": "key=data[8..11]（SIM 卡号前 3 字节 BCD）; key 可能碰撞 → 通过 SIM 完整匹配兜底",
        "hit_rate_expectation": {
            "single_device_long_running": "≥ 99.9%（仅第 1 帧 miss）",
            "multi_device_long_running": "≥ (frames_per_stream - 1)/frames_per_stream",
            "sim_prefix_collision": "命中率会下降（正确性优先，可接受）",
        },
    });
    Ok(success_response_with_message(
        "JT1078 HeaderLayoutCache 统计快照",
        payload,
    ))
}

/// POST /api/admin/protocol/cache/header-stats/reset
///
/// 重置 JT1078 HeaderLayoutCache 的全局计数器（不清空缓存条目本身，
/// 仅重置 hits/misses/writes/invalidates 等计数），常用于：
/// - 压测前清零以便统计"压测窗口内"的命中率
/// - 排查问题后恢复基准线
#[utoipa::path(
    post,
    path = "/api/v1/admin/protocol/cache/header-stats/reset",
    tag = "Admin Protocol",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn reset_jt1078_header_cache_stats() -> AppResult<HttpResponse> {
    info!("HTTP: POST /api/admin/protocol/cache/header-stats/reset");
    let before = crate::protocols::jt1078::get_header_cache_stats();
    crate::protocols::jt1078::reset_header_cache_stats();
    let after = crate::protocols::jt1078::get_header_cache_stats();
    Ok(success_response_with_message(
        "JT1078 HeaderLayoutCache 计数器已重置（缓存条目保留）",
        serde_json::json!({
            "before": {
                "total_calls": before.total_calls,
                "hits": before.hits,
                "misses": before.misses,
                "hit_rate_pct": format!("{:.3}", before.hit_rate * 100.0),
                "cache_entries": before.cache_entries,
            },
            "after": {
                "total_calls": after.total_calls,
                "hits": after.hits,
                "misses": after.misses,
                "hit_rate_pct": format!("{:.3}", after.hit_rate * 100.0),
                "cache_entries": after.cache_entries,
            },
            "note": "cache_entries 保持不变（缓存条目未清理）",
        }),
    ))
}

// ============================================================
// 优雅关闭端点
// ============================================================

/// POST /api/admin/protocol/graceful-shutdown
///
/// 执行协议网关优雅关闭：
/// 1. 保存连接快照到 Redis
/// 2. 向所有已连接设备发送 RST 信令（预留）
/// 3. 关闭监听端口（当前版本通过停止线程实现）
///
/// 注意：当前版本中协议线程运行在 std::thread（无取消机制），
/// 优雅关闭通过终止进程来完成。此处主要保存快照状态。
#[utoipa::path(
    post,
    path = "/api/v1/admin/protocol/graceful-shutdown",
    tag = "Admin Protocol",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn graceful_shutdown() -> AppResult<HttpResponse> {
    info!("HTTP: POST /api/admin/protocol/graceful-shutdown");

    // 1. 保存连接快照
    crate::services::connection_snapshot::save_snapshot().await;

    // 2. 统计即将断开的信息
    let dcm = crate::device_connection::DeviceConnectionManager::global();
    let connected = dcm.connected_devices();
    let count = connected.len();

    warn!(
        "[ADMIN] Graceful shutdown requested: {} connected devices will be disconnected. \
         Snapshots saved to Redis. Use 'nssm restart CarpTMS' or kill -SIGTERM to restart.",
        count
    );

    let result = serde_json::json!({
        "message": "连接快照已保存到 Redis，可以安全重启进程",
        "affected_devices": count,
        "devices": connected,
        "next_step": "执行 nssm restart CarpTMS 或 kill -SIGTERM 完成重启"
    });

    Ok(success_response_with_message("优雅关闭准备完成", result))
}

// ============================================================
// 重启端点
// ============================================================

/// POST /api/admin/protocol/restart
///
/// 触发协议网关软重启。
///
/// 当前实现：保存快照 → 通知调用方重启进程。
/// 完整的线程级热重启需要网关线程使用 CancellationToken 机制，
/// 计划在 v3.1 实现（当前使用 NSSM 进程重启作为兜底）。
#[utoipa::path(
    post,
    path = "/api/v1/admin/protocol/restart",
    tag = "Admin Protocol",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn restart_gateway() -> AppResult<HttpResponse> {
    info!("HTTP: POST /api/admin/protocol/restart");

    // 保存快照
    crate::services::connection_snapshot::save_snapshot().await;

    let dcm = crate::device_connection::DeviceConnectionManager::global();
    let count = dcm.connected_devices().len();

    let result = serde_json::json!({
        "message": "协议快照已保存。当前版本通过 NSSM 进程重启完成热重启。",
        "hint": "执行: nssm restart CarpTMS",
        "connected_devices_before_restart": count,
        "estimated_recovery_time": "15-30秒（NSSM重启 + 快照加载）"
    });

    Ok(success_response_with_message(
        "重启准备完成，请执行 nssm restart CarpTMS",
        result,
    ))
}

// ============================================================
// 快照管理端点
// ============================================================

/// POST /api/admin/protocol/snapshot/save
///
/// 手动触发连接快照保存
#[utoipa::path(
    post,
    path = "/api/v1/admin/protocol/snapshot/save",
    tag = "Admin Protocol",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn save_snapshot_manual() -> AppResult<HttpResponse> {
    info!("HTTP: POST /api/admin/protocol/snapshot/save");

    crate::services::connection_snapshot::save_snapshot().await;

    Ok(success_response_with_message(
        "连接快照已保存到 Redis",
        serde_json::json!({
            "key": "protocol:connection_snapshot",
            "ttl": "7200s (2 hours)"
        }),
    ))
}

/// POST /api/admin/protocol/snapshot/load
///
/// 手动从 Redis 加载连接快照到 DeviceConnectionManager
#[utoipa::path(
    post,
    path = "/api/v1/admin/protocol/snapshot/load",
    tag = "Admin Protocol",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn load_snapshot_manual() -> AppResult<HttpResponse> {
    info!("HTTP: POST /api/admin/protocol/snapshot/load");

    crate::services::connection_snapshot::load_snapshot().await;

    let dcm = crate::device_connection::DeviceConnectionManager::global();
    let mappings = dcm.get_all_ip_mappings();

    Ok(success_response_with_message(
        "连接快照已加载",
        serde_json::json!({
            "restored_ip_mappings": mappings.len(),
            "mappings": mappings
        }),
    ))
}

// ============================================================
// 路由配置
// ============================================================

/// 注册协议管理路由（需要 JWT Admin 认证）
///
/// 注意：本函数被注册在 `/api` scope 下（见 routes/mod.rs L267-L454），
/// 因此本 scope 路径应为 `/admin/protocol`，完整路径为 `/api/admin/protocol/...`。
pub fn configure_admin_protocol_routes(cfg: &mut web::ServiceConfig) {
    cfg.service(
        web::scope("/admin/protocol")
            // 状态查询
            .route("/status", web::get().to(get_protocol_status))
            .route("/video/health", web::get().to(get_video_health))
            // HeaderLayoutCache 命中率 & 计数器
            .route("/cache/header-stats", web::get().to(get_jt1078_header_cache_stats))
            .route("/cache/header-stats/reset", web::post().to(reset_jt1078_header_cache_stats))
            // 运维操作
            .route("/graceful-shutdown", web::post().to(graceful_shutdown))
            .route("/restart", web::post().to(restart_gateway))
            // 快照管理
            .route("/snapshot/save", web::post().to(save_snapshot_manual))
            .route("/snapshot/load", web::post().to(load_snapshot_manual)),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_protocol_status_serialization() {
        let status = ProtocolStatus {
            tcp_connected_devices: 5,
            registered_devices: vec!["dev1".into(), "dev2".into()],
            pending_reconnects: vec![],
            video: VideoStatus {
                active_streams: 3,
                total_subscribers: 2,
                total_frames: 1500,
                total_bytes: 3000000,
                streams: vec!["dev1_ch1".into()],
            },
            gateway_version: "v3.0-p1",
        };

        let json = serde_json::to_string(&status).unwrap();
        assert!(json.contains("v3.0-p1"));
        assert!(json.contains("dev1_ch1"));
    }
}
