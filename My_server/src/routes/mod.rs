//! / 路由模块,负责管理所有API路由
#[cfg(debug_assertions)]
use actix::StreamHandler;
#[cfg(debug_assertions)]
use actix_web::HttpRequest;
use actix_web::{error, web, HttpMessage, HttpResponse};
#[cfg(debug_assertions)]
use actix_web_actors::ws;
use actix_web_httpauth::middleware::HttpAuthentication;

// 导出子路由模块
pub mod adapter;
pub mod clean_vehicles;
#[cfg(feature = "simulated")]
pub mod deployment;
#[cfg(feature = "simulated")]
pub mod disaster_recovery;
pub mod jobs;
pub mod pagination; // 分页工具模块
pub mod port_status;
pub mod protocol;
pub mod reports;
pub mod reports_extended;
pub mod sync;
// 业务域子目录
pub mod admin;
pub mod cargo;
pub mod device;
pub mod map;
pub mod media;
pub mod organization;
pub mod security;
pub mod system;
pub mod transportation;

use crate::gateway::websocket_server;
use crate::health::handlers::{health_check, liveness_check, metrics_endpoint, readiness_check};

// 从请求中提取 token：优先从 HttpOnly cookie，fallback 到 Authorization header
pub fn extract_token_from_request(req: &actix_web::dev::ServiceRequest) -> Option<String> {
    // 1. 从 HttpOnly cookie 读取（推荐方式）
    if let Some(cookie) = req.cookie("access_token") {
        let token = cookie.value().trim();
        if !token.is_empty() {
            tracing::debug!(
                "从Cookie获取到access_token: {}",
                &token[..std::cmp::min(20, token.len())]
            );
            return Some(token.to_string());
        }
    } else {
        tracing::debug!("Cookie中没有找到access_token");
    }

    // 2. Fallback：从 Authorization header 读取
    if let Some(auth_header) = req.headers().get("Authorization") {
        if let Ok(auth_value) = auth_header.to_str() {
            if let Some(token) = auth_value.strip_prefix("Bearer ") {
                tracing::debug!(
                    "从Authorization header获取到token: {}",
                    &token[..std::cmp::min(20, token.len())]
                );
                return Some(token.to_string());
            } else {
                tracing::debug!("Authorization header格式不正确: {}", auth_value);
            }
        }
    } else {
        tracing::debug!("请求中没有Authorization header");
    }

    None
}

/// 检查路径是否在认证白名单中（精确匹配或前缀+分隔符匹配）
/// 防止 /api/auth/login-evil 这类恶意路径绕过认证
pub fn is_auth_whitelisted_path(path: &str) -> bool {
    let auth_whitelist = [
        "/api/auth/login",
        "/api/auth/refresh",
        "/api/auth/logout",
        "/api/auth/change-password",
    ];
    for whitelisted in &auth_whitelist {
        if path == *whitelisted
            || path
                .strip_prefix(whitelisted)
                .map(|suffix| suffix.is_empty() || suffix.starts_with('/') || suffix.starts_with('?'))
                .unwrap_or(false)
        {
            return true;
        }
    }
    false
}

