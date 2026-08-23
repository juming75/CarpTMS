//! DRM（数字版权管理）框架
//!
//! 提供视频/音频内容的加密保护与密钥轮换：
//! - `DrmProvider` trait 统一 DRM 密钥管理接口
//! - `AesGcmDrmProvider` 基于 AES-256-GCM 的内容加密实现
//! - 密钥存储在 Redis 中，TTL 24 小时，到期自动轮换
//! - 不可见水印生成（简化版隐写术存根）
//!
//! ## 加密格式
//!
//! 密文布局：`nonce(12B) || ciphertext(frame + 16B GCM tag)`
//!
//! ## 依赖说明
//!
//! `aes-gcm 0.10`、`sha2 0.10`、`ring 0.17`、`redis 0.24` 均已在 `Cargo.toml` 中声明。
//! `async-trait = "0.1"` 也已存在。无需修改 Cargo.toml。

use std::sync::Arc;

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use async_trait::async_trait;
use redis::AsyncCommands;
use thiserror::Error;
use tokio::sync::OnceCell;

/// AES-256 密钥长度（字节）
const KEY_LEN: usize = 32;
/// GCM nonce 长度（字节）
const NONCE_LEN: usize = 12;
/// 密钥在 Redis 中的 TTL（秒）= 24 小时
const KEY_TTL_SECS: u64 = 86400;
/// Redis 键前缀
const REDIS_KEY_PREFIX: &str = "drm:key:";

/// DRM 错误
#[derive(Debug, Error)]
pub enum DrmError {
    /// AES-GCM 加密失败
    #[error("AES-GCM 加密失败: {0}")]
    Encrypt(String),
    /// AES-GCM 解密失败
    #[error("AES-GCM 解密失败: {0}")]
    Decrypt(String),
    /// Redis 不可用
    #[error("Redis 连接不可用")]
    RedisUnavailable,
    /// Redis 操作失败
    #[error("Redis 错误: {0}")]
    Redis(String),
    /// 密钥长度不合法
    #[error("密钥长度不合法：期望 {expected}，实际 {actual}")]
    InvalidKeyLength { expected: usize, actual: usize },
    /// 密文过短（不足以包含 nonce）
    #[error("密文过短：最少 {0} 字节（nonce），实际 {1} 字节")]
    CiphertextTooShort(usize, usize),
    /// 安全随机数生成失败
    #[error("安全随机数生成失败: {0}")]
    Rng(String),
    /// 全局 DRM Provider 未初始化
    #[error("全局 DRM Provider 未初始化，请先调用 init_global_drm_provider()")]
    NotInitialized,
}

impl From<redis::RedisError> for DrmError {
    fn from(e: redis::RedisError) -> Self {
        Self::Redis(e.to_string())
    }
}

impl From<redis::aio::MultiplexedConnection> for DrmError {
    fn from(_: redis::aio::MultiplexedConnection) -> Self {
        DrmError::RedisUnavailable
    }
}

/// DRM 密钥管理接口
///
/// 定义内容加密/解密与密钥轮换的标准接口，
/// 可由不同后端实现（AES-GCM / SM4 / 国密套件等）。
#[async_trait]
pub trait DrmProvider: Send + Sync {
    /// 获取或创建指定 key_id 的内容密钥
    ///
    /// 优先从 Redis 读取，不存在则生成新密钥并存储（TTL 24h）。
    async fn get_or_create_key(&self, key_id: &str) -> Result<Vec<u8>, DrmError>;

    /// 强制轮换指定 key_id 的密钥（生成新密钥覆盖旧密钥）
    async fn rotate_key(&self, key_id: &str) -> Result<Vec<u8>, DrmError>;

    /// 加密单帧内容
    async fn encrypt_frame(&self, frame: &[u8], key_id: &str) -> Result<Vec<u8>, DrmError>;

    /// 解密单帧内容
    async fn decrypt_frame(&self, encrypted: &[u8], key_id: &str) -> Result<Vec<u8>, DrmError>;
}

/// AES-256-GCM DRM Provider
///
/// 密钥存储在 Redis 中（TTL 24h），到期后自动生成新密钥实现轮换。
/// 每次加密生成随机 12 字节 nonce，前置拼接在密文中。
pub struct AesGcmDrmProvider;

impl AesGcmDrmProvider {
    pub fn new() -> Self {
        Self
    }

    /// 从 Redis 获取密钥，不存在则生成并存储
    async fn fetch_or_create_key(&self, key_id: &str) -> Result<Vec<u8>, DrmError> {
        let redis_key = format!("{}{}", REDIS_KEY_PREFIX, key_id);
        let mut conn = Self::get_redis_conn().await?;

        // 尝试从 Redis 读取已有密钥
        if let Ok(Some(key_bytes)) = conn.get::<_, Option<Vec<u8>>>(&redis_key).await {
            if key_bytes.len() == KEY_LEN {
                return Ok(key_bytes);
            }
        }

        // 密钥不存在或长度不合法 → 生成新密钥
        let new_key = generate_random_key()?;
        conn.set_ex::<_, _, ()>(&redis_key, &new_key, KEY_TTL_SECS)
            .await?;
        tracing::debug!("DRM 密钥已创建/轮换: key_id={}", key_id);
        Ok(new_key)
    }

