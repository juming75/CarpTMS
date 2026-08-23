//! 流状态持久化 — SLA #8 可靠性提升
//!
//! 进程重启后恢复 JT1078 视频流的关键上下文，避免重连风暴：
//! - 关闭前将活跃流序列化到 Redis（key: `carptms:stream_snapshot`）
//! - 启动时加载快照，由视频模块重新拉起流
//! - 恢复成功后清理快照
//!
//! ## 数据流
//! ```text
//! save_snapshot():  [(terminal_no, channel_id, codec_type), ...] → Redis (TTL 24h)
//! load_snapshot():  Redis → Vec<StreamStateSnapshot>
//! clear_snapshot(): DEL carptms:stream_snapshot
//! ```

use ::redis::Client as RedisClient;
use ::redis::AsyncCommands;
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

/// Redis 中流状态快照的 key
const SNAPSHOT_KEY: &str = "carptms:stream_snapshot";
/// 快照 TTL（秒）— 避免僵尸快照长期占用
const SNAPSHOT_TTL: u64 = 86_400; // 24 小时

/// 单路视频流的状态快照
///
/// 用于进程重启后恢复 JT1078 流上下文。
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct StreamStateSnapshot {
    /// 终端手机号（JT808 终端标识）
    pub terminal_no: String,
    /// 逻辑通道号（JT1078 通道 ID）
    pub channel_id: String,
    /// 编码类型（H.264 / H.265 / G.711 等）
    pub codec_type: String,
    /// 最后已知的 PTS（时间戳，用于断点续传）
    pub last_pts: u64,
    /// 当前订阅者数量（回放/转发消费者）
    pub subscriber_count: u32,
}

/// 将活跃流列表序列化保存到 Redis
///
/// # 参数
/// - `redis`: Redis 客户端
/// - `streams`: 活跃流元组列表 `(terminal_no, channel_id, codec_type)`
///
/// # 说明
/// `last_pts` 与 `subscriber_count` 暂以默认值 0 持久化；
/// 后续接入视频模块的流管理器后可补充实时值。
pub async fn save_snapshot(
    redis: &RedisClient,
    streams: &[(String, String, String)],
) -> Result<(), ::redis::RedisError> {
    let snapshots: Vec<StreamStateSnapshot> = streams
        .iter()
        .map(|(terminal_no, channel_id, codec_type)| StreamStateSnapshot {
            terminal_no: terminal_no.clone(),
            channel_id: channel_id.clone(),
            codec_type: codec_type.clone(),
            last_pts: 0,
            subscriber_count: 0,
        })
        .collect();

    let count = snapshots.len();

    let json = serde_json::to_string(&snapshots).map_err(|e| {
        ::redis::RedisError::from((
            ::redis::ErrorKind::TypeError,
            "JSON serialize error",
            e.to_string(),
        ))
    })?;

    let mut conn = redis.get_multiplexed_tokio_connection().await?;
    let _: () = conn.set_ex(SNAPSHOT_KEY, json, SNAPSHOT_TTL).await?;

    info!(
        "[STATE_PERSIST] Saved stream snapshot: {} streams, TTL={}s",
        count, SNAPSHOT_TTL
    );
    Ok(())
}

/// 从 Redis 加载流状态快照
///
/// 启动时调用，返回空 Vec 表示无可用快照（全新启动）。
pub async fn load_snapshot(redis: &RedisClient) -> Vec<StreamStateSnapshot> {
    let conn = match redis.get_multiplexed_tokio_connection().await {
        Ok(c) => c,
        Err(e) => {
            warn!(
                "[STATE_PERSIST] Failed to get Redis connection for load: {}",
                e
            );
            return Vec::new();
        }
    };
    let mut conn = conn;

    match conn.get::<&str, Option<String>>(SNAPSHOT_KEY).await {
        Ok(Some(json)) => match serde_json::from_str::<Vec<StreamStateSnapshot>>(&json) {
            Ok(snapshots) => {
                info!(
                    "[STATE_PERSIST] Loaded stream snapshot: {} streams",
                    snapshots.len()
                );
                snapshots
            },
            Err(e) => {
                warn!(
                    "[STATE_PERSIST] Failed to parse snapshot JSON: {}",
                    e
                );
                Vec::new()
            },
        },
        Ok(None) => {
            info!("[STATE_PERSIST] No stream snapshot found in Redis — fresh start");
            Vec::new()
        },
        Err(e) => {
            warn!(
                "[STATE_PERSIST] Failed to load snapshot from Redis: {}",
                e
            );
            Vec::new()
        },
    }
}

/// 清理 Redis 中的流状态快照
///
/// 在快照成功恢复（或确认过期）后调用。
pub async fn clear_snapshot(redis: &RedisClient) {
    let conn = match redis.get_multiplexed_tokio_connection().await {
        Ok(c) => c,
        Err(e) => {
            warn!(
                "[STATE_PERSIST] Failed to get Redis connection for clear: {}",
                e
            );
            return;
        }
    };
    let mut conn = conn;

    match conn.del::<&str, ()>(SNAPSHOT_KEY).await {
        Ok(()) => info!("[STATE_PERSIST] Cleared stream snapshot"),
        Err(e) => warn!("[STATE_PERSIST] Failed to clear snapshot: {}", e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_snapshot_serialization() {
        let snapshot = StreamStateSnapshot {
            terminal_no: "13800138000".into(),
            channel_id: "1".into(),
            codec_type: "H.264".into(),
            last_pts: 12345,
            subscriber_count: 2,
        };

        let json = serde_json::to_string(&snapshot).unwrap();
        let restored: StreamStateSnapshot = serde_json::from_str(&json).unwrap();

        assert_eq!(restored.terminal_no, "13800138000");
        assert_eq!(restored.channel_id, "1");
        assert_eq!(restored.codec_type, "H.264");
        assert_eq!(restored.last_pts, 12345);
        assert_eq!(restored.subscriber_count, 2);
    }

    #[test]
    fn test_snapshot_vec_serialization() {
        let snapshots = vec![
            StreamStateSnapshot {
                terminal_no: "13800138000".into(),
                channel_id: "1".into(),
                codec_type: "H.264".into(),
                last_pts: 0,
                subscriber_count: 0,
            },
            StreamStateSnapshot {
                terminal_no: "13900139000".into(),
                channel_id: "2".into(),
                codec_type: "H.265".into(),
                last_pts: 0,
                subscriber_count: 0,
            },
        ];

        let json = serde_json::to_string(&snapshots).unwrap();
        let restored: Vec<StreamStateSnapshot> = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.len(), 2);
        assert_eq!(restored[1].codec_type, "H.265");
    }

    #[test]
    fn test_empty_snapshot_vec() {
        let snapshots: Vec<StreamStateSnapshot> = Vec::new();
        let json = serde_json::to_string(&snapshots).unwrap();
        let restored: Vec<StreamStateSnapshot> = serde_json::from_str(&json).unwrap();
        assert!(restored.is_empty());
    }
}