// JWT 验证器 - 使用 with_fn + Option<BearerAuth> 注册（不强制要求 Authorization Header）
pub async fn jwt_validator(
    req: actix_web::dev::ServiceRequest,
    _credentials: Option<actix_web_httpauth::extractors::bearer::BearerAuth>,
) -> Result<actix_web::dev::ServiceRequest, (actix_web::Error, actix_web::dev::ServiceRequest)> {
    // 关键修复: 跳过认证端点(登录/刷新/登出/修改密码)的JWT验证
    // 避免旧的过期Cookie导致登录请求返回401
    let path = req.path();
    if is_auth_whitelisted_path(path) {
        tracing::debug!("JWT验证 - 跳过认证端点: {}", path);
        return Ok(req);
    }

    // 调试级日志，避免生产环境泄露敏感头信息
    tracing::debug!("JWT验证 - 请求路径: {}", req.path());
    if let Some(cookies_header) = req.headers().get("Cookie") {
        let raw = cookies_header.to_str().unwrap_or("无法解析");
        // 脱敏：只显示前16字符 + ...，避免完整token入日志
        let masked: String = raw.chars().take(16).collect::<String>() + if raw.len() > 16 { "..." } else { "" };
        tracing::debug!("JWT验证 - Cookie头(脱敏): {}", masked);
    } else {
        tracing::debug!("JWT验证 - Cookie头: 不存在");
    }

    if let Some(auth_header) = req.headers().get("Authorization") {
        let raw = auth_header.to_str().unwrap_or("无法解析");
        let masked: String = raw.chars().take(20).collect::<String>() + if raw.len() > 20 { "..." } else { "" };
        tracing::debug!("JWT验证 - Authorization头(脱敏): {}", masked);
    } else {
        tracing::debug!("JWT验证 - Authorization头: 不存在");
    }

    // 支持从 Cookie 或 Authorization header 获取 token
    let token = match extract_token_from_request(&req) {
        Some(t) => t,
        None => {
            tracing::warn!("认证失败: 缺少认证凭证（Cookie 或 Authorization 头）");
            return Err((
                error::ErrorUnauthorized("缺少认证凭证（Cookie 或 Authorization 头）"),
                req,
            ));
        },
    };

    match crate::utils::jwt::verify_token_async(&token).await {
        Ok(claims) => {
            tracing::debug!(
                "JWT验证成功 - 用户ID: {}, 角色: {}",
                claims.sub,
                claims.role
            );
            req.extensions_mut().insert(claims);
            Ok(req)
        },
        Err(e) => {
            tracing::warn!("JWT验证失败: {}", e);
            Err((error::ErrorUnauthorized(format!("无效的token: {}", e)), req))
        },
    }
}

#[cfg(debug_assertions)]
fn add_test_routes(cfg: &mut web::ServiceConfig) {
    cfg.route("/ws/test", web::get().to(test_ws_route))
        .route("/ws/simple", web::get().to(simple_websocket_test_route));
}

#[cfg(debug_assertions)]
async fn test_ws_route() -> HttpResponse {
    tracing::info!("Test WS route called!");
    HttpResponse::Ok().body("WS route is working!")
}

#[cfg(debug_assertions)]
async fn simple_websocket_test_route(
    req: HttpRequest,
    stream: web::Payload,
) -> Result<HttpResponse, actix_web::Error> {
    tracing::info!("Simple WebSocket test route called!");
    ws::start(SimpleWsSession, &req, stream)
}

#[cfg(debug_assertions)]
struct SimpleWsSession;

#[cfg(debug_assertions)]
impl actix::Actor for SimpleWsSession {
    type Context = ws::WebsocketContext<Self>;
}

#[cfg(debug_assertions)]
impl StreamHandler<Result<ws::Message, ws::ProtocolError>> for SimpleWsSession {
    fn handle(&mut self, msg: Result<ws::Message, ws::ProtocolError>, ctx: &mut Self::Context) {
        match msg {
            Ok(ws::Message::Ping(msg)) => ctx.pong(&msg),
            Ok(ws::Message::Text(text)) => ctx.text(text),
            Ok(ws::Message::Binary(bin)) => ctx.binary(bin),
            _ => (),
        }
    }
}

// 路由配置函数

