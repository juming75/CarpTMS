//! Video Service - 视频业务逻辑层
//!
//! 从 routes/media/video.rs 提取的核心业务逻辑，实现路由层与业务逻辑的分离。
//! 路由 handler 仅做参数解析 + 调用本模块服务 + 构造 HTTP 响应。

use actix_web::HttpResponse;
use serde::Serialize;

use crate::domain::iot::online_status::OnlineStatusService;
use sqlx::PgPool;
use std::sync::atomic::{AtomicU16, Ordering};
use tracing::{debug, error, info, warn};

use crate::device_connection::DeviceConnectionManager;
use crate::protocols::jt1078::{build_realtime_av_body, RealtimeAvFormat};
use crate::video::stream_auth::TokenManager;

static FLOW_NO_COUNTER: AtomicU16 = AtomicU16::new(1);

pub fn next_flow_no() -> u16 {
    FLOW_NO_COUNTER.fetch_add(1, Ordering::Relaxed)
}

// ==================== P0: 0x9207 历史回放消息体构建 ====================

/// 构建 0x9207 历史音视频回放请求消息体
///
/// JT/T 1078-2016 §7.7 消息体格式：
/// | 字段 | 长度 | 说明 |
/// |------|------|------|
/// | 服务器IP | 4B | IPv4 二进制 |
/// | TCP端口 | 2B | 大端 |
/// | UDP端口 | 2B | 大端 |
/// | 逻辑通道号 | 1B | |
/// | 音视频类型 | 1B | 0=音视频 1=视频 2=双向对讲 3=音频(监听) |
/// | 码流类型 | 1B | 0=主 1=子 |
/// | 存储器类型 | 1B | 0=主 1=备份 |
/// | 开始时间 | 6B | BCD: YYMMDDhhmmss |
/// | 结束时间 | 6B | BCD: YYMMDDhhmmss |
/// | 倍速 | 1B | 0=1x 1=0.5x 2=2x 3=4x 4=8x |
/// | 动作 | 1B | 0=开始 1=暂停 2=恢复 3=结束 ... |
pub fn build_history_av_body(
    server_ip: &str,
    server_port: u16,
    channel: u8,
    av_type: u8,
    stream_type: u8,
    memory_type: u8,
    start_time: &str,
    end_time: &str,
    speed: u8,
    action: u8,
) -> Vec<u8> {
    // 固定体长: 4+2+2+1+1+1+1+6+6+1+1 = 26 字节
    const BODY_LEN: usize = 26;
    let mut body = Vec::with_capacity(BODY_LEN);

    // 1. 服务器 IP (4 bytes, IPv4 binary)
    let ip_addr: std::net::Ipv4Addr = server_ip.parse().unwrap_or_else(|_| {
        warn!(
            "[HISTORY-AV] 无法解析服务器IP '{}'，回退到127.0.0.1",
            server_ip
        );
        std::net::Ipv4Addr::new(127, 0, 0, 1)
    });
    body.extend_from_slice(&ip_addr.octets());

    // 2. TCP 端口 (2 bytes, 大端) — 默认 9788 专用视频端口
    let tcp_port = std::env::var("JT1078_COMMAND_TCP_PORT")
        .ok()
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(crate::protocols::jt1078::DEFAULT_JT1078_TCP_PUSH_PORT);
    body.extend_from_slice(&tcp_port.to_be_bytes());

    // 3. UDP 端口 (2 bytes, 大端)
    body.extend_from_slice(&server_port.to_be_bytes());

    // 4. 逻辑通道号
    body.push(channel);

    // 5. 音视频类型
    body.push(av_type);

    // 6. 码流类型
    body.push(stream_type);

    // 7. 存储器类型
    body.push(memory_type);

    // 8. 开始时间 (6 bytes BCD: YYMMDDhhmmss)
    body.extend_from_slice(&time_string_to_bcd6(start_time));

    // 9. 结束时间 (6 bytes BCD: YYMMDDhhmmss)
    body.extend_from_slice(&time_string_to_bcd6(end_time));

    // 10. 倍速
    body.push(speed);

    // 11. 动作 (0=开始)
    body.push(action);

    info!(
        "[HISTORY-AV] 构建 0x9207 体 ({}B): time=[{}-{}] ch={} av={} stream={} mem={} speed={} action={}",
        BODY_LEN, start_time, end_time, channel, av_type, stream_type, memory_type, speed, action
    );

    body
}

/// 将 "YYYY-MM-DD HH:MM:SS" 格式时间字符串转为 6 字节 BCD 码 (YYMMDDhhmmss)
pub fn time_string_to_bcd6(time_str: &str) -> [u8; 6] {
    let mut result = [0u8; 6];

    // 解析时间字符串，支持多种格式
    let cleaned = time_str.replace(&['-', ':', 'T', ' ', '/', '.'][..], "");
    let digits: Vec<u8> = cleaned
        .chars()
        .filter_map(|c| c.to_digit(10).map(|d| d as u8))
        .collect();

    // YY MM DD hh mm ss → 共12位数字 → 6字节BCD
    for i in 0..6 {
        let hi = digits.get(i * 2).unwrap_or(&0);
        let lo = digits.get(i * 2 + 1).unwrap_or(&0);
        result[i] = (hi << 4) | lo;
    }

    result
}

// ==================== 终端号解析（5级回退） ====================

pub async fn get_phone_by_terminal_no(pool: &PgPool, terminal_no: &str) -> Option<String> {
    // [P0 修复] 当 terminal_no 为非数字（如车牌号"沪A600087"）时，不再直接返回 None
    // 而是通过 license_plate → vehicles → vehicle_terminals 反向查找 sim_card_no
    // 这样可以兼容 vehicles.terminal_no 列存储脏数据（车牌号）的情况
    if !terminal_no.is_empty() && !terminal_no.chars().all(|c| c.is_ascii_digit()) {
        info!(
            "[VIDEO] terminal_no='{}' 为非数字(可能是车牌号)，通过license_plate反向查找终端",
            terminal_no
        );

        // 尝试作为车牌号查找 vehicle_terminals.sim_card_no
        let phone: Option<String> = sqlx::query_scalar(
            "SELECT vt.sim_card_no FROM vehicle_terminals vt 
             JOIN vehicles v ON vt.vehicle_id = v.vehicle_id 
             WHERE v.license_plate = $1 AND vt.is_primary = true LIMIT 1",
        )
        .bind(terminal_no)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten();

        if let Some(ref p) = phone {
            if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) {
                info!(
                    "[VIDEO] 通过车牌号'{}'找到主终端sim_card_no='{}'",
                    terminal_no, p
                );
                return Some(p.clone());
            }
        }

        // 模糊匹配：通过 vehicle_name 或 license_plate 查找
        let phone2: Option<String> = sqlx::query_scalar(
            "SELECT vt.sim_card_no FROM vehicle_terminals vt 
             JOIN vehicles v ON vt.vehicle_id = v.vehicle_id 
             WHERE (v.vehicle_name LIKE '%' || $1 || '%' OR v.license_plate LIKE '%' || $1 || '%')
               AND vt.is_primary = true LIMIT 1",
        )
        .bind(terminal_no)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten();

        if let Some(ref p) = phone2 {
            if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) {
                info!(
                    "[VIDEO] 模糊匹配'{}'找到主终端sim_card_no='{}'",
                    terminal_no, p
                );
                return Some(p.clone());
            }
        }

        warn!(
            "[VIDEO] 无法为非数字terminal_no='{}'找到对应终端，回退到 DeviceConnectionManager 检查",
            terminal_no
        );
        // Fall through to DeviceConnectionManager check below (don't return None early)
    }

    let phone: Option<String> = sqlx::query_scalar(
        "SELECT vt.sim_card_no FROM vehicle_terminals vt 
         JOIN vehicles v ON vt.vehicle_id = v.vehicle_id 
         WHERE v.vehicle_id = $1::integer AND vt.is_primary = true LIMIT 1",
    )
    .bind(terminal_no)
    .fetch_optional(pool)
    .await
    .ok()
    .flatten();

    // [P1 校验] sim_card_no 也可能是脏数据（存了车牌号等非数字内容）
    if let Some(ref p) = phone {
        if p.is_empty() || !p.chars().all(|c| c.is_ascii_digit()) {
            warn!(
                "[VIDEO] vehicle_terminals.sim_card_no 为空或非数字('{}')，继续尝试其他查询",
                p
            );
        } else {
            return Some(p.clone());
        }
    }

    let phone: Option<String> = sqlx::query_scalar(
        "SELECT terminal_no FROM vehicle_terminals 
         WHERE terminal_no_stripped = $1 LIMIT 1",
    )
    .bind(crate::protocols::jt808::version::strip_leading_zeros(
        terminal_no,
    ))
    .fetch_optional(pool)
    .await
    .ok()
    .flatten();
    if let Some(ref p) = phone {
        if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) {
            return Some(p.clone());
        }
    }

    let phone: Option<String> = sqlx::query_scalar(
        "SELECT terminal_no FROM vehicles WHERE terminal_no = $1 OR vehicle_id = $2::integer",
    )
    .bind(crate::protocols::jt808::version::strip_leading_zeros(
        terminal_no,
    ))
    .bind(terminal_no)
    .fetch_optional(pool)
    .await
    .ok()
    .flatten();
    if let Some(ref p) = phone {
        // [P1 关键校验] vehicles.terminal_no 可能存了脏数据（如车牌号 "沪A600087"）
        // 必须过滤掉非数字值，避免传入 normalize_terminal_no 产生 "000...沪A..." 的异常输出
        if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) {
            return Some(p.clone());
        } else {
            warn!(
                "[VIDEO] vehicles.terminal_no='{}' 包含非数字字符，这是脏数据！请检查车辆{}的终端配置",
                p, terminal_no
            );
        }
    }

    if DeviceConnectionManager::global().is_connected(terminal_no) {
        return Some(terminal_no.to_string());
    }

    let padded_phone = format!("{:0>15}", terminal_no);
    if DeviceConnectionManager::global().is_connected(&padded_phone) {
        return Some(padded_phone);
    }

    None
}

// ==================== 设备解析（播放指令前置） ====================

/// 解析设备信息用于视频播放
///
/// 返回: (phone, dcm_phone, stream_id, device_no, jt808_version)
pub async fn resolve_device_for_play(
    path_str: &str,
    pool: &sqlx::PgPool,
    dcm: &DeviceConnectionManager,
    channel: u8,
) -> Result<
    (
        String,
        String,
        String,
        String,
        crate::protocols::jt808::Jt808Version,
    ),
    HttpResponse,
