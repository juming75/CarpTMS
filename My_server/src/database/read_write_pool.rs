//! 高性能读写分离连接池

use crate::errors::AppError;
use sqlx::{Acquire, PgPool, Postgres};
use std::sync::{Arc, OnceLock};

/// 读写分离连接池
pub struct ReadWritePool {
    read_pool: PgPool,
    write_pool: PgPool,
    #[allow(dead_code)]
    read_only_threshold: u32,
}

impl ReadWritePool {
    pub async fn new(read_url: &str, write_url: &str) -> Result<Self, AppError> {
        let read_pool = PgPool::connect(read_url).await?;
        let write_pool = PgPool::connect(write_url).await?;

        Ok(Self {
            read_pool,
            write_pool,
            read_only_threshold: 1000,
        })
    }

    pub async fn get_read_connection(
        &self,
    ) -> Result<sqlx::pool::PoolConnection<Postgres>, AppError> {
        Ok(self.read_pool.acquire().await?)
    }

    pub async fn get_write_connection(
        &self,
    ) -> Result<sqlx::pool::PoolConnection<Postgres>, AppError> {
        Ok(self.write_pool.acquire().await?)
    }

    pub fn read_pool(&self) -> &PgPool {
        &self.read_pool
    }

    pub fn write_pool(&self) -> &PgPool {
        &self.write_pool
    }

    /// 获取只读连接数阈值（用于连接池监控和负载均衡决策）
    pub fn threshold(&self) -> u32 {
        self.read_only_threshold
    }

    pub async fn execute_read<F, T>(&self, f: F) -> Result<T, AppError>
    where
        F: FnOnce(&mut sqlx::PgConnection) -> Result<T, AppError>,
    {
        let mut conn = self.read_pool.acquire().await?;
        f(&mut conn)
    }

    pub async fn execute_write<F, T>(&self, f: F) -> Result<T, AppError>
    where
        F: FnOnce(&mut sqlx::PgConnection) -> Result<T, AppError>,
    {
        let mut conn = self.write_pool.acquire().await?;
        let mut tx = conn.begin().await?;

        let result = match f(&mut tx) {
            Ok(t) => {
                tx.commit().await?;
                Ok(t)
            },
            Err(e) => {
                tx.rollback().await?;
                Err(e)
            },
        };

        result
    }
}

static READ_WRITE_POOL: OnceLock<Arc<ReadWritePool>> = OnceLock::new();

pub fn get_read_write_pool() -> &'static Arc<ReadWritePool> {
    READ_WRITE_POOL
        .get()
        .expect("ReadWritePool not initialized")
}

pub fn init_read_write_pool(pool: &sqlx::PgPool, read_pool: Option<&sqlx::PgPool>) {
    let rw_pool = Arc::new(ReadWritePool {
        read_pool: read_pool.cloned().unwrap_or_else(|| pool.clone()),
        write_pool: pool.clone(),
        read_only_threshold: 1000,
    });
    let _ = READ_WRITE_POOL.set(rw_pool);
}
