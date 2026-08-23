//! / 视频路由模块

use crate::device_connection::DeviceConnectionManager;
use crate::video::stream_auth::TokenManager;
use actix_web::{web, web::ServiceConfig, HttpResponse};
use std::sync::Arc;
use tracing::info;

use crate::application::services::video_service::*;

// 使用公共函数，已移至 protocols::jt1078::build_realtime_av_body

/// [视频质量监控] 获取所有流的质量统计
/// GET /api/video/quality-stats
#[utoipa::path(
    get,
    path = "/api/video/quality-stats",
    tag = "Video",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_quality_stats() -> HttpResponse {
    tracing::info!("[VIDEO-QUALITY-API] get_quality_stats called");

    let vsm = crate::video::VideoStreamManager::global();
    let stats = vsm.get_quality_stats().await;

    tracing::info!(
        "[VIDEO-QUALITY-API] Returning {} streams quality stats",
        stats.len()
    );

    HttpResponse::Ok().json(serde_json::json!({
        "code": 200,
        "message": "Quality statistics retrieved successfully",
        "data": stats,
        "timestamp": chrono::Utc::now().to_rfc3339(),
    }))
}
/// 诊断 MediaHub 和 VideoStreamManager 中的实际流状态
#[utoipa::path(
    get,
    path = "/api/video/diagnose-streams",
    tag = "Video",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn diagnose_streams() -> HttpResponse {
    // 检查 MediaHub
    let media_hub = crate::video::media_hub::MediaHub::global();
    let media_hub_streams = media_hub.list_active_streams().await;

    // 检查 VideoStreamManager
    let manager = crate::video::video_manager::VideoStreamManager::global();
    let manager_streams = manager.get_all_streams().await;
    let manager_stream_ids: Vec<String> = manager_streams
        .iter()
        .map(|s| s.stream_id.clone())
        .collect();

    HttpResponse::Ok().json(serde_json::json!({
        "media_hub_streams": media_hub_streams,
        "video_stream_manager_streams": manager_stream_ids,
        "media_hub_count": media_hub_streams.len(),
        "manager_count": manager_stream_ids.len()
    }))
}