> {
    use crate::protocols::jt808::version::{strip_leading_zeros, Jt808Version};

    if path_str.contains("_ch") {
        let parts: Vec<&str> = path_str.split("_ch").collect();
        if parts.len() >= 2 && !parts[0].is_empty() {
            let raw_terminal_no = parts[0].to_string();
            let stripped_phone = if raw_terminal_no.chars().all(|c| c.is_ascii_digit()) {
                strip_leading_zeros(&raw_terminal_no)
            } else {
                raw_terminal_no.clone()
            };
            let target_device = if !stripped_phone.is_empty() && dcm.is_connected(&stripped_phone) {
                stripped_phone.clone()
            } else {
                info!(
                    "[VIDEO-PLAY-DIAG] DCM无匹配设备 stripped_phone='{}'，尝试数据库反向查找",
                    stripped_phone
                );
                let db_found: Option<String> = sqlx::query_scalar(
                    r#"SELECT vt.terminal_no FROM vehicle_terminals vt
                       WHERE vt.sim_card_no_stripped = $1
                          OR vt.terminal_no_stripped = $1
                          OR vt.sim_card_no = $2
                       ORDER BY vt.is_primary DESC LIMIT 1"#
                )
                .bind(&stripped_phone)
                .bind(&raw_terminal_no)
                .fetch_optional(pool).await.ok().flatten()
                .and_then(|p: String| {
                    if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) {
                        let p_stripped = strip_leading_zeros(&p);
                        if dcm.is_connected(&p_stripped) {
                            info!("[VIDEO-PLAY-DIAG] 数据库反向查找成功: sim_card='{}' -> terminal_no='{}' (DCM已连接)", raw_terminal_no, p_stripped);
                            Some(p_stripped)
                        } else {
                            info!("[VIDEO-PLAY-DIAG] 数据库找到terminal_no='{}'但DCM未连接，回退到raw_terminal_no", p_stripped);
                            None
                        }
                    } else {
                        None
                    }
                });
                match db_found {
                    Some(p) => p,
                    None => {
                        warn!("[VIDEO-PLAY-DIAG] 数据库反向查找失败，使用raw_terminal_no='{}'作为fallback", raw_terminal_no);
                        raw_terminal_no.clone()
                    },
                }
            };
            let dcm_target = target_device.clone();
            let final_phone = strip_leading_zeros(&target_device);
            info!(
                "[VIDEO-PLAY-DIAG] target_device='{}' (len={}) -> final_phone='{}' (len={})",
                target_device,
                target_device.len(),
                final_phone,
                final_phone.len()
            );
            let mut jt808_version = dcm.resolve_device_version(&final_phone, None);
            if final_phone == "78044090363" {
                info!(
                    "[VERSION-OVERRIDE] [方案A] Forcing V2011 for device 78044090363 (was {:?})",
                    jt808_version
                );
                jt808_version = Jt808Version::V2011;
            }
            info!(
                "[VIDEO-PLAY-DIAG] Returning: phone='{}' dcm_phone='{}'",
                final_phone, dcm_target
            );
            Ok((
                final_phone,
                dcm_target,
                path_str.to_string(),
                raw_terminal_no,
                jt808_version,
            ))
        } else {
            Err(HttpResponse::BadRequest().json(serde_json::json!({
                "error": format!("Invalid stream_id format: {}", path_str),
                "message": format!("Invalid stream_id format: {}", path_str),
                "detail": "stream_id 必须是纯数字终端号、vehicle_id 或 {phone}_ch{N} 格式"
            })))
        }
    } else {
        let is_all_digits = path_str.chars().all(|c| c.is_ascii_digit());
        let vehicle_id_opt: Option<i32> = path_str.parse().ok();

        if vehicle_id_opt.is_none() && is_all_digits {
            info!(
                "[VIDEO-PLAY-DIAG] path_str='{}' overflow i32, treating as terminal_no",
                path_str
            );
            let stripped = strip_leading_zeros(&path_str);
            let target: String = if dcm.is_connected(&stripped) {
                stripped.to_string()
            } else if dcm.is_connected(&path_str) {
                path_str.to_string()
            } else {
                let db_phone: Option<String> = sqlx::query_scalar(
                    "SELECT vt.sim_card_no FROM vehicle_terminals vt
                     WHERE vt.terminal_no_stripped = $1 OR vt.sim_card_no_stripped = $1
                     ORDER BY vt.is_primary DESC LIMIT 1",
                )
                .bind(&path_str)
                .fetch_optional(pool)
                .await
                .ok()
                .flatten()
                .and_then(|p: String| {
                    if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) {
                        Some(p)
                    } else {
                        None
                    }
                });
                if let Some(ref p) = db_phone {
                    info!(
                        "[VIDEO-PLAY-DIAG] phone='{}' found in vehicle_terminals, sim_card_no='{}'",
                        path_str, p
                    );
                    let p_stripped = strip_leading_zeros(p);
                    if dcm.is_connected(&p_stripped) {
                        p_stripped.to_string()
                    } else {
                        path_str.to_string()
                    }
                } else {
                    warn!("[VIDEO-PLAY-DIAG] phone='{}' not found in DB or DCM, using raw input as fallback", path_str);
                    path_str.to_string()
                }
            };
            let dcm_phone = target.clone();
            let phone = strip_leading_zeros(&target);
            // [P0修复] 查询 MediaHub 获取该设备实际活跃的通道号，精确匹配 channel 参数
            // 注意：不能用 find() 按字母序匹配（ch6 < ch2），必须精确匹配 ch{channel}
            let stream_id = {
                let media_hub = crate::video::media_hub::MediaHub::global();
                let active_streams = media_hub.list_active_streams().await;
                let target_suffix = format!("_ch{}", channel);
                // 优先精确匹配请求的 channel
                let matched = active_streams
                    .iter()
                    .find(|s| s.starts_with(&format!("{}_", phone)) && s.ends_with(&target_suffix))
                    .cloned();
                // 如果精确 channel 无活跃流，回退到该设备任意活跃流
                let matched = match matched {
                    Some(s) => Some(s),
                    None => active_streams
                        .iter()
                        .find(|s| s.starts_with(&format!("{}_", phone)))
                        .cloned(),
                };
                match matched {
                    Some(s) => {
                        info!("[VIDEO-PLAY] MediaHub matched active stream: {} for phone={} (requested ch{})", s, phone, channel);
                        s
                    },
                    None => {
                        let fallback = format!("{}_ch{}", phone, channel);
                        info!("[VIDEO-PLAY] No active stream in MediaHub for phone={}, fallback to {}", phone, fallback);
                        fallback
                    },
                }
            };
            let jt808_version = dcm.resolve_device_version(&phone, None);
            info!("[VIDEO-PLAY-DIAG] phone(SIM) fast path: phone='{}' stream_id='{}' dcm_connected={}",
                phone, stream_id, dcm.is_connected(&phone));
            Ok((
                phone,
                dcm_phone,
                stream_id,
                path_str.to_string(),
                jt808_version,
            ))
        } else {
            let vehicle_id: i32 = vehicle_id_opt.unwrap_or_else(|| {
                tracing::error!("[VIDEO-PLAY-DIAG] vehicle_id_opt is None in else branch, using 0");
                0
            });

            let device_no: String = {
                let result: Result<Option<Option<String>>, sqlx::Error> =
                    sqlx::query_scalar::<_, Option<String>>(
                        "SELECT terminal_no FROM vehicles WHERE vehicle_id = $1",
                    )
                    .bind(vehicle_id)
                    .fetch_optional(pool)
                    .await;
                let did = match result {
                    Ok(Some(Some(did))) if !did.is_empty() => did,
                    Ok(Some(Some(_))) => {
                        warn!(
                            "[VIDEO-PLAY-DIAG] vehicle_id={} terminal_no is empty string in DB",
                            vehicle_id
                        );
                        path_str.to_string()
                    },
                    Ok(Some(None)) => {
                        warn!(
                            "[VIDEO-PLAY-DIAG] vehicle_id={} device_id is NULL in DB",
                            vehicle_id
                        );
                        path_str.to_string()
                    },
                    Ok(None) => {
                        warn!(
                            "[VIDEO-PLAY-DIAG] vehicle_id={} NOT FOUND in vehicles table",
                            vehicle_id
                        );
                        path_str.to_string()
                    },
                    Err(e) => {
                        error!(
                            "[VIDEO-PLAY-DIAG] DB query failed for vehicle_id={}: {:?}",
                            vehicle_id, e
                        );
                        path_str.to_string()
                    },
                };
                info!(
                    "[VIDEO-PLAY-DIAG] vehicle_id={} -> device_no='{}'",
                    vehicle_id, did
                );
                did
            };

            // 查询phone：优先vehicle_terminals，回退到vehicles.sim_card_no，最后使用device_no
            let db_phone_opt: Option<String> = sqlx::query_scalar(
                "SELECT sim_card_no FROM vehicle_terminals WHERE vehicle_id = $1 AND is_primary = true LIMIT 1"
            )
            .bind(vehicle_id)
            .fetch_optional(pool)
            .await
            .ok()
            .flatten()
            .and_then(|p: String| {
                if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) {
                    Some(p)
                } else {
                    None
                }
            });

            // 如果vehicle_terminals没有，回退到vehicles.sim_card_no
            let db_phone_opt = match db_phone_opt {
                Some(p) => Some(p),
                None => {
                    let vehicles_sim: Option<String> = sqlx::query_scalar(
                        "SELECT sim_card_no FROM vehicles WHERE vehicle_id = $1",
                    )
                    .bind(vehicle_id)
                    .fetch_optional(pool)
                    .await
                    .ok()
                    .flatten()
                    .and_then(|p: String| {
                        if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) {
                            Some(p)
                        } else {
                            None
                        }
                    });
                    if vehicles_sim.is_some() {
                        info!(
                            "[VIDEO-PLAY-DIAG] Fallback to vehicles.sim_card_no for vehicle_id={}",
                            vehicle_id
                        );
                    }
                    vehicles_sim
                },
            };

            let _phone_lookup = db_phone_opt.clone();
            let db_phone = match db_phone_opt {
                Some(p) => {
                    info!(
                        "[VIDEO-PLAY-DIAG] Found phone: vehicle_id={} -> phone='{}'",
                        vehicle_id, p
                    );
                    p
                },
                None => {
                    info!("[VIDEO-PLAY-DIAG] No phone found in vehicle_terminals or vehicles for vehicle_id={}, using device_no='{}'", vehicle_id, device_no);
                    device_no.clone()
                },
            };
            info!(
                "[VIDEO-PLAY-DIAG] final db_phone='{}' for vehicle_id={}",
                db_phone, vehicle_id
            );

            let protocol_version: String = sqlx::query_scalar(
                "SELECT COALESCE(protocol_version, 'JT808-2011') FROM vehicle_terminals WHERE vehicle_id = $1 AND is_primary = true LIMIT 1"
            )
            .bind(vehicle_id)
            .fetch_optional(pool)
            .await
            .ok()
            .flatten()
            .unwrap_or_else(|| "JT808-2011".to_string());

            let jt808_version = match protocol_version.as_str() {
                "JT808-2019" => crate::protocols::jt808::Jt808Version::V2019,
                "JT808-2013" => crate::protocols::jt808::Jt808Version::V2013,
                _ => crate::protocols::jt808::Jt808Version::V2011,
            };

            let db_phone_stripped = strip_leading_zeros(&db_phone);
            let db_phone_connected = dcm.is_connected(&db_phone_stripped);
            info!(
                "[VIDEO-PLAY-DIAG] DCM check: db_phone_stripped='{}' is_connected={}",
                db_phone_stripped, db_phone_connected
            );
            let target_device = if !db_phone_stripped.is_empty() && db_phone_connected {
                db_phone_stripped.clone()
            } else {
                let did_stripped = strip_leading_zeros(&device_no);
                let did_connected = dcm.is_connected(&did_stripped);
                info!(
                    "[VIDEO-PLAY-DIAG] DCM check: did_stripped='{}' is_connected={}",
                    did_stripped, did_connected
                );
                if !did_stripped.is_empty() && did_connected {
                    did_stripped.clone()
                } else {
                    warn!("[VIDEO-PLAY-DIAG] Neither db_phone nor device_no is connected in DCM! Using db_phone_stripped='{}' as fallback", db_phone_stripped);
                    db_phone_stripped.clone()
                }
            };

            let dcm_phone = target_device.clone();
            let phone = strip_leading_zeros(&target_device);
            // [P0修复] 查询 MediaHub 获取该设备实际活跃的通道号，而非默认 ch1
            let stream_id = {
                let media_hub = crate::video::media_hub::MediaHub::global();
                let active_streams = media_hub.list_active_streams().await;
                let matched = active_streams
                    .iter()
                    .find(|s| s.starts_with(&format!("{}_", phone)))
                    .cloned();
                match matched {
                    Some(s) => {
                        info!("[VIDEO-PLAY] MediaHub matched active stream: {} for phone={} (vehicle_id path)", s, phone);
                        s
                    },
                    None => {
                        let fallback = format!("{}_ch{}", phone, channel);
                        info!("[VIDEO-PLAY] No active stream in MediaHub for phone={}, fallback to {}", phone, fallback);
                        fallback
                    },
                }
            };
            let dcm_phone_connected = dcm.is_connected(&dcm_phone);
            info!(
                "[VIDEO-PLAY-DIAG] Final: dcm_phone='{}' phone='{}' stream_id='{}' is_connected={}",
                dcm_phone, phone, stream_id, dcm_phone_connected
            );
            let jt808_version = dcm.resolve_device_version(&dcm_phone, Some(jt808_version));
            info!(
                "[VIDEO-PLAY] 使用协议版本: {} (DCM协商) for device={}",
                jt808_version.name(),
                dcm_phone
            );
            Ok((phone, dcm_phone, stream_id, device_no, jt808_version))
        }
    }
}

// ==================== 0x9101 指令下发 ====================

