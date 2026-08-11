//! / JT808 设备会话管理 (v2.0 — tokio 原生, 移除 actix 依赖)
//! 管理车载终端的会话状态、认证、心跳等
//!
//! [PERF] 使用 DashMap 替代 Arc<RwLock<HashMap>>，减少锁争用，提升热路径并发性能。

use chrono::{DateTime, Utc};
use dashmap::DashMap;
use std::sync::Arc;
use std::time::Duration;
use tracing::{debug, info, warn};

/// JT808 设备会话
#[derive(Debug, Clone)]
pub struct Jt808DeviceSession {
    /// 设备ID(手机号)
    pub terminal_no: String,
    /// 手机号(BCD编码)
    pub phone: String,
    /// 认证状态
    pub auth_status: AuthStatus,
    /// 最后活动时间
    pub last_activity: DateTime<Utc>,
    /// 心跳时间
    pub heartbeat_time: DateTime<Utc>,
    /// 序列号管理
    pub flow_no: u16,
    /// 版本号
    pub version: Option<String>,
    /// 制造商ID
    pub manufacturer_id: Option<String>,
    /// 终端型号
    pub model: Option<String>,
    /// 终端ID
    pub terminal_id: Option<String>,
    /// SIM卡ICCID
    pub iccid: Option<String>,
    /// 创建时间
    pub created_at: DateTime<Utc>,
}

/// 认证状态
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthStatus {
    /// 未认证
    Unauthenticated,
    /// 认证中
    Authenticating,
    /// 已认证
    Authenticated,
    /// 认证失败
    Failed,
}

/// 设备连接消息
#[derive(Debug, Clone)]
pub struct DeviceConnect {
    pub terminal_no: String,
    pub phone: String,
}

/// 设备断开消息
#[derive(Debug, Clone)]
pub struct DeviceDisconnect {
    pub terminal_no: String,
    pub reason: String,
}

/// 设备心跳消息
#[derive(Debug, Clone)]
pub struct DeviceHeartbeat {
    pub terminal_no: String,
    pub timestamp: DateTime<Utc>,
}

/// 更新会话信息
#[derive(Debug, Clone)]
pub struct UpdateSession {
    pub terminal_no: String,
    pub flow_no: Option<u16>,
    pub timestamp: DateTime<Utc>,
}

/// 查询会话
#[derive(Debug, Clone)]
pub struct QuerySession {
    pub terminal_no: String,
}

/// 获取所有会话
#[derive(Debug, Clone)]
pub struct GetAllSessions;

/// 清理过期会话
#[derive(Debug, Clone)]
pub struct CleanupExpiredSessions {
    pub timeout_seconds: u64,
}

/// 会话错误
#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("Device not found: {0}")]
    DeviceNotFound(String),

    #[error("Device already authenticated: {0}")]
    AlreadyAuthenticated(String),

    #[error("Invalid session state")]
    InvalidState,

    #[error("IO error: {0}")]
    IoError(#[from] std::io::Error),
}

/// JT808 会话管理器 (v2.0: tokio 原生, 无 actix 依赖)
///
/// # 使用方式
/// ```ignore
/// let sm = Arc::new(Jt808SessionManager::new());
/// sm.start_cleanup_task();
/// sm.device_connect(DeviceConnect { ... }).await?;
/// ```
pub struct Jt808SessionManager {
    /// 会话存储: terminal_no -> Session
    sessions: Arc<DashMap<String, Jt808DeviceSession>>,
    /// 会话超时时间(秒)
    session_timeout: Duration,
    /// 心跳间隔(秒)
    heartbeat_interval: Duration,
}

impl Jt808SessionManager {
    /// 创建新的会话管理器
    pub fn new() -> Self {
        Self {
            sessions: Arc::new(DashMap::new()),
            session_timeout: Duration::from_secs(600), // 10分钟超时
            heartbeat_interval: Duration::from_secs(60), // 60秒心跳
        }
    }

