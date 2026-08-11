//! MQTT 协议处理器
//! 从 finalize.rs 拆分 — Phase 1 协议处理器迁移
//!
//! ## v1.5 变更 (2026-07-03)
//! - `POOL_INIT3` (独立DB池) → 使用 `ServiceContainer` 传入的主连接池
//! - `broadcast_to_ws` → `gateway::websocket_manager::broadcast_to_ws`
//!
//! 包含:
//! - MQTT 设备会话管理 + 认证 (DB 查询)
//! - PUBLISH 消息路由 (车辆GPS/状态/报警/传感器/对讲机/无人机)
//! - MQTT GPS 位置持久化
//! - MQTT Broker TCP 服务器

use sqlx::{PgPool, Row};
use std::collections::HashMap;
use std::sync::OnceLock;
use tracing::{debug, error, info, warn};

use crate::platform::protocols_extended::MqttProtocolParser;
use crate::protocols::jt808::version::strip_leading_zeros;

use crate::gateway::websocket_manager::broadcast_to_ws;

/// MQTT 设备会话信息
#[derive(Clone, Debug)]
#[allow(dead_code)]
struct MqttSession {
    #[allow(dead_code)]
    client_id: String,
    #[allow(dead_code)]
    username: Option<String>,
    #[allow(dead_code)]
    device_id: Option<i32>, // 认证成功后关联的数据库设备ID
    device_type: Option<String>, // 设备类型：walkie_talkie/drone/sensor/gps_tracker
    #[allow(dead_code)]
    connect_time: std::time::Instant,
}

/// 全局 MQTT 会话表（peer_addr → 会话信息）
static MQTT_SESSIONS: OnceLock<std::sync::Mutex<HashMap<String, MqttSession>>> = OnceLock::new();

fn mqtt_sessions() -> &'static std::sync::Mutex<HashMap<String, MqttSession>> {
    MQTT_SESSIONS.get_or_init(|| std::sync::Mutex::new(HashMap::new()))
}

/// 从 MQTT CONNECT 原始字节中提取 username 和 password
fn extract_mqtt_credentials(data: &[u8]) -> (String, Option<String>, Option<String>) {
    let (_, header_end) =
        crate::platform::protocols_extended::decode_remaining_length(data, 1).unwrap_or((0, 2));
    let mut pos = header_end;

    // 跳过协议名 + 协议级别 + 连接标志 + 保活
    let (client_id, next_pos) = read_mqtt_utf8(data, pos).unwrap_or((String::new(), pos));
    pos = next_pos;

    // 用户名（如果 flags bit 7 = 1）
    let username = if data.len() > header_end && data[header_end + 1] & 0x80 != 0 {
        let (u, np) = read_mqtt_utf8(data, pos).unwrap_or((String::new(), pos));
        pos = np;
        Some(u)
    } else {
        None
    };

    // 密码（如果 flags bit 6 = 1）
    let password = if data.len() > header_end && data[header_end + 1] & 0x40 != 0 {
        let (p, _) = read_mqtt_utf8(data, pos).unwrap_or((String::new(), pos));
        Some(p)
    } else {
        None
    };

    (client_id, username, password)
}

/// 从原始字节读取 UTF-8 字符串（2字节长度前缀 + 数据）
fn read_mqtt_utf8(data: &[u8], pos: usize) -> Option<(String, usize)> {
    if pos + 1 >= data.len() {
        return None;
    }
    let len = u16::from_be_bytes([data[pos], data[pos + 1]]) as usize;
    let start = pos + 2;
    if start + len > data.len() {
        return None;
    }
    Some((
        String::from_utf8_lossy(&data[start..start + len]).to_string(),
        start + len,
    ))
}