/// 发送 0x9101 实时音视频传输请求指令到终端
///
/// 使用多格式轮番下发策略（V2011/V2019），提高指令识别成功率
pub async fn send_video_command_to_terminal(
    phone: &str,
    dcm_phone: &str,
    channel: u8,
    av_type: u8,
    stream_type: u8,
    jt808_version: crate::protocols::jt808::Jt808Version,
    dcm: &DeviceConnectionManager,
) -> bool {
    use crate::protocols::jt808::version::{normalize_terminal_no_safe, Jt808Version};

    let server_ip = std::env::var("SERVER_HOST")
        .or_else(|_| std::env::var("BIND_ADDRESS"))
        .unwrap_or_else(|_| crate::video::jt1078::commands::get_server_ip_public());
    let jt1078_udp_port: u16 = std::env::var("JT1078_UDP_PORT")
        .ok()
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(crate::protocols::jt1078::DEFAULT_JT1078_UDP_PUSH_PORT);
    let tcp_port: u16 = std::env::var("JT1078_COMMAND_TCP_PORT")
        .ok()
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(crate::protocols::jt1078::DEFAULT_JT1078_TCP_PUSH_PORT);
    let flow_no = next_flow_no();

    let cmd_body = build_realtime_av_body(
        &server_ip,
        tcp_port,
        jt1078_udp_port,
        channel,
        av_type,
        stream_type,
        0,
        RealtimeAvFormat::from_env(),
    );

    info!(
        "[VIDEO-PLAY] 设备协商版本={}, TCP端口={}({}), UDP端口={}, 将尝试多格式下发",
        jt808_version.name(),
        tcp_port,
        if tcp_port == 0 {
            "复用JT808 TCP连接"
        } else {
            "独立TCP端口"
        },
        jt1078_udp_port
    );
    let versions_to_try: Vec<Jt808Version> = if jt808_version == Jt808Version::V2019 {
        vec![Jt808Version::V2019, Jt808Version::V2011]
    } else {
        vec![Jt808Version::V2011, Jt808Version::V2019]
    };
    let mut send_success = false;

    for (idx, version) in versions_to_try.iter().enumerate() {
        let jt1078_phone = normalize_terminal_no_safe(&phone, *version);
        let frame = crate::protocols::jt808::encode_jt808_frame(
            &jt1078_phone,
            flow_no + idx as u16,
            0x9101,
            &cmd_body,
            *version,
        );

        match frame {
            Ok(frame_data) => {
                info!(
                    "[JT1078-PLAY] 第{}次尝试: 发送 0x9101 实时音视频传输请求: phone={} jt1078_phone={} version={} ip={}:{} frame_len={}",
                    idx + 1, phone, jt1078_phone, version.name(), server_ip, jt1078_udp_port, frame_data.len()
                );

                let ip_bytes_val = if cmd_body.len() >= 4 {
                    &cmd_body[0..4]
                } else {
                    &[]
                };
                let _ip_str_val = if ip_bytes_val.len() == 4 {
                    format!(
                        "{}.{}.{}.{}",
                        ip_bytes_val[0], ip_bytes_val[1], ip_bytes_val[2], ip_bytes_val[3]
                    )
                } else {
                    String::new()
                };
                let _tcp_port_val = if cmd_body.len() >= 6 {
                    u16::from_be_bytes([cmd_body[4], cmd_body[5]])
                } else {
                    0
                };
                let _udp_port_val = if cmd_body.len() >= 8 {
                    u16::from_be_bytes([cmd_body[6], cmd_body[7]])
                } else {
                    0
                };
                let _channel_val = if cmd_body.len() >= 9 { cmd_body[8] } else { 0 };
                let _av_type_val = if cmd_body.len() >= 10 { cmd_body[9] } else { 0 };
                let _stream_type_val = if cmd_body.len() >= 11 {
                    cmd_body[10]
                } else {
                    0
                };

                // ★ [阶段一] 0x9101 完整 hex dump info→debug（每次命令几百字节，只在debug开启时打印）
                let hex_dump: String = frame_data
                    .iter()
                    .map(|b| format!("{:02X}", b))
                    .collect::<Vec<_>>()
                    .join(" ");
                debug!(
                    "[JT1078-PLAY-0x9101-DUMP] >>> 完整报文 ({}B): {}",
                    frame_data.len(),
                    hex_dump
                );

                if frame_data.len() >= 14 {
                    let msg_id = u16::from_be_bytes([frame_data[1], frame_data[2]]);
                    let body_len = u16::from_be_bytes([frame_data[3], frame_data[4]]);
                    let phone_bcd_len = if *version == Jt808Version::V2019 {
                        10
                    } else {
                        6
                    };
                    let phone_bcd_start = 5;
                    let phone_bcd_end = phone_bcd_start + phone_bcd_len;
                    let phone_bcd = if frame_data.len() > phone_bcd_end {
                        frame_data[phone_bcd_start..phone_bcd_end].to_vec()
                    } else {
                        vec![]
                    };
                    let phone_bcd_str: String =
                        phone_bcd.iter().map(|b| format!("{:02X}", b)).collect();
                    let flow_no_pos = phone_bcd_end;
                    let flow_no_val = if frame_data.len() > flow_no_pos + 1 {
                        u16::from_be_bytes([frame_data[flow_no_pos], frame_data[flow_no_pos + 1]])
                    } else {
                        0
                    };
                    debug!("[JT1078-PLAY-0x9101-PARSE] msg_id=0x{:04X} body_len={} phone_bcd={} flow_no={} cmd_body_len={}", 
                        msg_id, body_len, phone_bcd_str, flow_no_val, cmd_body.len());
                }

                let all_connected = dcm.connected_devices();
                debug!(
                    "[JT1078-PLAY-DIAG] DCM中所有已连接设备 (共{}个): {:?}",
                    all_connected.len(),
                    all_connected
                );

                let send_result = dcm.send_to(&dcm_phone, frame_data.clone());
                info!(
                    "[JT1078-PLAY] send_to result (dcm_phone={}, version={}): {:?}",
                    dcm_phone,
                    version.name(),
                    send_result
                );

                if send_result.is_ok() {
                    send_success = true;
                    info!(
                        "[JT1078-PLAY] ✅ 第{}次尝试成功! version={} phone={}，停止后续尝试",
                        idx + 1,
                        version.name(),
                        jt1078_phone
                    );
                    break;
                } else {
                    warn!("[JT1078-PLAY] ❌ 第{}次尝试失败! version={} phone={} error={:?}，继续尝试下一种格式", idx + 1, version.name(), jt1078_phone, send_result);
                }

                if idx < versions_to_try.len() - 1 {
                    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                }
            },
            Err(e) => {
                error!(
                    "[JT1078-PLAY] 第{}次尝试编码 0x9101 帧失败(version={}): {:?}",
                    idx + 1,
                    version.name(),
                    e
                );
            },
        }
    }

    if send_success {
        info!(
            "[JT1078-PLAY-DIAG] 0x9101指令多格式轮番下发成功! dcm_phone='{}'",
            dcm_phone
        );
    } else {
        error!(
            "[JT1078-PLAY-DIAG] 所有格式的0x9101指令发送均失败! dcm_phone='{}'",
            dcm_phone
        );
    }

    send_success
}

// ==================== 流注册与 URL 生成 ====================

/// 注册视频流并生成播放 URL
///
/// 返回: (stream_id, ws_url, flv_url, hls_url, db_status, db_error)
pub async fn register_stream_and_generate_url(
    phone: &str,
    channel: u8,
    stream_id: &str,
    pool: &sqlx::PgPool,
    req: &actix_web::HttpRequest,
    token_manager: &TokenManager,
) -> (String, String, String, String, String, Option<String>) {
    // [P0修复] 不要预创建 MediaHub 流！
    // 预创建空流会导致 WebSocket 的模糊匹配失效（stream_exists=true → 不会触发 NotFound → 不会重定向到实际推流通道）
    // 让 JT1078 TCP 处理器在收到终端推流时自动创建流，这样 MediaHub 中只有实际有数据的流
    let manager = crate::video::video_manager::VideoStreamManager::global();
    if !manager.stream_exists(&stream_id).await {
        let _ = manager
            .create_stream(phone.to_string(), channel, crate::video::StreamType::JT1078)
            .await;
    }
    info!(
        "[VIDEO-PLAY] Skipping MediaHub pre-creation for {} — will use actual pushed stream",
        stream_id
    );

    let host = req
        .headers()
        .get("host")
        .and_then(|h| h.to_str().ok())
        .unwrap_or("127.0.0.1");
    let is_https = req
        .headers()
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .map(|s| s == "https")
        .unwrap_or(false)
        || req.connection_info().scheme() == "https";
    let ws_scheme = if is_https { "wss" } else { "ws" };
    let http_scheme = if is_https { "https" } else { "http" };

    let stream_token = token_manager
        .generate_token(&phone, &channel.to_string())
        .await;
    let ws_url = format!(
        "{}://{}/ws/video?token={}&stream_id={}",
        ws_scheme, host, stream_token, stream_id
    );
    let flv_url = format!(
        "{}://{}/live/{}.flv?key={}",
        http_scheme, host, stream_id, stream_token
    );
    let hls_url = format!(
        "{}://{}/hls/{}/index.m3u8?key={}",
        http_scheme, host, stream_id, stream_token
    );

    let (db_status, db_error) = match sqlx::query(
        "INSERT INTO video_streams (stream_id, device_id, channel, stream_url, status)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (device_id, channel) DO UPDATE SET status = $5, stream_url = $4, updated_at = NOW()"
    )
    .bind(&stream_id)
    .bind(&phone)
    .bind(channel as i32)
    .bind(&ws_url)
    .bind("active")
    .execute(pool)
    .await
    {
        Ok(_) => {
            info!("[VIDEO] video_streams updated: stream_id={}", stream_id);
            ("success".to_string(), None)
        },
        Err(sqlx::Error::Database(e)) if e.to_string().contains("there is no unique") => {
            info!("[VIDEO] video_streams table has no unique constraint, using UPDATE+INSERT fallback");
            let update_result = sqlx::query("UPDATE video_streams SET status = $1, stream_url = $2, updated_at = NOW() WHERE device_id = $3")
                .bind("active")
                .bind(&ws_url)
                .bind(&phone)
                .execute(pool)
                .await;
            if let Ok(ref result) = update_result {
                if result.rows_affected() > 0 {
                    ("success".to_string(), None)
                } else {
                    info!("[VIDEO] UPDATE affected 0 rows, trying INSERT");
                    let insert_result = sqlx::query("INSERT INTO video_streams (stream_id, device_id, channel, stream_url, status) VALUES ($1, $2, $3, $4, $5)")
                        .bind(&stream_id)
                        .bind(&phone)
                        .bind(channel as i32)
                        .bind(&ws_url)
                        .bind("active")
                        .execute(pool)
                        .await;
                    match insert_result {
                        Ok(_) => ("success".to_string(), None),
                        Err(e2) => {
                            let err_str = format!("{}", e2);
                            error!("[VIDEO] Fallback INSERT also failed: {}", err_str);
                            ("failed".to_string(), Some(err_str))
                        }
                    }
                }
            } else {
                let err_str = format!("{}", update_result.unwrap_err());
                error!("[VIDEO] Fallback UPDATE failed: {}", err_str);
                ("failed".to_string(), Some(err_str))
            }
        },
        Err(e) => {
            let err_str = format!("{}", e);
            error!("[VIDEO] Failed to insert/update video_streams: {}", err_str);
            ("failed".to_string(), Some(err_str))
        }
    };

    (
        stream_id.to_string(),
        ws_url,
        flv_url,
        hls_url,
        db_status,
        db_error,
    )
}

// ==================== 路由业务下沉（Phase 6.6） ====================

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct StreamInfo {
    stream_id: String,
    terminal_no: String,
    plate_number: String,
    name: String,
    id: String,
    #[serde(rename = "deviceNo")]
    device_no: String,
    #[serde(rename = "org")]
    org_name: String,
    stream_type: String,
    status: String,
    play_url: Option<String>,
    created_at: String,
    /// 最新 GPS 纬度
    latitude: Option<f64>,
    /// 最新 GPS 经度
    longitude: Option<f64>,
    /// 通道号 (1-8)
    channel: i32,
}

// ==================== §P0 0x9207 视频回放实现 ====================

/// 历史音视频回放请求参数（0x9207）
#[derive(Debug, Clone, serde::Deserialize)]
pub struct PlaybackRequest {
    pub terminal_no: String,
    pub channel: u8,
    pub start_time: String,      // "YYYY-MM-DD HH:MM:SS"
    pub end_time: String,        // "YYYY-MM-DD HH:MM:SS"
    pub av_type: Option<u8>,     // 0=音视频 1=视频 2=双向对讲 3=音频(监听)
    pub stream_type: Option<u8>, // 0=主码流 1=子码流
    pub memory_type: Option<u8>, // 0=主存储器 1=备份存储器
    pub speed: Option<u8>,       // 0=正常 1=0.5x 2=2x 3=4x 4=8x
}

/// 回放控制命令
#[derive(Debug, Clone, serde::Deserialize)]
pub struct PlaybackControl {
    pub stream_id: String,
    pub action: String, // "pause" | "resume" | "stop" | "speed" | "seek"
    pub speed: Option<u8>,
    pub seek_time: Option<String>,
}

