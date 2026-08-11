//! 登录暴力破解防护模块
//!
//! 基于 Redis 实现登录失败次数限制和账户临时锁定机制。
//! 符合三级等保 S4-2 身份鉴别要求（失败锁定策略）。
//!
//! ## 功能特性
//! - 登录失败次数计数（可配置阈值）
//! - 账户临时锁定（可配置锁定时间）
//! - IP 级别速率限制（防止分布式暴力破解）
//! - 锁定状态查询和剩余时间返回
//!
//! ## 配置项（环境变量）
//! - `LOGIN_MAX_ATTEMPTS`: 最大允许失败次数（默认 5）
//! - `LOGIN_LOCKOUT_DURATION`: 锁定时长秒数（默认 1800 = 30分钟）
//! - `LOGIN_IP_RATE_LIMIT`: 单 IP 每分钟最大尝试次数（默认 10）

use redis::aio::MultiplexedConnection;
use std::sync::Arc;
use tracing::{info, warn};

/// 登录暴力破解防护器
pub struct LoginBruteForceGuard {
    /// Redis 多路复用连接（Arc 共享，每次操作时 clone 出可变副本）
    redis: Arc<MultiplexedConnection>,
    /// 最大失败次数
    max_attempts: u32,
    /// 锁定时长（秒）
    lockout_duration_secs: i64,
}

impl LoginBruteForceGuard {
    /// 从 Arc<Redis> 创建（用于 Actix Data 注入场景）
    pub fn from_arc(redis: Arc<MultiplexedConnection>) -> Self {
        let max_attempts = std::env::var("LOGIN_MAX_ATTEMPTS")
            .ok()
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(5);

        let lockout_duration = std::env::var("LOGIN_LOCKOUT_DURATION")
            .ok()
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(1800); // 默认30分钟

        Self {
            redis,
            max_attempts,
            lockout_duration_secs: lockout_duration,
        }
    }

    /// 构建用户级别的 Redis key
    fn user_key(username: &str) -> String {
        format!("security:login_attempts:user:{}", username)
    }

    /// 构建 IP 级别的 Redis key
    fn ip_key(ip: &str) -> String {
        format!("security:login_attempts:ip:{}", ip)
    }

    /// 检查用户是否被锁定
    pub async fn check_user_lockout(&self, username: &str) -> Result<(), crate::errors::AppError> {
        let key = Self::user_key(username);
        let mut conn = self.redis.as_ref().clone();
        let attempts: i64 = redis::cmd("GET")
            .arg(&key)
            .query_async(&mut conn)
            .await
            .unwrap_or(0);

        if attempts >= self.max_attempts as i64 {
            // 查询剩余锁定时间
            let ttl: i64 = redis::cmd("TTL")
                .arg(&key)
                .query_async(&mut conn)
                .await
                .unwrap_or(0);
            let remaining_minutes = (ttl + 59) / 60; // 向上取整到分钟

            warn!(
                "Login blocked for user='{}': {} attempts (max={}), locked for {}s",
                username, attempts, self.max_attempts, ttl
            );

            return Err(crate::errors::AppError::account_locked(&format!(
                "账户已临时锁定，请 {} 分钟后重试",
                remaining_minutes.max(1)
            )));
        }

        Ok(())
    }

