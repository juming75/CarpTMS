//! /! 协议管理模块
//!
//! 负责协议版本检测、协议自动协商、动态端口分配和协议动态扩展

use actix_web::{web, HttpRequest, HttpResponse};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::RwLock;

// 协议版本信息
#[derive(Debug, Serialize, Deserialize)]
pub struct ProtocolVersion {
    pub version: String,
    pub supported: bool,
    pub features: Vec<String>,
}

// 协议协商请求
#[derive(Debug, Deserialize, Serialize)]
pub struct ProtocolNegotiationRequest {
    pub client_versions: Vec<String>,
    pub client_features: Vec<String>,
}

// 协议协商响应
#[derive(Debug, Serialize, Deserialize)]
pub struct ProtocolNegotiationResponse {
    pub selected_version: String,
    pub supported_features: Vec<String>,
    pub server_features: Vec<String>,
}

// 动态端口分配请求
#[derive(Debug, Deserialize, Serialize)]
pub struct DynamicPortRequest {
    pub protocol: String,
    pub version: String,
    pub required_features: Vec<String>,
}

// 动态端口分配响应
#[derive(Debug, Serialize, Deserialize)]
pub struct DynamicPortResponse {
    pub port: u16,
    pub protocol: String,
    pub version: String,
    pub expires_at: u64, // 过期时间戳
}

// 协议扩展信息
#[derive(Debug, Serialize, Deserialize)]
pub struct ProtocolExtension {
    pub name: String,
    pub version: String,
    pub status: String,
    pub features: Vec<String>,
}

// 协议管理状态
pub struct ProtocolManager {
    pub supported_versions: Arc<RwLock<HashMap<String, ProtocolVersion>>>,
    pub allocated_ports: Arc<RwLock<HashMap<u16, DynamicPortResponse>>>,
    pub extensions: Arc<RwLock<Vec<ProtocolExtension>>>,
    pub next_port: Arc<RwLock<u16>>,
}

impl Default for ProtocolManager {
    fn default() -> Self {
        let mut supported_versions = HashMap::new();
        supported_versions.insert(
            "1.0".to_string(),
            ProtocolVersion {
                version: "1.0".to_string(),
                supported: true,
                features: vec!["basic_auth", "json_api", "websocket"]
                    .into_iter()
                    .map(|s| s.to_string())
                    .collect(),
            },
        );
        supported_versions.insert(
            "2.0".to_string(),
            ProtocolVersion {
                version: "2.0".to_string(),
                supported: true,
                features: vec![
                    "basic_auth",
                    "json_api",
                    "websocket",
                    "streaming",
                    "batch_operations",
                ]
                .into_iter()
                .map(|s| s.to_string())
                .collect(),
            },
        );

        Self {
            supported_versions: Arc::new(RwLock::new(supported_versions)),
            allocated_ports: Arc::new(RwLock::new(HashMap::new())),
            extensions: Arc::new(RwLock::new(vec![
                ProtocolExtension {
                    name: "jt808".to_string(),
                    version: "1.0".to_string(),
                    status: "active".to_string(),
                    features: vec!["gps_tracking", "command_execution"]
                        .into_iter()
                        .map(|s| s.to_string())
                        .collect(),
                },
                ProtocolExtension {
                    name: "gb28181".to_string(),
                    version: "1.0".to_string(),
                    status: "active".to_string(),
                    features: vec!["video_streaming", "device_management"]
                        .into_iter()
                        .map(|s| s.to_string())
                        .collect(),
                },
            ])),
            next_port: Arc::new(RwLock::new(9000)),
        }
    }
}

// 全局协议管理器实例
pub static PROTOCOL_MANAGER: std::sync::LazyLock<ProtocolManager> =
    std::sync::LazyLock::new(ProtocolManager::default);

// 获取支持的协议版本
#[utoipa::path(
    get,
    path = "/api/protocol/versions",
    tag = "Protocol",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_supported_versions() -> HttpResponse {
    let manager = &PROTOCOL_MANAGER;
    let versions = manager.supported_versions.read().await;

    let extensions = manager.extensions.read().await;
    let response = serde_json::json!({
        "success": true,
        "data": {
            "versions": versions.values().collect::<Vec<_>>(),
            "extensions": *extensions
        }
    });
    HttpResponse::Ok().json(response)
}