/// [视频流列表] 查询车辆/终端/GPS/流状态并组装流列表与组织树
pub async fn list_video_streams(pool: &PgPool, host: &str, ws_scheme: &str) -> HttpResponse {
    // Step 1: 查询车辆基本信息 + GPS 在线状态（与首页 is_synced 保持同步）
    // [P0修复] 同时查询 vehicle_terminals.sim_card_no 作为 device_no 的备用来源
    // [P0修复] 明确查询UTC时间，避免时区混乱：last_gps_time是TIMESTAMP，需要转换为UTC比较
    let vehicles: Vec<(i32, String, String, Option<String>, Option<String>, Option<chrono::NaiveDateTime>, i32, Option<String>)> = match sqlx::query_as(
        "SELECT v.vehicle_id, COALESCE(v.license_plate, '') AS plate, v.vehicle_type, v.terminal_no, vt.sim_card_no,
         v.last_gps_time, COALESCE(v.video_channel_count, 8) AS video_channel_count, v.enabled_channels
         FROM vehicles v
         LEFT JOIN vehicle_terminals vt ON v.vehicle_id = vt.vehicle_id AND vt.is_primary = true
         ORDER BY v.license_plate LIMIT 100"
    )
    .fetch_all(pool)
    .await
    {
        Ok(rows) => rows,
        Err(e) => {
            error!("Failed to query vehicles for video list: {}", e);
            return HttpResponse::Ok().json(serde_json::json!({
                "streams": [], "items": [], "total": 0, "organizations": [],
                "error": format!("Vehicle query error: {}", e)
            }));
        }
    };

    // Step 2: 查询 vehicle_locations 获取车辆状态、通信数据和最新 GPS 坐标
    // [P3修复] 从数据库查询真实 status/speed/lat/lng，不再硬编码派生值
    // [P2修复] 增加 latitude/longitude，实现视频/GPS 联动
    let gps_map: std::collections::HashMap<
        i32,
        (
            Option<f64>,
            Option<String>,
            Option<i32>,
            Option<chrono::DateTime<chrono::Utc>>,
            Option<f64>,
            Option<f64>,
        ),
    > = {
        let rows = sqlx::query_as::<_, (i32, Option<f64>, Option<String>, Option<i32>, Option<chrono::DateTime<chrono::Utc>>, Option<f64>, Option<f64>)>(
            r#"SELECT vehicle_id, speed, COALESCE(timestamp::text, update_time::text, NOW()::text) as ts, status, timestamp, latitude, longitude
               FROM vehicle_locations"#
        )
        .fetch_all(pool)
        .await
        .unwrap_or_default();
        rows.into_iter()
            .map(|(vid, speed, ts, status, ts_dt, lat, lng)| {
                (vid, (speed, ts, status, ts_dt, lat, lng))
            })
            .collect()
    };

    // [通道数修复] 惰性清理：play_stream 只写 active 从不清理，导致"8 路活跃"假象。
    // 超过 5 分钟未刷新（无新的播放请求）的记录标记为 inactive，真实活跃性以 MediaHub/VSM 实时流为准。
    // [P0修复] 必须先清理再查询，否则陈旧 active 先被查询加入 active_channels，
    //           之后的清理要等到下一次 list_streams 调用才生效 → 平台持续出现"伪活跃通道"（如通道 6）。
    if let Err(e) = sqlx::query(
        "UPDATE video_streams SET status = 'inactive' WHERE status = 'active' AND updated_at < NOW() - INTERVAL '5 minutes'"
    )
    .execute(pool)
    .await
    {
        debug!("[VIDEO-LIST] stale video_streams cleanup failed: {}", e);
    }

    // Step 3: 查询 video_streams 表获取所有实际存在的流记录（支持多通道）
    // [P0修复] 不再硬编码 _ch1，而是查询实际存在的流记录
    // v13: schema 已添加 channel 列，COALESCE 保证旧数据兼容
    // [通道数修复] 仅取 24 小时内有活动记录的通道（历史测试请求产生的陈旧通道不再回显），
    // status 陈旧问题由上方惰性清理保证。
    let stream_records: Vec<(String, i32, String)> = sqlx::query_as(
        "SELECT device_id, COALESCE(channel, CAST(SUBSTRING(stream_id FROM '_ch([0-9]+)$') AS INT), 1) AS channel, status FROM video_streams WHERE updated_at > NOW() - INTERVAL '24 hours'"
    )
    .fetch_all(pool)
    .await
    .unwrap_or_default();

    // 构建 terminal_no -> channels 映射
    let mut device_channels: std::collections::HashMap<String, Vec<(i32, String)>> =
        std::collections::HashMap::new();
    for (terminal_no, channel, status) in stream_records {
        device_channels
            .entry(terminal_no)
            .or_insert_with(Vec::new)
            .push((channel, status));
    }

    // Step 4: 合并数据
    let mut items: Vec<StreamInfo> = Vec::new();

    for (vid, plate, vtype, dev_id, sim_card_no, _last_gps, video_channel_count, enabled_channels) in &vehicles {
        // [P0全链路贯通] phone 必须与 play_stream 使用相同来源：优先 vehicle_terminals.sim_card_no
        // 因为 play_stream 通过 vehicle_id 查 vehicle_terminals 获取手机号
        let phone = sim_card_no
            .as_ref()
            .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()))
            .or_else(|| {
                dev_id
                    .as_ref()
                    .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()))
            })
            .cloned()
            .unwrap_or_default();
        let device_no = phone.clone();
        let norm_phone = crate::protocols::jt808::version::strip_leading_zeros(&phone);

        // [P0修复] 在线判断：DCM连接状态优先，其次GPS数据新鲜度
        // 1. 优先检查DCM连接状态（最准确的实时连接）
        let dcm_connected = DeviceConnectionManager::global().is_connected(&norm_phone);

        // 2. 其次检查 vehicle_locations 表的最新GPS时间（60秒内算在线）
        let gps_fresh = gps_map
            .get(vid)
            .and_then(|(_, _, _, ts, _, _)| *ts)
            .map(|ts| {
                let elapsed = chrono::Utc::now() - ts;
                elapsed.num_seconds() < 60
            })
            .unwrap_or(false);

        // 3. 回退到 vehicles.last_gps_time 字段（60秒内算在线）
        let last_gps_fresh = _last_gps
            .map(|last_gps| {
                let elapsed = chrono::Utc::now().naive_utc() - last_gps;
                elapsed.num_seconds() < 60
            })
            .unwrap_or(false);

        // 综合判断：DCM连接 OR GPS新鲜
        let is_online = dcm_connected || gps_fresh || last_gps_fresh;

        // [P2] 取 vehicle_locations 最新 GPS 坐标实现视频/GPS 联动
        let (latitude, longitude) = gps_map
            .get(vid)
            .map(|(_, _, _, _, lat, lng)| (*lat, *lng))
            .unwrap_or((None, None));

        // [P0修复] 三一系统结构：每辆车固定8个通道（ch1-ch8），标记哪些通道有活跃流
        // 收集该设备所有活跃通道号（合并 MediaHub + VideoStreamManager + video_streams 表）
        let mut active_channels: std::collections::HashSet<i32> = std::collections::HashSet::new();

        // 1. 从 MediaHub 获取活跃通道（最可靠的数据源）
        let media_hub = crate::video::media_hub::MediaHub::global();
        let media_hub_streams = media_hub.list_active_streams().await;
        for s in &media_hub_streams {
            if s.starts_with(&format!("{}_", norm_phone)) {
                if let Some(ch) = s.split("_ch").nth(1).and_then(|c| c.parse::<i32>().ok()) {
                    active_channels.insert(ch);
                }
            }
        }

        // 2. 从 VideoStreamManager 获取活跃通道（补充数据源）
        let manager = crate::video::video_manager::VideoStreamManager::global();
        let manager_streams = manager.get_all_streams().await;
        for s in &manager_streams {
            if s.stream_id.starts_with(&format!("{}_", norm_phone)) {
                if let Some(ch) = s
                    .stream_id
                    .split("_ch")
                    .nth(1)
                    .and_then(|c| c.parse::<i32>().ok())
                {
                    active_channels.insert(ch);
                }
            }
        }

        // 3. 从 video_streams 表获取活跃通道（数据库持久化数据）
        if let Some(db_ch) = device_channels.get(&norm_phone) {
            for (ch, status) in db_ch {
                if status == "active" || status == "online" {
                    active_channels.insert(*ch);
                }
            }
        }

        // [通道数修复] 通道集合 = 实时活跃通道 ∪ 24h 内已知通道（video_streams 表）∪ 数据库配置通道。
        // 真实活跃性仅由 MediaHub/VideoStreamManager 实时流决定（active_channels），
        // video_streams 表的 status 仅作"该通道存在过"的回显依据，避免陈旧 active 造成全绿假象。
        // [P0修复] 优先使用数据库中通过 0x1205 探测到的实际通道数，无记录时回退到车辆配置的通道数。
        let mut known_channels: std::collections::HashSet<i32> = active_channels.clone();
        if let Some(db_ch) = device_channels.get(&norm_phone) {
            for (ch, _status) in db_ch {
                if *ch >= 1 && *ch <= 16 {
                    known_channels.insert(*ch);
                }
            }
        }

        // ====== [0路支持] 显式判定"无视频通道"车辆（纯GPS/BD终端）======
        // 触发条件（任一即可，优先级从高到低）：
        //   1. video_channel_count = 0  → 用户在车辆管理表单明确选了"0路"
        //   2. enabled_channels = Some("") 且 video_channel_count <= 0  → 用户清空所有通道复选框
        // 匹配的车辆：known_channels清空 → channel_list = [] → 不生成任何通道StreamInfo、channel_nodes
        // （历史探测到的视频通道也不再计入，因为用户显式关闭了视频能力）
        let explicitly_zero_video = *video_channel_count == 0
            || (enabled_channels
                .as_ref()
                .map(|ec| ec.trim().is_empty())
                .unwrap_or(false)
                && *video_channel_count <= 0);

        // 从 vehicles.enabled_channels 字段解析预配置通道列表
        // [BUG修复] enabled_channels 可能是 None / 空串 / 纯空白串 / 前后含空格 / 半角全角逗号混排
        let mut parsed_from_config: Vec<i32> = Vec::new();
        if !explicitly_zero_video {
            if let Some(ref ec_raw) = enabled_channels {
                let ec = ec_raw.trim();
                if !ec.is_empty() {
                    // 兼容全角逗号／中文逗号，统一替换为半角
                    let normalized = ec.replace('，', ",").replace('／', ",").replace('/', ",");
                    for ch_str in normalized.split(',') {
                        let s = ch_str.trim();
                        // 兼容 "ch1" "CH 2" 等写法（车辆管理表单可能出现的输入）
                        let cleaned: String = s
                            .chars()
                            .filter(|c| c.is_ascii_digit())
                            .collect();
                        if let Ok(ch) = cleaned.parse::<i32>() {
                            if ch >= 1 && ch <= 16 {
                                known_channels.insert(ch);
                                parsed_from_config.push(ch);
                            }
                        }
                    }
                }
            }
        }

        // 0路标记：如果用户明确配置了无视频，清空所有known/active，保证通道数为0
        if explicitly_zero_video {
            known_channels.clear();
            active_channels.clear();
        }

        // 无任何通道记录时，使用数据库配置的通道数生成通道列表（注意：video_channel_count=0 时，1..=0 范围为空）
        let channel_list: Vec<i32> = if explicitly_zero_video {
            Vec::new()
        } else if known_channels.is_empty() {
            // 未配置通道时，用 video_channel_count 生成默认通道范围。NULL→8，0→空，N→1..N
            let count = if *video_channel_count > 0 {
                *video_channel_count
            } else if enabled_channels.is_none() && *video_channel_count == 0 {
                // 未配置任何通道，也没有显式置0 → 默认8路（兼容老数据：video_channel_count 写为 0 但实际是8路的旧记录）
                8
            } else {
                *video_channel_count
            };
            (1..=count).collect()
        } else {
            let mut v: Vec<i32> = known_channels.into_iter().collect();
            v.sort_unstable();
            v
        };
        let channels: Vec<(i32, String)> = channel_list
            .into_iter()
            .map(|ch| {
                let status = if active_channels.contains(&ch) {
                    "online".to_string()
                } else {
                    "offline".to_string()
                };
                (ch, status)
            })
            .collect();

        if is_online {
            info!(
                "[VIDEO-LIST] 设备 {}({}) 在线，通道 {:?} 中活跃: {:?} (config={:?}, phone={}, dev_id={:?}, sim={:?})",
                norm_phone,
                plate,
                channels.iter().map(|(c, _)| *c).collect::<Vec<_>>(),
                active_channels,
                parsed_from_config,
                phone,
                dev_id,
                sim_card_no,
            );
        } else {
            // 离线车辆也打印一次诊断（首次调用或通道解析失败时），控制日志量
            tracing::debug!(
                "[VIDEO-LIST] 设备 {}({}) 离线，通道 {:?} 活跃: {:?} config={:?}",
                norm_phone,
                plate,
                channels.iter().map(|(c, _)| *c).collect::<Vec<_>>(),
                active_channels,
                parsed_from_config,
            );
        }

        // 为每个通道生成独立的 StreamInfo
        let channel_count = channels.len();
        for (channel, stream_status) in channels {
            let stream_id = format!("{}_ch{}", norm_phone, channel);

            // 只有活跃通道才生成 WebSocket URL（有实际推流的通道才能播放）
            let play_url = if stream_status == "online" {
                Some(format!(
                    "{}://{}/ws/video?stream_id={}",
                    ws_scheme, host, stream_id
                ))
            } else {
                None
            };

            let created_at = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();

            // 通道级别状态：活跃通道显示在线，否则显示离线
            let display_status = stream_status.clone();

            items.push(StreamInfo {
                stream_id: stream_id.clone(),
                terminal_no: phone.clone(),
                plate_number: plate.clone(),
                name: if channel_count > 1 {
                    format!("{}-CH{}", plate, channel)
                } else {
                    plate.clone()
                },
                id: format!("{}_{}", vid, channel),
                device_no: device_no.clone(),
                org_name: String::new(),
                stream_type: vtype.clone(),
                status: display_status,
                play_url,
                created_at,
                latitude,
                longitude,
                channel,
            });
        }
    }

    // Step 4: 构建组织树（供前端设备列表树形控件使用）
    // 三一系统结构：每辆车固定8个通道节点，标记活跃状态
    let total_devices = vehicles.len();
    // 在线计数基于车辆级别：DCM连接或GPS数据新鲜
    let online_devices = vehicles
        .iter()
        .filter(|(vid, _, _, dev_id, sim_card_no, last_gps, _, _)| {
            let phone = sim_card_no
                .as_ref()
                .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()))
                .or_else(|| {
                    dev_id
                        .as_ref()
                        .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()))
                })
                .cloned()
                .unwrap_or_default();
            let norm_phone = crate::protocols::jt808::version::strip_leading_zeros(&phone);
            let oss = OnlineStatusService::new();
            let gps_ts = gps_map.get(vid).and_then(|(_, _, _, ts, _, _)| *ts);
            oss.is_online_by_terminal(&norm_phone, gps_ts.map(|t| t.naive_utc()))
                || oss.is_gps_fresh(*last_gps)
        })
        .count();

    // 按设备分组items，每辆车N个通道
    // [BUG修复] StreamInfo.id 格式为 "{vehicle_id}_{channel}"（如 "66_3"），
    // 直接 parse::<i32>() 会因"_"失败，unwrap_or(0) 导致所有通道归到 vid=0，
    // 其他车辆 channels_src 为空 → 前端 fallback 只剩"通道1"一个。
    // 正确做法：取下划线前半部分解析vehicle_id。
    let mut device_items: std::collections::HashMap<i32, Vec<&StreamInfo>> =
        std::collections::HashMap::new();
    for item in &items {
        let vid: i32 = item
            .id
            .split_once('_')
            .map(|(v, _)| v.parse::<i32>().unwrap_or(0))
            .unwrap_or_else(|| item.id.parse::<i32>().unwrap_or(0));
        if vid > 0 {
            device_items.entry(vid).or_default().push(item);
        }
    }

    let root_org = serde_json::json!({
        "id": "root",
        "name": format!("全部车辆 ({}在线/{})", online_devices, total_devices),
        "children": [],
        "devices": vehicles.iter().map(|(vid, plate, _vtype, dev_id, sim_card_no, _last_gps, video_channel_count, enabled_channels)| {
            // vehicles 元组字段顺序（见 line 1054 的 sqlx::query_as）：
            // 6: i32 video_channel_count  7: Option<String> enabled_channels
            // [0路支持] 显式"纯GPS/BD无视频"判定（与上方 StreamInfo 生成逻辑完全一致）。
            let explicitly_zero_video = *video_channel_count == 0
                || (enabled_channels
                    .as_ref()
                    .map(|ec| ec.trim().is_empty())
                    .unwrap_or(false)
                    && *video_channel_count <= 0);
            let phone = sim_card_no
                .as_ref()
                .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()))
                .or_else(|| dev_id.as_ref().filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit())))
                .cloned()
                .unwrap_or_default();
            let norm_phone = crate::protocols::jt808::version::strip_leading_zeros(&phone);

            // 获取该车辆的8个通道items
            let channels = device_items.get(vid).cloned().unwrap_or_default();

            // 计算活跃通道数
            let active_count = channels.iter().filter(|c| c.status == "online").count();

            // 车辆状态
            let (speed, comm_time, location_status, ts_dt, latitude, longitude) = gps_map.get(vid)
                .map(|(s, t, st, ts, lat, lng)| (*s, t.clone(), *st, *ts, *lat, *lng))
                .unwrap_or((None, None, None, None, None, None));

            // 统一在线状态判定 (domain::iot::online_status)
            let oss = OnlineStatusService::new();
            let is_online = oss.is_online_by_terminal(&norm_phone, ts_dt.map(|t| t.naive_utc()))
                || oss.is_gps_fresh(*_last_gps);

            let vehicle_status = if is_online {
                let spd = speed.unwrap_or(0.0);
                if spd > 0.5 {
                    "行驶".to_string()
                } else if location_status == Some(0) {
                    "熄火".to_string()
                } else {
                    "停车".to_string()
                }
            } else {
                "离线".to_string()
            };

            let signal = if is_online {
                let freshness_secs = ts_dt.map(|t| {
                    let now = chrono::Utc::now();
                    (now - t).num_seconds()
                }).unwrap_or(9999);
                if freshness_secs <= 30 {
                    "良好"
                } else if freshness_secs <= 300 {
                    "一般"
                } else {
                    "弱"
                }
            } else {
                "无信号"
            };

            // ===== [0路支持] 组织树通道节点生成 =====
            // explicitly_zero_video 已在闭包开头（line 1433）定义，类型正确。

            // [P0修复] 不再固定8个通道节点：通道 = 实时活跃通道 ∪ 24h 内已知通道，状态完全按实际推流标记，
            // 避免"8路全绿"假象（之前 (1..=8).map 会把不存在/未推流通道默认 offline，但前端会基于车辆 online 误标 active）。
            let channels_src: Vec<(i32, String)> = device_items.get(vid).cloned().unwrap_or_default()
                .into_iter()
                .map(|c| (c.channel, c.status.clone()))
                .collect();
            let channel_nodes: Vec<serde_json::Value> = if explicitly_zero_video {
                // 纯GPS/BD终端：明确配置了无视频，不伪造任何通道节点，前端设备树直接显示"无视频"标识
                Vec::new()
            } else if channels_src.is_empty() {
                // 非显式0路，但目前没有任何通道数据 → 保留一个可点击发起播放的入口（触发0x9101拉流探测）
                vec![serde_json::json!({
                    "id": format!("{}_ch1", norm_phone),
                    "channel": 1,
                    "status": "offline",
                    "name": "通道1",
                    "type": "channel"
                })]
            } else {
                channels_src.iter().map(|(ch, st)| {
                    serde_json::json!({
                        "id": format!("{}_ch{}", norm_phone, ch),
                        "channel": ch,
                        "status": st,
                        "name": format!("通道{}", ch),
                        "type": "channel"
                    })
                }).collect()
            };

            // video_enabled 供前端显示"无视频"/"GPS-only"等提示标签
            let video_enabled = !explicitly_zero_video;
            let total_channels = channel_nodes.len() as i64;

            serde_json::json!({
                "id": format!("{}_{}", vid, phone),
                "vehicle_id": vid,
                "name": plate,
                "device_no": phone,
                "terminal_no": dev_id,
                "status": if is_online { "online" } else { "offline" },
                "active_channels": active_count,
                "total_channels": total_channels,
                "video_enabled": video_enabled,
                "channels": channel_nodes,
                "plate_number": plate,
                "vehicle_status": vehicle_status,
                "signal": signal,
                "comm_time": comm_time.unwrap_or_default(),
                "speed": speed.unwrap_or(0.0),
                "latitude": latitude,
                "longitude": longitude,
            })
        }).collect::<Vec<_>>()
    });

    HttpResponse::Ok().json(serde_json::json!({
        "streams": items.clone(),
        "items": items,
        "total": total_devices,
        "online": online_devices,
        "offline": total_devices - online_devices,
        "organizations": [root_org]
    }))
}

