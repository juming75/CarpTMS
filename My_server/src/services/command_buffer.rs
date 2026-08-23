//! 离线终端指令缓冲 — SLA #8 可靠性提升
//!
//! 终端离线期间，平台下发的 JT808 指令（0x8300 文本下发、0x8100 注册应答、
//! 0x8103 参数设置、0x8105 终端控制等）将丢失。本模块将这些指令暂存到 Redis，
//! 终端重连后由 `flush_buffer` 一次性回放，避免指令丢失。
//!
//! ## 约束
//! - 每个终端最多缓冲 100 条指令（超出后丢弃最旧）
//! - 缓冲 TTL 24 小时，超时自动清理
//!
//! ## 数据流
//! ```text
//! buffer_command():  Vec<u8> → RPUSH carptms:cmd_buffer:{terminal_no} (+LTRIM +EXPIRE)
//! flush_buffer():    LRANGE 0 -1 → Vec<Vec<u8>>，随后 DEL
//! buffer_size():     LLEN
//! ```

use ::redis::AsyncCommands;
use tracing::{info, warn};

/// 每个终端最大缓冲指令条数
const MAX_BUFFER_SIZE: isize = 100;
/// 缓冲 TTL（秒）
const BUFFER_TTL: i64 = 86_400; // 24 小时

/// 离线终端指令缓冲器
///
/// 所有方法均为关联异步函数，直接使用全局 Redis 连接（`crate::redis`），
/// 无需实例化。终端重连时调用 `flush_buffer` 回放并清空缓冲。
pub struct CommandBuffer;

impl CommandBuffer {
    /// 构造 Redis key
    fn key(terminal_no: &str) -> String {
        format!("carptms:cmd_buffer:{}", terminal_no)
    }

    /// 缓冲一条 JT808 指令
    ///
    /// 将原始指令字节追加到终端对应的 Redis 列表，并裁剪保留最新
    /// `MAX_BUFFER_SIZE` 条，刷新 TTL。
    ///
    /// # 参数
    /// - `terminal_no`: 终端手机号
    /// - `command`: JT808 完整报文字节（含消息头/体/校验）
    pub async fn buffer_command(terminal_no: &str, command: Vec<u8>) {
        let key = Self::key(terminal_no);

        let Some(conn) = crate::redis::get_redis_connection().await else {
            warn!(
                "[CMD_BUFFER] Redis unavailable, cannot buffer command for {} ({} bytes lost)",
                terminal_no,
                command.len()
            );
            return;
        };
        let mut conn = conn.clone();

        // 追加到列表尾部（保持时序）
        let _: ::redis::RedisResult<()> = conn.rpush(&key, command.as_slice()).await;

        // 裁剪保留最新 MAX_BUFFER_SIZE 条（丢弃最旧）
        let _: ::redis::RedisResult<()> =
            conn.ltrim(&key, -MAX_BUFFER_SIZE, -1).await;

        // 刷新 TTL，避免僵尸缓冲长期占用
        let _: ::redis::RedisResult<()> = conn.expire(&key, BUFFER_TTL).await;
    }

    /// 回放并清空终端的指令缓冲
    ///
    /// 终端重连后调用，返回按入队顺序排列的缓冲指令列表，随后删除 Redis key。
    ///
    /// # 返回
    /// 缓冲的指令字节列表；Redis 不可用时返回空 Vec。
    pub async fn flush_buffer(terminal_no: &str) -> Vec<Vec<u8>> {
        let key = Self::key(terminal_no);

        let Some(conn) = crate::redis::get_redis_connection().await else {
            warn!(
                "[CMD_BUFFER] Redis unavailable, cannot flush buffer for {}",
                terminal_no
            );
            return Vec::new();
        };
        let mut conn = conn.clone();

        match conn.lrange::<&str, Vec<Vec<u8>>>(&key, 0, -1).await {
            Ok(commands) => {
                let count = commands.len();
                // 回放后清空缓冲
                let _: ::redis::RedisResult<()> = conn.del(&key).await;
                if count > 0 {
                    info!(
                        "[CMD_BUFFER] Flushed {} buffered commands for {}",
                        count, terminal_no
                    );
                }
                commands
            },
            Err(e) => {
                warn!(
                    "[CMD_BUFFER] Failed to flush buffer for {}: {}",
                    terminal_no, e
                );
                Vec::new()
            },
        }
    }

    /// 查询终端当前缓冲指令条数
    pub async fn buffer_size(terminal_no: &str) -> usize {
        let key = Self::key(terminal_no);

        let Some(conn) = crate::redis::get_redis_connection().await else {
            return 0;
        };
        let mut conn = conn.clone();

        conn.llen::<&str, usize>(&key).await.unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_key_format() {
        assert_eq!(
            CommandBuffer::key("13800138000"),
            "carptms:cmd_buffer:13800138000"
        );
    }

    #[test]
    fn test_key_format_special_chars() {
        // 含前导零的终端号
        assert_eq!(
            CommandBuffer::key("013800138000"),
            "carptms:cmd_buffer:013800138000"
        );
    }

    #[test]
    fn test_constants() {
        assert_eq!(MAX_BUFFER_SIZE, 100);
        assert_eq!(BUFFER_TTL, 86_400);
    }
}