pub fn configure_routes(cfg: &mut web::ServiceConfig) {
    cfg
        .route("/api/health", web::get().to(health_check))
        .route("/api/health/ready", web::get().to(readiness_check))
        .route("/api/health/live", web::get().to(liveness_check))
        .route("/api/health/pool", web::get().to(crate::health::handlers::pool_stats))
        .route("/metrics", web::get().to(metrics_endpoint))
        // 服务总线状态（无需认证，方便运维诊断）
        .route("/api/service-bus/status", web::get().to(service_bus_status))
        .route("/api/service-bus/services", web::get().to(service_bus_services))
        // 认证路由（login/refresh/logout/change-password）
        // 注意: configure_auth_scope 内部已自带 /api/auth scope，此处不可再包一层，
        // 否则会注册成 /api/auth/api/auth/login 导致前端 /api/auth/login 404
        .configure(security::configure_auth_scope);

    // 组织品牌配置 - GET 公开访问（登录页展示），PUT 需要认证
    cfg.route(
        "/api/settings/org-config",
        web::get().to(system::settings::get_org_config),
    );

    // Phase4-A3: API 版本发现端点（无需认证）
    cfg.configure(system::api_version::configure_api_version_routes);

    // Phase4-C4: SLI/SLO 状态端点（无需认证，运维诊断用）
    cfg.configure(system::sli_status::configure_sli_routes);

    // 测试路由 - 仅在开发/调试模式可用，生产构建自动排除
    #[cfg(debug_assertions)]
    cfg.configure(add_test_routes);

    cfg
        .route(
            "/ws",
            web::get().to(websocket_server::websocket_index_route),
        )
        // 视频 WebSocket 路由（使用顶层 video 模块的 ws_handler）
        .configure(crate::video::ws_handler::configure_video_ws_routes)
        // 视频 REST + WebRTC 信令路由
        .configure(media::configure_media_routes)
        // [P0修复] FLV 流分发路由（/live/{stream_id}.flv，与前端play_url严格对齐）
        .configure(crate::video::distributors::configure_flv_routes)
        // [P0修复] HLS 流分发路由（/hls/{stream_id}/index.m3u8 + .ts 分片）
        .configure(crate::video::distributors::configure_hls_routes)
        // JT1078 命令交互路由
        .configure(crate::video::jt1078::commands::configure_jt1078_command_routes)
        // ONVIF/RTSP 设备发现与流接入路由
        .configure(media::onvif_rtsp::configure_onvif_rtsp_routes)
        // 天地图瓦片代理（解决云服务器无法直连外部CDN的问题）
        .configure(map::tianditu_proxy::configure_tianditu_proxy)
        // GPS实时位置路由（无需认证，地图展示用）
        .configure(transportation::gps::configure_gps_routes)
        // 轨迹跟踪与回放路由（tracking.vue 7个API端点）
        .configure(transportation::tracking::configure_tracking_routes)
        // 本地地图文件服务路由
        .configure(crate::map_service::configure_routes)
        // 服务发现路由 (load_balancing 模块提供)
        .configure(crate::load_balancing::configure_service_discovery_routes)
        // 动态速率限制配置路由
        .configure(system::dynamic_rate_config::configure_dynamic_config_routes)
        // 系统监控/切换路由（原仅存在于未编译的 bootstrap 引用，激活挂载）
        .configure(system::monitoring::configure_routes)
        // JT1078 设备管理路由（scope /api/v1/jt1078，原孤儿 configure 激活）
        .configure(crate::video::jt1078::device::configure_device_routes)
        // === /api scope（唯一认证业务挂载；/api/v1 别名 scope 已收敛移除，
        //     前端零 /api/v1 直调，版本协商由 X-API-Version 中间件继续提供）===
        .service(
            web::scope("/api")
                // 服务状态路由(允许 guest 访问)
                .route(
                    "/services/status",
                    web::get().to(system::services::get_services_status),
                )
                // 端口状态监控路由(允许 guest 访问，调试用)
                .configure(port_status::configure_port_status_routes)
                // 协议管理路由
                .configure(protocol::configure_protocol_routes)
                // JT808 指令路由
                .configure(device::jt808_command::configure_jt808_command_routes)
                // OpenAPI 车辆查询路由（对外接口，无需认证）
                .configure(admin::openapi_vehicles::configure_openapi_vehicles_routes)
                // OpenAPI 平台测试连接（无需认证，用于前端测试）
                .route("/openapi/platforms/{id}/test", web::post().to(admin::openapi_platforms::test_platform_connection))
                // 需要认证的业务路由
                .configure(configure_authenticated_business_routes),
        );

    // BFF 路由 — 前端专用数据聚合层（解决问题4: 前后端解耦）
    cfg.configure(crate::bff::routes::configure_bff_routes);

    // AI 域路由（ML/自适应/Qwen，scope /api/ai，原孤儿 configure 激活；feature = "ai"）
    #[cfg(feature = "ai")]
    cfg.configure(crate::ai::routes::configure_ai_routes);
}