/// [视频流详情] 查询单个流的状态与播放地址
pub async fn get_video_stream_info(pool: &PgPool, stream_id: String) -> HttpResponse {
    match sqlx::query_as::<
        _,
        (
            String,
            String,
            Option<String>,
            chrono::DateTime<chrono::Utc>,
        ),
    >(
        r#"SELECT device_id, status::TEXT, stream_url AS play_url, created_at AS connected_at
           FROM video_streams WHERE device_id = $1"#,
    )
    .bind(&stream_id)
    .fetch_optional(pool)
    .await
    {
        Ok(Some((terminal_no, status, play_url, connected_at))) => {
            HttpResponse::Ok().json(serde_json::json!({
                "stream_id": stream_id,
                "terminal_no": terminal_no,
                "status": status,
                "play_url": play_url,
                "connected_at": connected_at.format("%Y-%m-%d %H:%M:%S").to_string()
            }))
        },
        Ok(None) => HttpResponse::Ok().json(serde_json::json!({
            "stream_id": stream_id,
            "status": "offline",
            "play_url": null
        })),
        Err(e) => {
            error!("Failed to query stream info: {}", e);
            HttpResponse::Ok().json(serde_json::json!({
                "stream_id": stream_id,
                "status": "unknown"
            }))
        },
    }
}