/// 视频链路诊断端点 — 逐段排查车辆→终端→连接→视频的完整路径
#[utoipa::path(
    get,
    path = "/api/video/diagnose/{input}",
    tag = "Video",
    params(("input" = String, Path, description = "诊断输入")),
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn diagnose_video(pool: web::Data<sqlx::PgPool>, path: web::Path<String>) -> HttpResponse {
    diagnose_video_link(pool.get_ref(), path.into_inner()).await
}
/// GET /api/video/metrics - 视频流连接级指标（活跃流数/订阅者数）
#[utoipa::path(
    get,
    path = "/api/video/metrics",
    tag = "Video",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_stream_metrics() -> HttpResponse {
    let vsm = crate::video::VideoStreamManager::global();
    let stats = vsm.get_statistics().await;

    let streams = vsm.get_all_streams().await;
    let active_streams_detail: Vec<serde_json::Value> = streams
        .iter()
        .filter(|s| s.online)
        .map(|s| {
            serde_json::json!({
                "stream_id": s.stream_id,
                "terminal_no": s.terminal_no,
                "stream_type": s.stream_type,
                "client_count": s.client_count,
                "video_codec": s.video_codec,
            })
        })
        .collect();

    HttpResponse::Ok().json(serde_json::json!({
        "code": 200,
        "message": "Stream metrics retrieved",
        "data": {
            "total_streams": stats.total_streams,
            "active_streams": stats.active_streams,
            "total_clients": stats.total_clients,
            "total_subscriptions": stats.total_subscriptions,
            "active_streams_detail": active_streams_detail,
        },
        "timestamp": chrono::Utc::now().to_rfc3339(),
    }))
}
/// 配置视频路由（含 P0 0x9207 回放端点）
pub fn configure_video_routes(cfg: &mut ServiceConfig) {
    tracing::info!("[VIDEO-ROUTES] Starting to register video routes...");

    cfg.service(
        web::scope("/api/video")
            .route("/streams", web::get().to(list_streams))
            .route("/streams/{stream_id}", web::get().to(get_stream_info))
            .route("/streams/{stream_id}/stats", web::get().to(get_stream_diagnostics))
            .route("/streams/{stream_id}/play", web::get().to(play_stream))
            .route("/streams/{stream_id}/play", web::post().to(play_stream))
            // [P2] 强制请求 IDR 关键帧（0x9102 控制指令 6，或重发 0x9101 触发推流）
            .route("/streams/{stream_id}/force-keyframe", web::post().to(force_keyframe))
            .route("/quality-stats", web::get().to(get_quality_stats))
            .route("/metrics", web::get().to(get_stream_metrics))
            .route("/diagnose/{input}", web::get().to(diagnose_video))
            .route("/diagnose-streams", web::get().to(diagnose_streams))
            .route("/connected-devices", web::get().to(get_connected_devices))
            .route("/ip-mapping", web::get().to(get_ip_mapping))
            // ★ P0: 0x9207 历史视频回放
            .route("/playback", web::post().to(playback_stream))
            .route("/playback/{stream_id}/control", web::post().to(control_playback))
            // Phase 2 (P1): 视频加密管理 API
            .route("/encryption/keys", web::post().to(add_encryption_key))
            .route("/encryption/stats", web::get().to(get_encryption_stats))
            .route("/encryption/keys/{key_id}/activate", web::post().to(activate_encryption_key))
            // Phase 3 (P2): GCC 拥塞控制 + 多核UDP QoS API
            .route("/qos/gcc-status", web::get().to(get_gcc_status))
            .route("/qos/frame-drop-stats", web::get().to(get_frame_drop_stats))
            .route("/qos/multicore-info", web::get().to(get_multicore_info))
            .route("/streams/debug/{terminal_no}", web::get().to(debug_video_streams)),
    );

    tracing::info!("[VIDEO-ROUTES] Video routes registered successfully (15+ endpoints including /quality-stats)");
}

/// 调试video_streams表
#[utoipa::path(
    get,
    path = "/api/video/streams/debug/{terminal_no}",
    tag = "Video",
    params(("terminal_no" = String, Path, description = "终端编号")),
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn debug_video_streams(
    terminal_no: web::Path<String>,
    pool: web::Data<sqlx::PgPool>,
) -> HttpResponse {
    let did = terminal_no.into_inner();
    let rows: Vec<(i32, String, String, String, Option<String>, chrono::DateTime<chrono::Utc>)> = 
        sqlx::query_as(
            "SELECT id, device_id, stream_type, status, stream_url, created_at FROM video_streams WHERE device_id = $1"
        )
        .bind(&did)
        .fetch_all(pool.get_ref())
        .await
        .unwrap_or_default();

    HttpResponse::Ok().json(serde_json::json!({
        "terminal_no": did,
        "count": rows.len(),
        "records": rows.iter().map(|(id, did, stype, status, url, ca)| {
            serde_json::json!({
                "id": id,
                "terminal_no": did,
                "stream_type": stype,
                "status": status,
                "stream_url": url,
                "created_at": ca.format("%Y-%m-%d %H:%M:%S").to_string()
            })
        }).collect::<Vec<_>>()
    }))
}

// ==================== Phase 3 (P2/P3): QoS 监控 API ====================

