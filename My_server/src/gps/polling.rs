//! GPS 轮询保活服务
//!
//! 当终端 15 分钟内没有通过 0x0200 上报 GPS 数据时，
//! 平台自动通过已有 JT808 TCP 连接下发 0x8201 位置查询指令。
//! 只对 DCM 中在线的设备下发，每 15 分钟轮询一次。

use crate::device_connection::DeviceConnectionManager;
use crate::protocols::jt808::{encode_jt808_frame, Jt808CommandBuilder};
use sqlx::PgPool;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::Arc;
use tracing::{error, info, warn};

/// 全局流水号计数器（独立于其他模块）
static POLL_FLOW_NO: AtomicU16 = AtomicU16::new(1);

fn next_poll_flow_no() -> u16 {
    POLL_FLOW_NO.fetch_add(1, Ordering::Relaxed)
}

/// GPS 数据超时阈值（秒）—— 超过此时间无 0x0200 上报则发起轮询
const GPS_TIMEOUT_SECS: i64 = 900; // 15 分钟

/// 轮询检查间隔（秒）
const POLL_INTERVAL_SECS: u64 = 900; // 15 分钟

/// 启动 GPS 轮询保活后台任务
pub fn start_gps_polling(pool: Arc<PgPool>) {
    info!(
        "[GPS-POLL] Starting GPS polling keeper (timeout={}s, interval={}s)",
        GPS_TIMEOUT_SECS, POLL_INTERVAL_SECS
    );

    tokio::spawn(async move {
        let mut ticker =
            tokio::time::interval(tokio::time::Duration::from_secs(POLL_INTERVAL_SECS));
        // 首次立即执行一次
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

        loop {
            ticker.tick().await;
            if let Err(e) = poll_stale_devices(&pool).await {
                error!("[GPS-POLL] Poll cycle failed: {}", e);
            }
        }
    });
}

/// 查询超时设备并发起 0x8201 轮询
async fn poll_stale_devices(pool: &PgPool) -> Result<(), String> {
    let dcm = DeviceConnectionManager::global();
    let online_devices = dcm.connected_devices();

    if online_devices.is_empty() {
        info!("[GPS-POLL] No devices online, skipping poll");
        return Ok(());
    }

    // 查询所有在线设备的最后 GPS 上报时间
    // vehicle_locations 表按 vehicle_id 索引，需要通过 terminal_no → vehicle_id 映射
    // [P1修复] 明确转换为UTC时区，解决TIMESTAMP vs TIMESTAMPTZ类型不匹配问题
    let stale_rows = sqlx::query_as::<_, (String, chrono::NaiveDateTime)>(
        r#"SELECT vt.terminal_no, vl.created_at AT TIME ZONE 'UTC' as created_at_utc
           FROM vehicle_terminals vt
           JOIN vehicle_locations vl ON vt.vehicle_id = vl.vehicle_id
           WHERE vt.terminal_no = ANY($1)
           ORDER BY vt.terminal_no, vl.created_at DESC"#,
    )
    .bind(&online_devices)
    .fetch_all(pool)
    .await
    .map_err(|e| format!("DB query failed: {}", e))?;

    // 构建 terminal_no → last_gps_time 映射（取最新时间）
    let mut last_gps: std::collections::HashMap<String, chrono::NaiveDateTime> =
        std::collections::HashMap::new();
    for (phone, time) in &stale_rows {
        if last_gps.get(phone).map_or(true, |t| time > t) {
            last_gps.insert(phone.clone(), *time);
        }
    }

    let now = chrono::Utc::now();
    let mut polled = 0u32;
    let mut skipped = 0u32;

    for phone in &online_devices {
        let is_stale = match last_gps.get(phone) {
            Some(last_time) => {
                // 转为 UTC 比较
                let elapsed = now.naive_utc() - *last_time;
                elapsed.num_seconds() > GPS_TIMEOUT_SECS
            },
            None => {
                // 数据库中完全没有该设备的 GPS 记录 —— 也需要轮询
                true
            },
        };

        if is_stale {
            let flow_no = next_poll_flow_no();
            let version = dcm.resolve_device_version(phone, None);
            let body = Jt808CommandBuilder::build_query_location(flow_no);

            match encode_jt808_frame(phone, flow_no, 0x8201, &body, version) {
                Ok(frame) => {
                    let frame_data = frame.clone();
                    match dcm.send_to(phone, frame) {
                        Ok(()) => {
                            let retry_engine =
                                crate::infrastructure::command_retry::CommandRetryEngine::global();
                            retry_engine
                                .register_pending(phone, 0x8201, flow_no, frame_data)
                                .await;
                            let elapsed_info = last_gps
                                .get(phone)
                                .map(|t| format!("last_gps={}", t))
                                .unwrap_or_else(|| "no_gps_record".to_string());
                            info!(
                                "[GPS-POLL] 0x8201 sent to {} ({}) — stale device",
                                phone, elapsed_info
                            );
                            polled += 1;
                        },
                        Err(e) => {
                            warn!("[GPS-POLL] 0x8201 send failed for {}: {}", phone, e);
                        },
                    }
                },
                Err(e) => {
                    warn!("[GPS-POLL] 0x8201 encode failed for {}: {:?}", phone, e);
                },
            }
        } else {
            skipped += 1;
        }
    }

    info!(
        "[GPS-POLL] Cycle complete: online={} polled={} skipped={}",
        online_devices.len(),
        polled,
        skipped
    );
    Ok(())
}