    /// 检查 IP 级别速率限制
    pub async fn check_ip_rate_limit(&self, ip: &str) -> Result<(), crate::errors::AppError> {
        let ip_rate_limit: u32 = std::env::var("LOGIN_IP_RATE_LIMIT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(10); // 默认每分钟10次

        let key = format!("{}:minute", Self::ip_key(ip));
        let mut conn = self.redis.as_ref().clone();
        let count: i64 = redis::cmd("GET")
            .arg(&key)
            .query_async(&mut conn)
            .await
            .unwrap_or(0);

        if count >= ip_rate_limit as i64 {
            warn!(
                "IP rate limit exceeded: ip={}, count={}/min (limit={})",
                ip, count, ip_rate_limit
            );
            return Err(crate::errors::AppError::too_many_requests(
                "操作过于频繁，请稍后重试",
            ));
        }

        Ok(())
    }

    /// 记录一次登录失败
    pub async fn record_failure(&self, username: &str, ip: &str) {
        let user_key = Self::user_key(username);

        // 用户级别：递增失败计数（delta=1）
        let mut conn = self.redis.as_ref().clone();
        let attempts: i64 = redis::cmd("INCR")
            .arg(&user_key)
            .query_async(&mut conn)
            .await
            .unwrap_or(1);

        // 第一次失败时设置过期时间（后续 INCR 不会重置 TTL）
        if attempts == 1 {
            let _: () = redis::cmd("EXPIRE")
                .arg(&user_key)
                .arg(self.lockout_duration_secs)
                .query_async(&mut conn)
                .await
                .unwrap_or(());
        }

        // IP 级别：记录当前分钟的失败次数
        let ip_minute_key = format!(
            "{}:{}",
            Self::ip_key(ip),
            chrono::Utc::now().format("%Y%m%d%H%M")
        );
        let mut conn2 = self.redis.as_ref().clone();
        let _: () = redis::cmd("INCR")
            .arg(&ip_minute_key)
            .query_async(&mut conn2)
            .await
            .unwrap_or(());
        let _: () = redis::cmd("EXPIRE")
            .arg(&ip_minute_key)
            .arg(120i64)
            .query_async(&mut conn2)
            .await
            .unwrap_or(()); // 保留2分钟

        warn!(
            "Login failure recorded: user='{}', ip={}, user_attempts={}/{}",
            username, ip, attempts, self.max_attempts
        );
    }

    /// 清除用户的登录失败计数（登录成功时调用）
    pub async fn clear_failures(&self, username: &str) {
        let key = Self::user_key(username);
        let mut conn = self.redis.as_ref().clone();
        let deleted: i64 = redis::cmd("DEL")
            .arg(&key)
            .query_async(&mut conn)
            .await
            .unwrap_or(0);

        if deleted > 0 {
            info!(
                "Login failures cleared for user='{}' (successful login)",
                username
            );
        }
    }

    /// 查询用户当前的失败次数和锁定状态
    pub async fn get_status(&self, username: &str) -> BruteForceStatus {
        let key = Self::user_key(username);
        let mut conn = self.redis.as_ref().clone();
        let attempts: i64 = redis::cmd("GET")
            .arg(&key)
            .query_async(&mut conn)
            .await
            .unwrap_or(0);
        let ttl: i64 = redis::cmd("TTL")
            .arg(&key)
            .query_async(&mut conn)
            .await
            .unwrap_or(0);

        let is_locked = attempts >= self.max_attempts as i64 && ttl > 0;

        BruteForceStatus {
            attempts,
            max_attempts: self.max_attempts,
            is_locked,
            remaining_seconds: if is_locked { Some(ttl) } else { None },
        }
    }
}

/// 暴力破解防护状态
#[derive(Debug, Clone, serde::Serialize)]
pub struct BruteForceStatus {
    /// 当前累计失败次数
    pub attempts: i64,
    /// 最大允许失败次数
    pub max_attempts: u32,
    /// 当前是否处于锁定状态
    pub is_locked: bool,
    /// 剩余锁定时间（秒），未锁定时为 None
    pub remaining_seconds: Option<i64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_user_key_format() {
        assert_eq!(
            LoginBruteForceGuard::user_key("admin"),
            "security:login_attempts:user:admin"
        );
    }

    #[test]
    fn test_ip_key_format() {
        assert_eq!(
            LoginBruteForceGuard::ip_key("192.168.1.1"),
            "security:login_attempts:ip:192.168.1.1"
        );
    }

    #[test]
    fn test_brute_force_status_serialization() {
        let status = BruteForceStatus {
            attempts: 5,
            max_attempts: 5,
            is_locked: true,
            remaining_seconds: Some(1800),
        };
        let json = serde_json::to_string(&status).unwrap();
        assert!(json.contains("\"is_locked\":true"));
        assert!(json.contains("\"attempts\":5"));
    }
}