// 协议自动协商
#[utoipa::path(
    post,
    path = "/api/protocol/negotiate",
    tag = "Protocol",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn negotiate_protocol(req: web::Json<ProtocolNegotiationRequest>) -> HttpResponse {
    let manager = &PROTOCOL_MANAGER;
    let versions = manager.supported_versions.read().await;

    // 查找客户端支持的最高版本
    let mut selected_version = "1.0".to_string();
    let mut max_version = 0.0;

    for client_version in &req.client_versions {
        if let Ok(version_num) = client_version.parse::<f32>() {
            if version_num > max_version && versions.contains_key(client_version) {
                max_version = version_num;
                selected_version = client_version.clone();
            }
        }
    }

    let selected_proto = match versions.get(&selected_version) {
        Some(proto) => proto,
        None => {
            let response = serde_json::json!({
                "success": false,
                "error": format!("Protocol version '{}' not found", selected_version)
            });
            return HttpResponse::BadRequest().json(response);
        },
    };

    // 计算支持的特性
    let supported_features: Vec<String> = selected_proto
        .features
        .iter()
        .filter(|feature| req.client_features.contains(feature))
        .cloned()
        .collect();

    let response = serde_json::json!({
        "success": true,
        "data": ProtocolNegotiationResponse {
            selected_version,
            supported_features,
            server_features: selected_proto.features.clone()
        }
    });
    HttpResponse::Ok().json(response)
}

// 动态端口分配
#[utoipa::path(
    post,
    path = "/api/protocol/allocate-port",
    tag = "Protocol",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn allocate_port(req: web::Json<DynamicPortRequest>) -> HttpResponse {
    let manager = &PROTOCOL_MANAGER;

    // 检查协议版本是否支持
    let versions = manager.supported_versions.read().await;
    if !versions.contains_key(&req.version) {
        let response = serde_json::json!({
            "success": false,
            "error": "Unsupported protocol version"
        });
        return HttpResponse::BadRequest().json(response);
    }

    // 分配端口
    let mut next_port = manager.next_port.write().await;
    let port = *next_port;
    *next_port += 1;

    // 记录端口分配
    let mut allocated_ports = manager.allocated_ports.write().await;
    let expires_at = (chrono::Utc::now().timestamp() + 3600) as u64; // 1小时过期

    allocated_ports.insert(
        port,
        DynamicPortResponse {
            port,
            protocol: req.protocol.clone(),
            version: req.version.clone(),
            expires_at,
        },
    );

    let response = serde_json::json!({
        "success": true,
        "data": DynamicPortResponse {
            port,
            protocol: req.protocol.clone(),
            version: req.version.clone(),
            expires_at
        }
    });
    HttpResponse::Ok().json(response)
}

// 获取协议扩展列表
#[utoipa::path(
    get,
    path = "/api/protocol/extensions",
    tag = "Protocol",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_extensions() -> HttpResponse {
    let manager = &PROTOCOL_MANAGER;
    let extensions = manager.extensions.read().await;

    let response = serde_json::json!({
        "success": true,
        "data": *extensions
    });
    HttpResponse::Ok().json(response)
}

// 协议版本检测中间件
#[utoipa::path(
    get,
    path = "/api/protocol/detect",
    tag = "Protocol",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn protocol_version_detect(req: HttpRequest) -> HttpResponse {
    // 从请求头中检测协议版本
    let version = req
        .headers()
        .get("X-Protocol-Version")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("1.0");

    let manager = &PROTOCOL_MANAGER;
    let versions = manager.supported_versions.read().await;

    let supported = versions.contains_key(version);

    let response = serde_json::json!({
        "success": true,
        "data": {
            "detected_version": version,
            "supported": supported,
            "available_versions": versions.keys().collect::<Vec<_>>()
        }
    });
    HttpResponse::Ok().json(response)
}

