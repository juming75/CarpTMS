//! API Gateway module
//!
//! 统一 API 网关：认证、限流、熔断、路由分发
//!
//! ## v1.3 架构改进
//! - 已删除 ServerState，直接使用 ServiceContainer 注册服务
//! - 8 个服务分组 → 33 行 `.app_data()` 注册

use actix_web::middleware::Compress;
use actix_web::{web, App, HttpRequest, HttpResponse, HttpServer};
use once_cell::sync::Lazy;
use redis::Client as RedisClient;
use std::path::Path;
use std::sync::Arc;

// 全局共享 HTTP Client（复用连接池，避免每次请求新建 TCP+TLS 连接）
static SHARED_CLIENT: Lazy<reqwest::Client> = Lazy::new(|| {
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .pool_max_idle_per_host(20)
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36")
        .build()
        .expect("Failed to build shared HTTP client")
});

use crate::di::AppContainer;
use crate::errors::CircuitBreaker;
use crate::init::service_container::ServiceContainer;
use crate::middleware::rate_limiter::RateLimiterMiddleware;
use crate::routes::configure_routes;

/// API Gateway configuration
#[derive(Clone)]
pub struct ApiGatewayConfig {
    pub address: String,
    pub service_container: Arc<ServiceContainer>,
    pub redis_client: Arc<RedisClient>,
    pub circuit_breaker: Arc<CircuitBreaker>,
    pub monitoring_manager: Arc<crate::infrastructure::monitoring::MonitoringManager>,
    pub edge_service: Arc<crate::edge::EdgeComputingService>,
    #[cfg(feature = "simulated")]
    pub deployment_manager: Arc<crate::deployment::BlueGreenDeploymentManager>,
    pub sensor_aggregator: Arc<crate::sensors::SensorDataAggregator>,
    pub background_tasks: Arc<crate::background::BackgroundTaskManager>,
}

/// API Gateway service
pub struct ApiGateway {
    config: ApiGatewayConfig,
}

impl ApiGateway {
    pub fn new(config: ApiGatewayConfig) -> Self {
        Self { config }
    }