/// 获取 GCC 拥塞控制状态（从 MediaHub 聚合真实数据）
#[utoipa::path(
    get,
    path = "/api/video/qos/gcc-status",
    tag = "Video",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_gcc_status() -> HttpResponse {
    let hub = crate::video::media_hub::MediaHub::global();
    let stats = hub.get_stats().await;
    let frame_drop = hub.aggregate_frame_drop_stats().await;

    HttpResponse::Ok().json(serde_json::json!({
        "code": 200,
        "data": {
            "active_streams": stats.active_streams,
            "total_frames": stats.total_frames,
            "total_bytes": stats.total_bytes,
            "uptime_secs": stats.uptime_secs,
            "frame_drop": {
                "drop_level": format!("{:?}", frame_drop.drop_level),
                "total_dropped": frame_drop.total_dropped,
                "dropped_iframes": frame_drop.dropped_iframes,
                "video_bitrate_bps": frame_drop.video_bitrate_bps,
                "available_bandwidth_bps": frame_drop.available_bandwidth_bps,
            },
            "streams": stats.streams_stats.iter().map(|(id, s)| {
                serde_json::json!({
                    "stream_id": id,
                    "total_frames": s.total_frames,
                    "keyframe_count": s.keyframe_count,
                    "subscriber_count": s.subscriber_count,
                    "frame_drop_stats": s.frame_drop_stats.as_ref().map(|fd| {
                        serde_json::json!({
                            "drop_level": format!("{:?}", fd.drop_level),
                            "total_dropped": fd.total_dropped,
                            "dropped_iframes": fd.dropped_iframes,
                        })
                    }),
                })
            }).collect::<Vec<_>>(),
        },
    }))
}

/// 获取自适应丢帧统计（从 MediaHub 聚合）
#[utoipa::path(
    get,
    path = "/api/video/qos/frame-drop-stats",
    tag = "Video",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_frame_drop_stats() -> HttpResponse {
    let hub = crate::video::media_hub::MediaHub::global();
    let stats = hub.aggregate_frame_drop_stats().await;

    HttpResponse::Ok().json(serde_json::json!({
        "code": 200,
        "data": {
            "drop_level": format!("{:?}", stats.drop_level),
            "total_dropped": stats.total_dropped,
            "dropped_iframes": stats.dropped_iframes,
            "video_bitrate_bps": stats.video_bitrate_bps,
            "available_bandwidth_bps": stats.available_bandwidth_bps,
            "level_duration_secs": stats.level_duration_secs,
            "policy": {
                "Normal": "Drop none",
                "DropB": "Drop B-frames only",
                "DropPB": "Drop P+B-frames, keep I-frames",
                "DropNonKeyframe": "Drop all non-IDR + trigger JT808 0x9105",
            },
        },
    }))
}

/// 获取多核 UDP 服务器信息
#[utoipa::path(
    get,
    path = "/api/video/qos/multicore-info",
    tag = "Video",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_multicore_info() -> HttpResponse {
    let config = crate::video::MultiCoreConfig::default();
    HttpResponse::Ok().json(serde_json::json!({
        "code": 200,
        "data": {
            "bind_addr": config.bind_addr,
            "worker_count": num_cpus::get(),
            "recv_buffer_mb": config.recv_buffer_size / (1024 * 1024),
            "enable_reuseport": config.enable_reuseport,
            "channel_capacity": config.channel_capacity,
            "platform": if cfg!(target_os = "linux") { "linux (SO_REUSEPORT native)" }
                        else if cfg!(target_os = "windows") { "windows (simulated multi-thread)" }
                        else { "other (single socket fallback)" },
            "note": "MultiCoreUdpServer replaces single UdpSocket for JT1078/GB28181 RTP. Start via init/protocol_handlers/.",
        },
    }))
}

// ==================== Phase 2 (P1): 视频加密管理 API ====================

/// 添加加密密钥请求
#[derive(Debug, serde::Deserialize)]
pub struct AddEncryptionKeyRequest {
    key_id: String,
    key_data: Option<String>,
    algorithm: Option<String>,
    ttl_seconds: Option<u64>,
}

