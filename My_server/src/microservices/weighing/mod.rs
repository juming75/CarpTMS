//! 称重微服务模块 [ARCHITECTURAL_PLACEHOLDER — v2 合并归档]
//!
//! ## 当前状态：单体架构中的称重功能已整合
//!
//! 称重数据的完整处理链路已通过以下模块接入主流程：
//!
//! | 职责 | 模块 | 状态 |
//! |------|------|:--:|
//! | HTTP REST API | `routes/weighing.rs` (6 端点: CRUD + 分页查询) | ✅ 活跃 |
//! | 业务服务层 | `application/services/weighing_data_service/` | ✅ 活跃 |
//! | DDD 领域模型 | `domain/entities/weighing_data/` + `domain/weighing/` | ✅ 活跃 |
//! | 协议适配层 | `truck_scale/` (TCP Server :9809, 5种地磅协议) | ✅ 活跃 |
//! | 轨迹集成 | `routes/tracking.rs` (load-analysis 端点) | ✅ 活跃 |

// ============================================================
// 本模块仅保留架构蓝图 — WeighingMicroserviceConfig
// 待 5 万辆车规模触发微服务拆分时激活
// ============================================================

/// 微服务配置 [架构预留]
///
/// 当车辆规模达到 5 万辆、称重数据出现瓶颈时，
/// 按此配置将称重功能从单体拆分为 3 个独立微服务：
///
/// 1. **weighing-api** (端口 8083) — CRUD 操作服务
/// 2. **weighing-stats** (端口 8084) — 统计查询服务
/// 3. **weighing-batch** (端口 8085) — 批处理服务（高频物联网数据）
///
/// ## 迁移前置条件
/// - consul/etcd 服务发现就绪
/// - gRPC 通信层可用
/// - 独立数据访问层从 truck_scale/db.rs 抽离
#[derive(Debug, Clone)]
pub struct WeighingMicroserviceConfig {
    /// API 服务端口
    pub api_port: u16,
    /// 统计服务端口
    pub stats_port: u16,
    /// 批处理服务端口
    pub batch_port: u16,
    /// 最大并发连接数
    pub max_connections: usize,
    /// 缓存 TTL（秒）
    pub cache_ttl_secs: u64,
}

impl Default for WeighingMicroserviceConfig {
    fn default() -> Self {
        Self {
            api_port: 8083,
            stats_port: 8084,
            batch_port: 8085,
            max_connections: 1000,
            cache_ttl_secs: 300,
        }
    }
}