    /// P1: 启动服务器（优雅停机版），监听 SIGTERM/SIGINT，排空连接后退出
    /// Phase 4.2: AppContainer 统一注入 + ws_manager 从容器获取
    pub async fn start_graceful(&self) -> std::io::Result<()> {
        let config = self.config.clone();
        // [P0 播放鉴权] 跨所有 actix worker 共享同一个 TokenManager，
        // 避免 play_stream 生成令牌与 /live、/hls 校验使用不同实例导致 401
        let stream_token_manager = crate::video::stream_auth::create_token_manager(3600);

        // Phase 4.2: 构建统一 DI 容器
        let app_container = Arc::new(AppContainer::new(
            config.service_container.clone(),
            config.redis_client.clone(),
            config.circuit_breaker.clone(),
            config.monitoring_manager.clone(),
            config.edge_service.clone(),
            #[cfg(feature = "simulated")]
            config.deployment_manager.clone(),
            config.sensor_aggregator.clone(),
            config.background_tasks.clone(),
        ));

        // 实时数据缓存（api::cache 端点依赖），基于 Redis 连接池构建
        let realtime_cache_pool =
            crate::infrastructure::redis::RedisPool::new((*config.redis_client).clone())
                .await
                .map_err(|e| {
                    std::io::Error::new(
                        std::io::ErrorKind::Other,
                        format!("RedisPool init failed: {}", e),
                    )
                })?;
        let realtime_cache = Arc::new(crate::infrastructure::cache::RealtimeCache::new(Arc::new(
            realtime_cache_pool,
        )));
        // JT1078 设备管理器（video/jt1078 device 域端点，跨 worker 共享）
        let jt1078_device_manager = Arc::new(
            crate::video::jt1078::device::DeviceManager::new(Default::default()),
        );

        let server = HttpServer::new(move || {
            let redis_client = config.redis_client.clone();
            let circuit_breaker = config.circuit_breaker.clone();
            let c = config.service_container.clone();
            let monitoring_manager = config.monitoring_manager.clone();
            let allowed_origins = c.infra.config.security.allowed_origins.clone();
            let stream_token_manager = stream_token_manager.clone();
            let container = app_container.clone();
            let realtime_cache = realtime_cache.clone();
            let jt1078_device_manager = jt1078_device_manager.clone();

            App::new()
                // Phase 4.2 DI: 统一容器（所有服务 + infra 依赖的入口）
                .app_data(web::Data::new(container.clone()))
                // 实时数据缓存（api::cache 域端点）
                .app_data(web::Data::new(realtime_cache.clone()))
                // JT1078 设备管理器（video/jt1078 device 域端点）
                .app_data(web::Data::new(jt1078_device_manager.clone()))
                // AI 服务状态与 ML 直引用（feature = "ai"）
                .configure(|cfg: &mut web::ServiceConfig| {
                    #[cfg(feature = "ai")]
                    {
                        cfg.app_data(web::Data::from(c.ai_state.clone()));
                        cfg.app_data(web::Data::from(c.monitoring.ml.clone()));
                    }
                    #[cfg(not(feature = "ai"))]
                    let _ = cfg;
                })
                // === 基础设施 ===
                .app_data(web::Data::new(c.infra.pool.clone()))
                .app_data(web::Data::new(c.infra.ws_app_state.clone()))
                .app_data(web::Data::new(c.core.auth.clone()))
                .app_data(web::Data::new(c.core.user.clone()))
                .app_data(web::Data::new(c.core.role.clone()))
                .app_data(web::Data::new(c.core.department.clone()))
                .app_data(web::Data::new(c.core.organization.clone()))
                .app_data(web::Data::new(c.core.settings.clone()))
                .app_data(web::Data::new(c.core.openapi_platform.clone()))
                .app_data(web::Data::new(c.transportation.vehicle.clone()))
                .app_data(web::Data::new(c.transportation.driver.clone()))
                .app_data(web::Data::new(c.transportation.vehicle_group.clone()))
                .app_data(web::Data::new(c.transportation.dispatch.clone()))
                .app_data(web::Data::new(c.transportation.statistic.clone()))
                .app_data(web::Data::new(c.transportation.location.clone()))
                .app_data(web::Data::new(c.cargo.order.clone()))
                .app_data(web::Data::new(c.cargo.finance.clone()))
                .app_data(web::Data::new(c.iot.device.clone()))
                .app_data(web::Data::new(c.monitoring.alert.clone()))
                .app_data(web::Data::new(c.monitoring.audit_log.clone()))
                .app_data(web::Data::new(c.monitoring.audit_use_cases.clone()))
                .app_data(web::Data::new(c.monitoring.system_monitor.clone()))
                .app_data(web::Data::new(c.monitoring.ml.clone()))
                .app_data(web::Data::new(c.monitoring.ml_deployment.clone()))
                // simulated modules (blockchain/disaster_recovery) registered via .configure() below
                .app_data(web::Data::new(c.infra.enhanced_cache.clone()))
                .app_data(web::Data::new(c.bff.datasource_manager.clone()))
                .app_data(web::Data::new(c.bff.vehicle_aggregator.clone()))
                .app_data(web::Data::new(c.bff.report_service.clone()))
                .app_data(web::Data::new(c.bff.template_engine.clone()))
                .app_data(web::Data::new(c.integration.video.clone()))
                .app_data(web::Data::new(c.integration.sync.clone()))
                .app_data(web::Data::new(c.integration.calibration.clone()))
                .app_data(web::Data::new(c.integration.weighing_data.clone()))
                // Phase 1 (P0): 视频流输出管理器（HTTP-FLV / HLS）
                .app_data({
                    let vm = crate::video::VideoStreamManager::global();
                    web::Data::new(vm.flv_manager())
                })
                .app_data({
                    let vm = crate::video::VideoStreamManager::global();
                    web::Data::new(vm.hls_manager())
                })
                .app_data(web::Data::new(stream_token_manager.clone()))
                .app_data(web::Data::new(redis_client.clone()))
                .app_data(web::Data::new(circuit_breaker.clone()))
                .app_data(web::Data::new(monitoring_manager.clone()))
                // === 激活模块 ===
                .app_data(web::Data::new(config.edge_service.clone()))
                .app_data(web::Data::new(config.sensor_aggregator.clone()))
                .app_data(web::Data::new(config.background_tasks.clone()))
                // === 中间件链 ===
                .wrap(RateLimiterMiddleware::new(
                    crate::middleware::rate_limiter::RateLimiterConfig::default(),
                    redis_client.clone(),
                ))
                .wrap(crate::middleware::resource_limiter::resource_limiter_middleware())
                .wrap(crate::config::cors::build_cors(&allowed_origins))
                .wrap(crate::middleware::request_header::default_header_middleware())
                .wrap(crate::middleware::log_sanitizer::LogSanitizer::new())
                .wrap(crate::middleware::metrics::MetricsMiddleware::new())
                .wrap(crate::middleware::request_timeout::RequestTimeout::new(
                    std::time::Duration::from_secs(60),
                ))
                .wrap(Compress::default())
                .wrap(actix_web::middleware::Logger::default())
                .configure(configure_routes)
                // OpenAPI 契约：Swagger UI (/swagger-ui/) + 文档 (/api-docs/openapi.json)
                .configure(crate::docs::openapi::configure_swagger)
                // Phase 1 (P0): HTTP-FLV / HLS 视频流输出路由
                .service(
                    web::scope("/live")
                        .wrap(crate::video::stream_auth::StreamAuthMiddleware::new(
                            stream_token_manager.clone(),
                        ))
                        .configure(crate::video::distributors::configure_flv_routes),
                )
                .service(
                    web::scope("/hls")
                        .wrap(crate::video::stream_auth::StreamAuthMiddleware::new(
                            stream_token_manager.clone(),
                        ))
                        .configure(crate::video::distributors::configure_hls_routes),
                )
                .route("/osm-tiles/{path:.*}", web::get().to(proxy_osm_tile))
                .route("/assets/{path:.*}", web::get().to(serve_static_asset))
                .route("/favicon.svg", web::get().to(serve_favicon))
                .route("/favicon.ico", web::get().to(serve_favicon)) // 兼容浏览器默认请求，避免 Mixed Content 警告
                // 模拟模块 app_data 注入 (仅 simulated feature 启用时)
                .configure(|cfg: &mut web::ServiceConfig| {
                    #[cfg(feature = "simulated")]
                    {
                        let c = config.service_container.clone();
                        cfg.app_data(web::Data::new(c.monitoring.blockchain.clone()));
                        cfg.app_data(web::Data::new(c.infra.disaster_recovery.clone()));
                    }
                    #[cfg(not(feature = "simulated"))]
                    let _ = cfg;
                })
                .default_service(web::get().to(spa_fallback))
        })
        .bind(&config.address)?;

        // P1: 优雅停机 — spawn 后台运行 + 监听信号
        tokio::spawn(server.run());
        graceful_shutdown_signal().await;
        tracing::info!("Draining connections...");
        tokio::time::sleep(std::time::Duration::from_secs(30)).await;
        tracing::info!("Server shut down");
        Ok(())
    }

