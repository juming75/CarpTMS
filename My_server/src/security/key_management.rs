//! 国密密钥管理系统（KMS）
//!
//! 提供密钥的生成、存储、轮换、分发功能。
//! 支持 SM2/SM3/SM4 三类密钥的全生命周期管理。
//!
//! # 密钥类型
//! - **SM4 对称密钥**：JT808 消息加密、JT1078 视频帧加密、GB28181 信令保护
//! - **SM2 密钥对**：终端认证、数字签名、密钥协商
//! - **SM3 HMAC 密钥**：消息完整性校验
//!
//! # 安全策略
//! - 密钥在内存中以加密形式存储（SM4-CTR 自加密）
//! - 支持定时轮换（默认 24 小时）
//! - 支持按终端/会话分配独立密钥

use super::sm4_crypto;
use dashmap::DashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use thiserror::Error;
use tokio::sync::RwLock;

/// 全局 KMS 单例（惰性初始化，进程内共享）
static GLOBAL_KMS: OnceLock<Arc<KeyManagementService>> = OnceLock::new();

/// 获取全局 KMS 单例（未初始化时返回 None）
///
/// 供 JT808/JT1078/GB28181 协议链路按终端查询密钥使用，
/// 避免在各模块间显式传递 KMS 引用。
pub fn global_kms() -> Option<Arc<KeyManagementService>> {
    GLOBAL_KMS.get().cloned()
}

/// 初始化全局 KMS 单例（幂等：仅首次调用生效，返回已存在的实例）
pub fn init_global_kms(default_ttl_secs: u64) -> Arc<KeyManagementService> {
    GLOBAL_KMS
        .get_or_init(|| Arc::new(KeyManagementService::new(default_ttl_secs)))
        .clone()
}

/// 密钥管理错误
#[derive(Debug, Error)]
pub enum KmsError {
    #[error("Key not found: {0}")]
    KeyNotFound(String),

    #[error("Key expired: {0}")]
    KeyExpired(String),

    #[error("Key generation failed: {0}")]
    KeyGeneration(String),

    #[error("Key storage failed: {0}")]
    StorageFailed(String),

    #[error("Master key not initialized")]
    MasterKeyNotInitialized,
}

/// 密钥元数据
#[derive(Debug)]
pub struct KeyMetadata {
    /// 密钥标识
    pub key_id: String,
    /// 密钥类型
    pub key_type: KeyType,
    /// 创建时间（Unix 时间戳）
    pub created_at: i64,
    /// 过期时间（Unix 时间戳，0 = 永不过期）
    pub expires_at: i64,
    /// 使用次数
    pub usage_count: u64,
    /// 所属终端 SIM 号（可选）
    pub terminal_id: Option<String>,
}

/// 密钥类型
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyType {
    /// SM4 对称密钥（16 字节）
    Sm4,
    /// SM2 密钥对
    Sm2,
    /// SM3 HMAC 密钥
    Sm3Hmac,
}

/// 存储的密钥条目
struct KeyEntry {
    /// 加密后的密钥数据（用主密钥 SM4-CTR 加密）
    encrypted_data: Vec<u8>,
    /// 加密 IV
    iv: [u8; 16],
    /// 元数据
    metadata: KeyMetadata,
    /// 使用计数（原子操作，线程安全）
    usage_counter: AtomicU64,
}

/// 密钥管理系统
pub struct KeyManagementService {
    /// 主密钥（用于加密存储其他密钥）
    master_key: Arc<RwLock<Option<[u8; 16]>>>,
    /// 密钥存储
    keys: DashMap<String, KeyEntry>,
    /// 默认密钥有效期（秒）
    default_ttl: u64,
    /// 统计：总密钥数
    total_keys: AtomicU64,
    /// 统计：轮换次数
    rotation_count: AtomicU64,
}

impl KeyManagementService {
    /// 创建 KMS 实例
    pub fn new(default_ttl_secs: u64) -> Self {
        Self {
            master_key: Arc::new(RwLock::new(None)),
            keys: DashMap::new(),
            default_ttl: default_ttl_secs,
            total_keys: AtomicU64::new(0),
            rotation_count: AtomicU64::new(0),
        }
    }