/// [实时播放] 注册流、下发 0x9101、等待推流并生成播放 URL
pub async fn play_video_stream(
    pool: &PgPool,
    path_str: String,
    query: &serde_json::Value,
    req: &actix_web::HttpRequest,
    token_manager: &TokenManager,
) -> HttpResponse {
    eprintln!("[DEBUG-PLAY] play_video_stream ENTER: path_str='{}'", path_str);
    let dcm = crate::device_connection::DeviceConnectionManager::global();

    // [P0修复] query参数可能是字符串("2")或数字(2)，必须兼容两种格式
    let parse_u8 = |v: Option<&serde_json::Value>| -> u8 {
        v.and_then(|val| {
            val.as_u64()
                .map(|x| x as u8)
                .or_else(|| val.as_str().and_then(|s| s.parse::<u8>().ok()))
        })
        .unwrap_or(1)
    };
    let mut channel: u8 = parse_u8(query.get("channel"));

    // [修复] 如果 query 参数未指定 channel（默认1），从 path_str 的 _ch{N} 后缀解析实际通道
    // 否则请求 /streams/xxx_ch2/play 时不带 channel 参数会被当作 ch1 处理
    if !query.get("channel").is_some() {
        if let Some(m) = path_str.rfind("_ch") {
            if let Ok(ch) = path_str[m + 3..].parse::<u8>() {
                if ch > 0 {
                    channel = ch;
                }
            }
        }
    }
    let av_type: u8 = query
        .get("av_type")
        .and_then(|v| v.as_u64())
        .map(|x| x as u8)
        .unwrap_or(0);
    let stream_type: u8 = query
        .get("stream_type")
        .and_then(|v| v.as_u64())
        .map(|x| x as u8)
        .unwrap_or(0);

    info!(
        "[VIDEO-PLAY-DIAG] 0x9101参数: channel={}, av_type={}, stream_type={}",
        channel, av_type, stream_type
    );

    crate::utils::log::debug_event(
        "E",
        "play_stream invoked",
        serde_json::json!({
            "path_str": path_str,
            "channel": channel,
            "av_type": av_type,
            "stream_type": stream_type,
            "connected_devices": dcm.connected_devices(),
        }),
    );

    info!(
        "[VIDEO-PLAY-DIAG] >>> play_stream ENTER: path_str='{}'",
        path_str
    );
    info!(
        "[VIDEO-PLAY-DIAG] DCM connected_devices: {:?}",
        dcm.connected_devices()
    );

    // Step 1: 解析设备信息
    let (phone, dcm_phone, stream_id, device_no, jt808_version) =
        match resolve_device_for_play(&path_str, pool, dcm, channel).await {
            Ok(result) => result,
            Err(response) => return response,
        };

    if phone.is_empty() || phone == "0" || phone.len() < 7 {
        error!(
            "[VIDEO-PLAY] path_str={} 归一化后phone无效='{}'",
            path_str, phone
        );
        return HttpResponse::BadRequest().json(serde_json::json!({
            "error": "终端编号无效",
            "message": "终端编号无效",
            "detail": format!("无法获取设备 '{}' 的有效终端编号(phone='{}')", path_str, phone),
        }));
    }
    info!(
        "[VIDEO-PLAY] path_str='{}' phone='{}' stream_id='{}'",
        path_str, phone, stream_id
    );

    // Step 2: 发送 0x9101 指令到终端
    let send_success = send_video_command_to_terminal(
        &phone,
        &dcm_phone,
        channel,
        av_type,
        stream_type,
        jt808_version,
        dcm,
    )
    .await;

    // Step 3: 等待终端推流并查询 MediaHub 找到实际活跃的流
    // [P0修复] 终端可能推流到任意通道（不一定是请求的 channel），必须等待并查询实际活跃的 stream_id
    let actual_stream_id = if send_success {
        wait_for_active_stream(&phone, channel, &stream_id, std::time::Duration::from_secs(15)).await
    } else {
        stream_id.clone()
    };

    // Step 4: 启动超时诊断任务（如果指令发送成功）
    if send_success {
        let diag_stream_id = actual_stream_id.clone();
        let diag_device_no = device_no.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(15)).await;
            let hub = crate::video::media_hub::MediaHub::global();
            let stats = hub.get_stream_stats(&diag_stream_id).await;
            match stats {
                Some(s) if s.gop_cache.frame_count > 0 => {
                    info!(
                        "[JT1078-PLAY-TIMEOUT] ✅ stream={} 已收到 {} 帧, 终端正常推流",
                        diag_stream_id, s.gop_cache.frame_count
                    );
                },
                _ => {
                    warn!(
                        "[JT1078-PLAY-TIMEOUT] ⚠️ stream={} 15秒内未收到任何JT1078视频数据! \
                           设备={} 可能: ①不支持JT1078视频 ②UDP端口不通 ③摄像头未连接",
                        diag_stream_id, diag_device_no
                    );
                },
            }
        });
    }

    info!("[VIDEO-PLAY-DIAG] <<< play_stream EXIT: phone='{}' stream_id='{}' actual_stream_id='{}' dcm_phone='{}'", phone, stream_id, actual_stream_id, dcm_phone);

    // Step 5: 注册流并生成播放 URL（使用实际活跃的 stream_id）
    let (stream_id_final, ws_url, flv_url, hls_url, db_status, db_error) =
        register_stream_and_generate_url(
            &phone,
            channel,
            &actual_stream_id,
            pool,
            &req,
            token_manager,
        )
        .await;

    // ★ [沪A88888修复 v5.0] 以真实码流为唯一真相来源：
    //   L0 (唯一有效): MediaHub.detect_stream_codec ← 直接从 GOP 缓存真实帧跑 detect_codec_from_bitstream
    //   L2 (兜底):     None ← 前端收到 null 时默认 H264 处理
    //
    // ★ 彻底取消 L1 streams 表 fallback — v4.0 的 L1 fallback 会把历史误判（旧代码 data[7] bug 写入的 H265）
    //   持续向外暴露，导致 CH2 永远读旧值。GOP 为空意味着终端尚未推流，此时前端默认 H264 是最安全的。
    //   如果终端真推 H.265，第一帧到达后 GOP 有数据，L0 会立即检测出 Strong H265，后续请求正确返回 H265。
    let video_codec = {
        let hub = crate::video::media_hub::MediaHub::global();
        match hub.detect_stream_codec(&actual_stream_id).await {
            Some(codec) => {
                info!(
                    "[PLAY-STREAM-CODEC] stream={} L0 MediaHub GOP detection → {:?} (100% reliable, from real bitstream)",
                    actual_stream_id, codec
                );
                Some(format!("{:?}", codec))
            },
            None => {
                // 无真实数据 → 返回 null，前端按默认 H264 处理
                info!(
                    "[PLAY-STREAM-CODEC] stream={} GopCache empty (no terminal push yet), return None → frontend defaults to H264",
                    actual_stream_id
                );
                None
            }
        }
    };

    HttpResponse::Ok().json(serde_json::json!({
        "stream_id": stream_id_final,
        "device_no": device_no,
        "phone": phone,
        "db_status": db_status,
        "db_error": db_error,
        "video_codec": video_codec,
        "play_url": ws_url,
        "ws_url": ws_url,
        "wss_url": ws_url,
        "flv_url": flv_url,
        "hls_url": hls_url,
        "protocol": "websocket"
    }))
}

/// [历史回放] 下发 0x9201 启动远程录像回放并生成播放 URL
pub async fn start_history_playback(
    pool: &PgPool,
    req: &PlaybackRequest,
    http_req: &actix_web::HttpRequest,
    token_manager: &TokenManager,
) -> HttpResponse {
    let dcm = crate::device_connection::DeviceConnectionManager::global();
    use crate::protocols::jt808::version::{
        normalize_terminal_no_safe, strip_leading_zeros, Jt808Version,
    };

    // 1. 查询终端 phone
    let device_no = &req.terminal_no;
    let phone_lookup = get_phone_by_terminal_no(pool, device_no).await;

    let phone = match phone_lookup {
        Some(p) if !p.is_empty() => normalize_terminal_no_safe(&p, Jt808Version::V2019),
        _ => {
            error!("[PLAYBACK] terminal_no={} 未找到终端", device_no);
            return HttpResponse::BadRequest().json(serde_json::json!({
                "error": format!("未找到 terminal_no='{}' 对应的终端", device_no)
            }));
        },
    };

    let channel = req.channel;
    let stream_id = format!("{}_ch{}_playback", phone, channel);
    info!(
        "[PLAYBACK] 请求回放: device={} phone={} stream_id={} time=[{} - {}]",
        device_no, phone, stream_id, req.start_time, req.end_time
    );

    // 2. 在 VideoStreamManager 注册回放流
    let manager = crate::video::video_manager::VideoStreamManager::global();
    let _ = manager
        .create_stream(phone.clone(), channel, crate::video::StreamType::JT1078)
        .await;

    // 2.1 在 MediaHub 注册流（确保WebSocket订阅时流已存在）
    let media_hub = crate::video::media_hub::MediaHub::global();
    if !media_hub.stream_exists(&stream_id).await {
        let _ = media_hub.create_stream(stream_id.clone()).await;
        info!("[PLAYBACK] Created stream in MediaHub: {}", stream_id);
    }

    // 3. 获取服务器配置
    let server_ip = std::env::var("SERVER_HOST")
        .or_else(|_| std::env::var("BIND_ADDRESS"))
        .unwrap_or_else(|_| crate::video::jt1078::commands::get_server_ip_public());
    // 0x9201中告知终端的UDP推流端口（默认 9788 专用视频端口）
    let jt1078_udp_port = std::env::var("JT1078_UDP_PORT")
        .unwrap_or_else(|_| crate::protocols::jt1078::DEFAULT_JT1078_UDP_PUSH_PORT.to_string())
        .parse::<u16>()
        .unwrap_or(crate::protocols::jt1078::DEFAULT_JT1078_UDP_PUSH_PORT);

    let av_type = req.av_type.unwrap_or(0);
    let stream_type = req.stream_type.unwrap_or(0);
    let memory_type = req.memory_type.unwrap_or(0);
    let speed = req.speed.unwrap_or(0);

    // 4. 构建 0x9201 消息体
    let cmd_body = build_history_av_body(
        &server_ip,
        jt1078_udp_port,
        channel,
        av_type,
        stream_type,
        memory_type,
        &req.start_time,
        &req.end_time,
        speed,
        0, // action=0 开始
    );

    // 5. 编码 JT808 帧
    let flow_no = next_flow_no();

    // [通用版本解析] 使用 DCM resolve_device_version 统一处理（DCM→V2011）
    let jt808_version = dcm.resolve_device_version(&phone, None);

    let jt1078_phone = normalize_terminal_no_safe(&phone, jt808_version);
    let frame = crate::protocols::jt808::encode_jt808_frame(
        &jt1078_phone,
        flow_no,
        0x9201,
        &cmd_body,
        jt808_version,
    );

    info!(
        "[PLAYBACK] 使用协议版本: {} (DCM协商) for device={}",
        jt808_version.name(),
        phone
    );

    // 6. 发送到终端
    match frame {
        Ok(frame_data) => {
            info!(
                "[PLAYBACK] 发送 0x9201 回放请求: phone={} ip={}:{} frame_len={}",
                phone,
                server_ip,
                jt1078_udp_port,
                frame_data.len()
            );

            let send_result = dcm.send_to(&phone, frame_data.clone());
            if let Err(e) = send_result {
                warn!("[PLAYBACK] 发送 0x9201 失败(phone={}): {}", phone, e);
                // DCM 使用去零后的 key，尝试使用 strip_leading_zeros 后的 phone
                let stripped_phone = strip_leading_zeros(&phone);
                if !stripped_phone.is_empty() && stripped_phone != phone {
                    let send_result_stripped = dcm.send_to(&stripped_phone, frame_data);
                    if let Err(e2) = send_result_stripped {
                        error!("[PLAYBACK] 去零后格式也失败: {}", e2);
                        return HttpResponse::InternalServerError().json(serde_json::json!({
                            "error": format!("终端 {} 不在线或无法发送指令", phone)
                        }));
                    }
                } else {
                    error!("[PLAYBACK] 终端 {} 不在线或无法发送指令", phone);
                    return HttpResponse::InternalServerError().json(serde_json::json!({
                        "error": format!("终端 {} 不在线或无法发送指令", phone)
                    }));
                }
            }
        },
        Err(e) => {
            error!("[PLAYBACK] 编码 0x9207 帧失败: {:?}", e);
            return HttpResponse::InternalServerError().json(serde_json::json!({
                "error": format!("帧编码失败: {}", e)
            }));
        },
    }

    // 7. 生成 WebSocket URL（与 play_stream 统一格式）
    let host = http_req
        .headers()
        .get("host")
        .and_then(|h| h.to_str().ok())
        .unwrap_or("127.0.0.1");
    let is_https = http_req
        .headers()
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .map(|s| s == "https")
        .unwrap_or(false)
        || http_req.connection_info().scheme() == "https";
    let ws_scheme = if is_https { "wss" } else { "ws" };
    let http_scheme = if is_https { "https" } else { "http" };

    // [P0 播放鉴权] 生成一次性流令牌并附加到所有播放 URL
    let stream_token = token_manager
        .generate_token(&phone, &channel.to_string())
        .await;
    let ws_url = format!("{}://{}/ws/video?token={}", ws_scheme, host, stream_token);
    let flv_url = format!(
        "{}://{}/live/{}.flv?key={}",
        http_scheme, host, stream_id, stream_token
    );
    let hls_url = format!(
        "{}://{}/hls/{}/index.m3u8?key={}",
        http_scheme, host, stream_id, stream_token
    );

    HttpResponse::Ok().json(serde_json::json!({
        "success": true,
        "stream_id": stream_id,
        "device_no": device_no,
        "play_url": ws_url,
        "ws_url": ws_url,
        "wss_url": ws_url,
        "flv_url": flv_url,
        "hls_url": hls_url,
        "protocol": "websocket",
        "channel": channel,
        "start_time": req.start_time,
        "end_time": req.end_time,
        "speed": speed,
        "status": "playing",
    }))
}

