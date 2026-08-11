//! / 网关模块
// 负责处理GPRS、TCP、UDP和WebSocket设备的连接、数据接收和发送
// v2.0: 统一网关 tcp_server_fixed (JT808 TCP/UDP 共用端口8988)

pub mod api_gateway;
pub mod client_api_server;
pub mod gprs_client;
pub mod gprs_server;
pub mod handlers;
pub mod router;
pub mod tcp_server_fixed; // v2.0: 统一网关（TCP+UDP共享端口8988，零拷贝+指标）
pub mod websocket_manager;
pub mod websocket_queue;
pub mod websocket_server;

// 导出 WebSocket 路由
pub use websocket_server::websocket_index_route;

// 导出路由器和处理器
pub use handlers::{
    HandlerFactory, MicroserviceOrderHandler, MicroserviceVehicleHandler, MonolithOrderHandler,
    MonolithVehicleHandler, RequestContext, RequestHandler,
};
pub use router::{ArchitectureRouter, RouteRule, RouteTarget, RouterStats};

// ============================================================
// Gateway actix Message types — 被 gprs_client/gprs_server 共用（legacy）
// ============================================================

use actix::prelude::*;
use std::net::SocketAddr;

/// 设备连接消息（actix Message）
#[derive(Message)]
#[rtype(result = "()")]
pub struct DeviceConnected {
    pub terminal_no: String,
    pub addr: SocketAddr,
    pub protocol: String,
}

/// 设备断开连接消息（actix Message）
#[derive(Message)]
#[rtype(result = "()")]
pub struct DeviceDisconnected {
    pub terminal_no: String,
    pub reason: String,
}

/// 设备数据消息（actix Message）
#[derive(Message)]
#[rtype(result = "()")]
pub struct DeviceData {
    pub terminal_no: String,
    pub data: Vec<u8>,
    pub protocol: String,
}

// ============================================================
// GatewayMessage — tokio mpsc 通道消息（替代 UdpServer 的 actix Addr）
// P2.1: UdpServer 不再依赖 actix Actor 系统，通过 mpsc channel 与下游通信
// ============================================================

/// 网关层内部消息（tokio 通道，非 actix Message）
#[derive(Debug, Clone)]
pub enum GatewayMessage {
    /// 设备连接（UDP 首包到达 / 新会话建立）
    DeviceConnected {
        terminal_no: String,
        addr: SocketAddr,
        protocol: String,
    },
    /// 设备断开连接
    DeviceDisconnected { terminal_no: String, reason: String },
    /// 设备数据（原始二进制帧）
    DeviceData {
        terminal_no: String,
        data: Vec<u8>,
        protocol: String,
    },
}