    /// 获取 Redis 连接（克隆自全局单例）
    async fn get_redis_conn() -> Result<redis::aio::MultiplexedConnection, DrmError> {
        let conn_ref = crate::redis::get_redis_connection()
            .await
            .ok_or(DrmError::RedisUnavailable)?;
        Ok(conn_ref.clone())
    }
}

impl Default for AesGcmDrmProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl DrmProvider for AesGcmDrmProvider {
    async fn get_or_create_key(&self, key_id: &str) -> Result<Vec<u8>, DrmError> {
        self.fetch_or_create_key(key_id).await
    }

    async fn rotate_key(&self, key_id: &str) -> Result<Vec<u8>, DrmError> {
        let redis_key = format!("{}{}", REDIS_KEY_PREFIX, key_id);
        let mut conn = Self::get_redis_conn().await?;

        // 生成新密钥并覆盖
        let new_key = generate_random_key()?;
        conn.set_ex::<_, _, ()>(&redis_key, &new_key, KEY_TTL_SECS)
            .await?;
        tracing::info!("DRM 密钥已手动轮换: key_id={}", key_id);
        Ok(new_key)
    }

    async fn encrypt_frame(&self, frame: &[u8], key_id: &str) -> Result<Vec<u8>, DrmError> {
        let key_bytes = self.fetch_or_create_key(key_id).await?;
        if key_bytes.len() != KEY_LEN {
            return Err(DrmError::InvalidKeyLength {
                expected: KEY_LEN,
                actual: key_bytes.len(),
            });
        }

        let key = Key::<Aes256Gcm>::from_slice(&key_bytes);
        let cipher = Aes256Gcm::new(key);

        // 生成随机 nonce
        let nonce_bytes = generate_random_nonce()?;
        let nonce = Nonce::from_slice(&nonce_bytes);

        // 加密（GCM 自动附加 16 字节认证标签）
        let ciphertext = cipher
            .encrypt(nonce, frame)
            .map_err(|e| DrmError::Encrypt(e.to_string()))?;

        // 布局：nonce(12B) || ciphertext
        let mut output = Vec::with_capacity(NONCE_LEN + ciphertext.len());
        output.extend_from_slice(&nonce_bytes);
        output.extend_from_slice(&ciphertext);
        Ok(output)
    }

    async fn decrypt_frame(&self, encrypted: &[u8], key_id: &str) -> Result<Vec<u8>, DrmError> {
        if encrypted.len() < NONCE_LEN {
            return Err(DrmError::CiphertextTooShort(NONCE_LEN, encrypted.len()));
        }

        let key_bytes = self.fetch_or_create_key(key_id).await?;
        if key_bytes.len() != KEY_LEN {
            return Err(DrmError::InvalidKeyLength {
                expected: KEY_LEN,
                actual: key_bytes.len(),
            });
        }

        let key = Key::<Aes256Gcm>::from_slice(&key_bytes);
        let cipher = Aes256Gcm::new(key);

        // 拆分 nonce 与密文
        let nonce = Nonce::from_slice(&encrypted[..NONCE_LEN]);
        let ciphertext = &encrypted[NONCE_LEN..];

        cipher
            .decrypt(nonce, ciphertext)
            .map_err(|e| DrmError::Decrypt(e.to_string()))
    }
}

// ============================================================
// 全局 Provider 单例与便捷函数
// ============================================================

static GLOBAL_DRM: OnceCell<Arc<dyn DrmProvider>> = OnceCell::const_new();

/// 初始化全局 DRM Provider（服务启动时调用）
pub fn init_global_drm_provider() {
    GLOBAL_DRM
        .set(Arc::new(AesGcmDrmProvider::new()) as Arc<dyn DrmProvider>)
        .ok();
    tracing::info!("全局 DRM Provider 已初始化（AES-256-GCM）");
}

/// 获取全局 DRM Provider
pub fn global_drm_provider() -> Option<Arc<dyn DrmProvider>> {
    GLOBAL_DRM.get().cloned()
}

/// 便捷函数：加密单帧（使用全局 Provider）
pub async fn encrypt_frame(frame: &[u8], key_id: &str) -> Result<Vec<u8>, DrmError> {
    let provider = global_drm_provider().ok_or(DrmError::NotInitialized)?;
    provider.encrypt_frame(frame, key_id).await
}