/// 添加加密密钥
#[utoipa::path(
    post,
    path = "/api/video/encryption/keys",
    tag = "Video",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn add_encryption_key(
    encryptor: web::Data<crate::video::VideoEncryptor>,
    body: web::Json<AddEncryptionKeyRequest>,
) -> HttpResponse {
    let algo = match body.algorithm.as_deref() {
        Some("Aes128Cbc" | "aes-128-cbc") => crate::video::EncryptionAlgorithm::Aes128Cbc,
        _ => crate::video::EncryptionAlgorithm::Aes256Gcm,
    };

    let key_data = match &body.key_data {
        Some(hex) => hex::decode(hex)
            .unwrap_or_else(|_| encryptor.generate_key(body.key_id.clone(), Some(algo))),
        None => encryptor.generate_key(body.key_id.clone(), Some(algo)),
    };

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let key = crate::video::video_encryption::EncryptionKey {
        key_id: body.key_id.clone(),
        key_data,
        algorithm: algo,
        created_at: now,
        expires_at: body.ttl_seconds.map(|t| now + t),
        is_active: true,
    };

    encryptor.add_key(key).await;
    info!("[Encryption] Key added: {}", body.key_id);

    HttpResponse::Ok().json(serde_json::json!({
        "code": 200,
        "message": "Key added",
        "key_id": body.key_id,
    }))
}

/// 获取加密统计
#[utoipa::path(
    get,
    path = "/api/video/encryption/stats",
    tag = "Video",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_encryption_stats(encryptor: web::Data<crate::video::VideoEncryptor>) -> HttpResponse {
    let stats = encryptor.get_stats().await;
    HttpResponse::Ok().json(serde_json::json!({
        "code": 200,
        "data": stats,
    }))
}

/// 激活指定的加密密钥
#[utoipa::path(
    post,
    path = "/api/video/encryption/keys/{key_id}/activate",
    tag = "Video",
    params(("key_id" = String, Path, description = "密钥ID")),
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn activate_encryption_key(
    encryptor: web::Data<crate::video::VideoEncryptor>,
    path: web::Path<String>,
) -> HttpResponse {
    let key_id = path.into_inner();
    match encryptor.set_active_key(&key_id).await {
        Ok(()) => {
            info!("[Encryption] Key activated: {}", key_id);
            HttpResponse::Ok().json(serde_json::json!({
                "code": 200,
                "message": format!("Key {} activated", key_id),
            }))
        },
        Err(e) => HttpResponse::BadRequest().json(serde_json::json!({
            "code": 400,
            "message": e,
        })),
    }
}

/// 获取所有已连接设备列表
#[utoipa::path(
    get,
    path = "/api/video/connected-devices",
    tag = "Video",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_connected_devices() -> HttpResponse {
    let dcm = DeviceConnectionManager::global();
    let devices = dcm.connected_devices();
    HttpResponse::Ok().json(serde_json::json!({
        "connected_devices": devices,
        "count": devices.len()
    }))
}

/// 获取 IP→phone 映射表
#[utoipa::path(
    get,
    path = "/api/video/ip-mapping",
    tag = "Video",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_ip_mapping() -> HttpResponse {
    let dcm = DeviceConnectionManager::global();
    let ip_mappings = dcm.get_all_ip_mappings();

    let ip_entries: Vec<serde_json::Value> = ip_mappings
        .iter()
        .map(|(ip, phone)| serde_json::json!({ "ip": ip, "phone": phone }))
        .collect();

    HttpResponse::Ok().json(serde_json::json!({
        "ip_mapping": ip_entries,
        "ip_mapping_count": ip_entries.len()
    }))
}

/// 列出所有视频流（含 GPS 在线状态 + 组织树）
#[utoipa::path(
    get,
    path = "/api/video/streams",
    tag = "Video",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn list_streams(req: actix_web::HttpRequest, pool: web::Data<sqlx::PgPool>) -> HttpResponse {
    // [P0修复] 获取请求主机信息，用于为在线设备生成 WebSocket URL
    let host = req
        .headers()
        .get("host")
        .and_then(|h| h.to_str().ok())
        .unwrap_or("127.0.0.1:8082");
    let is_https = req
        .headers()
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .map(|s| s == "https")
        .unwrap_or(false)
        || req.connection_info().scheme() == "https";
    let ws_scheme = if is_https { "wss" } else { "ws" };
    list_video_streams(pool.get_ref(), host, ws_scheme).await
}

