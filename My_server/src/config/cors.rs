//! / CORS 配置模块（从 app/mod.rs 迁移而来）
//!
//! 提供 CORS 配置辅助函数

/// 构建 CORS 配置（v2.0: 兼容生产环境，支持IP地址访问）
pub fn build_cors(allowed_origins: &[String]) -> actix_cors::Cors {
    let allowed_origins_owned: Vec<String> = allowed_origins.to_vec();

    if allowed_origins_owned.is_empty() {
        tracing::warn!(
            "[CORS] No origins configured! Using default whitelist (localhost + server IPs)."
        );
    }

    // 默认允许的来源（开发/测试环境）
    let server_host = std::env::var("SERVER_HOST").unwrap_or_else(|_| "127.0.0.1".to_string());
    let default_origins = vec![
        "http://localhost:5173".to_string(),
        "http://127.0.0.1:5173".to_string(),
        "http://localhost:8082".to_string(),
        "http://127.0.0.1:8082".to_string(),
        format!("http://{}:8082", server_host),
        format!("http://{}", server_host),
        format!("https://{}:8082", server_host),
        format!("https://{}", server_host),
    ];

    // 合并默认 origins 和配置的 origins
    let mut all_origins = default_origins;
    all_origins.extend(allowed_origins_owned);

    actix_cors::Cors::default()
        .allowed_methods(["GET", "POST", "PUT", "DELETE", "OPTIONS"])
        .allowed_headers([
            "Authorization",
            "Content-Type",
            "Accept",
            "Origin",
            "X-Request-ID",
        ])
        .expose_headers(["Content-Length", "X-Requested-With", "X-Request-ID", "Set-Cookie"])
        .max_age(3600)
        .supports_credentials()
        // 允许 WebSocket 连接
        .allowed_origin_fn(move |origin, _req| {
            let origin_str = origin.as_bytes();
            // 允许所有 localhost Origins（开发环境）
            if origin_str.starts_with(b"http://localhost")
                || origin_str.starts_with(b"http://127.0.0.1")
                || origin_str.starts_with(b"http://[::1]")
            {
                return true;
            }
            // 允许所有内网IP（192.168.x.x, 10.x.x.x, 172.16-31.x.x）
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
                // IP:port 或 IP 格式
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
