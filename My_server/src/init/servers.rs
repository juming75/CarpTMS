//! /! 服务器初始化模块

use crate::central::config::CentralConfig;
use crate::gateway::client_api_server::ClientApiServer;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use tracing::info;

/// P2: 从环境变量读取客户端服务端口，默认 9808
fn client_server_addr() -> SocketAddr {
    let port = std::env::var("CLIENT_SERVER_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(9808);
    SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(0, 0, 0, 0), port))
}

/// 启动客户端服务端通讯服务器(复用 ClientApiServer)
///
/// 等价替换已删除的 client_server::start_client_server,
/// 端口由环境变量 `CLIENT_SERVER_PORT` 控制，默认 9808。
pub async fn start_client_server_service() {
    info!("Initializing Client-Server Communication Server...");

    let addr = client_server_addr();
    let server = ClientApiServer::new(addr, 1000);

    // 启动服务器
    actix::spawn(async move {
        server.run().await;
        info!("Client-Server Communication Server exited");
    });

    info!(
        "Client-Server Communication Server started successfully on {}",
        addr
    );
}

/// 启动UDP服务器
///
/// # 参数
/// - `central_config` - 中心服务配置
pub async fn start_udp_server(_central_config: &CentralConfig) {
    // UDP 接收已合并到 tcp_server_fixed.rs 的 bind_udp_with_reuse() 中，
    // 此处保留空函数以兼容调用方签名。
    info!("[UDP] Standalone UDP server disabled; using tcp_server_fixed unified gateway");
}

/// 启动负载均衡相关任务
pub async fn start_load_balancing_tasks() {
    info!("Starting load balancing tasks...");

    // 启动服务注册中心心跳清理任务
    actix::spawn(async move {
        crate::load_balancing::SERVICE_REGISTRY
            .start_heartbeat_cleanup()
            .await;
    });

    // 启动服务注册中心健康检查任务
    actix::spawn(async move {
        crate::load_balancing::SERVICE_REGISTRY
            .start_health_checks()
            .await;
    });

    // 启动扩缩容监控任务
    actix::spawn(async move {
        crate::load_balancing::SCALING_MANAGER
            .start_scaling_monitor()
            .await;
    });

    info!("Load balancing tasks started successfully");
}