/// JT808协议处理诊断报告
#[derive(Debug, Serialize, Deserialize)]
pub struct Jt808DiagnosticReport {
    /// 报告生成时间
    pub report_time: chrono::DateTime<chrono::Utc>,
    /// 服务端口状态
    pub port_status: PortStatus,
    /// 协议版本信息
    pub protocol_versions: Vec<ProtocolVersionInfo>,
    /// 设备会话列表
    pub device_sessions: Vec<DeviceSessionInfo>,
    /// 最近位置上报记录
    pub recent_locations: Vec<LocationRecord>,
    /// 错误统计
    pub error_stats: ErrorStatistics,
    /// 建议
    pub recommendations: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PortStatus {
    pub port: u16,
    pub protocol: String,
    pub is_listening: bool,
    pub connections_count: u32,
    pub packets_received: u64,
    pub packets_sent: u64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ProtocolVersionInfo {
    pub version: String,
    pub frame_format: String,
    pub phone_field_width: usize,
    pub checksum_type: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct DeviceSessionInfo {
    pub terminal_no: String,
    pub auth_status: String,
    pub last_activity: chrono::DateTime<chrono::Utc>,
    pub heartbeat_time: Option<chrono::DateTime<chrono::Utc>>,
    pub is_online: bool,
    pub protocol_version: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct LocationRecord {
    pub terminal_no: String,
    pub latitude: f64,
    pub longitude: f64,
    pub speed: f64,
    pub timestamp: chrono::DateTime<chrono::Utc>,
    pub is_valid: bool,
    pub parse_method: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ErrorStatistics {
    pub total_parse_errors: u64,
    pub checksum_errors: u64,
    pub invalid_coordinates: u64,
    pub invalid_timestamps: u64,
}

/// 获取JT808协议处理诊断报告 — 全部从真实数据源查询
#[utoipa::path(
    get,
    path = "/api/protocol/jt808-diagnostic",
    tag = "Protocol",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_jt808_diagnostic_report() -> HttpResponse {
    use crate::database::read_write_pool::get_read_write_pool;
    use crate::device_connection::DeviceConnectionManager;
    use crate::init::protocol_handlers::jt808::get_jt808_session_manager;

    let report_time = chrono::Utc::now();
    let dcm = DeviceConnectionManager::global();

    // ── 1. 端口状态（从 PORT_STATS 实时读取）──
    let port_status = {
        if let Some(entry) = crate::routes::port_status::get_port_stats_entry(8988) {
            PortStatus {
                port: 8988,
                protocol: "JT808+JT1078".to_string(),
                is_listening: entry.state.as_str() != "unbound"
                    && entry.state.as_str() != "stopped",
                connections_count: dcm.connected_count() as u32,
                packets_received: entry.packets_rx,
                packets_sent: entry.packets_tx,
            }
        } else {
            PortStatus {
                port: 8988,
                protocol: "JT808+JT1078".to_string(),
                is_listening: false,
                connections_count: 0,
                packets_received: 0,
                packets_sent: 0,
            }
        }
    };

    // ── 2. 协议版本信息（标准定义，不变）──
    let protocol_versions = vec![
        ProtocolVersionInfo {
            version: "JT808-2011".to_string(),
            frame_format: "7e...7e".to_string(),
            phone_field_width: 6,
            checksum_type: "xor".to_string(),
        },
        ProtocolVersionInfo {
            version: "JT808-2013".to_string(),
            frame_format: "7e...7e".to_string(),
            phone_field_width: 6,
            checksum_type: "xor".to_string(),
        },
        ProtocolVersionInfo {
            version: "JT808-2019".to_string(),
            frame_format: "7e...7e".to_string(),
            phone_field_width: 10,
            checksum_type: "xor".to_string(),
        },
    ];

    // ── 3. 设备会话列表（合并 DCM + SessionManager + 版本协商）──
    let device_sessions = {
        let connected_ids = dcm.connected_devices();
        let version_map: std::collections::HashMap<String, u8> =
            dcm.get_all_versions().into_iter().collect();

        // 尝试从 SessionManager 获取认证状态和心跳信息
        let session_map: std::collections::HashMap<
            String,
            crate::protocols::jt808::session::Jt808DeviceSession,
        > = if let Some(sm) = get_jt808_session_manager() {
            sm.get_all_sessions()
                .await
                .into_iter()
                .map(|s| (s.terminal_no.clone(), s))
                .collect()
        } else {
            std::collections::HashMap::new()
        };

        if connected_ids.is_empty() && session_map.is_empty() {
            vec![DeviceSessionInfo {
                terminal_no: "N/A".to_string(),
                auth_status: "no_connections".to_string(),
                last_activity: report_time,
                heartbeat_time: None,
                is_online: false,
                protocol_version: "unknown".to_string(),
            }]
        } else {
            // 合并去重：DCM中的已连接设备 + SessionManager中的历史会话
            let mut all_ids: Vec<String> = connected_ids.clone();
            for id in session_map.keys() {
                if !all_ids.contains(id) {
                    all_ids.push(id.clone());
                }
            }

            all_ids
                .into_iter()
                .map(|terminal_no| {
                    let session = session_map.get(&terminal_no);
                    let is_online = dcm.is_connected(&terminal_no);
                    let auth_status = session
                        .map(|s| match s.auth_status {
                            crate::protocols::jt808::session::AuthStatus::Authenticated => {
                                "authenticated"
                            },
                            crate::protocols::jt808::session::AuthStatus::Authenticating => {
                                "authenticating"
                            },
                            crate::protocols::jt808::session::AuthStatus::Unauthenticated => {
                                "unauthenticated"
                            },
                            crate::protocols::jt808::session::AuthStatus::Failed => "failed",
                        })
                        .unwrap_or("unknown");

                    let protocol_version = version_map
                        .get(&terminal_no)
                        .map(|&code| match code {
                            0 => "V2011".to_string(),
                            1 => "V2013".to_string(),
                            2 => "V2019".to_string(),
                            _ => format!("v{}", code),
                        })
                        .or_else(|| session.as_ref().and_then(|s| s.version.clone()))
                        .unwrap_or_else(|| "unknown".to_string());

                    DeviceSessionInfo {
                        terminal_no: terminal_no.clone(),
                        auth_status: auth_status.to_string(),
                        last_activity: session.map(|s| s.last_activity).unwrap_or(report_time),
                        heartbeat_time: session.map(|s| s.heartbeat_time),
                        is_online,
                        protocol_version,
                    }
                })
                .collect()
        }
    };

    // ── 4. 最近GPS位置记录（从 vehicle_locations 查询）──
    let recent_locations = {
        let rw_pool = get_read_write_pool();
        let pool = rw_pool.read_pool();
        match sqlx::query_as::<_, (String, f64, f64, f64, chrono::DateTime<chrono::Utc>, i32)>(
            r#"SELECT vl.vehicle_id::text, vl.latitude, vl.longitude, vl.speed, vl.timestamp, vl.status
               FROM vehicle_locations vl
               ORDER BY vl.timestamp DESC NULLS LAST
               LIMIT 20"#
        )
        .fetch_all(pool)
        .await
        {
            Ok(rows) => {
                rows.into_iter().map(|(veh_id, lat, lng, speed, ts, status)| {
                    LocationRecord {
                        terminal_no: veh_id,
                        latitude: lat,
                        longitude: lng,
                        speed,
                        timestamp: ts,
                        is_valid: !(lat == 0.0 && lng == 0.0)
                            && lat >= 18.0 && lat <= 54.0
                            && lng >= 73.0 && lng <= 136.0,
                        parse_method: format!("vehicle_locations(status={})", status),
                    }
                }).collect()
            }
            Err(e) => {
                tracing::warn!("[DIAG] Failed to query vehicle_locations: {}", e);
                vec![]
            }
        }
    };

    // ── 5. 错误统计（从 Prometheus 指标读取）──
    let error_stats = {
        // 使用 VideoGatewayMetrics 的 Prometheus counter
        // tcp_decode_errors 包含了校验和错误、帧格式错误等
        let total_parse_errors = {
            // 通过全局指标读取，如果 Prometheus 未初始化则使用 0
            crate::video::metrics::VideoGatewayMetrics::global()
                .tcp_decode_errors
                .get()
        };
        let checksum_errors = {
            // checksum 错误没有单独 counter，归入 total_parse_errors
            // 此处通过 JT808CODEC 中的校验失败计数获取（如果有）
            // 保守起见区分出 checksum_errors = 0，后续可扩展
            // 通过 jt1078_parse_errors 作为额外参考
            crate::video::metrics::VideoGatewayMetrics::global()
                .jt1078_parse_errors
                .get()
        };

        ErrorStatistics {
            total_parse_errors,
            checksum_errors,
            invalid_coordinates: 0, // 坐标验证逻辑分散在 persist_jt808_location 中
            invalid_timestamps: 0,  // 时间戳合法性由 parse_body 保证，归入 total_parse_errors
        }
    };

    // ── 6. 智能建议（根据实际状态动态生成）──
    let server_ip = std::env::var("SERVER_HOST")
        .unwrap_or_else(|_| std::env::var("BIND_ADDRESS").unwrap_or_else(|_| "未配置".to_string()));

    let mut recommendations: Vec<String> = Vec::new();

    // 检查 SERVER_HOST
    if server_ip == "未配置" {
        recommendations.push(
            "🚨 SERVER_HOST 环境变量未配置！终端可能向错误IP推流，导致视频黑屏。".to_string(),
        );
        recommendations.push(format!(
            "   → 设置方法: nssm set CarpTMS AppEnvironmentExtra SERVER_HOST=<公网IP>"
        ));
    } else {
        recommendations.push(format!(
            "✅ 服务器IP已配置: SERVER_HOST={}（0x9101指令中使用此IP）",
            server_ip
        ));
    }

    // 检查端口监听
    if !port_status.is_listening {
        recommendations.push("🚨 端口 8988 未监听！JT808/JT1078 服务未启动。".to_string());
    }

    // 检查设备连接
    let connected_count = dcm.connected_count();
    if connected_count == 0 {
        recommendations.push(
            "📡 当前无设备连接。请检查: ①终端是否已供电 ②设备配置的服务器地址是否正确 ③防火墙是否放通8988端口"
                .to_string()
        );
    } else {
        recommendations.push(format!(
            "✅ 当前在线设备数: {}（DCM连接数）",
            connected_count
        ));
    }

    // 检查位置数据
    if recent_locations.is_empty() {
        recommendations.push(
            "📍 数据库无GPS位置记录。如果设备在线，请检查: ①终端是否上报0x0200位置数据 ②vehicle_locations表是否存在"
                .to_string()
        );
    } else {
        let valid_count = recent_locations.iter().filter(|l| l.is_valid).count();
        let invalid_count = recent_locations.len() - valid_count;
        if invalid_count > 0 {
            recommendations.push(format!(
                "⚠️  最近位置中有 {} 条坐标异常（全零或超出中国范围），可能是终端GPS未锁定",
                invalid_count
            ));
        }
        if valid_count > 0 {
            recommendations.push(format!("✅ 最近 {} 条有效GPS记录已入库", valid_count));
        }
    }

    // 检查会话管理器状态
    let sm_available = get_jt808_session_manager().is_some();
    if !sm_available {
        recommendations
            .push("⚠️  JT808 SessionManager 未初始化。设备和协议版本管理功能受限。".to_string());
    }

    // 检查错误率
    if error_stats.total_parse_errors > 100 {
        recommendations.push(format!(
            "⚠️  累计解析错误次数较高({}), 请检查: ①终端协议版本是否匹配 ②终端固件是否有bug",
            error_stats.total_parse_errors
        ));
    }

    // NAT/防火墙建议
    recommendations.push(format!(
        "🔒 防火墙检查: 确保TCP 8988端口已放通（当前入站包数: {}）",
        port_status.packets_received
    ));

    let report = Jt808DiagnosticReport {
        report_time,
        port_status,
        protocol_versions,
        device_sessions,
        recent_locations,
        error_stats,
        recommendations,
    };

    HttpResponse::Ok().json(serde_json::json!({
        "success": true,
        "data": report
    }))
}

// 配置协议管理路由
pub fn configure_protocol_routes(cfg: &mut web::ServiceConfig) {
    cfg.service(
        web::scope("/protocol")
            .route("/versions", web::get().to(get_supported_versions))
            .route("/negotiate", web::post().to(negotiate_protocol))
            .route("/allocate-port", web::post().to(allocate_port))
            .route("/extensions", web::get().to(get_extensions))
            .route("/detect", web::get().to(protocol_version_detect))
            .route(
                "/jt808-diagnostic",
                web::get().to(get_jt808_diagnostic_report),
            ),
    );
}