/// 认证业务路由（唯一挂载于 `/api` scope）
///
/// 原 `/api/v1` 别名双挂已收敛移除（前端零 /api/v1 直调，
/// 契约与前端统一以 /api 为唯一事实源）。
fn configure_authenticated_business_routes(cfg: &mut web::ServiceConfig) {
    cfg.service(
        web::scope("")
            // JWT认证中间件 - 支持Cookie和Header双模式认证
            .wrap(HttpAuthentication::with_fn(jwt_validator))
            // 运输域路由（车辆/车组/司机/位置）
            .configure(transportation::configure_transportation_routes)
            // 货物域路由（订单/财务/称重/标定）
            .configure(cargo::configure_cargo_routes)
            // 系统域路由（报警/统计/仪表盘/服务控制/监控/FeatureFlags/设置）
            .configure(system::configure_system_routes)
            // 组织品牌配置 PUT - 需要认证
            .route("/settings/org-config", web::put().to(system::settings::update_org_config))
            // 报表管理路由(用户级权限)
            .configure(reports::configure_report_routes)
            // 扩展报表路由（reports/*.vue 子报表页契约：超速/超载/运营/区域/作业/文件记录）
            .configure(reports_extended::configure_report_extended_routes)
            // 组织域路由（组织/部门/角色/用户/设置/模板）
            .configure(organization::configure_organization_routes)
            // OpenAPI 平台管理路由
            .configure(admin::openapi_platforms::configure_openapi_platforms_routes)
            // OpenAPI 加载点路由
            .configure(admin::openapi_loading_points::configure_loading_points_routes)
            // 地图服务路由（无需认证）
            .configure(map::map_service::configure_map_routes)
            // 数据同步路由(用户级权限)
            .route("/sync/execute", web::post().to(sync::execute_sync))
            .route(
                "/sync/status/{sync_id}",
                web::get().to(sync::get_sync_status),
            )
            .route("/sync/history", web::get().to(sync::get_sync_history))
            .route("/sync/cancel/{sync_id}", web::post().to(sync::cancel_sync))
            .route("/sync/history", web::delete().to(sync::clean_sync_history))
            // 工作管理路由
            .configure(jobs::configure_jobs_routes)
            // 设备域路由（设备/事件/JT808指令）
            .configure(device::configure_device_routes)
            // API 域路由（报警/实时缓存/传感器/轨迹，原 src/api 孤儿模块激活）
            .configure(crate::api::configure_api_routes)
            // 边缘计算路由(用户级权限)
            .service(crate::edge::routes::configure_edge_routes())
            // 统一调度路由
            .configure(crate::dispatch::routes::configure_dispatch_routes)
            // 安全 SIEM 路由
            .configure(security::security_siem::configure_security_siem_routes)
            // 机器学习服务路由（需认证）
            .service(crate::ml::routes::configure_ml_routes())
            // 模拟模块路由 (blockchain / disaster_recovery / deployment，需 `simulated` feature)
            .configure(|cfg: &mut web::ServiceConfig| {
                #[cfg(feature = "simulated")]
                {
                    cfg.service(crate::blockchain::routes::configure_blockchain_routes());
                    cfg.service(crate::disaster_recovery::routes::configure_disaster_recovery_routes());
                    cfg.configure(disaster_recovery::configure_dr_routes);
                    cfg.configure(deployment::configure_deployment_routes);
                }
                #[cfg(not(feature = "simulated"))]
                let _ = cfg;
            })
            // 缓存统计路由（需认证，仅管理员可操作）
            .route("/cache/stats", web::get().to(get_cache_stats))
            // 基准测试路由 — 仅开发/调试构建挂载，生产构建自动排除
            // （与 add_test_routes 同一 debug_assertions 门控模式）
            .configure(|cfg: &mut web::ServiceConfig| {
                #[cfg(debug_assertions)]
                {
                    cfg.route("/benchmark/http", web::post().to(run_http_benchmark));
                    cfg.route("/benchmark/jt1078", web::post().to(run_jt1078_simulation));
                }
                #[cfg(not(debug_assertions))]
                let _ = cfg;
            })
            // 自愈引擎路由（需认证，仅管理员可操作）
            .route("/selfheal/status", web::get().to(crate::infrastructure::self_heal::get_self_heal_status))
            .route("/selfheal/config", web::put().to(crate::infrastructure::self_heal::update_self_heal_config))
            .route("/selfheal/recover", web::post().to(crate::infrastructure::self_heal::trigger_manual_recovery))
            .route("/selfheal/watchdog/status", web::get().to(crate::infrastructure::self_heal::get_watchdog_status))
            // P1: 协议管理路由（需认证，仅管理员可操作）
            .configure(admin::admin_protocol::configure_admin_protocol_routes)
            // 系统监控大屏路由（/api/admin/metrics, /stream-monitor, /logs）
            .configure(admin::system_monitor::configure_system_monitor_routes)
            // 一键诊断抓包路由（需认证，仅管理员可操作）
            .configure(admin::diagnostic::configure_diagnostic_routes),
    );
}

