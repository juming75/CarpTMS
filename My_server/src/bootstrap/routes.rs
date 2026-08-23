//! 路由配置模块

use actix_web::web;
use actix_files as af;
use crate::{
    health_check, metrics_endpoint, middleware, ApiDoc,
    routes,
};
use super::services::ApplicationState;

/// 配置应用所有路由
pub fn configure_app_routes(cfg: &mut web::ServiceConfig, state: ApplicationState) -> Result<(), Box<dyn std::error::Error>> {
    cfg.service(
        utoipa_swagger_ui::SwaggerUi::new("/docs/{_:.*}")
            .url("/api-docs/openapi.json", ApiDoc::openapi()),
    )
    .route("/api/health", web::get().to(health_check))
    .route("/metrics", web::get().to(metrics_endpoint))
    // NOTE: 业务路由(auth/weighing/vehicles/groups/users/reports等)
    // 已统一在 routes::configure_routes() 中注册，此处不再重复定义
    // 避免与 routes/mod.rs 中的 .route() 注册冲突导致 panic
    .app_data(web::Data::new(state.vehicle_aggregator.clone()))
    .app_data(web::Data::new(state.report_service.clone()))
    .app_data(web::Data::new(state.template_engine.clone()))
    .app_data(web::Data::new(state.video_service.clone()))
    .app_data(web::Data::new(state.video_service.recording_manager.clone()))
    .app_data(web::Data::new(state.flv_manager.clone()))
    .app_data(web::Data::new(state.hls_manager.clone()))
    .app_data(web::Data::new(state.rtmp_manager.clone()))
    .app_data(web::Data::new(state.token_manager.clone())) // Phase 1 P0: 流鉴权
    .app_data(web::Data::new(state.video_encryptor.clone())) // Phase 2 P1: 视频加密
    .app_data(web::Data::new(state.auth_service.clone()))
    .app_data(web::Data::new(state.vehicle_service.clone()))
    // [P0修复] 音频对讲链路: 注册 AudioForwarder 到 app_data
    .app_data({
        let queue_mgr = std::sync::Arc::new(
            crate::protocols::jt1078_audio::audio_queue::AudioQueueManager::default()
        );
        // [P0] 初始化全局 AudioQueueManager，供 8988 handler 分流音频帧
        crate::protocols::jt1078_audio::audio_queue::AudioQueueManager::init_global(queue_mgr.clone());
        web::Data::new(std::sync::Arc::new(
            crate::protocols::jt1078_audio::audio_forwarder::AudioForwarder::new(queue_mgr)
        ))
    })
    .configure(routes::bff::routes::configure_bff_routes)
    .configure(routes::video::configure_video_routes)
    // Phase 1 (P0): 视频流输出路由 - 使用 StreamAuthMiddleware 保护
    .service(
        web::scope("/live")
            .wrap(crate::video::stream_auth::StreamAuthMiddleware::new(state.token_manager.clone()))
            .configure(crate::video::distributors::configure_flv_routes),
    )
    .service(
        web::scope("/hls")
            .wrap(crate::video::stream_auth::StreamAuthMiddleware::new(state.token_manager.clone()))
            .configure(crate::video::distributors::configure_hls_routes),
    )
    .configure(crate::video::distributors::configure_rtmp_routes)
    // 统一业务路由入口（含认证中间件 + 所有 CRUD 路由）
    .configure(routes::configure_routes)
    .configure(crate::load_balancing::configure_service_discovery_routes)
    .configure(crate::dynamic_rate_config::configure_dynamic_config_routes)
    .configure(routes::monitoring::configure_routes)
    .configure(routes::audit::configure_routes)
    // [P0修复] 注册音频对讲 WebSocket + REST 路由
    .configure(crate::protocols::jt1078_audio::websocket_audio::configure_audio_routes);

    // 前端静态文件服务
    let frontend_paths = vec![
        std::path::Path::new("frontend_static"),
        std::path::Path::new("dist"),
        std::path::Path::new("../My_client/dist"),
        std::path::Path::new("../../My_client/dist"),
    ];
    
    let mut frontend_dist = None;
    for path in &frontend_paths {
        if path.exists() {
            if let Ok(canonical) = path.canonicalize() {
                tracing::info!("Found frontend dist at: {:?}", canonical);
                frontend_dist = Some(canonical);
                break;
            }
        }
    }
    
    if let Some(frontend_dist) = frontend_dist {
        tracing::info!("Serving frontend from: {:?}", frontend_dist);
        
        let dist = frontend_dist.clone();
        let dist_root = frontend_dist.clone();
        
        // 统一的前端请求处理器 - 使用 HttpRequest 获取完整路径
        cfg.route(
            "/{_:.*}",
            web::get().to(move |req: web::HttpRequest| {
                let full_path = req.path().to_string();
                // 去掉前导 /
                let path_str = full_path.trim_start_matches('/').to_string();
                
                // API 路由直接返回 404
                if path_str.starts_with("api/") 
                    || path_str.starts_with("live/")
                    || path_str.starts_with("hls/")
                    || path_str.starts_with("ws/")
                    || path_str.starts_with("docs/")
                    || path_str.starts_with("metrics")
                    || path_str.starts_with("v1/")
                {
                    return actix_web::HttpResponse::NotFound().body("Not Found");
                }
                
                // 检查是否为静态资源（assets/ 路径）
                if path_str.starts_with("assets/") {
                    let file_path = dist.join(&path_str);
                    tracing::debug!("Serving asset: {:?} (exists={}, is_file={})", 
                        file_path, file_path.exists(), file_path.is_file());
                    if file_path.exists() && file_path.is_file() {
                        let ext = file_path.extension().and_then(|e| e.to_str()).unwrap_or("");
                        let content_type = match ext {
                            "js" => "application/javascript; charset=utf-8",
                            "css" => "text/css; charset=utf-8",
                            "svg" => "image/svg+xml",
                            "png" => "image/png",
                            "jpg" | "jpeg" => "image/jpeg",
                            "gif" => "image/gif",
                            "wasm" => "application/wasm",
                            "map" => "application/json",
                            "json" => "application/json",
                            "woff2" => "font/woff2",
                            "woff" => "font/woff",
                            "ico" => "image/x-icon",
                            _ => "application/octet-stream",
                        };
                        match std::fs::read(&file_path) {
                            Ok(bytes) => return actix_web::HttpResponse::Ok()
                                .content_type(content_type)
                                .body(bytes),
                            Err(e) => {
                                tracing::warn!("Failed to read asset {:?}: {}", file_path, e);
                                return actix_web::HttpResponse::InternalServerError().body("Read error");
                            }
                        }
                    } else {
                        tracing::warn!("Asset not found: {:?}", file_path);
                        return actix_web::HttpResponse::NotFound().body("File not found");
                    }
                }
                
                // [xiaoyu 集成] 非 assets 但真实存在的静态文件（如 xiaoyu.html）直接直出
                if !path_str.is_empty() && !path_str.contains("api/") {
                    let direct_file = dist.join(&path_str);
                    if direct_file.exists() && direct_file.is_file() {
                        tracing::debug!("Serving direct file: {:?}", direct_file);
                        let ext = direct_file.extension().and_then(|e| e.to_str()).unwrap_or("");
                        let content_type = match ext {
                            "html" => "text/html; charset=utf-8",
                            "js" => "application/javascript; charset=utf-8",
                            "css" => "text/css; charset=utf-8",
                            "svg" => "image/svg+xml",
                            "png" => "image/png",
                            "jpg" | "jpeg" => "image/jpeg",
                            "json" => "application/json",
                            "ico" => "image/x-icon",
                            _ => "application/octet-stream",
                        };
                        match std::fs::read(&direct_file) {
                            Ok(bytes) => return actix_web::HttpResponse::Ok()
                                .content_type(content_type)
                                .body(bytes),
                            Err(e) => {
                                tracing::warn!("Failed to read file {:?}: {}", direct_file, e);
                                return actix_web::HttpResponse::InternalServerError().body("Read error");
                            }
                        }
                    }
                }
                
                // 非 assets 路径：SPA fallback，返回 index.html
                let index = dist.join("index.html");
                async move {
                    match tokio::fs::read_to_string(&index).await {
                        Ok(content) => actix_web::HttpResponse::Ok()
                            .content_type("text/html; charset=utf-8")
                            .body(content),
                        Err(_) => actix_web::HttpResponse::NotFound().body("Not Found"),
                    }
                }
            }),
        );
        
        // 根路径返回 index.html
        cfg.route(
            "/",
            web::get().to(move || {
                let index = dist_root.join("index.html");
                async move {
                    match tokio::fs::read_to_string(&index).await {
                        Ok(content) => actix_web::HttpResponse::Ok()
                            .content_type("text/html; charset=utf-8")
                            .body(content),
                        Err(_) => actix_web::HttpResponse::NotFound().body("Not Found"),
                    }
                }
            }),
        );
    } else {
        tracing::warn!("Frontend dist not found. Tried: {:?}. Build frontend with: cd My_client && npm run build", frontend_paths);
    }

    Ok(())
}
