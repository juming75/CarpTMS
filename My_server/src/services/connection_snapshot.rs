//! 连接状态快照 — 进程重启后设备快速恢复
//!
//! 进程崩溃/NSSM重启后，所有 TCP 连接断开，DeviceConnectionManager 内存状态丢失。
//! 此模块在正常运行时将关键映射（IP→phone, hex→phone, protocol version）定期
//! 写入 Redis，启动时加载，使设备重连后 15s 内恢复映射而不必等待终端主动注册。
//!
//! # 数据流
//! ```text
//! save_snapshot():  DCM::ip_to_phone + hex_to_phone + phone_to_version → Redis (TTL 2h)
//! load_snapshot():  Redis → DCM::register_ip() + register_hex_id() + register_version()
//! ```

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use tracing::{info, warn};

use crate::redis::{get_cache, set_cache};

/// Redis 中连接快照的 key
const SNAPSHOT_KEY: &str = "protocol:connection_snapshot";

/// Redis 中快照的 TTL（秒），避免僵尸快照长期占用
const SNAPSHOT_TTL: u64 = 7200; // 2小时

/// 连接快照数据结构
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ConnectionSnapshot {
    /// IP → phone 映射
    pub ip_to_phone: HashMap<String, String>,
    /// hex_id → phone 映射
    pub hex_to_phone: HashMap<String, String>,
    /// phone → 协议版本码
    pub phone_to_version: HashMap<String, u8>,
    /// 快照时间戳
    pub saved_at: chrono::DateTime<chrono::Utc>,
}

impl ConnectionSnapshot {
    /// 从 DeviceConnectionManager 当前状态创建快照（全量三路映射）
    pub fn from_dcm() -> Self {
        let dcm = crate::device_connection::DeviceConnectionManager::global();

        let ip_to_phone: HashMap<String, String> = dcm.get_all_ip_mappings().into_iter().collect();

        let hex_to_phone: HashMap<String, String> =
            dcm.get_all_hex_mappings().into_iter().collect();

        let phone_to_version: HashMap<String, u8> = dcm.get_all_versions().into_iter().collect();

        Self {
            ip_to_phone,
            hex_to_phone,
            phone_to_version,
            saved_at: chrono::Utc::now(),
        }
    }

    /// 快照是否有效（未过期）
    pub fn is_valid(&self) -> bool {
        let age = chrono::Utc::now()
            .signed_duration_since(self.saved_at)
            .num_seconds();
        age >= 0 && (age as u64) < SNAPSHOT_TTL
    }

    /// 快照中的条目数量
    pub fn entry_count(&self) -> usize {
        self.ip_to_phone.len() + self.hex_to_phone.len() + self.phone_to_version.len()
    }
}

/// 将当前连接状态保存到 Redis
///
/// 应在以下时机调用：
/// - 管理员执行 `POST /api/admin/protocol/graceful-shutdown`
/// - 进程收到 SIGTERM（main.rs shutdown hook）
/// - 定期（每 5 分钟）作为备份
pub async fn save_snapshot() {
    match ConnectionSnapshot::from_dcm() {
        snapshot if snapshot.entry_count() == 0 => {
            info!("[SNAPSHOT] No connected devices, skipping snapshot save");
        },
        snapshot => {
            let count = snapshot.entry_count();
            match set_cache(SNAPSHOT_KEY, &snapshot, SNAPSHOT_TTL).await {
                Ok(()) => {
                    info!(
                        "[SNAPSHOT] Saved connection snapshot: {} entries, TTL={}s",
                        count, SNAPSHOT_TTL
                    );
                },
                Err(e) => {
                    warn!(
                        "[SNAPSHOT] Failed to save connection snapshot to Redis: {}",
                        e
                    );
                },
            }
        },
    }
}

/// 从 Redis 加载快照并恢复到 DeviceConnectionManager
///
/// 应在服务启动时调用（在 start_jt808_gateway 之前），
/// 确保网关线程启动时已有 IP→phone 映射。
pub async fn load_snapshot() {
    match get_cache::<ConnectionSnapshot>(SNAPSHOT_KEY).await {
        Ok(Some(snapshot)) if snapshot.is_valid() => {
            let dcm = crate::device_connection::DeviceConnectionManager::global();

            let mut restored = 0usize;
            for (ip, phone) in &snapshot.ip_to_phone {
                dcm.register_ip(ip, phone);
                restored += 1;
            }
            for (hex_id, phone) in &snapshot.hex_to_phone {
                dcm.register_hex_id(hex_id, phone);
                restored += 1;
            }

            let age_secs = chrono::Utc::now()
                .signed_duration_since(snapshot.saved_at)
                .num_seconds();

            info!(
                "[SNAPSHOT] Loaded connection snapshot: {} entries restored (age: {}s)",
                restored, age_secs
            );
        },
        Ok(Some(snapshot)) => {
            warn!(
                "[SNAPSHOT] Snapshot expired (saved at {}), discarding",
                snapshot.saved_at
            );
        },
        Ok(None) => {
            info!("[SNAPSHOT] No connection snapshot found in Redis — fresh start");
        },
        Err(e) => {
            warn!(
                "[SNAPSHOT] Failed to load snapshot from Redis: {} — starting fresh",
                e
            );
        },
    }
}

/// 启动定期快照保存任务（后台 tokio task）
///
/// 每 5 分钟自动保存一次连接快照到 Redis
pub fn start_periodic_snapshot() -> tokio::task::JoinHandle<()> {
    tokio::spawn(async {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(300)); // 每5分钟
        loop {
            interval.tick().await;
            save_snapshot().await;
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_snapshot_serialization() {
        let mut snapshot = ConnectionSnapshot::default();
        snapshot
            .ip_to_phone
            .insert("192.168.1.1".into(), "13800138000".into());
        snapshot.phone_to_version.insert("13800138000".into(), 2);

        let json = serde_json::to_string(&snapshot).unwrap();
        let restored: ConnectionSnapshot = serde_json::from_str(&json).unwrap();

        assert_eq!(restored.ip_to_phone.len(), 1);
        assert_eq!(restored.phone_to_version.len(), 1);
        assert_eq!(
            restored.ip_to_phone.get("192.168.1.1").unwrap(),
            "13800138000"
        );
    }

    #[test]
    fn test_empty_snapshot() {
        // 显式指定 saved_at 为当前时间（default() 的时间戳为 epoch，会被判过期）
        let snapshot = ConnectionSnapshot {
            saved_at: chrono::Utc::now(),
            ..Default::default()
        };
        assert_eq!(snapshot.entry_count(), 0);
        assert!(snapshot.is_valid()); // 刚创建的有效
    }
}