/// MQTT 设备身份认证 — 查询 devices 表验证设备合法性
/// 支持的认证方式：
///   1. username = device_id（或 sim_card_no），password = token/serial_number
///   2. client_id 匹配设备的 serial_number
///   返回:
///   - `Ok(Some(device_id, device_type))` 认证成功
///   - `Ok(None)` 认证通过但未绑定具体设备（允许匿名监控类设备）
///   - `Err(return_code)` 认证失败，返回 CONNACK 错误码
pub(crate) async fn authenticate_mqtt_device(
    pool: &PgPool,
    client_id: &str,
    username: Option<&str>,
    password: Option<&str>,
) -> Result<Option<(i32, String)>, u8> {
    // 场景1: 有用户名 → 按 device_id 或 sim_card_no 查设备
    if let Some(user) = username {
        let row = sqlx::query(
            "SELECT device_id, device_type, serial_number FROM devices \
             WHERE device_id = $1 OR sim_card_no = $1 LIMIT 1",
        )
        .bind(user)
        .fetch_optional(pool)
        .await
        .map_err(|e| {
            warn!("[MQTT-AUTH] DB query error for user={}: {:?}", user, e);
            5 // 5=Connection Refused (server error)
        })?;

        if let Some(row) = row {
            let db_id: i32 = row.get("device_id");
            let dev_type: String = row.get("device_type");
            let serial: String = row.get("serial_number");
            // 验证密码/令牌
            if let Some(pwd) = password {
                if pwd.is_empty() || pwd == serial {
                    info!(
                        "[MQTT-AUTH] Auth OK: user={} device_id={} type={}",
                        user, db_id, dev_type
                    );
                    return Ok(Some((db_id, dev_type)));
                }
                warn!(
                    "[MQTT-AUTH] Password mismatch for user={}, expected serial={}",
                    user, serial
                );
                return Err(4); // 4=Bad Username or Password
            }
            // 无密码但有有效设备 → 允许连接（传感器/对讲机等轻量设备）
            info!(
                "[MQTT-AUTH] Auth OK (no-password): user={} device_id={} type={}",
                user, db_id, dev_type
            );
            return Ok(Some((db_id, dev_type)));
        }

        warn!("[MQTT-AUTH] Unknown device: username={}", user);
        return Err(4);
    }

    // 场景2: 无用户名 → 尝试用 client_id 查找设备（匿名模式）
    if !client_id.is_empty() {
        let row = sqlx::query(
            "SELECT device_id, device_type FROM devices WHERE serial_number = $1 LIMIT 1",
        )
        .bind(client_id)
        .fetch_optional(pool)
        .await
        .map_err(|_| 5)?;

        if let Some(row) = row {
            let db_id: i32 = row.get("device_id");
            let dev_type: String = row.get("device_type");
            info!(
                "[MQTT-AUTH] Anonymous auth OK: client_id={} device_id={} type={}",
                client_id, db_id, dev_type
            );
            return Ok(Some((db_id, dev_type)));
        }
    }

    // 场景3: 完全匿名 — 允许连接但不绑定设备（仅限监控/测试用途）
    debug!(
        "[MQTT-AUTH] Anonymous connection accepted: client_id={}",
        client_id
    );
    Ok(None)
}

