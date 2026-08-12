//! 端口状态监控 — 实时统计各协议端口的数据收发情况
//!
//! 帮助工程师快速判断 GPS/BD/视频 数据是否正常接入：
//! - 端口状态：未绑定 / 已绑定 / 运行中 / 已停止
//! - 今日连接数 / 收包数
//! - 最后一次收到数据的时间
//! - **主动TCP连接健康检测** (GET /api/ports/health)

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use actix_web::{web, HttpResponse};
use serde::Serialize;
use tokio::time::timeout as tokio_timeout;

use crate::errors::{AppError, AppResult};

// ─── 端口状态枚举 ───

/// 端口生命周期四态模型
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PortState {
    /// 未绑定：端口未监听，可能是启动失败或被占用
    Unbound,
    /// 已绑定：端口已监听，等待连接（无连接无数据）
    Bound,
    /// 运行中：端口有连接或有收发数据
    Running,
    /// 已停止：端口曾经运行但已停止（故障/主动关闭）
    Stopped,
}

impl PortState {
    pub fn as_str(&self) -> &'static str {
        match self {
            PortState::Unbound => "unbound",
            PortState::Bound => "bound",
            PortState::Running => "running",
            PortState::Stopped => "stopped",
        }
    }

    pub fn label_cn(&self) -> &'static str {
        match self {
            PortState::Unbound => "未绑定",
            PortState::Bound => "已绑定",
            PortState::Running => "启动",
            PortState::Stopped => "停止",
        }
    }
}

impl std::fmt::Display for PortState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

// ─── 全局端口统计（懒加载单例） ───

lazy_static::lazy_static! {
    /// 全局端口统计数据存储器
    static ref PORT_STATS: Arc<Mutex<HashMap<u16, PortStatEntry>>> = Arc::new(Mutex::new({
        let mut m = HashMap::new();
        let now = chrono::Utc::now().to_rfc3339();
        // 初始化所有已知端口（每个端口只注册一次）
        // 使用辅助宏减少重复代码
        macro_rules! port_entry {
            ($port:expr, $name:expr, $proto:expr) => {
                ($port, PortStatEntry {
                    name: $name.into(),
                    protocol: $proto.into(),
                    state: PortState::Unbound,
                    bound: false,
                    connections: 0, packets_rx: 0, packets_tx: 0,
                    last_data_time: now.clone(), started_at: now.clone(),
                    tcp_healthy: None,
                    last_health_check_time: None,
                })
            };
        }
        m.extend([
            port_entry!(8988, "JT808 GPS/BD + JT1078 视频", "TCP+UDP"),
            port_entry!(1883, "MQTT Broker", "TCP"),
            port_entry!(1700, "LoRaWAN Gateway", "UDP"),
            port_entry!(9808, "Client API Server", "TCP"),
            port_entry!(9809, "Truck Scale", "TCP"),
            port_entry!(5060, "GB28181 SIP", "UDP"),
            port_entry!(9788, "JT1078 视频(已关闭，统一走8988)", "TCP+UDP"),
            port_entry!(9789, "JT1078 视频(已关闭，统一走8988)", "TCP"),
        ]);
        m
    }));
}

// ─── 数据结构 ───