    pub async fn start(&self) -> std::io::Result<()> {
        let config = self.config.clone();
        // [P0 播放鉴权] 跨所有 actix worker 共享同一个 TokenManager
        let stream_token_manager = crate::video::stream_auth::create_token_manager(3600);

        // Phase 4.2: 构建统一 DI 容器
        let app_container = Arc::new(AppContainer::new(
            config.service_container.clone(),
            config.redis_client.clone(),
            config.circuit_breaker.clone(),
            config.monitoring_manager.clone(),
            config.edge_service.clone(),
            #[cfg(feature = "simulated")]
            config.deployment_manager.clone(),
            config.sensor_aggregator.clone(),
            config.background_tasks.clone(),
        ));

        // 实时数据缓存（api::cache 端点依赖），基于 Redis 连接池构建
        let realtime_cache_pool =
            crate::infrastructure::redis::RedisPool::new((*config.redis_client).clone())
                .await
                .map_err(|e| {
                    std::io::Error::new(
                        std::io::ErrorKind::Other,
                        format!("RedisPool init failed: {}", e),
                    )
                })?;
        let realtime_cache = Arc::new(crate::infrastructure::cache::RealtimeCache::new(Arc::new(
            realtime_cache_pool,
        )));
        // JT1078 设备管理器（video/jt1078 device 域端点，跨 worker 共享）
        let jt1078_device_manager = Arc::new(
            crate::video::jt1078::device::DeviceManager::new(Default::default()),
        );

        HttpServer::new(move || {
            let redis_client = config.redis_client.clone();
            let circuit_breaker = config.circuit_breaker.clone();
            let c = config.service_container.clone();
            let monitoring_manager = config.monitoring_manager.clone();
            let allowed_origins = c.infra.config.security.allowed_origins.clone();
            let stream_token_manager = stream_token_manager.clone();
            let container = app_container.clone();
            let realtime_cache = realtime_cache.clone();
            let jt1078_device_manager = jt1078_device_manager.clone();

            App::new()
                // Phase 4.2 DI: 统一容器入口
                .app_data(web::Data::new(container.clone()))
                // 实时数据缓存（api::cache 域端点）
                .app_data(web::Data::new(realtime_cache.clone()))
                // JT1078 设备管理器（video/jt1078 device 域端点）
                .app_data(web::Data::new(jt1078_device_manager.clone()))
                // AI 服务状态与 ML 直引用（feature = "ai"）
                .configure(|cfg: &mut web::ServiceConfig| {
                    #[cfg(feature = "ai")]
                    {
                        cfg.app_data(web::Data::from(c.ai_state.clone()));
                        cfg.app_data(web::Data::from(c.monitoring.ml.clone()));
                    }
                    #[cfg(not(feature = "ai"))]
                    let _ = cfg;
                })
                // === 基础设施 ===
                .app_data(web::Data::new(c.infra.pool.clone()))
                .app_data(web::Data::new(c.infra.ws_app_state.clone()))
                // === 核心服务 ===
                .app_data(web::Data::new(c.core.auth.clone()))
                .app_data(web::Data::new(c.core.user.clone()))
                .app_data(web::Data::new(c.core.role.clone()))
                .app_data(web::Data::new(c.core.department.clone()))
                .app_data(web::Data::new(c.core.organization.clone()))
                .app_data(web::Data::new(c.core.settings.clone()))
                .app_data(web::Data::new(c.core.openapi_platform.clone()))
                // === 运输服务 ===
                .app_data(web::Data::new(c.transportation.vehicle.clone()))
                .app_data(web::Data::new(c.transportation.driver.clone()))
                .app_data(web::Data::new(c.transportation.vehicle_group.clone()))
                .app_data(web::Data::new(c.transportation.dispatch.clone()))
                .app_data(web::Data::new(c.transportation.statistic.clone()))
                .app_data(web::Data::new(c.transportation.location.clone()))
                // === 货运服务 ===
                .app_data(web::Data::new(c.cargo.order.clone()))
                .app_data(web::Data::new(c.cargo.finance.clone()))
                // === IoT 服务 ===
                .app_data(web::Data::new(c.iot.device.clone()))
                // === 监控服务 ===
                .app_data(web::Data::new(c.monitoring.alert.clone()))
                .app_data(web::Data::new(c.monitoring.audit_log.clone()))
                .app_data(web::Data::new(c.monitoring.system_monitor.clone()))
                .app_data(web::Data::new(c.monitoring.ml.clone()))
                // === BFF 层 ===
                .app_data(web::Data::new(c.bff.datasource_manager.clone()))
                .app_data(web::Data::new(c.bff.vehicle_aggregator.clone()))
                .app_data(web::Data::new(c.bff.report_service.clone()))
                .app_data(web::Data::new(c.bff.template_engine.clone()))
                // === 集成服务 ===
                .app_data(web::Data::new(c.integration.video.clone()))
                .app_data(web::Data::new(c.integration.sync.clone()))
                .app_data(web::Data::new(c.integration.calibration.clone()))
                .app_data(web::Data::new(c.integration.weighing_data.clone()))
                // Phase 1 (P0): 视频流输出管理器（HTTP-FLV / HLS）
                .app_data({
                    let vm = crate::video::VideoStreamManager::global();
                    web::Data::new(vm.flv_manager())
                })
                .app_data({
                    let vm = crate::video::VideoStreamManager::global();
                    web::Data::new(vm.hls_manager())
                })
                .app_data(web::Data::new(stream_token_manager.clone()))
                // === 共享 ===
                .app_data(web::Data::new(redis_client.clone()))
                .app_data(web::Data::new(circuit_breaker.clone()))
                .app_data(web::Data::new(monitoring_manager.clone()))
                // === 激活模块 ===
                .app_data(web::Data::new(config.edge_service.clone()))
                .app_data(web::Data::new(config.sensor_aggregator.clone()))
                .app_data(web::Data::new(config.background_tasks.clone()))
                // === 中间件链（从内到外） ===
                .wrap(RateLimiterMiddleware::new(
                    crate::middleware::rate_limiter::RateLimiterConfig::default(),
                    redis_client.clone(),
                ))
                .wrap(crate::middleware::resource_limiter::resource_limiter_middleware())
                .wrap(crate::config::cors::build_cors(&allowed_origins))
                .wrap(crate::middleware::request_header::default_header_middleware())
                .wrap(crate::middleware::log_sanitizer::LogSanitizer::new())
                .wrap(crate::middleware::metrics::MetricsMiddleware::new())
                .wrap(crate::middleware::request_timeout::RequestTimeout::new(
                    std::time::Duration::from_secs(60),
                ))
                .wrap(Compress::default())
                .wrap(actix_web::middleware::Logger::default())
                // === 路由 + 静态资源 ===
                .configure(configure_routes)
                // OpenAPI 契约：Swagger UI (/swagger-ui/) + 文档 (/api-docs/openapi.json)
                .configure(crate::docs::openapi::configure_swagger)
                // Phase 1 (P0): HTTP-FLV / HLS 视频流输出路由
                .service(
                    web::scope("/live")
                        .wrap(crate::video::stream_auth::StreamAuthMiddleware::new(
                            stream_token_manager.clone(),
                        ))
                        .configure(crate::video::distributors::configure_flv_routes),
                )
                .service(
                    web::scope("/hls")
                        .wrap(crate::video::stream_auth::StreamAuthMiddleware::new(
                            stream_token_manager.clone(),
                        ))
                        .configure(crate::video::distributors::configure_hls_routes),
                )
                .route("/osm-tiles/{path:.*}", web::get().to(proxy_osm_tile))
                .route("/assets/{path:.*}", web::get().to(serve_static_asset))
                .route("/favicon.svg", web::get().to(serve_favicon))
                .route("/favicon.ico", web::get().to(serve_favicon)) // 兼容浏览器默认请求，避免 Mixed Content 警告
                .default_service(web::get().to(spa_fallback))
        })
        .bind(&config.address)?
        .run()
        .await
    }
}

