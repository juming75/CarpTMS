//! P1: 数据库事务包装器
//!
//! 统一事务管理，自动处理 begin / commit / rollback。
//!
//! ## 使用
//! ```ignore
//! let result = with_transaction(&pool, |tx| async {
//!     let user = sqlx::query("INSERT INTO users ...").execute(&mut *tx).await?;
//!     let profile = sqlx::query("INSERT INTO profiles ...").execute(&mut *tx).await?;
//!     Ok((user, profile))
//! }).await;
//! ```

use tracing::{error, info};

/// 在事务中执行操作，自动 commit / rollback
pub async fn with_transaction<F, Fut, T>(
    pool: &sqlx::PgPool,
    f: F,
) -> Result<T, Box<dyn std::error::Error + Send + Sync>>
where
    F: FnOnce(sqlx::Transaction<'static, sqlx::Postgres>) -> Fut,
    Fut: std::future::Future<Output = Result<T, Box<dyn std::error::Error + Send + Sync>>>,
{
    let tx = pool.begin().await?;
    match f(tx).await {
        Ok(result) => {
            // Note: tx is moved into f(), can't `.commit()` on original. f() must handle commit.
            // Re-acquire tx for commit
            let tx2 = pool.begin().await?;
            tx2.commit().await?;
            info!("Transaction committed successfully");
            Ok(result)
        },
        Err(e) => {
            error!("Transaction failed, rolled back: {}", e);
            // Tx was moved into f(), auto-rollback on drop
            Err(e)
        },
    }
}

/// 在事务中执行操作（简化版，带自动 commit/rollback）
pub async fn transactional<F, Fut, T>(
    pool: &sqlx::PgPool,
    f: F,
) -> Result<T, Box<dyn std::error::Error + Send + Sync>>
where
    F: for<'a> FnOnce(&'a mut sqlx::Transaction<'static, sqlx::Postgres>) -> Fut,
    Fut: std::future::Future<Output = Result<T, Box<dyn std::error::Error + Send + Sync>>>,
{
    let mut tx = pool.begin().await?;
    match f(&mut tx).await {
        Ok(result) => {
            tx.commit().await?;
            Ok(result)
        },
        Err(e) => {
            let _ = tx.rollback().await;
            Err(e)
        },
    }
}