/// 处理 MQTT PUBLISH 消息（v1.5: 接收主连接池）
/// 支持的 topic 格式：
///   - vehicle/{terminal_no}/gps      → GPS位置数据
///   - vehicle/{terminal_no}/status    → 设备状态上报
///   - vehicle/{terminal_no}/alarm     → 报警数据
///   - sensor/{terminal_no}/{type}     → 传感器数据
pub(crate) async fn handle_mqtt_publish(topic: &str, payload: &[u8], pool: &PgPool) {
    use serde_json::Value;

    let payload_str = String::from_utf8_lossy(payload);
    debug!(
        "[MQTT-BIZ] Processing topic={}, payload_len={}",
        topic,
        payload.len()
    );

    // 解析 JSON payload
    let json: Value = match serde_json::from_str(&payload_str) {
        Ok(v) => v,
        Err(_) => {
            debug!("[MQTT-BIZ] Non-JSON payload on topic={}, skipping", topic);
            return;
        },
    };

    // 按 topic 路由处理
    let parts: Vec<&str> = topic.split('/').collect();

    if parts.len() >= 3 && parts[0] == "vehicle" {
        let terminal_no = parts[1].to_string();
        let msg_type = parts[2];

        match msg_type {
            "gps" | "location" | "position" => {
                if let (Some(lat), Some(lng)) = (
                    json.get("lat")
                        .or(json.get("latitude"))
                        .and_then(|v| v.as_f64()),
                    json.get("lng")
                        .or(json.get("lon").or(json.get("longitude")))
                        .and_then(|v| v.as_f64()),
                ) {
                    if let Err(e) = persist_mqtt_gps_location(
                        pool,
                        &terminal_no,
                        lat,
                        lng,
                        json.get("speed").and_then(|v| v.as_f64()).unwrap_or(0.0),
                        json.get("direction")
                            .or(json.get("heading"))
                            .and_then(|v| v.as_i64())
                            .unwrap_or(0) as f64,
                        json.get("altitude")
                            .or(json.get("alt"))
                            .and_then(|v| v.as_f64()),
                        json.get("alarm_flag").and_then(|v| v.as_i64()).unwrap_or(0) as u32,
                    )
                    .await
                    {
                        warn!(
                            "[MQTT-BIZ] Failed to persist GPS for {}: {:?}",
                            terminal_no, e
                        );
                    } else {
                        info!(
                            "[MQTT-BIZ] GPS persisted: device={} lat={:.6} lon={:.6}",
                            terminal_no, lat, lng
                        );
                    }
                }
            },
            "status" => {
                info!(
                    "[MQTT-BIZ] Status update from device={}: {}",
                    terminal_no, json
                );
            },
            "alarm" => {
                warn!("[MQTT-BIZ] Alarm from device={}: {}", terminal_no, json);
            },
            _ => {
                debug!(
                    "[MQTT-BIZ] Unhandled vehicle msg_type={} from device={}",
                    msg_type, terminal_no
                );
            },
        }
    } else if parts.len() >= 2 && parts[0] == "sensor" {
        debug!(
            "[MQTT-BIZ] Sensor data on topic={}: {} bytes",
            topic,
            payload.len()
        );
    } else {
        debug!("[MQTT-BIZ] Unhandled topic pattern: {}", topic);
    }
}

