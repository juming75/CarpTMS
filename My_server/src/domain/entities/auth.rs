//! 认证领域实体（DDD Schema）

use chrono::NaiveDateTime;
use serde::{Deserialize, Serialize};
use sqlx::FromRow;

/// 登录请求
#[derive(Debug, Clone, Deserialize)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
}

/// 刷新令牌请求
#[derive(Debug, Clone, Deserialize)]
pub struct RefreshTokenRequest {
    pub refresh_token: String,
}

/// 令牌响应
#[derive(Debug, Clone, Serialize)]
pub struct TokenResponse {
    pub access_token: String,
    pub refresh_token: String,
    pub token_type: String,
    pub expires_in: i64,
    /// 是否需要修改密码（首次登录或密码过期）
    #[serde(default)]
    pub password_required: bool,
}

/// 密码修改请求
#[derive(Debug, Clone, Deserialize)]
pub struct PasswordChangeRequest {
    pub old_password: String,
    pub new_password: String,
}

/// 用户信息（从数据库查询）
#[derive(Debug, Clone, Serialize, FromRow)]
pub struct UserInfo {
    /// 用户ID
    pub id: i32,
    /// 用户名
    pub username: String,
    /// 真实姓名
    pub full_name: Option<String>,
    /// 角色/用户组名称
    pub role: String,
    /// 用户组ID
    pub group_id: i32,
    /// 创建时间
    pub created_at: NaiveDateTime,
    /// 更新时间
    pub updated_at: Option<NaiveDateTime>,
}

/// 用户认证信息（登录验证用）
#[derive(Debug, Clone, FromRow)]
pub struct UserAuth {
    /// 用户ID
    pub id: i32,
    /// 用户名
    pub username: String,
    /// 密码哈希
    pub password_hash: String,
    /// 用户组ID
    pub user_group_id: i32,
    /// 密码最后修改时间，NULL 表示从未修改过（首次登录需强制修改）
    pub password_changed_at: Option<NaiveDateTime>,
}
