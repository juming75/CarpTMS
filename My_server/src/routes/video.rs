//! / 视频路由模块

use actix_web::{web, web::ServiceConfig, HttpResponse};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
struct StreamInfo {
    stream_id: String,
    device_id: String,
    plate_number: String,
    stream_type: String,
    status: String,
    play_url: Option<String>,
    created_at: String,
}

/// 配置视频路由
pub fn configure_video_routes(cfg: &mut ServiceConfig) {
    cfg.service(
        web::scope("/api/video")
            .route("/streams", web::get().to(list_streams))
            .route("/streams/{stream_id}", web::get().to(get_stream_info))
            .route("/streams/{stream_id}/play", web::get().to(play_stream)),
    );
}

/// 列出所有视频流
async fn list_streams(pool: web::Data<sqlx::PgPool>) -> HttpResponse {
    match sqlx::query_as::<_, (String, String, String, String, Option<String>, chrono::NaiveDateTime)>(
        r#"SELECT v.device_id, v.plate_number, v.vehicle_type,
                  COALESCE(vs.status::TEXT, 'offline'),
                  vs.play_url,
                  COALESCE(vs.connected_at, NOW())
           FROM vehicles v
           LEFT JOIN video_streams vs ON v.device_id = vs.device_id
           WHERE v.status = 1
           ORDER BY v.plate_number
           LIMIT 100"#
    )
    .fetch_all(pool.get_ref())
    .await
    {
        Ok(rows) => {
            let streams: Vec<StreamInfo> = rows
                .into_iter()
                .map(|(device_id, plate_number, vehicle_type, status, play_url, created_at)| {
                    StreamInfo {
                        stream_id: device_id.clone(),
                        device_id,
                        plate_number,
                        stream_type: vehicle_type,
                        status,
                        play_url,
                        created_at: created_at.format("%Y-%m-%d %H:%M:%S").to_string(),
                    }
                })
                .collect();
            let total = streams.len();
            HttpResponse::Ok().json(serde_json::json!({
                "streams": streams,
                "total": total
            }))
        }
        Err(e) => {
            log::error!("Failed to query video streams: {}", e);
            HttpResponse::Ok().json(serde_json::json!({
                "streams": [],
                "total": 0,
                "error": "数据库查询失败"
            }))
        }
    }
}

/// 获取视频流信息
async fn get_stream_info(path: web::Path<String>, pool: web::Data<sqlx::PgPool>) -> HttpResponse {
    let stream_id = path.into_inner();

    match sqlx::query_as::<_, (String, String, Option<String>, chrono::NaiveDateTime)>(
        r#"SELECT device_id, status::TEXT, play_url, connected_at
           FROM video_streams WHERE device_id = $1"#
    )
    .bind(&stream_id)
    .fetch_optional(pool.get_ref())
    .await
    {
        Ok(Some((device_id, status, play_url, connected_at))) => {
            HttpResponse::Ok().json(serde_json::json!({
                "stream_id": stream_id,
                "device_id": device_id,
                "status": status,
                "play_url": play_url,
                "connected_at": connected_at.format("%Y-%m-%d %H:%M:%S").to_string()
            }))
        }
        Ok(None) => {
            HttpResponse::Ok().json(serde_json::json!({
                "stream_id": stream_id,
                "status": "offline",
                "play_url": null
            }))
        }
        Err(e) => {
            log::error!("Failed to query stream info: {}", e);
            HttpResponse::Ok().json(serde_json::json!({
                "stream_id": stream_id,
                "status": "unknown"
            }))
        }
    }
}

/// 播放视频流
async fn play_stream(path: web::Path<String>) -> HttpResponse {
    let stream_id = path.into_inner();
    let base_url = std::env::var("VIDEO_BASE_URL").unwrap_or_else(|_| "http://localhost:8082".to_string());

    HttpResponse::Ok().json(serde_json::json!({
        "stream_id": stream_id,
        "play_url": format!("{}/hls/{}.m3u8", base_url, stream_id),
        "flv_url": format!("{}/flv/{}.flv", base_url, stream_id),
        "rtmp_url": format!("rtmp://localhost:1935/live/{}", stream_id),
        "protocol": "hls"
    }))
}