// ============================================================
// 地图瓦片代理（解决HTTP页面加载HTTPS瓦片的混合内容问题）
// ============================================================

/// 代理OSM瓦片请求 → OpenStreetMap（HTTPS+HTTP双试）
#[utoipa::path(
    get,
    path = "/osm-tiles/{path}",
    tag = "Static",
    params(("path" = String, Path, description = "路径")),
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn proxy_osm_tile(path: web::Path<String>, req: HttpRequest) -> HttpResponse {
    // 先尝试HTTPS，失败后fallback到HTTP（部分网络环境HTTPS不通但HTTP通）
    match proxy_tile_request_with_headers(
        &path,
        "https://tile.openstreetmap.org",
        &req,
        Some(("User-Agent", "Mozilla/5.0 (compatible; CarpTMS/1.1)")),
        None,
    )
    .await
    {
        resp if resp.status().is_success() => resp,
        _ => {
            tracing::info!("[TileProxy] HTTPS failed, trying HTTP for OSM");
            proxy_tile_request_with_headers(
                &path,
                "http://tile.openstreetmap.org",
                &req,
                Some(("User-Agent", "Mozilla/5.0 (compatible; CarpTMS/1.1)")),
                None,
            )
            .await
        },
    }
}

/// 通用瓦片代理：转发到上游服务器，返回图片内容
/// 支持自定义HTTP头（解决天地图403 Referer检查等问题）
async fn proxy_tile_request_with_headers(
    path: &str,
    upstream_base: &str,
    req: &HttpRequest,
    extra_header1: Option<(&str, &str)>,
    extra_header2: Option<(&str, &str)>,
) -> HttpResponse {
    // 保留原始查询参数（天地图WMTS需要完整的query string）
    let query = req.query_string();
    let url = if query.is_empty() {
        format!("{}/{}", upstream_base, path)
    } else {
        format!("{}/{}?{}", upstream_base, path, query)
    };

    // 使用全局共享 Client（复用连接池，大幅提升瓦片加载速度）
    let mut request_builder = SHARED_CLIENT.get(&url);
    if let Some((k, v)) = extra_header1 {
        request_builder = request_builder.header(k, v);
    }
    if let Some((k, v)) = extra_header2 {
        request_builder = request_builder.header(k, v);
    }

    let cors_origin = std::env::var("CORS_ORIGIN").unwrap_or_else(|_| "*".to_string());

    match request_builder.send().await {
        Ok(response) => {
            if response.status().is_success() {
                match response.bytes().await {
                    Ok(bytes) => HttpResponse::Ok()
                        .content_type("image/png")
                        .insert_header(("Cache-Control", "public, max-age=86400"))
                        .insert_header(("Access-Control-Allow-Origin", cors_origin.as_str()))
                        .body(bytes.to_vec()),
                    Err(e) => {
                        tracing::warn!("[TileProxy] read body error from {}: {:?}", url, e);
                        HttpResponse::BadGateway().body("Failed to read tile data")
                    },
                }
            } else {
                tracing::warn!(
                    "[TileProxy] upstream returned {} for {}",
                    response.status(),
                    url
                );
                HttpResponse::BadGateway().body(format!("Upstream error: {}", response.status()))
            }
        },
        Err(e) => {
            tracing::warn!("[TileProxy] fetch error for {}: {:?}", url, e);
            HttpResponse::BadGateway().body(format!("Proxy error: {}", e))
        },
    }
}