/// 单个端口统计条目
#[derive(Debug, Clone, Serialize)]
pub struct PortStatEntry {
    pub name: String,
    pub protocol: String,
    /// 端口状态：unbound / bound / running / stopped
    pub state: PortState,
    /// 向后兼容：bound 字段（deprecated，改用 state）
    #[serde(skip_serializing_if = "is_false")]
    pub bound: bool,
    pub connections: u64,
    pub packets_rx: u64,
    pub packets_tx: u64,
    pub last_data_time: String,
    pub started_at: String,
    /// 最近一次 TCP 主动健康检测是否成功
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tcp_healthy: Option<bool>,
    /// 最近一次 TCP 健康检测时间
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_health_check_time: Option<String>,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// API 响应
#[derive(Debug, Clone, Serialize)]
pub struct PortStatsResponse {
    pub ports: Vec<(u16, PortStatEntry)>,
    pub total_ports: usize,
    pub bound_ports: usize,
    pub running_ports: usize,
    pub total_packets_rx: u64,
    pub timestamp: String,
}

// ── 状态转换辅助逻辑 ──

/// 根据当前统计数据推导端口应处于什么状态
fn derive_state(entry: &PortStatEntry) -> PortState {
    if entry.state == PortState::Stopped {
        return PortState::Stopped;
    }
    if entry.state == PortState::Unbound {
        return PortState::Unbound;
    }
    // bound 或 running 的判断：有连接或有收包 → running
    if entry.connections > 0 || entry.packets_rx > 0 {
        PortState::Running
    } else {
        PortState::Bound
    }
}

// ─── 公开 API（供 finalize.rs / protocol handlers 调用） ───

/// 标记端口已绑定成功（从 Unbound → Bound）
pub fn mark_port_bound(port: u16) {
    if let Ok(mut stats) = PORT_STATS.lock() {
        if let Some(entry) = stats.get_mut(&port) {
            if entry.state == PortState::Unbound {
                entry.state = PortState::Bound;
                entry.started_at = chrono::Utc::now().to_rfc3339();
            }
        } else {
            // 动态端口（如 GB28181 RTP、FLV/HLS 可配置端口）自动注册
            let now = chrono::Utc::now().to_rfc3339();
            stats.insert(
                port,
                PortStatEntry {
                    name: format!("Dynamic port {}", port),
                    protocol: "TCP/UDP".into(),
                    state: PortState::Bound,
                    bound: true,
                    connections: 0,
                    packets_rx: 0,
                    packets_tx: 0,
                    last_data_time: now.clone(),
                    started_at: now,
                    tcp_healthy: None,
                    last_health_check_time: None,
                },
            );
        }
    }
}

/// 标记端口为已停止（from Running/Bound → Stopped）
pub fn mark_port_stopped(port: u16) {
    if let Ok(mut stats) = PORT_STATS.lock() {
        if let Some(entry) = stats.get_mut(&port) {
            entry.state = PortState::Stopped;
        }
    }
}

/// 记录一个入站连接（自动升级状态 Bound→Running）
pub fn record_connection(port: u16) {
    if let Ok(mut stats) = PORT_STATS.lock() {
        if let Some(entry) = stats.get_mut(&port) {
            entry.connections += 1;
            if entry.state == PortState::Bound {
                entry.state = PortState::Running;
            }
        }
    }
}

/// 记录一个入站数据包（自动升级状态 Bound→Running）
pub fn record_packet_rx(port: u16) {
    if let Ok(mut stats) = PORT_STATS.lock() {
        if let Some(entry) = stats.get_mut(&port) {
            entry.packets_rx += 1;
            entry.last_data_time = chrono::Utc::now().to_rfc3339();
            if entry.state == PortState::Bound {
                entry.state = PortState::Running;
            }
        }
    }
}

/// 记录一个出站数据包（自动升级状态 Bound→Running）
pub fn record_packet_tx(port: u16) {
    if let Ok(mut stats) = PORT_STATS.lock() {
        if let Some(entry) = stats.get_mut(&port) {
            entry.packets_tx += 1;
            if entry.state == PortState::Bound {
                entry.state = PortState::Running;
            }
        }
    }
}

/// 获取指定端口的统计数据（供诊断仪表盘等模块查询）
pub fn get_port_stats_entry(port: u16) -> Option<PortStatEntry> {
    PORT_STATS
        .lock()
        .ok()
        .and_then(|stats| stats.get(&port).cloned())
}

/// 记录一次主动 TCP 健康检测结果
pub fn record_health_check(port: u16, healthy: bool) {
    if let Ok(mut stats) = PORT_STATS.lock() {
        if let Some(entry) = stats.get_mut(&port) {
            entry.tcp_healthy = Some(healthy);
            entry.last_health_check_time = Some(chrono::Utc::now().to_rfc3339());
        }
    }
}

/// 对单个端口执行 TCP 连接检测
/// 返回 (port, healthy, error_message)
pub async fn tcp_check_port(port: u16, timeout_secs: u64) -> (u16, bool, Option<String>) {
    let addr = format!("127.0.0.1:{}", port);
    let result = tokio_timeout(
        Duration::from_secs(timeout_secs),
        tokio::net::TcpStream::connect(&addr),
    )
    .await;

    match result {
        Ok(Ok(_stream)) => {
            record_health_check(port, true);
            (port, true, None)
        },
        Ok(Err(e)) => {
            record_health_check(port, false);
            (port, false, Some(e.to_string()))
        },
        Err(_elapsed) => {
            record_health_check(port, false);
            (
                port,
                false,
                Some(format!("Connection timed out after {}s", timeout_secs)),
            )
        },
    }
}

/// 对已绑定的所有端口执行批量 TCP 健康检测
pub async fn tcp_health_check_all(timeout_secs: u64) -> Vec<(u16, bool, Option<String>)> {
    let ports: Vec<u16> = {
        PORT_STATS
            .lock()
            .ok()
            .map(|stats| {
                stats
                    .iter()
                    .filter(|(_, v)| v.state != PortState::Unbound && v.state != PortState::Stopped)
                    .map(|(k, _)| *k)
                    .collect()
            })
            .unwrap_or_default()
    };

    let mut results = Vec::with_capacity(ports.len());
    for port in ports {
        results.push(tcp_check_port(port, timeout_secs).await);
    }
    results
}

// ─── PortHealthResponse ───

/// 批量端口健康检测的 API 响应
#[derive(Debug, Serialize)]
pub struct PortHealthResponse {
    pub results: Vec<PortHealthResult>,
    pub total: usize,
    pub healthy_count: usize,
    pub unhealthy_count: usize,
    pub timestamp: String,
}

#[derive(Debug, Serialize)]
pub struct PortHealthResult {
    pub port: u16,
    pub name: String,
    pub protocol: String,
    pub state: PortState,
    pub healthy: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

// ─── HTTP Handler ───

/// GET /api/ports/stats — 获取所有端口统计数据（无需认证，调试用途）
#[utoipa::path(
    get,
    path = "/api/ports/stats",
    tag = "System",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_port_stats() -> AppResult<HttpResponse> {
    let stats = PORT_STATS
        .lock()
        .map_err(|e| AppError::internal_error("Failed to lock port stats", Some(&e.to_string())))?;

    // 更新每个条目的 derived bound 字段 + 推导 running 端口
    let mut bound_count = 0usize;
    let mut running_count = 0usize;
    let mut total_rx: u64 = 0;
    let mut ports: Vec<(u16, PortStatEntry)> = stats
        .iter()
        .map(|(k, v)| {
            let state = derive_state(v);
            let mut entry = v.clone();
            // 向后兼容的 bound 字段
            entry.bound = state != PortState::Unbound && state != PortState::Stopped;
            if entry.bound {
                bound_count += 1;
            }
            if state == PortState::Running {
                running_count += 1;
            }
            entry.state = state;
            total_rx += v.packets_rx;
            (*k, entry)
        })
        .collect();

    ports.sort_by_key(|(port, _)| *port);

    let response = PortStatsResponse {
        ports,
        total_ports: stats.len(),
        bound_ports: bound_count,
        running_ports: running_count,
        total_packets_rx: total_rx,
        timestamp: chrono::Utc::now().to_rfc3339(),
    };

    Ok(HttpResponse::Ok().json(response))
}

/// GET /api/ports/health — 执行所有端口 TCP 主动健康检测
#[utoipa::path(
    get,
    path = "/api/ports/health",
    tag = "System",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_port_health() -> AppResult<HttpResponse> {
    let results_raw = tcp_health_check_all(3).await;

    let stats = PORT_STATS
        .lock()
        .map_err(|e| AppError::internal_error("Failed to lock port stats", Some(&e.to_string())))?;

    let results: Vec<PortHealthResult> = results_raw
        .into_iter()
        .map(|(port, healthy, error)| {
            let (name, protocol, state) = stats
                .get(&port)
                .map(|e| (e.name.clone(), e.protocol.clone(), e.state.clone()))
                .unwrap_or_else(|| ("Unknown".into(), "TCP/UDP".into(), PortState::Unbound));
            PortHealthResult {
                port,
                name,
                protocol,
                state,
                healthy,
                error,
            }
        })
        .collect();

    let healthy_count = results.iter().filter(|r| r.healthy).count();
    let unhealthy_count = results.len() - healthy_count;

    let response = PortHealthResponse {
        results,
        total: healthy_count + unhealthy_count,
        healthy_count,
        unhealthy_count,
        timestamp: chrono::Utc::now().to_rfc3339(),
    };

    Ok(HttpResponse::Ok().json(response))
}

/// 注册端口状态路由
pub fn configure_port_status_routes(cfg: &mut web::ServiceConfig) {
    cfg.route("/ports/stats", web::get().to(get_port_stats));
    cfg.route("/ports/health", web::get().to(get_port_health));
}