    /// 初始化主密钥（从环境变量或随机生成）
    pub async fn init_master_key(&self, key: Option<[u8; 16]>) {
        let master = key.unwrap_or_else(sm4_crypto::generate_key);
        let mut guard = self.master_key.write().await;
        *guard = Some(master);
    }

    /// 生成并存储 SM4 密钥
    pub async fn create_sm4_key(
        &self,
        key_id: &str,
        terminal_id: Option<&str>,
    ) -> Result<[u8; 16], KmsError> {
        let key_data = sm4_crypto::generate_key();
        self.store_key(key_id, KeyType::Sm4, &key_data, terminal_id)
            .await?;
        Ok(key_data)
    }

    /// 生成并存储 SM2 密钥对
    pub async fn create_sm2_keypair(
        &self,
        key_id: &str,
        terminal_id: Option<&str>,
    ) -> Result<super::sm2_keypair::Sm2KeyPair, KmsError> {
        let kp = super::sm2_keypair::generate_keypair()
            .map_err(|e| KmsError::KeyGeneration(e.to_string()))?;

        // 存储私钥+公钥组合
        let mut combined = Vec::with_capacity(96);
        combined.extend_from_slice(&kp.private_key);
        combined.extend_from_slice(&kp.public_key);
        self.store_key(key_id, KeyType::Sm2, &combined, terminal_id)
            .await?;

        Ok(kp)
    }