// ============================================================
// 服务总线状态端点（解决问题3&5: 服务发现接入主流程）
// ============================================================

/// 服务总线健康状态（无需认证，运维诊断用）
#[utoipa::path(
    get,
    path = "/api/service-bus/status",
    tag = "System",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn service_bus_status() -> HttpResponse {
    HttpResponse::Ok().json(serde_json::json!({
        "status": "ok",
        "mode": "monolith_ddd",
        "description": "Platform ServiceBus is running in LocalServiceBus mode. All services are in-process.",
        "services": "Use /api/service-bus/services for detailed service list"
    }))
}

/// 服务总线中的服务列表
#[utoipa::path(
    get,
    path = "/api/service-bus/services",
    tag = "System",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn service_bus_services() -> HttpResponse {
    HttpResponse::Ok().json(serde_json::json!({
        "services": [
            {"group": "core", "services": ["auth", "user", "role", "department", "organization", "settings", "openapi_platform"]},
            {"group": "transportation", "services": ["vehicle", "driver", "vehicle_group", "dispatch", "statistics", "location"]},
            {"group": "cargo", "services": ["order", "finance"]},
            {"group": "iot", "services": ["device"]},
            {"group": "monitoring", "services": ["alert", "audit_log", "system_monitor", "ml", "ml_deployment", "ai", "blockchain"]},
            {"group": "bff", "services": ["datasource", "vehicle_aggregator", "report", "template_engine"]},
            {"group": "integration", "services": ["video", "sync", "calibration", "weighing_data", "benchmark"]},
            {"group": "infrastructure", "services": ["disaster_recovery", "enhanced_cache"]}
        ],
        "total_services": 34,
        "mode": "monolith_ddd"
    }))
}

/// 获取缓存统计信息（需认证，仅管理员可操作）
#[utoipa::path(
    get,
    path = "/api/cache/stats",
    tag = "Cache",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_cache_stats(
    enhanced_cache: web::Data<crate::cache::EnhancedCacheManager>,
) -> HttpResponse {
    let stats = enhanced_cache.get_stats().await;
    HttpResponse::Ok().json(stats)
}

/// HTTP 基准测试请求参数
#[derive(Debug, serde::Deserialize)]
pub struct HttpBenchmarkRequest {
    pub target_url: String,
    pub concurrency: Option<usize>,
    pub total_requests: Option<usize>,
    pub request_interval_ms: Option<u64>,
}

