//! LoRaWAN 网关协议处理器
//! 从 finalize.rs 拆分 — Phase 1 协议处理器迁移
//!
//! 全链路: 接收→解析→认证→解密→入库→推送→回复

use sqlx::PgPool;
use std::collections::HashMap;
use tokio::net::UdpSocket;
use tracing::{error, info, warn};

use crate::gateway::websocket_manager::broadcast_to_ws;

/// P1: LoRaWAN Gateway (UDP 1700)
pub(crate) fn start_lorawan_gateway(pool: PgPool) {
    info!("Starting LoRaWAN gateway on 0.0.0.0:1700 (UDP, full pipeline)...");
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build();
        match rt {
            Ok(runtime) => runtime.block_on(async move {
                match UdpSocket::bind("0.0.0.0:1700").await {
                    Ok(socket) => {
                        crate::routes::port_status::mark_port_bound(1700);
                        info!("LoRaWAN gateway listening on 0.0.0.0:1700 (full pipeline active)");

                        let parser = crate::platform::protocols_extended::LoraWanProtocolParser::new(
                            hex::decode("2B7E151628AED2A6ABF7158809CF4F3C").unwrap_or(vec![0; 16])
                        );
                        let mut buf = [0u8; 1024];
                        let mut joined_devices: HashMap<String, ([u8; 8], Vec<u8>)> = HashMap::new();
                        // P1-5: DevAddr → vehicle_id 映射（JoinRequest 时缓存，DataUp GPS 路径使用）
                        let mut dev_addr_vehicle_map: HashMap<String, Option<i32>> = HashMap::new();

                        loop {
                            match socket.recv_from(&mut buf).await {
                                Ok((n, src)) => {
                                    crate::routes::port_status::record_packet_rx(1700);
                                    match parser.parse_message(&buf[..n]) {
                                        Ok(msg) => {
                                            match msg {
                                                crate::platform::protocols_extended::LorawanParsedMessage::JoinRequest { dev_eui, app_eui, dev_nonce: _dev_nonce } => {
                                                    let dev_eui_hex = hex::encode(dev_eui);
                                                    info!("[LoRaWAN] JoinRequest from {} (AppEUI={})", &dev_eui_hex, hex::encode(app_eui));

                                                    let auth_result = sqlx::query_as::<_, (String, String, Option<String>, Option<i32>)>(
                                                        "SELECT device_id, serial_number, device_type, vehicle_id FROM devices \
                                                         WHERE sim_card_no = $1 OR name = $1 LIMIT 1"
                                                    )
                                                    .bind(&dev_eui_hex)
                                                    .fetch_optional(&pool).await;

                                                    match auth_result {
                                                        Ok(Some(row)) => {
                                                            let db_terminal_no = row.0;
                                                            let device_type = row.2.unwrap_or_else(|| "sensor".to_string());
                                                            let vehicle_id = row.3;
                                                            info!("[LoRaWAN] Device authenticated: terminal_no={}, type={}, vehicle_id={:?}", db_terminal_no, device_type, vehicle_id);

                                                            // 生成 DevAddr（基于 terminal_no hash）
                                                            let dev_addr = {
                                                                use std::hash::{Hash, Hasher};
                                                                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                                                                db_terminal_no.hash(&mut hasher);
                                                                let h = hasher.finish();
                                                                [
                                                                    ((h >> 24) & 0xFF) as u8,
                                                                    ((h >> 16) & 0xFF) as u8,
                                                                    ((h >> 8) & 0xFF) as u8,
                                                                    (h & 0xFF) as u8,
                                                                ]
                                                            };

                                                            let app_nonce = [0xAB, 0xCD, 0xEF];
                                                            let net_id = [0x00, 0x00, 0x01];
                                                            let nwk_skey = vec![0u8; 16];
                                                            let app_skey = parser.app_key().to_vec();
                                                            let join_accept = parser.build_join_accept(
                                                                &app_nonce, &net_id, &dev_addr,
                                                                &nwk_skey, &app_skey,
                                                            );

                                                            if let Err(e) = socket.send_to(&join_accept, src).await {
                                                                warn!("[LoRaWAN] Failed to send JoinAccept: {}", e);
                                                            } else {
                                                                info!("[LoRaWAN] JoinAccept sent to {:?} (DevAddr={:02x?})", src, dev_addr);
                                                                joined_devices.insert(
                                                                    hex::encode(dev_addr),
                                                                    (dev_eui, app_skey.clone()),
                                                                );
                                                                // P1-5: 缓存 DevAddr → vehicle_id 映射供后续 GPS 持久化使用
                                                                dev_addr_vehicle_map.insert(
                                                                    hex::encode(dev_addr),
                                                                    vehicle_id,
                                                                );
                                                                broadcast_to_ws("lorawan_join", &dev_eui_hex, serde_json::json!({
                                                                    "event": "device_joined",
                                                                    "dev_addr": hex::encode(dev_addr),
                                                                    "device_type": device_type,
                                                                    "vehicle_id": vehicle_id,
                                                                })).await;
                                                            }
                                                        }
                                                        Ok(None) => {
                                                            warn!("[LoRaWAN] JoinRequest rejected: device not found in DB (DevEUI={})", dev_eui_hex);
                                                        }
                                                        Err(e) => {
                                                            error!("[LoRaWAN] DB error during auth: {}", e);
                                                        }
                                                    }
                                                }
                                                crate::platform::protocols_extended::LorawanParsedMessage::DataUp { dev_addr, f_port, fcnt, ref payload, fopts: _ }
                                                | crate::platform::protocols_extended::LorawanParsedMessage::ConfirmedDataUp { dev_addr, f_port, fcnt, ref payload, fopts: _ } => {
                                                    let dev_addr_hex = hex::encode(dev_addr);
                                                    info!("[LoRaWAN] DataUp from DevAddr={}: FPort={}, FCnt={}, payload={} bytes",
                                                        dev_addr_hex, f_port, fcnt, payload.len());

                                                    if !payload.is_empty() && f_port != 0 {
                                                        let sensors = crate::platform::protocols_extended::LoraWanProtocolParser::decode_cayenne_lpp(payload);
                                                        if !sensors.is_empty() {
                                                            for s in &sensors {
                                                                info!("[LoRaWAN] Sensor ch={} {:?}={} {:?}",
                                                                    s.channel, s.data_type, s.value, s.unit);
                                                            }

                                                            let sensors_json = serde_json::to_value(&sensors).unwrap_or(serde_json::Value::Null);
                                                            if let Err(e) = sqlx::query(
                                                                "INSERT INTO sensor_data (device_id, sensor_type, value, raw_data, received_at) \
                                                                 VALUES ($1, $2, $3, $4, NOW()) \
                                                                 ON CONFLICT (id) DO NOTHING"
                                                            )
                                                            .bind(&dev_addr_hex)
                                                            .bind(format!("lorawan_fport{}", f_port))
                                                            .bind(sensors_json.to_string())
                                                            .bind(hex::encode(payload))
                                                            .execute(&pool).await {
                                                                warn!("[LoRaWAN] DB insert failed: {}", e);
                                                            }

                                                            broadcast_to_ws("sensor_data", &dev_addr_hex, serde_json::json!({
                                                                "protocol": "LoRaWAN",
                                                                "dev_addr": dev_addr_hex,
                                                                "f_port": f_port,
                                                                "fcnt": fcnt,
                                                                "sensors": sensors,
                                                            })).await;

                                                            for s in &sensors {
                                                                if matches!(s.data_type, crate::platform::protocols_extended::LppDataType::Gps) {
                                                                    if let Some(obj) = s.value.as_object() {
                                                                        broadcast_to_ws("vehicle_location", &dev_addr_hex, serde_json::json!({
                                                                            "latitude": obj.get("latitude"),
                                                                            "longitude": obj.get("longitude"),
                                                                            "altitude": obj.get("altitude"),
                                                                            "protocol": "LoRaWAN-GPS",
                                                                        })).await;

                                                                        // P1-5: 持久化 LoRaWAN GPS 到 vehicle_locations / gps_history
                                                                        if let Some(vehicle_id) = dev_addr_vehicle_map.get(&dev_addr_hex).and_then(|v| *v) {
                                                                            let lat = obj.get("latitude").and_then(|v| v.as_f64());
                                                                            let lng = obj.get("longitude").and_then(|v| v.as_f64());
                                                                            let alt = obj.get("altitude").and_then(|v| v.as_f64());
                                                                            if let (Some(lat), Some(lng)) = (lat, lng) {
                                                                                persist_lorawan_gps_location(
                                                                                    &pool, vehicle_id, &dev_addr_hex,
                                                                                    lat, lng, alt.unwrap_or(0.0),
                                                                                ).await;
                                                                            }
                                                                        } else {
                                                                            warn!("[LoRaWAN] GPS data received but no vehicle_id mapping for DevAddr={}", dev_addr_hex);
                                                                        }
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }

                                                    if matches!(msg, crate::platform::protocols_extended::LorawanParsedMessage::ConfirmedDataUp { .. }) {
                                                        let ack_frame = build_lorawan_ack(&dev_addr, fcnt);
                                                        if let Err(e) = socket.send_to(&ack_frame, src).await {
                                                            warn!("[LoRaWAN] Failed to send ACK: {}", e);
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                        Err(e) => warn!("[LoRaWAN] Parse error from {}: {}", src, e),
                                    }
                                }
                                Err(e) => warn!("[LoRaWAN] recv error: {}", e),
                            }
                        }
                    }
                    Err(e) => error!("Failed to bind LoRaWAN port: {}", e),
                }
            }),
            Err(e) => error!("Failed to build tokio runtime for LoRaWAN: {}", e),
        }
    });
}

/// P1-5: 持久化 LoRaWAN GPS 定位数据到 vehicle_locations / gps_history
/// 与 MQTT GPS 持久化逻辑一致（persist_mqtt_gps_location）
async fn persist_lorawan_gps_location(
    pool: &PgPool,
    vehicle_id: i32,
    device_addr: &str,
    latitude: f64,
    longitude: f64,
    altitude: f64,
) {
    let now = chrono::Utc::now();
    let now_str = now.format("%Y-%m-%d %H:%M:%S").to_string();

    // 1) 更新 vehicle_locations（当前最新位置）
    if let Err(e) = sqlx::query(
        "INSERT INTO vehicle_locations (vehicle_id, latitude, longitude, altitude, speed, direction, \
         status, timestamp, update_time, gps_time) \
         VALUES ($1, $2, $3, $4, 0, 0, 1, $5, $5, $5) \
         ON CONFLICT (vehicle_id) DO UPDATE SET \
         latitude = $2, longitude = $3, altitude = $4, \
         timestamp = $5, update_time = $5, gps_time = $5"
    )
    .bind(vehicle_id)
    .bind(latitude)
    .bind(longitude)
    .bind(altitude)
    .bind(&now_str)
    .execute(pool)
    .await
    {
        warn!("[LoRaWAN GPS] vehicle_locations upsert failed for vehicle={}: {}", vehicle_id, e);
    }

    // 2) 写入 vehicle_realtime_locations（实时位置表）
    let _ = sqlx::query(
        "INSERT INTO vehicle_realtime_locations (vehicle_id, latitude, longitude, altitude, speed, \
         direction, timestamp, update_time) \
         VALUES ($1, $2, $3, $4, 0, 0, $5, $5) \
         ON CONFLICT (vehicle_id) DO UPDATE SET \
         latitude = $2, longitude = $3, altitude = $4, \
         timestamp = $5, update_time = $5"
    )
    .bind(vehicle_id)
    .bind(latitude)
    .bind(longitude)
    .bind(altitude)
    .bind(&now_str)
    .execute(pool)
    .await;

    // 3) 追加 vehicle_gps_history（GPS 轨迹历史）
    let _ = sqlx::query(
        "INSERT INTO vehicle_gps_history (vehicle_id, latitude, longitude, altitude, speed, \
         direction, accuracy, source, timestamp) \
         VALUES ($1, $2, $3, $4, 0, 0, 0, 'lorawan', $5)",
    )
    .bind(vehicle_id)
    .bind(latitude)
    .bind(longitude)
    .bind(altitude)
    .bind(&now_str)
    .execute(pool)
    .await;

    // 4) 更新 vehicles.last_gps_time
    let _ = sqlx::query("UPDATE vehicles SET last_gps_time = $1 WHERE vehicle_id = $2")
        .bind(&now_str)
        .bind(vehicle_id)
        .execute(pool)
        .await;

    info!(
        "[LoRaWAN GPS] Persisted: vehicle_id={}, dev_addr={}, lat={:.6}, lng={:.6}, alt={:.1}",
        vehicle_id, device_addr, latitude, longitude, altitude
    );
}

/// 构建 LoRaWAN 确认帧 (UnconfirmedDataDown / ACK)
fn build_lorawan_ack(dev_addr: &[u8; 4], fcnt: u16) -> Vec<u8> {
    let mut frame = Vec::with_capacity(13);
    frame.push(0x60);
    frame.extend_from_slice(dev_addr);
    frame.push(0xA0);
    frame.extend_from_slice(&fcnt.to_le_bytes());
    frame.push(0x00);
    frame.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]);
    frame
}
