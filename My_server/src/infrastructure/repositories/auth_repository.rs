//! 认证仓库实现（DDD Schema）

use std::sync::Arc;

use chrono::Utc;
use sqlx::PgPool;

use crate::domain::entities::auth::{UserAuth, UserInfo};
use crate::domain::use_cases::auth::AuthRepository;
use crate::errors::{AppError, AppResult};

/// 认证仓库实现
#[derive(Clone)]
pub struct AuthRepositoryImpl {
    db: Arc<PgPool>,
}

impl AuthRepositoryImpl {
    /// 创建认证仓库实例
    pub fn new(db: Arc<PgPool>) -> Self {
        Self { db }
    }

    /// 更新用户密码
    pub async fn update_password(&self, user_id: i32, new_password_hash: &str) -> AppResult<()> {
        sqlx::query(
            r#"UPDATE users
               SET password = $1,
                   update_time = $2,
                   password_changed_at = $3
               WHERE user_id = $4"#,
        )
        .bind(new_password_hash)
        .bind(Utc::now().naive_utc())
        .bind(Utc::now().naive_utc())
        .bind(user_id)
        .execute(&*self.db)
        .await
        .map_err(|e| AppError::db_error("Failed to update password", Some(&e.to_string())))?;

        Ok(())
    }
}

#[async_trait::async_trait]
impl AuthRepository for AuthRepositoryImpl {
    async fn get_user_by_username(&self, username: &str) -> AppResult<Option<UserAuth>> {
        let user = sqlx::query_as::<_, UserAuth>(
            r#"SELECT
                user_id AS id,
                user_name AS username,
                password AS password_hash,
                COALESCE(user_group_id, 0) AS user_group_id,
                password_changed_at
            FROM users
            WHERE user_name = $1"#,
        )
        .bind(username)
        .fetch_optional(&*self.db)
        .await
        .map_err(|e| AppError::db_error("Failed to get user by username", Some(&e.to_string())))?;

        Ok(user)
    }

    async fn get_user_by_id(&self, user_id: i32) -> AppResult<Option<UserInfo>> {
        let user = sqlx::query_as::<_, UserInfo>(
            r#"SELECT
                u.user_id AS id,
                u.user_name AS username,
                u.real_name AS full_name,
                COALESCE(ug.group_name, '普通用户') AS role,
                COALESCE(u.user_group_id, 0) AS group_id,
                u.create_time AS created_at,
                u.update_time AS updated_at
            FROM users u
            LEFT JOIN user_groups ug ON u.user_group_id = ug.group_id
            WHERE u.user_id = $1"#,
        )
        .bind(user_id)
        .fetch_optional(&*self.db)
        .await
        .map_err(|e| AppError::db_error("Failed to get user by id", Some(&e.to_string())))?;

        Ok(user)
    }

    async fn get_user_role(&self, user_id: i32) -> AppResult<(String, i32)> {
        let user_group_id: i32 = sqlx::query_scalar::<_, Option<i32>>(
            "SELECT user_group_id FROM users WHERE user_id = $1",
        )
        .bind(user_id)
        .fetch_one(&*self.db)
        .await
        .map_err(|e| AppError::db_error("Failed to get user group id", Some(&e.to_string())))?
        .unwrap_or(0);

        // 如果 user_groups 表不存在，根据 group_id 映射默认角色名
        let role = if user_group_id > 0 {
            let result = sqlx::query_scalar::<_, String>(
                "SELECT group_name FROM user_groups WHERE group_id = $1",
            )
            .bind(user_group_id)
            .fetch_one(&*self.db)
            .await;

            match result {
                Ok(name) => name,
                Err(_) => {
                    // user_groups 表不存在或无匹配记录，使用默认映射
                    match user_group_id {
                        1 => "admin".to_string(),
                        _ => "普通用户".to_string(),
                    }
                },
            }
        } else {
            "普通用户".to_string()
        };

        Ok((role, user_group_id))
    }

    async fn update_password(&self, user_id: i32, new_password_hash: &str) -> AppResult<()> {
        sqlx::query(
            r#"UPDATE users
               SET password = $1,
                   update_time = $2,
                   password_changed_at = $3
               WHERE user_id = $4"#,
        )
        .bind(new_password_hash)
        .bind(Utc::now().naive_utc())
        .bind(Utc::now().naive_utc())
        .bind(user_id)
        .execute(&*self.db)
        .await
        .map_err(|e| AppError::db_error("Failed to update password", Some(&e.to_string())))?;

        Ok(())
    }
}