/// [回放控制] 下发 0x9202 控制远程录像回放（暂停/恢复/停止/倍速/拖动）
pub async fn control_history_playback(
    pool: &PgPool,
    stream_id: String,
    req: &PlaybackControl,
) -> HttpResponse {
    let dcm = crate::device_connection::DeviceConnectionManager::global();
    use crate::protocols::jt808::version::{normalize_terminal_no_safe, Jt808Version};

    // 从 stream_id 解析 phone 和 channel
    let (phone_input, channel) = if stream_id.contains("_ch") {
        let parts: Vec<&str> = stream_id.split("_ch").collect();
        let raw_phone = parts[0].to_string();
        let ch: u8 = parts
            .get(1)
            .and_then(|s| s.chars().next()?.to_digit(10))
            .unwrap_or(1) as u8;
        (raw_phone, ch)
    } else {
        return HttpResponse::BadRequest().json(serde_json::json!({
            "error": "无效的 stream_id 格式",
            "message": "无效的 stream_id 格式",
            "detail": "回放流 ID 格式不正确"
        }));
    };

    // 查询终端 phone
    let phone = match get_phone_by_terminal_no(pool, &phone_input).await {
        Some(p) => normalize_terminal_no_safe(&p, Jt808Version::V2019),
        None => normalize_terminal_no_safe(&phone_input, Jt808Version::V2019),
    };

    // Action → 0x9202 action 码映射（JT/T 1078-2016 §5.6 远程录像回放控制）
    let (action_code, new_speed, new_seek_time) = match req.action.as_str() {
        "pause" => (1, None, None),
        "resume" => (2, None, None),
        "stop" => (3, None, None),
        "speed" => (0, req.speed, None), // 重新开始+新倍速
        "seek" => (7, None, req.seek_time.clone()), // 拖动到指定时间
        _ => {
            return HttpResponse::BadRequest().json(serde_json::json!({
                "error": format!("未知动作: {}. 支持: pause/resume/stop/speed/seek", req.action),
                "message": format!("未知动作: {}. 支持: pause/resume/stop/speed/seek", req.action),
            }));
        },
    };

    let server_ip = std::env::var("SERVER_HOST")
        .or_else(|_| std::env::var("BIND_ADDRESS"))
        .unwrap_or_else(|_| crate::video::jt1078::commands::get_server_ip_public());
    // 0x9202中告知终端的UDP推流端口（默认 9788 专用视频端口）
    let jt1078_udp_port = std::env::var("JT1078_UDP_PORT")
        .unwrap_or_else(|_| crate::protocols::jt1078::DEFAULT_JT1078_UDP_PUSH_PORT.to_string())
        .parse::<u16>()
        .unwrap_or(crate::protocols::jt1078::DEFAULT_JT1078_UDP_PUSH_PORT);

    let cmd_body = build_history_av_body(
        &server_ip,
        jt1078_udp_port,
        channel,
        0,
        0,
        0,
        new_seek_time.as_deref().unwrap_or("260101000000"), // 默认时间
        "260101000000",
        new_speed.unwrap_or(0),
        action_code,
    );

    let flow_no = next_flow_no();

    // [通用版本解析] 使用 DCM resolve_device_version 统一处理
    let jt808_version = dcm.resolve_device_version(&phone, None);

    let jt1078_phone = normalize_terminal_no_safe(&phone, jt808_version);
    let frame = crate::protocols::jt808::encode_jt808_frame(
        &jt1078_phone,
        flow_no,
        0x9202,
        &cmd_body,
        jt808_version,
    );

    match frame {
        Ok(frame_data) => {
            let _ = dcm.send_to(&phone, frame_data);
            info!(
                "[PLAYBACK-CONTROL] {} → {} (action={})",
                stream_id, req.action, action_code
            );
        },
        Err(e) => {
            error!("[PLAYBACK-CONTROL] 编码失败: {:?}", e);
        },
    }

    HttpResponse::Ok().json(serde_json::json!({
        "success": true,
        "stream_id": stream_id,
        "action": req.action,
        "action_code": action_code,
    }))
}

/// [视频链路诊断] 逐段排查车辆→终端→连接→视频的完整路径
pub async fn diagnose_video_link(pool: &PgPool, input: String) -> HttpResponse {
    let mut report = serde_json::json!({"input": &input, "checks": []});
    // 确保 checks 字段始终是一个数组
    if !report["checks"].is_array() {
        report["checks"] = serde_json::json!([]);
    }
    // 此时 checks 一定是数组，用 expect 安全获取可变引用
    let checks = report["checks"]
        .as_array_mut()
        .expect("刚刚赋值为空数组，应始终为数组");

    // Step 0: 判断输入是 vehicle_id(数字) 还是 license_plate(非数字)
    let vehicle_id: Option<i32> = input.parse().ok();
    let is_digit = vehicle_id.is_some();

    // Step 1: 查 vehicles 表
    let vehicle_row: Option<(i32, String, String, Option<String>)> = if is_digit {
        sqlx::query_as("SELECT vehicle_id, license_plate, COALESCE(vehicle_type,''), terminal_no FROM vehicles WHERE vehicle_id = $1")
            .bind(vehicle_id.unwrap_or_else(|| {
                tracing::error!("[DIAG] is_digit=true but vehicle_id is None, using 0");
                0
            }))
            .fetch_optional(pool).await.ok().flatten()
    } else {
        sqlx::query_as("SELECT vehicle_id, license_plate, COALESCE(vehicle_type,''), terminal_no FROM vehicles WHERE license_plate = $1")
            .bind(&input)
            .fetch_optional(pool).await.ok().flatten()
    };
    let input_is_digits = input.chars().all(|c| c.is_ascii_digit());

    checks.push(match &vehicle_row {
        Some((vid, plate, vtype, dev_id)) => {
            let did = dev_id.as_deref().unwrap_or("NULL");
            let did_ok = did.chars().all(|c| c.is_ascii_digit());
            serde_json::json!({
                "step": "vehicles表",
                "status": if did_ok { "ok" } else { "warn" },
                "vehicle_id": vid, "license_plate": plate, "vehicle_type": vtype,
                "terminal_no": did,
                "detail": if did_ok {
                    format!("terminal_no='{}' 是纯数字，格式正确", did)
                } else {
                    format!("terminal_no='{}' 非纯数字(脏数据！应存SIM卡号而非车牌)", did)
                }
            })
        }
        None => serde_json::json!({"step": "vehicles表", "status": "fail", "detail": "未找到该车辆（输入非车牌也非vehicle_id）"})
    });

    // Step 1.5 [P0修复] 当 vehicles 表未命中但输入是全数字（可能是SIM卡号）时：
    // 直接从 vehicle_terminals 表反向查找 terminal_no / sim_card_no
    let mut vehicle_row_reverse: Option<(i32, String, String, Option<String>)> = None;
    let mut reverse_found_phone = String::new();
    if vehicle_row.is_none() && input_is_digits {
        let stripped_input = crate::protocols::jt808::version::strip_leading_zeros(&input);
        // 测试多种格式匹配 vehicle_terminals
        for candidate in [&input, &stripped_input] {
            if candidate.is_empty() {
                continue;
            }
            let rev: Option<(i32, String, Option<String>)> = sqlx::query_as(
                "SELECT vt.vehicle_id, COALESCE(vt.sim_card_no,''), COALESCE(vt.protocol_version,'')
                 FROM vehicle_terminals vt
                 WHERE vt.terminal_no_stripped = $1 OR vt.sim_card_no_stripped = $1
                 ORDER BY vt.is_primary DESC LIMIT 1"
            )
            .bind(candidate)
            .fetch_optional(pool).await.ok().flatten();
            if let Some((vid, sim, pv)) = rev {
                reverse_found_phone = sim.clone();
                let v: Option<(String, String, Option<String>)> = sqlx::query_as(
                    "SELECT license_plate, COALESCE(vehicle_type,''), terminal_no FROM vehicles WHERE vehicle_id = $1"
                ).bind(vid).fetch_optional(pool).await.ok().flatten();
                if let Some((plate, vtype, dev_id)) = v {
                    let plate_clone = plate.clone();
                    vehicle_row_reverse = Some((vid, plate, vtype, dev_id));
                    checks.push(serde_json::json!({
                        "step": "phone→vehicles反向查找",
                        "status": "ok",
                        "vehicle_id": vid,
                        "license_plate": plate_clone,
                        "phone_in_terminals": candidate,
                        "sim_card_no": sim,
                        "protocol_version": pv,
                        "detail": format!("通过phone='{}' 在vehicle_terminals中反向查找到 vehicle_id={} license_plate='{}'",
                                       candidate, vid, plate_clone)
                    }));
                } else {
                    checks.push(serde_json::json!({
                        "step": "phone→vehicles反向查找",
                        "status": "warn",
                        "phone_in_terminals": candidate,
                        "sim_card_no": sim,
                        "vehicle_id_found": vid,
                        "detail": format!("vehicle_terminals中有记录(vehicle_id={})，但vehicles表中无对应记录！数据不一致", vid)
                    }));
                }
                break;
            }
        }
    }
    if vehicle_row.is_none() && vehicle_row_reverse.is_none() && input_is_digits {
        // 连vehicle_terminals也没有 → 检查DCM（可能是未注册到DB但在线设备）
        let dcm = crate::device_connection::DeviceConnectionManager::global();
        let stripped = crate::protocols::jt808::version::strip_leading_zeros(&input);
        let dcm_hit = if dcm.is_connected(&stripped) {
            Some(stripped.clone())
        } else if dcm.is_connected(&input) {
            Some(input.clone())
        } else {
            // 模糊匹配DCM中的所有设备
            dcm.connected_devices()
                .iter()
                .find(|d| {
                    let ds = crate::protocols::jt808::version::strip_leading_zeros(d);
                    ds.contains(&stripped) || stripped.contains(&ds)
                })
                .cloned()
        };
        if let Some(ref dcm_key) = dcm_hit {
            reverse_found_phone = dcm_key.clone();
            checks.push(serde_json::json!({
                "step": "phone→vehicles反向查找",
                "status": "ok",
                "source": "DCM(设备在线但DB无记录)",
                "dcm_key": dcm_key,
                "detail": format!("数据库无此设备的记录，但TCP 8988上 {} 已连接！可直接用此key下发指令", dcm_key)
            }));
        } else {
            checks.push(serde_json::json!({
                "step": "phone→vehicles反向查找",
                "status": "fail",
                "detail": format!("数据库和DCM中均未找到 phone='{}'。请先在系统中录入该终端(vehicle_terminals 表)", input)
            }));
        }
    }

    // Step 2: 查 vehicle_terminals 表
    let effective_vehicle_row = vehicle_row.as_ref().or(vehicle_row_reverse.as_ref());
    let vid_for_query = effective_vehicle_row.map(|r| r.0);
    let terminals: Vec<(String, String, String, bool)> = if let Some(vid) = vid_for_query {
        sqlx::query_as("SELECT terminal_no, COALESCE(sim_card_no,''), COALESCE(protocol_version,''), is_primary FROM vehicle_terminals WHERE vehicle_id = $1 ORDER BY is_primary DESC")
            .bind(vid)
            .fetch_all(pool).await.unwrap_or_default()
    } else {
        vec![]
    };
    checks.push(if terminals.is_empty() {
        serde_json::json!({"step": "vehicle_terminals表", "status": "fail", "detail": "无终端绑定记录！需要录入终端(sim_card_no)"})
    } else {
        let primary = terminals.iter().find(|t| t.3);
        let list = terminals.iter().map(|(tn, sim, pv, ip)| {
            serde_json::json!({"terminal_no": tn, "sim_card_no": sim, "protocol": pv, "is_primary": ip})
        }).collect::<Vec<_>>();
        let sim_ok = primary.is_some_and(|t| t.1.chars().all(|c| c.is_ascii_digit()));
        serde_json::json!({
            "step": "vehicle_terminals表",
            "status": if sim_ok { "ok" } else { "warn" },
            "count": terminals.len(),
            "terminals": list,
            "detail": if sim_ok {
                let sim_card = primary.map(|t| t.1.clone()).unwrap_or_default();
                format!("主终端sim_card_no='{}' 格式正确", sim_card)
            } else {
                "主终端sim_card_no为空或非数字！".to_string()
            }
        })
    });

    // Step 3: 查 get_phone_by_terminal_no() 结果
    let device_no = effective_vehicle_row
        .map(|r| r.3.as_deref().unwrap_or(""))
        .unwrap_or("");
    let phone_result = if device_no.is_empty() && !reverse_found_phone.is_empty() {
        // 反向查找已找到 phone，跳过get_phone_by_terminal_no的5级回退
        Some(reverse_found_phone.clone())
    } else if device_no.is_empty() && input_is_digits {
        // 直接用输入作为phone（无DB记录但在线设备）
        let stripped = crate::protocols::jt808::version::strip_leading_zeros(&input);
        let dcm = crate::device_connection::DeviceConnectionManager::global();
        if dcm.is_connected(&stripped) {
            Some(stripped.clone())
        } else {
            // 最后尝试：get_phone_by_terminal_no 用原始输入
            get_phone_by_terminal_no(pool, &input).await
        }
    } else {
        get_phone_by_terminal_no(pool, device_no).await
    };
    checks.push(match &phone_result {
        Some(phone) => serde_json::json!({
            "step": "phone查询(get_phone_by_terminal_no)",
            "status": "ok",
            "phone": phone,
            "detail": format!("成功解析终端号 phone='{}'", phone)
        }),
        None => serde_json::json!({
            "step": "phone查询(get_phone_by_terminal_no)",
            "status": "fail",
            "detail": format!("无法从terminal_no='{}' 解析出终端phone号！5级回退全部失败", device_no)
        })
    });

    // Step 4: 归一化（全链路归一化 v2.0：核心标识层统一去零）
    let normalized = phone_result
        .as_ref()
        .map(|p| crate::protocols::jt808::version::strip_leading_zeros(p));
    checks.push(match &normalized {
        Some(n) if !n.is_empty() => serde_json::json!({
            "step": "终端号归一化(strip_leading_zeros→去零)",
            "status": "ok",
            "normalized": n,
            "detail": format!("归一化后 phone='{}'", n)
        }),
        Some(_) => serde_json::json!({"step": "终端号归一化(strip_leading_zeros→去零)", "status": "fail", "detail": "归一化返回空字符串"}),
        None => serde_json::json!({"step": "终端号归一化(strip_leading_zeros→去零)", "status": "skip", "detail": "上一步失败，跳过"})
    });

    // Step 5: 设备连接状态
    let dcm = crate::device_connection::DeviceConnectionManager::global();
    let connected = dcm.connected_devices();
    let is_connected = normalized.as_ref().is_some_and(|n| dcm.is_connected(n));
    let ip_mapping: Vec<String> = {
        let norm_trimmed = normalized
            .as_ref()
            .map(|n| n.trim_start_matches('0').to_string());
        connected
            .iter()
            .filter(|d| {
                let d_trim = d.trim_start_matches('0');
                norm_trimmed.as_ref().is_some_and(|nt| {
                    d_trim == nt || d_trim.contains(nt.as_str()) || nt.contains(d_trim)
                })
            })
            .cloned()
            .collect()
    };

    // [DIAG增强] 生成DCM设备列表对比（显示每个已连接设备的归一化key和stream_id）
    let dcm_comparison: Vec<serde_json::Value> = connected
        .iter()
        .map(|d| {
            let d_norm = crate::protocols::jt808::version::strip_leading_zeros(d);
            let stream_id_match = normalized
                .as_ref()
                .map(|n| n == &d_norm || n == d)
                .unwrap_or(false);
            serde_json::json!({
                "dcm_key": d,
                "normalized": d_norm,
                "stream_id_would_be": format!("{}_ch1", d_norm),
                "matches_target": stream_id_match,
            })
        })
        .collect();

    // 检查是否有任何已连接设备与目标phone匹配（更宽松的模糊匹配）
    let fuzzy_match_devices: Vec<&String> = if !is_connected && !ip_mapping.is_empty() {
        ip_mapping.iter().collect()
    } else if !is_connected {
        // 尝试与所有已连接设备做模糊匹配
        if let Some(target) = normalized.as_ref() {
            connected
                .iter()
                .filter(|d| {
                    let d_stripped = crate::protocols::jt808::version::strip_leading_zeros(d);
                    let t_stripped = crate::protocols::jt808::version::strip_leading_zeros(target);
                    d_stripped.contains(&t_stripped) || t_stripped.contains(&d_stripped)
                })
                .collect()
        } else {
            vec![]
        }
    } else {
        vec![]
    };

    let conn_detail = if is_connected {
        "设备已连接 ✅ — DCM可以正常下发0x9101指令".to_string()
    } else if !fuzzy_match_devices.is_empty() {
        format!(
            "目标phone='{}' 未直接匹配，但模糊匹配到 {} 个设备: {:?}。如果指令下发失败，请用匹配到的DCM key",
            normalized.as_deref().unwrap_or("N/A"),
            fuzzy_match_devices.len(),
            fuzzy_match_devices
        )
    } else {
        format!(
            "设备未连接！目标phone='{}' 不在DCM中。当前 {} 个已连接设备: {:?}",
            normalized.as_deref().unwrap_or("N/A"),
            connected.len(),
            connected
        )
    };

    checks.push(serde_json::json!({
        "step": "设备连接状态",
        "status": if is_connected { "ok" } else if !fuzzy_match_devices.is_empty() { "warn" } else { "fail" },
        "is_connected": is_connected,
        "connected_devices_count": connected.len(),
        "all_connected_devices": connected,
        "dcm_comparison": dcm_comparison,
        "fuzzy_matches": fuzzy_match_devices.iter().map(|d| d.to_string()).collect::<Vec<_>>(),
        "detail": conn_detail,
        "action": if !is_connected && !connected.is_empty() {
            Some(format!(
                "故障排查：DB phone='{}' 不在DCM已连接列表 {:?} 中。可能原因：1) 车辆注册的设备号(SIM卡号)与实际终端SIM卡号不一致；2) DCM中的key被去零后与DB格式不同。请用 /api/video/connected-devices 查看实际在线设备列表",
                normalized.as_deref().unwrap_or("N/A"),
                connected
            ))
        } else {
            None
        }
    }));

    // Step 6: video_streams 表
    let stream_id = normalized.as_ref().map(|n| format!("{}_ch1", n));
    let stream_rows: Vec<(String, String, Option<String>)> = if let Some(ref norm) = normalized {
        sqlx::query_as(
            "SELECT device_id, status, stream_url FROM video_streams WHERE device_id = $1",
        )
        .bind(norm)
        .fetch_all(pool)
        .await
        .unwrap_or_default()
    } else {
        vec![]
    };
    checks.push(serde_json::json!({
        "step": "video_streams表",
        "status": if stream_rows.is_empty() { "warn" } else { "ok" },
        "stream_id": stream_id.as_deref().unwrap_or("N/A"),
        "records": stream_rows.iter().map(|(did, s, u)| {
            serde_json::json!({"terminal_no": did, "status": s, "url": u})
        }).collect::<Vec<_>>(),
        "detail": if stream_rows.is_empty() { "无stream记录（需先调用play端点创建）" } else { "已有stream记录" }
    }));

    // 总结
    let has_fail = checks.iter().any(|c| c["status"] == "fail");
    report["summary"] = match (has_fail, is_connected) {
        (true, _) => serde_json::json!("链路断裂：请根据上面标记'fail'的步骤逐一修复"),
        (false, false) => serde_json::json!("终端号映射正确，但设备未连接TCP 8988，请检查终端是否在线"),
        (false, true) => serde_json::json!("链路正常！如仍无影像，检查：1) 终端是否支持JT1078？ 2) UDP 8988 视频帧是否到达？ 3) 视频编码格式是否兼容？"),
    };

    HttpResponse::Ok().json(report)
}