    /// 生成并存储 SM3 HMAC 密钥
    pub async fn create_sm3_hmac_key(
        &self,
        key_id: &str,
        terminal_id: Option<&str>,
    ) -> Result<[u8; 32], KmsError> {
        use rand::RngCore;
        let mut key_data = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut key_data);
        self.store_key(key_id, KeyType::Sm3Hmac, &key_data, terminal_id)
            .await?;
        Ok(key_data)
    }

    /// 获取 SM4 密钥
    pub async fn get_sm4_key(&self, key_id: &str) -> Result<[u8; 16], KmsError> {
        let data = self.get_key_data(key_id).await?;
        if data.len() != 16 {
            return Err(KmsError::KeyNotFound(format!(
                "SM4 key length error: {}",
                data.len()
            )));
        }
        let mut key = [0u8; 16];
        key.copy_from_slice(&data);
        Ok(key)
    }

    /// 获取 SM2 密钥对
    pub async fn get_sm2_keypair(
        &self,
        key_id: &str,
    ) -> Result<super::sm2_keypair::Sm2KeyPair, KmsError> {
        let data = self.get_key_data(key_id).await?;
        if data.len() != 96 {
            return Err(KmsError::KeyNotFound(format!(
                "SM2 keypair length error: {}",
                data.len()
            )));
        }
        Ok(super::sm2_keypair::Sm2KeyPair {
            private_key: data[..32].to_vec(),
            public_key: data[32..96].to_vec(),
        })
    }

    /// 获取 SM3 HMAC 密钥
    pub async fn get_sm3_hmac_key(&self, key_id: &str) -> Result<[u8; 32], KmsError> {
        let data = self.get_key_data(key_id).await?;
        if data.len() != 32 {
            return Err(KmsError::KeyNotFound(format!(
                "SM3 HMAC key length error: {}",
                data.len()
            )));
        }
        let mut key = [0u8; 32];
        key.copy_from_slice(&data);
        Ok(key)
    }

    /// 删除密钥
    pub fn delete_key(&self, key_id: &str) -> bool {
        self.keys.remove(key_id).is_some()
    }

    /// 轮换密钥（生成新密钥，旧密钥保留 5 分钟用于解密历史数据）
    pub async fn rotate_key(
        &self,
        key_id: &str,
        terminal_id: Option<&str>,
    ) -> Result<Vec<u8>, KmsError> {
        let entry = self
            .keys
            .get(key_id)
            .ok_or_else(|| KmsError::KeyNotFound(key_id.to_string()))?;
        let key_type = entry.metadata.key_type;
        drop(entry);

        // 旧密钥标记为过期（保留 5 分钟）
        if let Some(mut entry) = self.keys.get_mut(key_id) {
            entry.metadata.expires_at = chrono::Utc::now().timestamp() + 300;
        }

        // 生成新密钥
        let new_key_id = format!("{}_rotated_{}", key_id, chrono::Utc::now().timestamp());
        match key_type {
            KeyType::Sm4 => {
                let new_key = self.create_sm4_key(&new_key_id, terminal_id).await?;
                self.rotation_count.fetch_add(1, Ordering::Relaxed);
                Ok(new_key.to_vec())
            }
            KeyType::Sm2 => {
                let kp = self.create_sm2_keypair(&new_key_id, terminal_id).await?;
                self.rotation_count.fetch_add(1, Ordering::Relaxed);
                let mut combined = Vec::with_capacity(96);
                combined.extend_from_slice(&kp.private_key);
                combined.extend_from_slice(&kp.public_key);
                Ok(combined)
            }
            KeyType::Sm3Hmac => {
                let new_key = self.create_sm3_hmac_key(&new_key_id, terminal_id).await?;
                self.rotation_count.fetch_add(1, Ordering::Relaxed);
                Ok(new_key.to_vec())
            }
        }
    }

    /// 清理过期密钥
    pub fn cleanup_expired(&self) -> usize {
        let now = chrono::Utc::now().timestamp();
        let mut removed = 0;
        let keys_to_remove: Vec<String> = self
            .keys
            .iter()
            .filter(|entry| {
                entry.value().metadata.expires_at > 0
                    && entry.value().metadata.expires_at < now
            })
            .map(|entry| entry.key().clone())
            .collect();

        for key_id in keys_to_remove {
            if self.keys.remove(&key_id).is_some() {
                removed += 1;
            }
        }
        removed
    }

    /// 获取 KMS 统计信息
    pub fn stats(&self) -> KmsStats {
        KmsStats {
            total_keys: self.total_keys.load(Ordering::Relaxed),
            active_keys: self.keys.len() as u64,
            rotation_count: self.rotation_count.load(Ordering::Relaxed),
        }
    }

    /// 获取密钥元数据
    pub fn get_metadata(&self, key_id: &str) -> Option<KeyMetadata> {
        self.keys.get(key_id).map(|e| {
            let meta = &e.metadata;
            KeyMetadata {
                key_id: meta.key_id.clone(),
                key_type: meta.key_type,
                created_at: meta.created_at,
                expires_at: meta.expires_at,
                usage_count: e.usage_counter.load(Ordering::Relaxed),
                terminal_id: meta.terminal_id.clone(),
            }
        })
    }

    // ─── 内部方法 ───

    async fn store_key(
        &self,
        key_id: &str,
        key_type: KeyType,
        data: &[u8],
        terminal_id: Option<&str>,
    ) -> Result<(), KmsError> {
        let master = self
            .master_key
            .read()
            .await
            .ok_or(KmsError::MasterKeyNotInitialized)?;

        let iv = sm4_crypto::generate_iv();
        let encrypted = sm4_crypto::encrypt_ctr(&master, &iv, data)
            .map_err(|e| KmsError::StorageFailed(e.to_string()))?;

        let now = chrono::Utc::now().timestamp();
        let metadata = KeyMetadata {
            key_id: key_id.to_string(),
            key_type,
            created_at: now,
            expires_at: if self.default_ttl > 0 {
                now + self.default_ttl as i64
            } else {
                0
            },
            usage_count: 0,
            terminal_id: terminal_id.map(|s| s.to_string()),
        };

        self.keys.insert(
            key_id.to_string(),
            KeyEntry {
                encrypted_data: encrypted,
                iv,
                metadata,
                usage_counter: AtomicU64::new(0),
            },
        );
        self.total_keys.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    async fn get_key_data(&self, key_id: &str) -> Result<Vec<u8>, KmsError> {
        let entry = self
            .keys
            .get(key_id)
            .ok_or_else(|| KmsError::KeyNotFound(key_id.to_string()))?;

        // 检查过期
        if entry.metadata.expires_at > 0
            && entry.metadata.expires_at < chrono::Utc::now().timestamp()
        {
            return Err(KmsError::KeyExpired(key_id.to_string()));
        }

        let master = self
            .master_key
            .read()
            .await
            .ok_or(KmsError::MasterKeyNotInitialized)?;

        let data = sm4_crypto::decrypt_ctr(&master, &entry.iv, &entry.encrypted_data)
            .map_err(|e| KmsError::StorageFailed(e.to_string()))?;

        entry.usage_counter.fetch_add(1, Ordering::Relaxed);
        Ok(data)
    }
}