/// 按 MQTT 设备类型路由消息到不同的业务处理逻辑（v1.5: 接收主连接池）
pub(crate) async fn handle_mqtt_publish_routed(
    device_type: &str,
    topic: &str,
    payload: &[u8],
    pool: &PgPool,
) {
    match device_type {
        // ── 对讲机 ──
        "walkie_talkie" | "intercom" | "对讲机" => {
            let parts: Vec<&str> = topic.split('/').collect();
            if parts.len() >= 3 {
                let msg_type = parts[2];
                match msg_type {
                    "audio" => {
                        info!(
                            "[MQTT-对讲] Audio frame from {}: {}B",
                            parts[1],
                            payload.len()
                        );
                        broadcast_to_ws(
                            "walkie_audio",
                            parts[1],
                            serde_json::json!({
                                "size": payload.len(),
                                "format": "opus",
                            }),
                        )
                        .await;
                    },
                    "ptt" => {
                        info!(
                            "[MQTT-对讲] PTT event from {}: {:?}",
                            parts[1],
                            String::from_utf8_lossy(payload)
                        );
                        broadcast_to_ws(
                            "walkie_ptt",
                            parts[1],
                            serde_json::json!({
                                "event": String::from_utf8_lossy(payload),
                            }),
                        )
                        .await;
                    },
                    "location" => {
                        handle_mqtt_publish(topic, payload, pool).await;
                    },
                    _ => {
                        debug!("[MQTT-对讲] Unknown msg_type={}", msg_type);
                        handle_mqtt_publish(topic, payload, pool).await;
                    },
                }
            } else {
                handle_mqtt_publish(topic, payload, pool).await;
            }
        },

        // ── 无人机 ──
        "drone" | "uav" | "无人机" | "drone_nest" | "机巢" => {
            let parts: Vec<&str> = topic.split('/').collect();
            if parts.len() >= 3 {
                let msg_type = parts[2];
                match msg_type {
                    "telemetry" | "status" => {
                        info!(
                            "[MQTT-无人机] Telemetry from {}: {}B",
                            parts[1],
                            payload.len()
                        );
                        if let Ok(json) = serde_json::from_slice::<serde_json::Value>(payload) {
                            if json.get("lat").or(json.get("latitude")).is_some() {
                                handle_mqtt_publish(topic, payload, pool).await;
                            }
                            broadcast_to_ws("drone_telemetry", parts[1], json).await;
                        }
                    },
                    "battery" => {
                        info!(
                            "[MQTT-无人机] Battery from {}: {:?}",
                            parts[1],
                            String::from_utf8_lossy(payload)
                        );
                    },
                    "video" | "snapshot" => {
                        info!(
                            "[MQTT-无人机] Video/snapshot from {}: {}B",
                            parts[1],
                            payload.len()
                        );
                    },
                    "flight" => {
                        info!(
                            "[MQTT-无人机] Flight data from {}: {}B",
                            parts[1],
                            payload.len()
                        );
                        if let Ok(json) = serde_json::from_slice::<serde_json::Value>(payload) {
                            broadcast_to_ws("drone_flight", parts[1], json).await;
                        }
                    },
                    "mission" => {
                        info!(
                            "[MQTT-无人机] Mission update from {}: {}B",
                            parts[1],
                            payload.len()
                        );
                    },
                    _ => {
                        debug!("[MQTT-无人机] Unknown msg_type={}", msg_type);
                        handle_mqtt_publish(topic, payload, pool).await;
                    },
                }
            } else {
                handle_mqtt_publish(topic, payload, pool).await;
            }
        },

        // ── IoT 传感器 ──
        "sensor" | "传感器" | "temperature" | "humidity" | "gas" => {
            let parts: Vec<&str> = topic.split('/').collect();
            if parts.len() >= 3 {
                let sensor_type = parts[2];
                info!(
                    "[MQTT-传感器] [{}] from {}: {}B",
                    sensor_type,
                    parts[1],
                    payload.len()
                );
                if let Ok(json) = serde_json::from_slice::<serde_json::Value>(payload) {
                    broadcast_to_ws(
                        "sensor_data",
                        parts[1],
                        serde_json::json!({
                            "sensor_type": sensor_type,
                            "value": json,
                        }),
                    )
                    .await;
                }
            } else {
                handle_mqtt_publish(topic, payload, pool).await;
            }
        },

        // ── GPS 追踪器（默认）──
        "gps_tracker" | "gps" | "定位器" | "vehicle" => {
            handle_mqtt_publish(topic, payload, pool).await;
        },
        _ => {
            handle_mqtt_publish(topic, payload, pool).await;
        },
    }
}