// ============================================================
// 轮询等待终端推流 — 从 play_stream 提取的可测试函数
// ============================================================

/// 轮询等待终端推流，返回实际活跃的 stream_id
///
/// 自适应轮询策略：前 5 秒快速轮询(200ms)，后续慢速轮询(1s)
/// 超时后回退到 requested_stream_id
///
/// # 参数
/// - `phone`: 终端手机号（strip_leading_zeros 后的值）
/// - `channel`: 请求的逻辑通道号
/// - `requested_stream_id`: 请求的 stream_id（超时回退用）
/// - `timeout`: 最大等待时间
///
/// # 返回
/// 找到则返回实际活跃的 stream_id，超时则返回 requested_stream_id
async fn wait_for_active_stream(
    phone: &str,
    channel: u8,
    requested_stream_id: &str,
    timeout: std::time::Duration,
) -> String {
    info!("[VIDEO-PLAY] 0x9101 sent, waiting for terminal to push stream...");
    let wait_start = std::time::Instant::now();
    let mut found_stream = None;

    // 自适应轮询：前5秒快速轮询(200ms)，后续慢速轮询(1s)
    // 慢终端初始化摄像头+编码器可能需要 5-10 秒，15 秒超时覆盖大多数场景
    while wait_start.elapsed() < timeout {
        let poll_interval = if wait_start.elapsed() < std::time::Duration::from_secs(5) {
            std::time::Duration::from_millis(200)
        } else {
            std::time::Duration::from_secs(1)
        };
        tokio::time::sleep(poll_interval).await;

        let hub = crate::video::media_hub::MediaHub::global();
        let active_streams = hub.list_active_streams().await;

        // [修复] 只接受精确匹配 channel 的流，禁止重定向到其他通道
        // 旧行为"退而求其次：任意通道"会导致：用户请求CH1 → 被重定向到CH19（已活跃但非用户选择）
        let target_suffix = format!("_ch{}", channel);
        let exact_match = active_streams
            .iter()
            .find(|s| s.starts_with(&format!("{}_", phone)) && s.ends_with(&target_suffix))
            .cloned();

        if let Some(s) = exact_match {
            info!(
                "[VIDEO-PLAY] Found exact match stream: {} after {}ms",
                s,
                wait_start.elapsed().as_millis()
            );
            // ★ [沪A88888修复] 找到流后再等 2.5s，让关键帧(SPS/PPS)到达并完成
            //   detect_codec_from_bitstream 编码确认。避免 play_stream 在编码纠正前
            //   返回错误的 video_codec（如把 H.264 误判为 H.265）。
            tokio::time::sleep(std::time::Duration::from_millis(2500)).await;
            info!(
                "[VIDEO-PLAY] Codec confirmation window elapsed (+2500ms), stream={} ready",
                s
            );
            found_stream = Some(s);
            break;
        }
    }

    match found_stream {
        Some(s) => {
            info!(
                "[VIDEO-PLAY] Using actual pushed stream: {} (requested was {})",
                s, requested_stream_id
            );
            s
        }
        None => {
            warn!(
                "[VIDEO-PLAY] No active stream found after {}s, using requested stream_id: {}",
                timeout.as_secs(),
                requested_stream_id
            );
            requested_stream_id.to_string()
        }
    }
}

// ============================================================
// 单元测试
// ============================================================

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    /// 生成唯一测试 ID，避免并行测试流 ID 冲突
    static TEST_ID_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn unique_test_phone() -> String {
        let id = TEST_ID_COUNTER.fetch_add(1, Ordering::SeqCst);
        format!("999_test_{}", id)
    }

    /// 测试正常推流场景：终端在短延迟后推流，轮询应发现实际 stream_id
    #[tokio::test]
    async fn test_wait_for_active_stream_normal_push() {
        let phone = unique_test_phone();
        let channel = 1u8;
        let requested = format!("{}_ch{}", phone, channel);
        let actual_stream = format!("{}_ch{}", phone, channel);

        // 模拟终端 500ms 后推流
        let push_phone = phone.clone();
        let push_stream = actual_stream.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            let hub = crate::video::media_hub::MediaHub::global();
            let _ = hub.create_stream(push_stream).await;
            tracing::info!("[TEST] Simulated stream push: {}", push_phone);
        });

        // 轮询等待，超时 3 秒
        let result = wait_for_active_stream(
            &phone,
            channel,
            &requested,
            std::time::Duration::from_secs(3),
        )
        .await;

        // 清理
        let hub = crate::video::media_hub::MediaHub::global();
        let _ = hub.remove_stream(&actual_stream).await;

        assert_eq!(
            result, actual_stream,
            "应返回实际推流的 stream_id，而非回退值"
        );
    }

    /// 测试超时未推流场景：终端未推流，轮询超时后应回退到 requested_stream_id
    #[tokio::test]
    async fn test_wait_for_active_stream_timeout() {
        let phone = unique_test_phone();
        let channel = 1u8;
        let requested = format!("{}_ch{}", phone, channel);

        // 不模拟任何推流，直接等待超时
        let result = wait_for_active_stream(
            &phone,
            channel,
            &requested,
            std::time::Duration::from_secs(2),
        )
        .await;

        assert_eq!(
            result, requested,
            "超时后应回退到 requested_stream_id"
        );
    }

    /// 测试精确通道匹配：终端推送到请求的通道，应返回精确匹配的 stream_id
    #[tokio::test]
    async fn test_wait_for_active_stream_exact_channel_match() {
        let phone = unique_test_phone();
        let channel = 3u8;
        let requested = format!("{}_ch{}", phone, channel);
        let actual_stream = format!("{}_ch{}", phone, channel);

        // 立即推流（不等延迟）
        let hub = crate::video::media_hub::MediaHub::global();
        let _ = hub.create_stream(actual_stream.clone()).await;

        let result = wait_for_active_stream(
            &phone,
            channel,
            &requested,
            std::time::Duration::from_secs(2),
        )
        .await;

        // 清理
        let _ = hub.remove_stream(&actual_stream).await;

        assert_eq!(
            result, actual_stream,
            "应返回精确匹配通道的 stream_id"
        );
    }

    /// 测试任意通道回退：终端推送到不同通道，应回退到任意匹配的 stream_id
    #[tokio::test]
    async fn test_wait_for_active_stream_any_channel_fallback() {
        let phone = unique_test_phone();
        let requested_channel = 1u8;
        let actual_channel = 2u8; // 终端推到了 ch2，而非请求的 ch1
        let requested = format!("{}_ch{}", phone, requested_channel);
        let actual_stream = format!("{}_ch{}", phone, actual_channel);

        // 模拟终端 300ms 后推流到 ch2
        let push_stream = actual_stream.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            let hub = crate::video::media_hub::MediaHub::global();
            let _ = hub.create_stream(push_stream).await;
        });

        let result = wait_for_active_stream(
            &phone,
            requested_channel,
            &requested,
            std::time::Duration::from_secs(3),
        )
        .await;

        // 清理
        let hub = crate::video::media_hub::MediaHub::global();
        let _ = hub.remove_stream(&actual_stream).await;

        assert_eq!(
            result, actual_stream,
            "无精确匹配时应回退到任意通道的活跃流"
        );
    }
}