/// 获取视频流信息
#[utoipa::path(
    get,
    path = "/api/video/streams/{stream_id}",
    tag = "Video",
    params(("stream_id" = String, Path, description = "流ID")),
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_stream_info(path: web::Path<String>, pool: web::Data<sqlx::PgPool>) -> HttpResponse {
    get_video_stream_info(pool.get_ref(), path.into_inner()).await
}

/// 单流实时诊断统计（前端黑屏排查：帧到达/关键帧/fps/订阅者）
#[utoipa::path(
    get,
    path = "/api/video/streams/{stream_id}/stats",
    tag = "Video",
    params(("stream_id" = String, Path, description = "流ID，格式 {terminal_no}_ch{channel}")),
    responses(
        (status = 200, description = "操作成功"),
        (status = 404, description = "流不存在")
    )
)]
pub async fn get_stream_diagnostics(path: web::Path<String>) -> HttpResponse {
    let stream_id = path.into_inner();
    let vsm = crate::video::VideoStreamManager::global();
    let hub = crate::video::media_hub::MediaHub::global();

    let fps = vsm.get_stream_framerate(&stream_id).await;
    let stream_meta = vsm
        .get_all_streams()
        .await
        .into_iter()
        .find(|s| s.stream_id == stream_id);
    let hub_stats = hub.get_stream_stats(&stream_id).await;

    if stream_meta.is_none() && hub_stats.is_none() {
        return HttpResponse::NotFound().json(serde_json::json!({
            "code": 404,
            "message": "流不存在（终端未推流或流已被清理）",
            "data": { "stream_id": stream_id },
        }));
    }

    let total_frames = hub_stats.as_ref().map(|s| s.total_frames).unwrap_or(0);
    let keyframe_count = hub_stats.as_ref().map(|s| s.keyframe_count).unwrap_or(0);
    let broadcast_key_count = hub_stats.as_ref().map(|s| s.broadcast_key_count).unwrap_or(0);
    let fake_idr_dropped = hub_stats.as_ref().map(|s| s.fake_idr_dropped).unwrap_or(0);
    // [P0 v3] H.264/H.265 真实随机访问点分类统计
    let h264_idr_broadcast = hub_stats.as_ref().map(|s| s.h264_idr_broadcast).unwrap_or(0);
    let hevc_idr_broadcast = hub_stats.as_ref().map(|s| s.hevc_idr_broadcast).unwrap_or(0);
    let hevc_cra_broadcast = hub_stats.as_ref().map(|s| s.hevc_cra_broadcast).unwrap_or(0);
    let hevc_cra_fake_dropped = hub_stats.as_ref().map(|s| s.hevc_cra_fake_dropped).unwrap_or(0);
    let idr_fake_dropped = hub_stats.as_ref().map(|s| s.idr_fake_dropped).unwrap_or(0);
    // [P1] H.264 IDR slice_header 校验失败次数
    let slice_header_invalid = hub_stats.as_ref().map(|s| s.slice_header_invalid).unwrap_or(0);
    // [P2] IDR 间隔监控 + 0x9105 强制请求状态
    let last_real_key_age_secs = hub_stats.as_ref().and_then(|s| s.last_real_key_age_secs);
    let force_keyframe_request_count = hub_stats.as_ref().map(|s| s.force_keyframe_request_count).unwrap_or(0);
    let last_force_keyframe_age_secs = hub_stats.as_ref().and_then(|s| s.last_force_keyframe_age_secs);
    let subscriber_count = hub_stats.as_ref().map(|s| s.subscriber_count).unwrap_or(0);
    let total_bytes = hub_stats.as_ref().map(|s| s.total_bytes).unwrap_or(0);
    let last_activity_secs_ago = stream_meta
        .as_ref()
        .and_then(|m| m.last_activity_at)
        .and_then(|t| t.elapsed().ok())
        .map(|d| d.as_secs());

    // [D1] NAL 级与终端标志位对照诊断：
    //   broadcast_key_count = NAL 级真实 key 广播数（is_rap，可信）
    //   keyframe_count      = 终端标志位入口计数（不可信，仅供对照）
    //   fake_idr_dropped    = 疑似 key 但 <800B 被门限丢弃数（FU-A 分片未重组时会 >0）
    // [P0 v3] 补充：h264_idr/hevc_idr/hevc_cra 分别独立累计
    let diagnosis = if total_frames == 0 {
        "no_frames" // 后端未收到任何帧：终端未推流/0x9101 未送达/端口未监听
    } else if broadcast_key_count == 0 && fake_idr_dropped == 0 {
        "waiting_keyframe" // NAL 级从未见过 key：上行无 IDR，或前端等待中
    } else if broadcast_key_count == 0 && fake_idr_dropped > 0 {
        "fake_idr_gate" // IDR 疑似到达但 <800B 被门限丢弃：查 FU-A 重组（B1）
    } else if keyframe_count == 0 {
        "keyframe_flag_unreliable" // 服务器有 NAL 级 key 但终端标志位为 0：虚标方向相反
    } else if last_activity_secs_ago.map(|s| s >= 10).unwrap_or(false) {
        "stream_stalled" // 曾正常但已停帧 ≥10s
    } else {
        "ok"
    };

    HttpResponse::Ok().json(serde_json::json!({
        "code": 200,
        "data": {
            "stream_id": stream_id,
            "diagnosis": diagnosis,
            "fps": fps,
            "online": stream_meta.as_ref().map(|m| m.online).unwrap_or(false),
            "client_count": stream_meta.as_ref().map(|m| m.client_count).unwrap_or(0),
            "video_codec": stream_meta.as_ref().map(|m| format!("{:?}", m.video_codec)),
            "last_activity_secs_ago": last_activity_secs_ago,
            "hub": {
                "total_frames": total_frames,
                "keyframe_count": keyframe_count,
                "broadcast_key_count": broadcast_key_count,
                "fake_idr_dropped": fake_idr_dropped,
                // [P0 v3] H.264/H.265 真实随机访问点分类统计
                "h264_idr_broadcast": h264_idr_broadcast,
                "hevc_idr_broadcast": hevc_idr_broadcast,
                "hevc_cra_broadcast": hevc_cra_broadcast,
                "hevc_cra_fake_dropped": hevc_cra_fake_dropped,
                "idr_fake_dropped": idr_fake_dropped,
                // [P1] H.264 IDR slice_header 校验失败
                "slice_header_invalid": slice_header_invalid,
                // [P2] IDR 间隔监控 + 0x9105 强制请求状态
                "last_real_key_age_secs": last_real_key_age_secs,
                "force_keyframe_request_count": force_keyframe_request_count,
                "last_force_keyframe_age_secs": last_force_keyframe_age_secs,
                "subscriber_count": subscriber_count,
                "total_bytes": total_bytes,
            },
        },
        "timestamp": chrono::Utc::now().to_rfc3339(),
    }))
}