/// 执行 HTTP 基准测试（需认证，仅管理员可操作）
#[utoipa::path(
    post,
    path = "/api/benchmark/http",
    tag = "Benchmark",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn run_http_benchmark(req: web::Json<HttpBenchmarkRequest>) -> HttpResponse {
    let runner = crate::video::bench::BenchmarkRunner::new(
        req.concurrency.unwrap_or(50),
        req.total_requests.unwrap_or(500),
    )
    .with_interval(req.request_interval_ms.unwrap_or(20));

    let report = runner.run_http_benchmark(&req.target_url).await;
    HttpResponse::Ok().json(report)
}

/// JT1078 模拟请求参数
#[derive(Debug, serde::Deserialize)]
pub struct Jt1078SimRequest {
    pub target_addr: String,
    pub terminal_no: Option<String>,
    pub duration_secs: Option<u64>,
    pub fps: Option<u32>,
    pub concurrency: Option<usize>,
}

/// 执行 JT1078 流量模拟（需认证，仅管理员可操作）
#[utoipa::path(
    post,
    path = "/api/benchmark/jt1078",
    tag = "Benchmark",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn run_jt1078_simulation(req: web::Json<Jt1078SimRequest>) -> HttpResponse {
    let runner = crate::video::bench::BenchmarkRunner::new(req.concurrency.unwrap_or(1), 1);

    let terminal_no = req
        .terminal_no
        .clone()
        .unwrap_or_else(|| "sim-device-001".to_string());
    let report = runner
        .run_jt1078_simulator(
            &req.target_addr,
            &terminal_no,
            req.duration_secs.unwrap_or(60),
            req.fps.unwrap_or(25),
        )
        .await;

    HttpResponse::Ok().json(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    // ========== P0 修复回归测试：JWT 白名单路径校验 ==========

    #[test]
    fn test_exact_whitelist_match() {
        assert!(is_auth_whitelisted_path("/api/auth/login"));
        assert!(is_auth_whitelisted_path("/api/auth/refresh"));
        assert!(is_auth_whitelisted_path("/api/auth/logout"));
        assert!(is_auth_whitelisted_path("/api/auth/change-password"));
    }

    #[test]
    fn test_prefix_with_slash_separated() {
        // 合法：前缀 + / 开头的子路径
        assert!(is_auth_whitelisted_path("/api/auth/login/"));
        assert!(is_auth_whitelisted_path("/api/auth/refresh/callback"));
    }

    #[test]
    fn test_prefix_with_query_string() {
        // 合法：前缀 + ? 查询参数
        assert!(is_auth_whitelisted_path("/api/auth/login?redirect=/home"));
        assert!(is_auth_whitelisted_path("/api/auth/logout?reason=expired"));
    }

    #[test]
    fn test_evil_path_not_whitelisted() {
        // 漏洞重现：/api/auth/login-evil 在修复前可通过 starts_with 绕过
        assert!(!is_auth_whitelisted_path("/api/auth/login-evil"));
        assert!(!is_auth_whitelisted_path("/api/auth/loginspoof"));
        assert!(!is_auth_whitelisted_path("/api/auth/refreshhijack"));
    }

    #[test]
    fn test_similar_but_different_paths() {
        // 路径前缀相似但不匹配白名单
        assert!(!is_auth_whitelisted_path("/api/auth/register"));
        assert!(!is_auth_whitelisted_path("/api/auth/verify"));
        assert!(!is_auth_whitelisted_path("/api/v2/auth/login"));
        assert!(!is_auth_whitelisted_path("/api/authx/login"));
    }

    #[test]
    fn test_completely_unrelated_paths() {
        assert!(!is_auth_whitelisted_path("/api/vehicles"));
        assert!(!is_auth_whitelisted_path("/api/v1/reports/speeding"));
        assert!(!is_auth_whitelisted_path("/health"));
        assert!(!is_auth_whitelisted_path("/"));
        assert!(!is_auth_whitelisted_path(""));
    }

    #[test]
    fn test_substring_not_whitelisted() {
        // contains() 也不应误匹配
        assert!(!is_auth_whitelisted_path("/api/v1/some/api/auth/login/embedded"));
    }
}
