//! 用户 DTO（DDD Schema）

use chrono::NaiveDateTime;
use serde::{Deserialize, Serialize};

use crate::domain::entities::user::User;

/// 用户 DTO
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserDto {
    /// 用户ID
    pub id: i32,
    /// 用户名
    pub username: String,
    /// 真实姓名
    pub full_name: String,
    /// 电话号码
    pub phone_number: Option<String>,
    /// 邮箱
    pub email: Option<String>,
    /// 用户组ID
    pub user_group_id: i32,
    /// 组织ID
    pub organization_id: Option<String>,
    /// 用户组名称
    pub user_group_name: Option<String>,
    /// 状态
    pub status: i32,
    /// 最后登录时间
    pub last_login_time: Option<NaiveDateTime>,
    /// 创建时间
    pub created_at: NaiveDateTime,
    /// 更新时间
    pub updated_at: Option<NaiveDateTime>,
}

/// 从领域实体转换为 DTO
impl From<User> for UserDto {
    fn from(user: User) -> Self {
        Self {
            id: user.id,
            username: user.username,
            full_name: user.full_name,
            phone_number: user.phone_number,
            email: user.email,
            user_group_id: user.user_group_id.unwrap_or(0),
            organization_id: None,
            user_group_name: None,
            status: user.status,
            last_login_time: user.last_login_time,
            created_at: user.created_at,
            updated_at: user.updated_at,
        }
    }
}

/// 用户简要 DTO（用于列表显示）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserSummaryDto {
    /// 用户ID
    pub id: i32,
    /// 用户名
    pub username: String,
    /// 真实姓名
    pub full_name: String,
    /// 状态
    pub status: i32,
}

impl From<User> for UserSummaryDto {
    fn from(user: User) -> Self {
        Self {
            id: user.id,
            username: user.username,
            full_name: user.full_name,
            status: user.status,
        }
    }
}

/// 用户登录 DTO
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserLoginDto {
    /// 用户名
    pub username: String,
    /// 密码
    pub password: String,
}

/// 用户登录响应 DTO
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserLoginResponseDto {
    /// 用户信息
    pub user: UserDto,
    /// 访问令牌
    pub access_token: String,
    /// 刷新令牌
    pub refresh_token: Option<String>,
    /// 过期时间（秒）
    pub expires_in: i64,
}

/// 用户创建 DTO
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserCreateDto {
    /// 用户名
    pub username: String,
    /// 密码
    pub password: String,
    /// 真实姓名
    pub full_name: String,
    /// 电话号码
    pub phone_number: Option<String>,
    /// 邮箱
    pub email: Option<String>,
    /// 用户组ID
    pub user_group_id: i32,
    /// 状态
    pub status: i32,
}

/// 用户更新 DTO
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserUpdateDto {
    /// 密码
    pub password: Option<String>,
    /// 真实姓名
    pub full_name: Option<String>,
    /// 电话号码
    pub phone_number: Option<String>,
    /// 邮箱
    pub email: Option<String>,
    /// 用户组ID
    pub user_group_id: Option<i32>,
    /// 状态
    pub status: Option<i32>,
}
