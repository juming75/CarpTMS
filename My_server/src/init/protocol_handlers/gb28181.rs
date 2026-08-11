//! GB28181 SIP + RTP 媒体流服务器
//! 从 finalize.rs 拆分 — Phase 1 协议处理器迁移

use sqlx::PgPool;
use tracing::{error, info, warn};

use crate::video::config::VideoConfig;
use crate::video::sip_server::Gb28181SipServer;
use crate::video::video_manager::VideoStreamManager;

/// GB28181 SIP 服务器 (端口 5060) - 全链路: REGISTER→DB持久化→Catalog→INVITE→SDP→WS广播
pub(crate) fn start_gb28181_sip_server(pool: PgPool) {
    info!("Starting GB28181 SIP server on 0.0.0.0:5060 (with DB persistence)...");
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build();
        match rt {
            Ok(runtime) => runtime.block_on(async {
                let video_config = VideoConfig::from_env();
                let config = video_config.gb28181;
                if !config.enabled {
                    info!("GB28181 SIP server disabled by config");
                    return;
                }
                crate::routes::port_status::mark_port_bound(5060);
                let server = Gb28181SipServer::with_pool(config, Some(pool));
                match server.start("0.0.0.0").await {
                    Ok(_) => {
                        info!("GB28181 SIP server bound on 0.0.0.0:5060 (DB+Catalog+WS enabled)");
                    },
                    Err(e) => error!("GB28181 SIP server failed to start: {:?}", e),
                }
            }),
            Err(e) => error!("Failed to build tokio runtime for GB28181 SIP: {:?}", e),
        }
    });
}

/// GB28181 RTP 媒体流接收服务器
/// 在 SIP INVITE 协商完成后接收设备推送的 RTP 视频流
pub(crate) fn start_gb28181_rtp_server() {
    use tokio::net::UdpSocket;

    let config = VideoConfig::from_env().gb28181;
    if !config.enabled {
        info!("GB28181 RTP server disabled by config");
        return;
    }

    let rtp_port = config.rtp_port_start.max(10000);
    info!(
        "Starting GB28181 RTP media server on 0.0.0.0:{} (port range {}-{})",
        rtp_port, config.rtp_port_start, config.rtp_port_end
    );

    let stream_manager = VideoStreamManager::global();

    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build();
        match rt {
            Ok(runtime) => runtime.block_on(async {
                let bind_addr = format!("0.0.0.0:{}", rtp_port);
                match UdpSocket::bind(&bind_addr).await {
                    Ok(socket) => {
                        crate::routes::port_status::mark_port_bound(rtp_port);
                        info!("GB28181 RTP server bound on {}", bind_addr);
                        let mut buf = vec![0u8; 65536];
                        loop {
                            match socket.recv_from(&mut buf).await {
                                Ok((len, addr)) => {
                                    let data = &buf[..len];
                                    // 提取 SSRC（RTP 头字节 8-11）
                                    let ssrc = if len >= 12 {
                                        u32::from_be_bytes([data[8], data[9], data[10], data[11]])
                                    } else {
                                        0
                                    };
                                    if let Err(e) =
                                        stream_manager.handle_gb28181_rtp(data, ssrc).await
                                    {
                                        warn!("[GB28181-RTP] {} error processing: {:?}", addr, e);
                                    }
                                },
                                Err(e) => warn!("[GB28181-RTP] recv error: {:?}", e),
                            }
                        }
                    },
                    Err(e) => error!("[GB28181-RTP] bind failed on {}: {:?}", bind_addr, e),
                }
            }),
            Err(e) => error!("[GB28181-RTP] runtime build failed: {:?}", e),
        }
    });
}
