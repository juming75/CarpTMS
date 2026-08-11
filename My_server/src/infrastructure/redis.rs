use redis::aio::ConnectionManager;
use redis::{AsyncCommands, Client, RedisResult};

pub struct RedisPool {
    conn_manager: ConnectionManager,
}

impl RedisPool {
    pub async fn new(client: Client) -> RedisResult<Self> {
        let conn_manager = client.get_connection_manager().await?;
        Ok(Self { conn_manager })
    }

    pub async fn get(&self) -> ConnectionManager {
        self.conn_manager.clone()
    }

    pub async fn set_ex(&self, key: &str, value: &str, ttl: u64) -> RedisResult<()> {
        let mut conn = self.conn_manager.clone();
        conn.set_ex(key, value, ttl).await
    }

    pub async fn get_str(&self, key: &str) -> RedisResult<Option<String>> {
        let mut conn = self.conn_manager.clone();
        conn.get(key).await
    }

    pub async fn del(&self, key: &str) -> RedisResult<()> {
        let mut conn = self.conn_manager.clone();
        conn.del(key).await
    }
}

impl Clone for RedisPool {
    fn clone(&self) -> Self {
        Self {
            conn_manager: self.conn_manager.clone(),
        }
    }
}
