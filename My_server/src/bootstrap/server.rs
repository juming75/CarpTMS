//! /! HTTP服务器启动模块

use actix_web::{web, App};
use tracing::info;
use num_cpus;
use std::sync::Arc;

use super::{
    config::AppConfig,
    services::ApplicationState,
    routes::configure_app_routes,
};

/// 配置CORS - 从配置动态加载允许的来源（v2.0: 兼容生产环境）
fn configure_cors(allowed_origins: &[String]) -> actix_cors::Cors {
    let allowed_origins_owned: Vec<String> = allowed_origins.to_vec();

    if allowed_origins_owned.is_empty() {
        tracing::warn!(
            "[CORS] No origins configured! Using default whitelist."
        );
    }

    // 默认允许的来源（开发/测试环境 + 服务器IP）
    let server_host = std::env::var("SERVER_HOST").unwrap_or_else(|_| "127.0.0.1".to_string());
    let default_origins = [
        "http://localhost:5173",
        "http://127.0.0.1:5173",
        "http://localhost:8082",
        "http://127.0.0.1:8082",
    ];

    // 合并默认 origins、SERVER_HOST 和配置的 origins
    let mut all_origins: Vec<String> = default_origins.iter().map(|s| s.to_string()).collect();
    all_origins.push(format!("http://{}:8082", server_host));
    all_origins.push(format!("http://{}", server_host));
    all_origins.push(format!("https://{}:8082", server_host));
    all_origins.push(format!("https://{}", server_host));
    all_origins.extend(allowed_origins_owned);

    actix_cors::Cors::default()
        .allowed_methods(["GET", "POST", "PUT", "DELETE", "OPTIONS"])
        .allowed_headers([
            "Authorization",
            "Content-Type",
            "Accept",
            "Origin",
            "X-Request-ID",
            "X-CSRF-Token",
        ])
        .expose_headers(["Content-Length", "X-Requested-With", "X-Request-ID", "X-CSRF-Token", "Set-Cookie"])
        .max_age(3600)
        .supports_credentials()
        .allowed_origin_fn(move |origin, _req| {
            let origin_str = origin.as_bytes();
            // 允许所有 localhost Origins
            if origin_str.starts_with(b"http://localhost")
                || origin_str.starts_with(b"http://127.0.0.1")
                || origin_str.starts_with(b"http://[::1]")
            {
                return true;
            }
            // 允许所有内网IP
            if origin_str.starts_with(b"http://192.168.")
                || origin_str.starts_with(b"http://10.")
                || origin_str.starts_with(b"http://172.16.")
                || origin_str.starts_with(b"http://172.17.")
                || origin_str.starts_with(b"http://172.18.")
                || origin_str.starts_with(b"http://172.19.")
                || origin_str.starts_with(b"http://172.2")
                || origin_str.starts_with(b"http://172.30.")
                || origin_str.starts_with(b"http://172.31.")
            {
                return true;
            }
            // 允许公网IP访问（云服务器通过公网IP访问自身）
            if origin_str.starts_with(b"http://") && origin_str.len() > 7 {
                let rest = &origin_str[7..];
                if rest.iter().all(|b| b.is_ascii_digit() || *b == b'.' || *b == b':') {
                    return true;
                }
            }
            // 允许配置的 origins
            for allowed in &all_origins {
                if origin_str == allowed.as_bytes() {
                    return true;
                }
            }
            tracing::warn!("[CORS] Rejected origin: {:?}", origin_str);
            false
        })
}

/// 配置中间件
fn configure_middleware(allowed_origins: &[String]) -> impl actix_web::dev::Middleware {
    use carptms::middleware;

    (
        middleware::rate_limiter::RateLimiterMiddleware::default(),
        middleware::csrf_protection::csrf_middleware(),
        middleware::audit_logger::AuditLogger::default(),
        middleware::request_logger::RequestLogger::new(),
        actix_web::middleware::Logger::default(),
        configure_cors(allowed_origins),  // 动态CORS
        middleware::circuit_breaker::CircuitBreakerMiddleware::default(),
        middleware::request_header::default_header_middleware(),
        middleware::metrics::MetricsMiddleware::new(),
    )
}

/// 创建并配置HTTP应用
pub fn create_app(
    state: ApplicationState,
    redis_client: Arc<redis::Client>,
    config: &crate::config::unified::UnifiedConfig,
) -> App<
    impl actix_web::dev::ServiceFactory<
        actix_web::dev::ServiceRequest,
        Config = (),
        Error = actix_web::Error,
        InitError = (),
    >,
> {
    App::new()
        .app_data(web::Data::new(state.pool.clone()))
        .wrap(configure_middleware(&config.security.allowed_origins))
        .configure(|cfg| configure_app_routes(cfg, state))
}

/// 启动HTTP服务器
pub async fn start_server(
    config: AppConfig,
    state: ApplicationState,
) -> std::io::Result<()> {
    let host = config.server.host;
    let port = config.server.port;
    let server_address = format!("{}:{}", host, port);

    let protocol = if config.server.security.enable_tls {
        "https"
    } else {
        "http"
    };

    tracing::info!(protocol = %protocol, address = %server_address, "Starting server");
    info!("Starting server at {}://{}", protocol, server_address);

    tracing::debug!(address = %server_address, "Binding server to address");

    // 创建应用
    let app = create_app(state, config.redis_client, &config.config);

    // 绑定服务器
    let server = actix_web::HttpServer::new(move || app.clone())
        .workers(num_cpus::get()) // Use number of CPU cores for worker threads
        .bind(&server_address)?

    tracing::info!(address = %server_address, "Successfully bound server to address");
    info!("Successfully bound server to address: {}", server_address);

    tracing::info!("Starting server...");
    info!("Starting server...");

    // 配置优雅关闭
    let server = server
        .shutdown_timeout(30) // 设置30秒的关闭超时
        .run();

    // 等待信号以优雅关闭服务器
    let graceful = server.handle().clone();
    actix_rt::spawn(async move {
        #[cfg(unix)]
        {
            // 等待SIGINT或SIGTERM信号
            tokio::signal::ctrl_c()
                .await
                .expect("Failed to listen for shutdown signal");
            tracing::info!("Received shutdown signal, starting graceful shutdown...");
            info!("Received shutdown signal, starting graceful shutdown...");

            // 执行优雅关闭
            graceful.stop(true).await;
        }
        #[cfg(not(unix))]
        {
            // ★ [Windows 稳定性修复] actix bootstrap server ctrl_c 误触发修复
            use std::io::IsTerminal;
            if std::io::stdin().is_terminal() {
                tracing::info!("[bootstrap] Windows: Console attached, installing Ctrl-C handler");
                tokio::signal::ctrl_c()
                    .await
                    .expect("Failed to listen for shutdown signal");
                tracing::info!("Received shutdown signal, starting graceful shutdown...");
                info!("Received shutdown signal, starting graceful shutdown...");
                graceful.stop(true).await;
            } else {
                tracing::info!("[bootstrap] Windows: No console (service mode), Ctrl-C disabled.");
                // 永不完成 — actix server 会持续运行直到进程终止
                std::future::pending::<()>().await;
            }
        }
    });

    // 运行服务器
    server.await
}