/// [P2] 强制请求终端发送 IDR 关键帧
///
/// 通过 MediaHub 标记本次 0x9105 / 0x9102 强制请求；节流 5 秒。
/// 实际 JT808 指令下发由调用方在外部链路完成（0x9102 控制指令 6=关键帧请求，
/// 或重新下发 0x9101 触发终端重新推流 → 自然带来新 IDR）。
/// 状态通过 `/api/video/streams/{id}/stats` 中的 `force_keyframe_request_count` /
/// `last_force_keyframe_age_secs` 字段观察。
#[utoipa::path(
    post,
    path = "/api/video/streams/{stream_id}/force-keyframe",
    tag = "Video",
    params(("stream_id" = String, Path, description = "流ID")),
    responses(
        (status = 200, description = "已接受 / 节流中"),
        (status = 404, description = "流不存在"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn force_keyframe(path: web::Path<String>) -> HttpResponse {
    use crate::video::media_hub::ForceKeyframeResult;
    let stream_id = path.into_inner();
    let hub = crate::video::media_hub::MediaHub::global();
    let result = hub.mark_force_keyframe_request(&stream_id).await;
    match result {
        ForceKeyframeResult::Accepted => {
            tracing::info!("[P2-FORCE-IDR] ACCEPTED stream_id={}", stream_id);
            HttpResponse::Ok().json(serde_json::json!({
                "code": 200,
                "message": "Force keyframe request accepted",
                "data": { "stream_id": stream_id, "result": "accepted" },
                "timestamp": chrono::Utc::now().to_rfc3339(),
            }))
        },
        ForceKeyframeResult::Throttled => {
            tracing::info!("[P2-FORCE-IDR] THROTTLED stream_id={}", stream_id);
            HttpResponse::Ok().json(serde_json::json!({
                "code": 200,
                "message": "Force keyframe request throttled (within 5s window)",
                "data": { "stream_id": stream_id, "result": "throttled" },
                "timestamp": chrono::Utc::now().to_rfc3339(),
            }))
        },
        ForceKeyframeResult::StreamNotFound => {
            HttpResponse::NotFound().json(serde_json::json!({
                "code": 404,
                "message": "Stream not found (terminal not pushing or stream cleaned up)",
                "data": { "stream_id": stream_id, "result": "not_found" },
                "timestamp": chrono::Utc::now().to_rfc3339(),
            }))
        },
        ForceKeyframeResult::LockError => {
            HttpResponse::InternalServerError().json(serde_json::json!({
                "code": 500,
                "message": "Internal lock error",
                "data": { "stream_id": stream_id, "result": "lock_error" },
                "timestamp": chrono::Utc::now().to_rfc3339(),
            }))
        },
    }
}

/// 播放视频流 — 注册流并下发 JT808 0x9101 指令请求终端推流，返回播放 URL
#[utoipa::path(
    get,
    path = "/api/video/streams/{stream_id}/play",
    tag = "Video",
    params(("stream_id" = String, Path, description = "流ID")),
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn play_stream(
    path: web::Path<String>,
    pool: web::Data<sqlx::PgPool>,
    query: web::Query<serde_json::Value>,
    req: actix_web::HttpRequest,
    token_manager: web::Data<Arc<TokenManager>>,
) -> HttpResponse {
    play_video_stream(
        pool.get_ref(),
        path.into_inner(),
        &query.0,
        &req,
        token_manager.get_ref(),
    )
    .await
}

// ==================== P0: 0x9201/0x9202 历史视频回放 ====================

/// 启动历史视频回放 — 发送 JT808 0x9201 指令到终端（JT/T 1078-2016 §5.6）
#[utoipa::path(
    post,
    path = "/api/video/playback",
    tag = "Video",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn playback_stream(
    body: web::Json<PlaybackRequest>,
    pool: web::Data<sqlx::PgPool>,
    req: actix_web::HttpRequest,
    token_manager: web::Data<Arc<TokenManager>>,
) -> HttpResponse {
    start_history_playback(pool.get_ref(), &body, &req, token_manager.get_ref()).await
}

/// 控制回放（暂停/恢复/停止/倍速/拖动）
#[utoipa::path(
    post,
    path = "/api/video/playback/{stream_id}/control",
    tag = "Video",
    params(("stream_id" = String, Path, description = "流ID")),
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn control_playback(
    path: web::Path<String>,
    body: web::Json<PlaybackControl>,
    pool: web::Data<sqlx::PgPool>,
) -> HttpResponse {
    control_history_playback(pool.get_ref(), path.into_inner(), &body).await
}