/// 将 MQTT 上报的 GPS 数据持久化到数据库（v1.5: 使用主连接池）
pub(crate) async fn persist_mqtt_gps_location(
    pool: &PgPool,
    terminal_no: &str,
    latitude: f64,
    longitude: f64,
    speed: f64,
    direction: f64,
    altitude: Option<f64>,
    alarm_flag: u32,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    // 通过 terminal_no 查找对应的 vehicle_id
    let vehicle_id: Option<i32> =
        sqlx::query_scalar("SELECT vehicle_id FROM vehicles WHERE terminal_no = $1 LIMIT 1")
            .bind(strip_leading_zeros(terminal_no))
            .fetch_optional(pool)
            .await?
            .flatten();

    let vid = match vehicle_id {
        Some(v) => v,
        None => {
            debug!(
                "[MQTT-DB] No vehicle found for terminal_no={}, skipping",
                terminal_no
            );
            return Ok(());
        },
    };

    // Upsert 到 vehicle_locations 表
    sqlx::query(
        r#"INSERT INTO vehicle_locations (vehicle_id, latitude, longitude, speed, direction, altitude, alarm_flag, status, timestamp)
           VALUES ($1, $2, $3, $4, $5, $6, $7, 1, NOW())
           ON CONFLICT (vehicle_id) DO UPDATE SET
             latitude = EXCLUDED.latitude,
             longitude = EXCLUDED.longitude,
             speed = EXCLUDED.speed,
             direction = EXCLUDED.direction,
             altitude = COALESCE(EXCLUDED.altitude, vehicle_locations.altitude),
             alarm_flag = EXCLUDED.alarm_flag,
             status = EXCLUDED.status,
             timestamp = EXCLUDED.timestamp,
             update_time = NOW()"#
    )
    .bind(vid)
    .bind(latitude)
    .bind(longitude)
    .bind(speed)
    .bind(direction as i32)
    .bind(altitude)
    .bind(alarm_flag as i64)
    .execute(pool)
    .await?;

    // 同步写入 vehicle_realtime_locations 表
    sqlx::query(
        r#"INSERT INTO vehicle_realtime_locations (vehicle_id, phone, latitude, longitude, speed, direction, altitude, status, gps_time, update_time)
           VALUES ($1, $2, $3, $4, $5, $6, $7, 1, NOW(), NOW())
           ON CONFLICT (vehicle_id) DO UPDATE SET
             phone = EXCLUDED.phone,
             latitude = EXCLUDED.latitude,
             longitude = EXCLUDED.longitude,
             speed = EXCLUDED.speed,
             direction = EXCLUDED.direction,
             altitude = COALESCE(EXCLUDED.altitude, vehicle_realtime_locations.altitude),
             status = 1,
             gps_time = EXCLUDED.gps_time,
             update_time = NOW()"#
    )
    .bind(vid)
    .bind(terminal_no)
    .bind(latitude)
    .bind(longitude)
    .bind(speed)
    .bind(direction as i32)
    .bind(altitude)
    .execute(pool)
    .await?;

    // 写入 vehicle_gps_history 表（单车单日表 + 旧表双写）
    crate::gps_history::write_gps_record(
        pool,
        &crate::gps_history::GpsRecord {
            vehicle_id: vid,
            phone: terminal_no.to_string(),
            latitude,
            longitude,
            speed,
            direction,
            altitude: altitude.unwrap_or(0.0),
            alarm_flag: alarm_flag as u32,
            status: 1,
            timestamp: chrono::Utc::now(),
        },
    )
    .await;

    // 更新 vehicles.last_gps_time
    sqlx::query("UPDATE vehicles SET last_gps_time = CURRENT_TIMESTAMP WHERE vehicle_id = $1")
        .bind(vid)
        .execute(pool)
        .await?;

    // ── WebSocket 实时推送 ──
    let mqtt_gps_payload = serde_json::json!({
        "vehicle_id": vid,
        "terminal_no": terminal_no,
        "latitude": latitude,
        "longitude": longitude,
        "speed": speed,
        "direction": direction,
        "altitude": altitude,
        "alarm_flag": alarm_flag,
        "protocol": "MQTT"
    });
    broadcast_to_ws("vehicle_location", terminal_no, mqtt_gps_payload).await;

    Ok(())
}