// ============================================================
// 静态资源 + SPA fallback
// ============================================================

fn frontend_static_dir() -> String {
    if let Ok(dir) = std::env::var("FRONTEND_STATIC_DIR") {
        // 用户/部署明确指定，直接使用
        return dir;
    }

    // 未指定时，按优先级探测第一个存在的目录（单一使用，不复制不重复）：
    //   1) 服务器部署 & 本地 cargo run（位于 My_server/）：../My_client/dist
    //        服务器: D:\CarpTMS\My_server\ .. \My_client\dist → 正确
    //        本地  : My_server\ .. \My_client\dist → 与本地构建产物一致
    //   2) 若运行目录在项目根： ./My_client/dist
    //   3) 旧工作流/其他场景： ../frontend_static ./frontend_static ./dist
    let candidates = [
        "../My_client/dist",
        "./My_client/dist",
        "../../My_client/dist",
        "../frontend_static",
        "./frontend_static",
        "./dist",
    ];
    for c in candidates {
        let p = std::path::Path::new(c);
        if p.exists() && p.join("index.html").exists() {
            tracing::info!(
                "FRONTEND_STATIC_DIR not set; auto-detected frontend at: {:?}",
                p.canonicalize().unwrap_or_else(|_| p.to_path_buf())
            );
            return c.to_string();
        }
    }
    // 兜底：服务器部署约定路径（即使不存在，日志会明确报出）
    "../frontend_static".to_string()
}

