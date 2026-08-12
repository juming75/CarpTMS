//! ONVIF/RTSP 设备管理与流接入 API

use actix_web::{web, HttpResponse};
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
pub struct OnvifDiscoverRequest {
    pub username: Option<String>,
    pub password: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct OnvifDeviceResponse {
    pub uuid: String,
    pub address: String,
    pub name: String,
    pub manufacturer: String,
    pub model: String,
    pub firmware_version: String,
    pub serial_number: String,
}

#[derive(Debug, Deserialize)]
pub struct PtzControlRequest {
    pub device_uuid: String,
    pub action: String, // up/down/left/right/stop/zoom_in/zoom_out
}

#[derive(Debug, Deserialize)]
pub struct RtspPullRequest {
    pub rtsp_url: String,
    pub stream_id: Option<String>,
}

/// POST /api/onvif/discover — WS-Discovery 搜索
#[utoipa::path(
    post,
    path = "/api/onvif/discover",
    tag = "Media",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn discover_onvif_devices(body: web::Json<OnvifDiscoverRequest>) -> HttpResponse {
    let mut protocol = if let (Some(u), Some(p)) = (&body.username, &body.password) {
        crate::protocols::onvif::OnvifProtocol::with_auth(u.clone(), p.clone())
    } else {
        crate::protocols::onvif::OnvifProtocol::new()
    };
    match protocol.discover().await {
        Ok(devices) => HttpResponse::Ok().json(serde_json::json!({
            "success": true,
            "devices": devices.iter().map(|d| OnvifDeviceResponse {
                uuid: d.uuid.clone(),
                address: d.address.clone(),
                name: d.name.clone(),
                manufacturer: d.manufacturer.clone(),
                model: d.model.clone(),
                firmware_version: d.firmware_version.clone(),
                serial_number: d.serial_number.clone(),
            }).collect::<Vec<_>>(),
            "count": devices.len(),
        })),
        Err(e) => HttpResponse::InternalServerError().json(serde_json::json!({
            "success": false, "error": e
        })),
    }
}

/// POST /api/onvif/device-info — 查询设备信息
#[utoipa::path(
    post,
    path = "/api/onvif/device-info",
    tag = "Media",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_device_info(body: web::Json<serde_json::Value>) -> HttpResponse {
    let address = body.get("address").and_then(|v| v.as_str()).unwrap_or("");
    let protocol = crate::protocols::onvif::OnvifProtocol::new();
    let dev = crate::protocols::onvif::OnvifDevice {
        address: address.to_string(),
        uuid: String::new(),
        name: String::new(),
        manufacturer: String::new(),
        model: String::new(),
        firmware_version: String::new(),
        serial_number: String::new(),
        types: String::new(),
        scopes: vec![],
    };
    match protocol.register_device(&dev).await {
        Ok((mf, model, fw, sn, _)) => HttpResponse::Ok().json(serde_json::json!({
            "success": true, "manufacturer": mf, "model": model,
            "firmware_version": fw, "serial_number": sn,
        })),
        Err(e) => HttpResponse::InternalServerError().json(serde_json::json!({
            "success": false, "error": e
        })),
    }
}

/// POST /api/onvif/ptz — PTZ 控制
#[utoipa::path(
    post,
    path = "/api/onvif/ptz",
    tag = "Media",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn ptz_control(body: web::Json<PtzControlRequest>) -> HttpResponse {
    let cfg = match body.action.as_str() {
        "up" => crate::protocols::onvif::PtzConfig {
            pan_speed: 0.0,
            tilt_speed: 0.5,
            ..Default::default()
        },
        "down" => crate::protocols::onvif::PtzConfig {
            pan_speed: 0.0,
            tilt_speed: -0.5,
            ..Default::default()
        },
        "left" => crate::protocols::onvif::PtzConfig {
            pan_speed: -0.5,
            tilt_speed: 0.0,
            ..Default::default()
        },
        "right" => crate::protocols::onvif::PtzConfig {
            pan_speed: 0.5,
            tilt_speed: 0.0,
            ..Default::default()
        },
        "zoom_in" => crate::protocols::onvif::PtzConfig {
            zoom_speed: 0.5,
            ..Default::default()
        },
        "zoom_out" => crate::protocols::onvif::PtzConfig {
            zoom_speed: -0.5,
            ..Default::default()
        },
        _ => crate::protocols::onvif::PtzConfig::default(),
    };
    let protocol = crate::protocols::onvif::OnvifProtocol::new();
    let cmd = protocol.build_ptz_move(&cfg);
    tracing::info!(
        "[ONVIF] PTZ control: device={} action={}",
        body.device_uuid,
        body.action
    );
    HttpResponse::Ok().json(serde_json::json!({
        "success": true, "command": cmd.len(), "action": body.action,
    }))
}

/// POST /api/rtsp/describe — 连接 RTSP 获取 SDP
#[utoipa::path(
    post,
    path = "/api/rtsp/describe",
    tag = "Media",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn rtsp_describe(body: web::Json<RtspPullRequest>) -> HttpResponse {
    let mut protocol = crate::protocols::rtsp::RtspProtocol::new();
    match protocol.connect_and_describe(&body.rtsp_url).await {
        Ok(info) => HttpResponse::Ok().json(serde_json::json!({
            "success": true, "sdp": info.sdp,
            "video_track": info.video_track_url, "audio_track": info.audio_track_url,
        })),
        Err(e) => HttpResponse::InternalServerError().json(serde_json::json!({
            "success": false, "error": e
        })),
    }
}

/// 注册 ONVIF/RTSP 路由
pub fn configure_onvif_rtsp_routes(cfg: &mut web::ServiceConfig) {
    cfg.service(
        web::scope("/api/onvif")
            .route("/discover", web::post().to(discover_onvif_devices))
            .route("/device-info", web::post().to(get_device_info))
            .route("/ptz", web::post().to(ptz_control)),
    )
    .service(web::scope("/api/rtsp").route("/describe", web::post().to(rtsp_describe)));
}