    /// 配置会话管理器
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.session_timeout = timeout;
        self
    }

    pub fn with_heartbeat_interval(mut self, interval: Duration) -> Self {
        self.heartbeat_interval = interval;
        self
    }

    /// 启动定时清理任务（在 tokio runtime 中调用）
    ///
    /// 使用 `Arc<Jt808SessionManager>` 以保证清理任务持有有效引用。
    pub fn start_cleanup_task(self: &Arc<Self>) {
        info!("JT808 session manager started (tokio native)");

        let self_ref = self.clone();
        let timeout_seconds = self.session_timeout.as_secs();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(60));
            loop {
                interval.tick().await;
                let count = self_ref.cleanup_expired(timeout_seconds);
                if count > 0 {
                    debug!("Cleaned up {} expired sessions", count);
                }
            }
        });
    }

    /// 设备连接
    pub async fn device_connect(&self, msg: &DeviceConnect) -> Result<(), SessionError> {
        if self.sessions.contains_key(&msg.terminal_no) {
            warn!(
                "Device {} already connected, updating session",
                msg.terminal_no
            );
            if let Some(mut session) = self.sessions.get_mut(&msg.terminal_no) {
                session.last_activity = Utc::now();
                session.heartbeat_time = Utc::now();
            }
            return Ok(());
        }

        let session = Jt808DeviceSession {
            terminal_no: msg.terminal_no.clone(),
            phone: msg.phone.clone(),
            auth_status: AuthStatus::Unauthenticated,
            last_activity: Utc::now(),
            heartbeat_time: Utc::now(),
            flow_no: 0,
            version: None,
            manufacturer_id: None,
            model: None,
            terminal_id: None,
            iccid: None,
            created_at: Utc::now(),
        };

        self.sessions.insert(msg.terminal_no.clone(), session);
        info!("Device {} connected and session created", msg.terminal_no);
        Ok(())
    }

    /// 设备断开
    pub async fn device_disconnect(&self, msg: &DeviceDisconnect) {
        if let Some((_, session)) = self.sessions.remove(&msg.terminal_no) {
            info!(
                "Device {} disconnected: {}, session duration: {}s",
                msg.terminal_no,
                msg.reason,
                (Utc::now() - session.created_at).num_seconds()
            );
        } else {
            debug!("Device {} not found in sessions", msg.terminal_no);
        }
    }

    /// 设备心跳
    pub async fn device_heartbeat(&self, msg: &DeviceHeartbeat) {
        if let Some(mut session) = self.sessions.get_mut(&msg.terminal_no) {
            session.last_activity = msg.timestamp;
            session.heartbeat_time = msg.timestamp;
            debug!("Device {} heartbeat updated", msg.terminal_no);
        } else {
            warn!("Heartbeat from unknown device: {}", msg.terminal_no);
        }
    }

    /// 设置设备认证状态（0x0102 鉴权成功后调用）
    pub async fn set_auth_status(
        &self,
        terminal_no: &str,
        status: AuthStatus,
    ) -> Result<(), SessionError> {
        if let Some(mut session) = self.sessions.get_mut(terminal_no) {
            let old_status = session.auth_status.clone();
            session.auth_status = status.clone();
            info!(
                "Device {} auth status changed: {:?} -> {:?}",
                terminal_no, old_status, status
            );
            Ok(())
        } else {
            Err(SessionError::DeviceNotFound(terminal_no.to_string()))
        }
    }

    /// 获取设备认证状态
    pub async fn get_auth_status(&self, terminal_no: &str) -> Option<AuthStatus> {
        self.sessions
            .get(terminal_no)
            .map(|s| s.auth_status.clone())
    }

    /// 更新会话
    pub async fn update_session(&self, msg: &UpdateSession) -> Result<(), SessionError> {
        if let Some(mut session) = self.sessions.get_mut(&msg.terminal_no) {
            session.last_activity = msg.timestamp;
            if let Some(flow_no) = msg.flow_no {
                session.flow_no = flow_no;
            }
            debug!(
                "Session {} updated, flow_no: {}",
                msg.terminal_no, session.flow_no
            );
            Ok(())
        } else {
            Err(SessionError::DeviceNotFound(msg.terminal_no.clone()))
        }
    }

    /// 查询单个会话
    pub async fn query_session(&self, msg: &QuerySession) -> Option<Jt808DeviceSession> {
        self.sessions.get(&msg.terminal_no).map(|s| s.clone())
    }

    /// 获取所有会话
    pub async fn get_all_sessions(&self) -> Vec<Jt808DeviceSession> {
        self.sessions.iter().map(|e| e.value().clone()).collect()
    }

    /// 清理过期会话
    pub fn cleanup_expired(&self, timeout_seconds: u64) -> usize {
        let now = Utc::now();
        let mut expired_devices = Vec::new();

        for entry in self.sessions.iter() {
            let elapsed = now.signed_duration_since(entry.value().last_activity);
            if elapsed.num_seconds() as u64 > timeout_seconds {
                expired_devices.push(entry.key().clone());
            }
        }

        let count = expired_devices.len();
        for terminal_no in &expired_devices {
            if let Some((_, session)) = self.sessions.remove(terminal_no) {
                info!(
                    "Expired session removed: {}, duration: {}s",
                    terminal_no,
                    (now - session.created_at).num_seconds()
                );
            }
        }

        count
    }
}

impl Default for Jt808SessionManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_session_creation() {
        let session = Jt808DeviceSession {
            terminal_no: "123456".to_string(),
            phone: "12345678901".to_string(),
            auth_status: AuthStatus::Unauthenticated,
            last_activity: Utc::now(),
            heartbeat_time: Utc::now(),
            flow_no: 0,
            version: None,
            manufacturer_id: None,
            model: None,
            terminal_id: None,
            iccid: None,
            created_at: Utc::now(),
        };

        assert_eq!(session.terminal_no, "123456");
        assert_eq!(session.auth_status, AuthStatus::Unauthenticated);
    }

    #[test]
    fn test_session_manager() {
        let manager = Jt808SessionManager::new();
        assert_eq!(manager.session_timeout.as_secs(), 600);
    }

    #[tokio::test]
    async fn test_device_connect_and_heartbeat() {
        let sm = Arc::new(Jt808SessionManager::new());

        // Connect
        sm.device_connect(&DeviceConnect {
            terminal_no: "dev001".to_string(),
            phone: "13800138000".to_string(),
        })
        .await
        .unwrap();

        let session = sm
            .query_session(&QuerySession {
                terminal_no: "dev001".to_string(),
            })
            .await;
        assert!(session.is_some());
        assert_eq!(session.unwrap().phone, "13800138000");

        // Heartbeat
        sm.device_heartbeat(&DeviceHeartbeat {
            terminal_no: "dev001".to_string(),
            timestamp: Utc::now(),
        })
        .await;

        // Disconnect
        sm.device_disconnect(&DeviceDisconnect {
            terminal_no: "dev001".to_string(),
            reason: "test".to_string(),
        })
        .await;

        // Should be gone
        let session = sm
            .query_session(&QuerySession {
                terminal_no: "dev001".to_string(),
            })
            .await;
        assert!(session.is_none());
    }
}