fn mime_type_from_ext(ext: &str) -> &'static str {
    match ext {
        "js" => "application/javascript",
        "mjs" => "application/javascript",
        "css" => "text/css",
        "html" => "text/html; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "eot" => "application/vnd.ms-fontobject",
        "map" => "application/json",
        "webp" => "image/webp",
        _ => "application/octet-stream",
    }
}

#[utoipa::path(
    get,
    path = "/assets/{path}",
    tag = "Static",
    params(("path" = String, Path, description = "路径")),
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn serve_static_asset(path: web::Path<String>) -> HttpResponse {
    let file_path = path.into_inner();
    let dir = frontend_static_dir();
    let full_path = Path::new(&dir).join("assets").join(&file_path);

    if file_path.contains("..") {
        return HttpResponse::BadRequest().body("Invalid path");
    }

    match tokio::fs::read(&full_path).await {
        Ok(content) => {
            let ext = full_path.extension().and_then(|e| e.to_str()).unwrap_or("");
            let content_type = mime_type_from_ext(ext);
            HttpResponse::Ok()
                .content_type(content_type)
                .insert_header(("Cache-Control", "no-cache, no-store, must-revalidate"))
                .insert_header(("Pragma", "no-cache"))
                .insert_header(("Expires", "0"))
                .body(content)
        },
        Err(_) => HttpResponse::NotFound().body("File not found"),
    }
}

#[utoipa::path(
    get,
    path = "/favicon.svg",
    tag = "Static",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn serve_favicon() -> HttpResponse {
    let dir = frontend_static_dir();
    let favicon_path = Path::new(&dir).join("favicon.svg");

    match tokio::fs::read(&favicon_path).await {
        Ok(content) => HttpResponse::Ok()
            .content_type("image/svg+xml")
            .insert_header(("Cache-Control", "public, max-age=86400"))
            .body(content),
        Err(_) => HttpResponse::NotFound().body("Favicon not found"),
    }
}

