//! / Truck Scale 3.5 协议适配模块
//
// 此模块为 Truck Scale 3.5 客户端提供协议适配服务
// 支持以下协议:
// - BSJ 协议
// - YW 协议
// - GB/T 32960 协议
// - DB44 协议
// - TF_CarManager 协议
//
// ## 称重数据集成接入 (v2 合并)
//
// | 层级 | 模块 | 说明 |
// |------|------|------|
// | HTTP API | `routes/weighing.rs` | REST CRUD (6 端点) |
// | 业务服务 | `application/services/weighing_data_service/` | 服务实现 |
// | 领域模型 | `domain/entities/weighing_data/` + `domain/weighing/` | DDD 聚合 |
// | TCP 网关 | `truck_scale/tcp_gateway/` | 地磅设备协议适配 :9809 |
// | 轨迹分析 | `routes/tracking.rs` → load-analysis 端点 | 载重分析 |
// | 架构蓝图 | `microservices/weighing/` | 未来微服务拆分方案 |

pub mod auth;
pub mod config;
pub mod db;
pub mod handlers;
pub mod integration;
pub mod models;
pub mod protocol;
pub mod tcp_gateway;
pub mod transformers;
pub mod websocket;

pub use config::TruckScaleConfig;
// pub use crud::{TruckScaleCrud, WeighingRecord};
pub use db::TruckScaleDb;
pub use integration::ServiceIntegration;
pub use protocol::builder::ProtocolBuilder;
pub use protocol::message_protocol::{MessageSerializer, UnifiedMessage};
pub use protocol::parser::ProtocolParser;
pub use tcp_gateway::server::TruckScaleServer;
pub use websocket::WebSocketMessageForwarder;

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/truck_scale/db_test.rs"
    ));
}
