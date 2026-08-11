//! 辅助服务器启动器
//! Client API 服务器 + Truck Scale 服务器

use sqlx::PgPool;
use std::sync::Arc;
use std::time::Duration;
use tracing::{error, info};

use crate::truck_scale::{TruckScaleConfig, TruckScaleServer};

/// Client API 服务器 (端口 9808)
pub(crate) fn start_client_api_server() {
    info!("Starting Client API server on 0.0.0.0:9808...");
    std::thread::spawn(|| {
        match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(runtime) => runtime.block_on(async {
                let addr: std::net::SocketAddr = match "0.0.0.0:9808".parse() {
                    Ok(a) => a,
                    Err(e) => {
                        error!("Client API server: invalid address: {}", e);
                        return;
                    },
                };
                let mut server =
                    crate::gateway::client_api_server::ClientApiServer::new(addr, 1000);
                match crate::gateway::client_api_server::ClientApiServer::start(&mut server).await {
                    Ok(_) => {
                        crate::routes::port_status::mark_port_bound(9808);
                        info!("Client API server bound on 0.0.0.0:9808");
                        server.run().await;
                    },
                    Err(e) => error!(
                        "Client API server failed to start (port may be in use): {:?}",
                        e
                    ),
                }
            }),
            Err(e) => error!("Failed to build tokio runtime for Client API: {:?}", e),
        }
    });
}

/// Truck Scale 服务器 (端口 9809)
pub(crate) fn start_truck_scale_server(pool: PgPool) {
    info!("Starting Truck Scale server on 0.0.0.0:9809...");
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build();
        match rt {
            Ok(runtime) => runtime.block_on(async {
                let config = TruckScaleConfig::from_env().unwrap_or_default();
                let pool = Arc::new(pool);
                let mut server = TruckScaleServer::new(config, pool);
                crate::routes::port_status::mark_port_bound(9809);
                if let Err(e) = server.start().await {
                    error!("Truck Scale server failed to start: {:?}", e);
                    return;
                }
                info!("Truck Scale server bound on 0.0.0.0:9809");
                loop {
                    tokio::time::sleep(Duration::from_secs(3600)).await;
                }
            }),
            Err(e) => error!("Failed to build tokio runtime for Truck Scale: {:?}", e),
        }
    });
}