/// 便捷函数：解密单帧（使用全局 Provider）
pub async fn decrypt_frame(encrypted: &[u8], key_id: &str) -> Result<Vec<u8>, DrmError> {
    let provider = global_drm_provider().ok_or(DrmError::NotInitialized)?;
    provider.decrypt_frame(encrypted, key_id).await
}

// ============================================================
// 不可见水印
// ============================================================

/// 生成用户级不可见水印数据
///
/// 基于 user_id 通过 SHA-256 派生确定性 16 字节水印。
/// 完整实现可将此水印嵌入媒体帧的最低有效位（LSB）实现隐写。
///
/// 水印用途：内容泄露时追溯至具体用户。
pub fn generate_watermark(user_id: i64) -> Vec<u8> {
    use sha2::{Digest, Sha256};

    let mut hasher = Sha256::new();
    hasher.update(b"carptms-drm-watermark-v1");
    hasher.update(user_id.to_le_bytes());
    let result = hasher.finalize();

    // 取前 16 字节作为水印
    result[..16].to_vec()
}

// ============================================================
// 内部工具函数
// ============================================================

/// 生成 32 字节安全随机密钥
fn generate_random_key() -> Result<Vec<u8>, DrmError> {
    use ring::rand::SecureRandom;
    let mut key = vec![0u8; KEY_LEN];
    ring::rand::SystemRandom::new()
        .fill(&mut key)
        .map_err(|e| DrmError::Rng(e.to_string()))?;
    Ok(key)
}

/// 生成 12 字节安全随机 nonce
fn generate_random_nonce() -> Result<[u8; NONCE_LEN], DrmError> {
    use ring::rand::SecureRandom;
    let mut nonce = [0u8; NONCE_LEN];
    ring::rand::SystemRandom::new()
        .fill(&mut nonce)
        .map_err(|e| DrmError::Rng(e.to_string()))?;
    Ok(nonce)
}

/// 启动后台密钥轮换定时器（每 24 小时检查一次）
///
/// 由于密钥在 Redis 中设置了 24h TTL，过期后自动删除。
/// 下次 `encrypt_frame` 调用时会自动生成新密钥。
/// 此定时器用于主动轮换活跃密钥，避免请求时才生成的延迟。
pub fn start_key_rotation_timer(active_key_ids: Vec<String>) {
    if active_key_ids.is_empty() {
        return;
    }
    tokio::spawn(async move {
        let mut interval =
            tokio::time::interval(tokio::time::Duration::from_secs(KEY_TTL_SECS));
        interval.tick().await; // 跳过首次
        loop {
            interval.tick().await;
            let Some(provider) = global_drm_provider() else {
                continue;
            };
            for key_id in &active_key_ids {
                if let Err(e) = provider.rotate_key(key_id).await {
                    tracing::warn!("DRM 密钥自动轮换失败 key_id={}: {}", key_id, e);
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_generate_watermark_deterministic() {
        let w1 = generate_watermark(42);
        let w2 = generate_watermark(42);
        assert_eq!(w1, w2);
        assert_eq!(w1.len(), 16);
    }

    #[test]
    fn test_generate_watermark_unique() {
        let w1 = generate_watermark(1);
        let w2 = generate_watermark(2);
        assert_ne!(w1, w2);
    }

    #[test]
    fn test_generate_random_key() {
        let key = generate_random_key().unwrap();
        assert_eq!(key.len(), KEY_LEN);
        // 两次生成不应相同（概率极低）
        let key2 = generate_random_key().unwrap();
        assert_ne!(key, key2);
    }

    #[test]
    fn test_generate_random_nonce() {
        let nonce = generate_random_nonce().unwrap();
        assert_eq!(nonce.len(), NONCE_LEN);
    }

    #[tokio::test]
    async fn test_encrypt_decrypt_without_redis() {
        // 不依赖 Redis 的本地加密/解密测试
        let key_bytes = generate_random_key().unwrap();
        let key = Key::<Aes256Gcm>::from_slice(&key_bytes);
        let cipher = Aes256Gcm::new(key);

        let nonce_bytes = generate_random_nonce().unwrap();
        let nonce = Nonce::from_slice(&nonce_bytes);

        let plaintext = b"hello drm frame";
        let ciphertext = cipher
            .encrypt(nonce, plaintext.as_slice())
            .expect("加密");

        let mut combined = Vec::with_capacity(NONCE_LEN + ciphertext.len());
        combined.extend_from_slice(&nonce_bytes);
        combined.extend_from_slice(&ciphertext);

        // 解密
        let key2 = Key::<Aes256Gcm>::from_slice(&key_bytes);
        let cipher2 = Aes256Gcm::new(key2);
        let nonce2 = Nonce::from_slice(&combined[..NONCE_LEN]);
        let decrypted = cipher2
            .decrypt(nonce2, &combined[NONCE_LEN..])
            .expect("解密");

        assert_eq!(decrypted, plaintext);
    }
}