pub async fn spa_fallback(req: HttpRequest) -> HttpResponse {
    let path = req.path().to_string();
    if path.starts_with("/api/") || path.starts_with("/ws/") {
        return HttpResponse::NotFound().json(serde_json::json!({
            "code": "NOT_FOUND",
            "message": format!("Resource not found: {}", path)
        }));
    }

    let dir = frontend_static_dir();

    // [xiaoyu 集成] 非 assets 但真实存在的静态文件（如 xiaoyu.html）直接直出。
    // 等价于 bootstrap/routes.rs 的 direct-file 分支；SPA fallback 只在文件不存在时兜底，
    // 否则 iframe 嵌入的 xiaoyu.html 等页面会被永远送回 index.html（首页）。
    let path_str = path.trim_start_matches('/').to_string();
    if !path_str.is_empty()
        && !path_str.starts_with("assets/")
        && !path_str.starts_with("api/")
        && !path_str.contains("..")
    {
        let direct_file = std::path::Path::new(&dir).join(&path_str);
        if direct_file.is_file() {
            let ext = direct_file.extension().and_then(|e| e.to_str()).unwrap_or("");
            let content_type = mime_type_from_ext(ext);
            if let Ok(content) = tokio::fs::read(&direct_file).await {
                return HttpResponse::Ok()
                    .content_type(content_type)
                    .insert_header(("Cache-Control", "no-cache, no-store, must-revalidate"))
                    .insert_header(("Pragma", "no-cache"))
                    .insert_header(("Expires", "0"))
                    .body(content);
            }
        }
    }

    let index_path = std::path::Path::new(&dir).join("index.html");

    match tokio::fs::read_to_string(&index_path).await {
        Ok(html) => HttpResponse::Ok()
            .content_type("text/html; charset=utf-8")
            // 禁用HTML缓存：每次部署后用户必须获取最新index.html（引用新的JS/CSS hash文件名）
            .insert_header(("Cache-Control", "no-cache, no-store, must-revalidate"))
            .insert_header(("Pragma", "no-cache"))
            .insert_header(("Expires", "0"))
            .body(html),
        Err(_) => HttpResponse::NotFound().json(serde_json::json!({
            "code": "NOT_FOUND",
            "message": format!("Frontend not found at {}", index_path.display())
        })),
    }
}

pub fn configure_api_gateway_routes(cfg: &mut web::ServiceConfig) {
    cfg.route(
        "/gateway/health",
        web::get().to(|| async { HttpResponse::Ok().body("API Gateway is healthy") }),
    );
}

// ============================================================
// P1: 优雅停机信号
// ============================================================

async fn graceful_shutdown_signal() {
    use tokio::signal;

    #[cfg(unix)]
    {
        let ctrl_c = async {
            match signal::ctrl_c().await {
                Ok(()) => {},
                Err(e) => tracing::warn!("Failed to install Ctrl+C handler: {}", e),
            }
        };

        let terminate = async {
            match signal::unix::signal(signal::unix::SignalKind::terminate()) {
                Ok(mut sig) => {
                    sig.recv().await;
                },
                Err(e) => tracing::warn!("Failed to install SIGTERM handler: {}", e),
            }
        };

        tokio::select! {
            _ = ctrl_c => {
                tracing::info!("Received SIGINT (Ctrl+C)");
            }
            _ = terminate => {
                tracing::info!("Received SIGTERM");
            }
        }
    }

    #[cfg(not(unix))]
    {
        // ★ [Windows 稳定性修复] 仅在进程有控制台时安装 Ctrl-C
        use std::io::IsTerminal;
        if std::io::stdin().is_terminal() {
            tracing::info!("[api-gateway] Windows: Console attached, installing Ctrl-C handler");
            match signal::ctrl_c().await {
                Ok(()) => tracing::info!("Received SIGINT (Ctrl+C)"),
                Err(e) => tracing::warn!("Failed to install Ctrl+C handler: {}", e),
            }
        } else {
            tracing::info!("[api-gateway] Windows: No console (service mode), Ctrl-C disabled.");
            // 服务模式下不监听 ctrl_c，避免误触发立即退出
            std::future::pending::<()>().await;
        }
    }
}


/// favicon.ico 兼容入口（转发到 serve_favicon，同 handler 多契约路径）
#[utoipa::path(
    get,
    path = "/favicon.ico",
    tag = "Static",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn serve_favicon_ico() -> impl actix_web::Responder {
    serve_favicon().await
}