/// KMS 统计信息
#[derive(Debug, Clone)]
pub struct KmsStats {
    pub total_keys: u64,
    pub active_keys: u64,
    pub rotation_count: u64,
}

// ─────────────────── 单元测试 ───────────────────

#[cfg(test)]
mod tests {
    use super::*;

    async fn create_test_kms() -> KeyManagementService {
        let kms = KeyManagementService::new(3600);
        kms.init_master_key(None).await;
        kms
    }

    #[tokio::test]
    async fn test_kms_sm4_key_lifecycle() {
        let kms = create_test_kms().await;

        let key = kms.create_sm4_key("test_sm4", Some("SIM001")).await.unwrap();
        assert_eq!(key.len(), 16);

        let retrieved = kms.get_sm4_key("test_sm4").await.unwrap();
        assert_eq!(key, retrieved);

        assert!(kms.delete_key("test_sm4"));
        assert!(kms.get_sm4_key("test_sm4").await.is_err());
    }

    #[tokio::test]
    async fn test_kms_sm2_keypair_lifecycle() {
        let kms = create_test_kms().await;

        let kp = kms.create_sm2_keypair("test_sm2", None).await.unwrap();
        assert_eq!(kp.private_key.len(), 32);

        let retrieved = kms.get_sm2_keypair("test_sm2").await.unwrap();
        assert_eq!(kp.private_key, retrieved.private_key);
        assert_eq!(kp.public_key, retrieved.public_key);
    }

    #[tokio::test]
    async fn test_kms_sm3_hmac_key() {
        let kms = create_test_kms().await;

        let key = kms.create_sm3_hmac_key("test_hmac", None).await.unwrap();
        assert_eq!(key.len(), 32);

        let retrieved = kms.get_sm3_hmac_key("test_hmac").await.unwrap();
        assert_eq!(key, retrieved);
    }

    #[tokio::test]
    async fn test_kms_key_not_found() {
        let kms = create_test_kms().await;
        assert!(kms.get_sm4_key("nonexistent").await.is_err());
    }

    #[tokio::test]
    async fn test_kms_stats() {
        let kms = create_test_kms().await;

        kms.create_sm4_key("k1", None).await.unwrap();
        kms.create_sm4_key("k2", None).await.unwrap();
        kms.create_sm2_keypair("k3", None).await.unwrap();

        let stats = kms.stats();
        assert_eq!(stats.total_keys, 3);
        assert_eq!(stats.active_keys, 3);
        assert_eq!(stats.rotation_count, 0);
    }

    #[tokio::test]
    async fn test_kms_rotation() {
        let kms = create_test_kms().await;

        let _key = kms.create_sm4_key("rotatable", None).await.unwrap();
        let new_key = kms.rotate_key("rotatable", None).await.unwrap();
        assert_eq!(new_key.len(), 16);

        let stats = kms.stats();
        assert_eq!(stats.rotation_count, 1);
    }

    #[tokio::test]
    async fn test_kms_master_key_required() {
        let kms = KeyManagementService::new(3600);
        let result = kms.create_sm4_key("test", None).await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_kms_metadata() {
        let kms = create_test_kms().await;

        kms.create_sm4_key("meta_test", Some("SIM123")).await.unwrap();

        let meta = kms.get_metadata("meta_test").unwrap();
        assert_eq!(meta.key_id, "meta_test");
        assert_eq!(meta.key_type, KeyType::Sm4);
        assert_eq!(meta.terminal_id, Some("SIM123".to_string()));
        assert!(meta.expires_at > meta.created_at);
    }
}