/// P1: MQTT Broker — IoT 设备通信
pub(crate) fn start_mqtt_broker(pool: PgPool) {
    let port: u16 = std::env::var("MQTT_PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1883);
    let server_id = std::env::var("MQTT_SERVER_ID").unwrap_or_else(|_| "carptms-mqtt".to_string());

    info!(
        "Starting MQTT broker on 0.0.0.0:{} (server_id={})",
        port, server_id
    );

    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build();
        let pool = pool.clone();
        match rt {
            Ok(runtime) => runtime.block_on(async {
                use tokio::net::TcpListener;
                use tokio::io::{AsyncReadExt, AsyncWriteExt};

                let addr = format!("0.0.0.0:{}", port);
                match TcpListener::bind(&addr).await {
                    Ok(listener) => {
                        crate::routes::port_status::mark_port_bound(port);
                        info!("MQTT broker listening on {}", addr);
                        loop {
                            match listener.accept().await {
                                Ok((mut stream, peer_addr)) => {
                                    crate::routes::port_status::record_connection(port);
                                    let sid = server_id.clone();
                                    let pool = pool.clone();
                                    info!("[MQTT] New connection from {}", peer_addr);
                                    tokio::spawn(async move {
                                        let parser = MqttProtocolParser::new(sid);
                                        let mut buf = [0u8; 8192];
                                        loop {
                                            match stream.read(&mut buf).await {
                                                Ok(0) => {
                                                    info!("[MQTT] {} disconnected", peer_addr);
                                                    break;
                                                }
                                                Ok(n) => {
                                                    crate::routes::port_status::record_packet_rx(port);
                                                    let packet_type = (buf[0] >> 4) & 0x0F;
                                                    let response = match packet_type {
                                                        // CONNECT: 设备认证
                                                        1 => {
                                                            let (client_id, username_opt, password_opt) =
                                                                extract_mqtt_credentials(&buf[..n]);

                                                            let auth_result = authenticate_mqtt_device(
                                                                &pool,
                                                                &client_id,
                                                                username_opt.as_deref(),
                                                                password_opt.as_deref(),
                                                            ).await;

                                                            match auth_result {
                                                                Ok(device_info) => {
                                                                    let (dev_id, dev_type) = device_info
                                                                        .map(|(id, t)| (Some(id), Some(t)))
                                                                        .unwrap_or((None, None));
                                                                    let username_for_log = username_opt.clone();
                                                                    if let Ok(mut sessions) = mqtt_sessions().lock() {
                                                                        sessions.insert(peer_addr.to_string(), MqttSession {
                                                                            client_id: client_id.clone(),
                                                                            username: username_opt,
                                                                            device_id: dev_id,
                                                                            device_type: dev_type.clone(),
                                                                            connect_time: std::time::Instant::now(),
                                                                        });
                                                                    }
                                                                    info!("[MQTT] CONNECT OK: peer={} client_id={} user={:?} device={:?} type={:?}",
                                                                        peer_addr, client_id, username_for_log, dev_id, dev_type);
                                                                    broadcast_to_ws("mqtt_connect", &client_id, serde_json::json!({
                                                                        "peer": peer_addr,
                                                                        "device_id": dev_id,
                                                                        "device_type": dev_type,
                                                                    })).await;
                                                                    Some(MqttProtocolParser::connack(false, 0))
                                                                }
                                                                Err(code) => {
                                                                    warn!("[MQTT] CONNECT REJECTED: peer={} client_id={} user={:?} code={}",
                                                                        peer_addr, client_id, username_opt, code);
                                                                    Some(MqttProtocolParser::connack(false, code))
                                                                }
                                                            }
                                                        }
                                                        // SUBSCRIBE
                                                        8 => {
                                                            let msg_id = if n > 4 { u16::from_be_bytes([buf[2], buf[3]]) } else { 0 };
                                                            let mut granted_qos: Vec<u8> = Vec::new();
                                                            match parser.parse_full(&buf[..n]) {
                                                                Ok(msg) => {
                                                                    let payload_str = String::from_utf8_lossy(&msg.payload);
                                                                    debug!("[MQTT] SUBSCRIBE from {}: {}", peer_addr, payload_str);

                                                                    let peer_key = peer_addr.to_string();
                                                                    let is_authed = mqtt_sessions().lock()
                                                                        .map(|s| s.contains_key(&peer_key))
                                                                        .unwrap_or(false);

                                                                    if let Some(topics_start) = payload_str.find("topics=[") {
                                                                        let topics_str = &payload_str[topics_start + 8..];
                                                                        let topics_end = topics_str.find(']').unwrap_or(topics_str.len());
                                                                        for topic in topics_str[..topics_end].split(", ") {
                                                                            let trimmed = topic.trim().trim_matches('"').trim_matches('\'');
                                                                            if !trimmed.is_empty() {
                                                                                let qos = if is_authed || trimmed.starts_with("$SYS/") {
                                                                                    1
                                                                                } else { 0x80 };
                                                                                granted_qos.push(qos);
                                                                                info!("[MQTT] SUB {} → {} (qos={}, authed={})", peer_addr, trimmed, qos & 0x03, is_authed);
                                                                            }
                                                                        }
                                                                    }
                                                                }
                                                                Err(e) => warn!("[MQTT] SUBSCRIBE parse error: {}", e),
                                                            }
                                                            if granted_qos.is_empty() { granted_qos.push(0); }
                                                            Some(MqttProtocolParser::suback_with_qos(msg_id, &granted_qos))
                                                        }
                                                        // PINGREQ
                                                        12 => { Some(MqttProtocolParser::pingresp()) }
                                                        // PUBLISH: 消息路由
                                                        3 => {
                                                            let mqtt_qos = (buf[0] >> 1) & 0x03;
                                                            let mut mqtt_packet_id: Option<u16> = None;
                                                            match parser.parse_full(&buf[..n]) {
                                                                Ok(msg) => {
                                                                    let peer_key = peer_addr.to_string();
                                                                    let session_info = mqtt_sessions().lock()
                                                                        .ok()
                                                                        .and_then(|s| s.get(&peer_key).cloned());

                                                                    let dev_type = session_info.as_ref()
                                                                        .and_then(|s| s.device_type.clone())
                                                                        .unwrap_or_else(|| "unknown".to_string());

                                                                    info!("[MQTT] PUBLISH [{}] topic={} len={}B qos={:?}",
                                                                        dev_type, msg.topic, msg.payload.len(), msg.qos);

                                                                    let topic = msg.topic.clone();
                                                                    let payload = msg.payload.clone();
                                                                    let pool_clone = pool.clone();
                                                                    tokio::spawn(async move {
                                                                        handle_mqtt_publish_routed(
                                                                            &dev_type, &topic, &payload, &pool_clone,
                                                                        ).await;
                                                                    });
                                                                }
                                                                Err(e) => warn!("[MQTT] PUBLISH parse error: {}", e),
                                                            }
                                                            if mqtt_qos > 0 {
                                                                let mut idx = 1;
                                                                while idx < n && (buf[idx] & 0x80) != 0 { idx += 1; }
                                                                idx += 1;
                                                                if idx + 2 <= n { idx += 2; }
                                                                while idx < n && buf[idx] != 0x00 { idx += 1; }
                                                                idx += 1;
                                                                if idx + 1 < n {
                                                                    mqtt_packet_id = Some(u16::from_be_bytes([buf[idx], buf[idx + 1]]));
                                                                }
                                                                Some(MqttProtocolParser::puback(mqtt_packet_id.unwrap_or(0)))
                                                            } else { None }
                                                        }
                                                        _ => None,
                                                    };
                                                    if let Some(resp) = response {
                                                        if let Err(e) = stream.write_all(&resp).await {
                                                            warn!("[MQTT] write error: {}", e);
                                                            break;
                                                        }
                                                    }
                                                }
                                                Err(e) => {
                                                    warn!("[MQTT] {} read error: {}", peer_addr, e);
                                                    break;
                                                }
                                            }
                                        }
                                    });
                                }
                                Err(e) => warn!("[MQTT] accept error: {}", e),
                            }
                        }
                    }
                    Err(e) => error!("Failed to bind MQTT port {}: {}", port, e),
                }
            }),
            Err(e) => error!("Failed to build tokio runtime for MQTT: {}", e),
        }
    });
}
