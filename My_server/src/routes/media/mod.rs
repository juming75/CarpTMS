//! 媒体域路由
//!
//! 视频管理、WebRTC 信令、ONVIF/RTSP 设备接入。

pub mod onvif_rtsp;
pub mod video;
pub mod webrtc;

use actix_web::web;

/// 配置媒体域路由（在认证 scope 内调用）
pub fn configure_media_routes(cfg: &mut web::ServiceConfig) {
    cfg.configure(video::configure_video_routes)
        .configure(webrtc::configure_webrtc_signaling_routes);
}
