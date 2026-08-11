//! / 安全密钥管理模块 — 永不 panic 版

use base64::Engine;
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::env;
use std::error::Error;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tracing::{info, warn};

fn default_instant() -> Instant {
    Instant::now()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecretVersion {
    pub version: u64,
    pub secret: String,
    #[serde(skip, default = "default_instant")]
    pub created_at: Instant,
    #[serde(skip)]
    pub expires_at: Option<Instant>,
    pub is_active: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SecretType {
    JwtSecret,
    JwtRefreshSecret,
    ApiInternalKey,
    TerminalAuthKey,
    EncryptionKey,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeyRotationConfig {
    pub auto_rotate: bool,
    pub rotation_period: Duration,
    pub transition_window: Duration,
    pub keep_versions: usize,
}
impl Default for KeyRotationConfig {
    fn default() -> Self {
        Self {
            auto_rotate: false,
            rotation_period: Duration::from_secs(86400 * 30),
            transition_window: Duration::from_secs(3600 * 24),
            keep_versions: 5,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SecretConfig {
    pub jwt_secret: String,
    pub jwt_refresh_secret: String,
    pub api_internal_key: String,
    pub terminal_auth_key: String,
    pub encryption_key: String,
    pub database_url: String,
    pub redis_url: String,
}

fn env_or(key: &str, dev_default: &str) -> String {
    env::var(key)
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| dev_default.to_string())
}

impl Default for SecretConfig {
    fn default() -> Self {
        // P1: 从不 panic，生产缺失由 validate_production_config() 拦截
        Self {
            jwt_secret: env_or("JWT_SECRET", "dev_only_jwt_secret_do_not_use_in_production"),
            jwt_refresh_secret: env_or(
                "JWT_REFRESH_SECRET",
                "dev_only_jwt_refresh_secret_do_not_use_in_production",
            ),
            api_internal_key: env_or(
                "API_INTERNAL_KEY",
                "dev_only_api_key_do_not_use_in_production",
            ),
            terminal_auth_key: env_or(
                "TERMINAL_AUTH_KEY",
                "dev_only_terminal_auth_key_do_not_use_in_production",
            ),
            encryption_key: env_or(
                "ENCRYPTION_KEY",
                "dev_only_encryption_key_do_not_use_in_production",
            ),
            database_url: env_or(
                "DATABASE_URL",
                "postgres://user:pass@localhost:5432/carptms_db",
            ),
            redis_url: env_or("REDIS_URL", "redis://localhost:6379"),
        }
    }
}

impl SecretConfig {
    pub fn load_from_env() -> Result<Self, Box<dyn Error>> {
        let config = Self::default();
        config.validate()?;
        Ok(config)
    }
    pub fn validate(&self) -> Result<(), Box<dyn Error>> {
        let is_production = env::var("PRODUCTION_MODE")
            .map(|v| v == "true")
            .unwrap_or(false);
        if is_production {
            self.validate_production_secrets()?
        } else {
            self.validate_dev_secrets()?
        }
        Ok(())
    }
    fn validate_production_secrets(&self) -> Result<(), Box<dyn Error>> {
        if self.jwt_secret.len() < 64 {
            return Err("JWT_SECRET must be >= 64 chars in production".into());
        }
        if self.jwt_refresh_secret.len() < 64 {
            return Err("JWT_REFRESH_SECRET must be >= 64 chars".into());
        }
        if self.encryption_key.len() != 64 {
            return Err("ENCRYPTION_KEY must be 64 hex chars".into());
        }
        if self.jwt_secret.contains("dev_only") {
            return Err("Cannot use dev JWT_SECRET in production".into());
        }
        info!("Production secrets validated");
        Ok(())
    }
    fn validate_dev_secrets(&self) -> Result<(), Box<dyn Error>> {
        if self.jwt_secret.contains("dev_only") {
            warn!("Using dev JWT secret - NOT for production");
        }
        if self.jwt_secret.len() < 32 {
            warn!("JWT_SECRET length < 32");
        }
        Ok(())
    }
    pub fn masked_info(&self) -> String {
        let prefix = &self.jwt_secret[..4.min(self.jwt_secret.len())];
        let db = self.database_url.split('@').next_back().unwrap_or("***");
        format!("jwt_secret: {}***, db_url: {}", prefix, db)
    }
}

pub fn validate_production_config() -> Result<(), String> {
    let is_production = env::var("APP_ENV").unwrap_or_default() == "production"
        || env::var("PRODUCTION_MODE").unwrap_or_default() == "true";
    if !is_production {
        info!("Development mode - skipping production config validation");
        return Ok(());
    }
    let mut errors: Vec<String> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();

    // ===== 安全关键项：校验不通过直接阻塞启动 =====
    let jwt = env::var("JWT_SECRET").unwrap_or_default();
    if jwt.is_empty() || jwt.contains("dev_only") || jwt.len() < 64 {
        errors.push("JWT_SECRET must be set, not contain dev values, >= 64 chars".into());
    }
    let db = env::var("DATABASE_URL_PRODUCTION")
        .or_else(|_| env::var("DATABASE_URL"))
        .unwrap_or_default();
    if db.is_empty() || db.contains(":123@") {
        errors.push("DATABASE_URL_PRODUCTION must be set and not use weak passwords".into());
    }
    let enc = env::var("ENCRYPTION_KEY").unwrap_or_default();
    if enc.is_empty() || enc.contains("dev_only") || enc.len() != 64 {
        errors.push("ENCRYPTION_KEY must be 64 hex chars".into());
    }
    if env::var("CORS_ALLOWED_ORIGINS").unwrap_or_default() == "*" {
        errors.push("CORS wildcard forbidden in production".into());
    }

    // ===== 非阻塞项：单机部署允许省略，仅记录WARN =====
    //   - DB_READ_URL_PRODUCTION 省略时，读请求默认走写库即可
    let read = env::var("DB_READ_URL_PRODUCTION")
        .or_else(|_| env::var("DB_READ_URL"))
        .unwrap_or_default();
    if read.is_empty() {
        warnings.push(
            "DB_READ_URL_PRODUCTION not set; read queries routed to write DB (single-node OK)"
                .into(),
        );
    }
    //   - Redis Sentinel: 单机部署用单实例Redis即可，无需哨兵
    let sn = env::var("REDIS_SENTINEL_ADDRS").unwrap_or_default();
    let sm = env::var("REDIS_SENTINEL_MASTER_NAME").unwrap_or_default();
    if sn.is_empty() || sm.is_empty() {
        warnings.push(
            "Redis Sentinel not configured; using standalone single-node Redis (single-node OK)"
                .into(),
        );
    }
    //   - TLS_ENABLED: 信管局备案期间，使用HTTP + 8082端口，HTTPS暂未启用
    if !env::var("TLS_ENABLED")
        .map(|v| v == "true")
        .unwrap_or(false)
    {
        warnings.push(
            "TLS_ENABLED=false; serving over plain HTTP (acceptable during ICP filing)".into(),
        );
    }

    // 输出WARN警告（无论是否有errors）
    for w in &warnings {
        tracing::warn!("[PROD-VALIDATE-WARN] {}", w);
    }

    if !errors.is_empty() {
        // 有安全/硬性错误：输出ERROR并终止
        for e in &errors {
            tracing::error!("[PROD-VALIDATE-ERR] {}", e);
        }
        Err(format!(
            "Production config validation failed:\n  errors: {}\n  warnings: {}",
            errors.join("\n          "),
            warnings.join("\n            ")
        ))
    } else {
        info!(
            "Production config validation PASSED ({} non-blocking warnings)",
            warnings.len()
        );
        Ok(())
    }
}

struct SecretVersionStore {
    versions: VecDeque<SecretVersion>,
    current_version: u64,
}

impl SecretVersionStore {
    fn new(initial: String) -> Self {
        let mut v = VecDeque::new();
        v.push_back(SecretVersion {
            version: 1,
            secret: initial,
            created_at: Instant::now(),
            expires_at: None,
            is_active: true,
        });
        Self {
            versions: v,
            current_version: 1,
        }
    }
    fn add_version(&mut self, secret: String, cfg: &KeyRotationConfig) -> u64 {
        if let Some(v) = self.versions.back_mut() {
            v.is_active = false;
            v.expires_at = Some(Instant::now() + cfg.transition_window);
        }
        self.current_version += 1;
        self.versions.push_back(SecretVersion {
            version: self.current_version,
            secret,
            created_at: Instant::now(),
            expires_at: None,
            is_active: true,
        });
        while self.versions.len() > cfg.keep_versions {
            self.versions.pop_front();
        }
        self.current_version
    }
    fn active(&self) -> Option<&SecretVersion> {
        self.versions.iter().find(|v| v.is_active)
    }
    fn valid(&self) -> Vec<&SecretVersion> {
        let now = Instant::now();
        self.versions
            .iter()
            .filter(|v| v.expires_at.is_none_or(|e| e > now))
            .collect()
    }
    fn get(&self, version: u64) -> Option<&SecretVersion> {
        self.versions.iter().find(|v| v.version == version)
    }
}

pub struct SecretManager {
    config: SecretConfig,
    stores: Arc<RwLock<std::collections::HashMap<SecretType, SecretVersionStore>>>,
    rotation_cfg: Arc<RwLock<KeyRotationConfig>>,
    last_rot: Arc<RwLock<std::collections::HashMap<SecretType, Instant>>>,
}

impl SecretManager {
    pub fn new() -> Result<Self, Box<dyn Error>> {
        let config = SecretConfig::load_from_env()?;
        let mut stores = std::collections::HashMap::new();
        let types = [
            SecretType::JwtSecret,
            SecretType::JwtRefreshSecret,
            SecretType::ApiInternalKey,
            SecretType::TerminalAuthKey,
            SecretType::EncryptionKey,
        ];
        let keys = [
            &config.jwt_secret,
            &config.jwt_refresh_secret,
            &config.api_internal_key,
            &config.terminal_auth_key,
            &config.encryption_key,
        ];
        for (i, t) in types.iter().enumerate() {
            stores.insert(*t, SecretVersionStore::new(keys[i].clone()));
        }
        let mut last = std::collections::HashMap::new();
        for t in &types {
            last.insert(*t, Instant::now());
        }
        info!("SecretManager initialized: {}", config.masked_info());
        Ok(Self {
            config,
            stores: Arc::new(RwLock::new(stores)),
            rotation_cfg: Arc::new(RwLock::new(KeyRotationConfig::default())),
            last_rot: Arc::new(RwLock::new(last)),
        })
    }
    pub fn jwt_secret(&self) -> &str {
        &self.config.jwt_secret
    }
    pub fn jwt_refresh_secret(&self) -> &str {
        &self.config.jwt_refresh_secret
    }
    pub fn api_key(&self) -> &str {
        &self.config.api_internal_key
    }
    pub fn terminal_auth_key(&self) -> &str {
        &self.config.terminal_auth_key
    }
    pub fn encryption_key(&self) -> &str {
        &self.config.encryption_key
    }
    pub fn database_url(&self) -> &str {
        &self.config.database_url
    }
    pub fn redis_url(&self) -> &str {
        &self.config.redis_url
    }
    pub fn set_rotation_cfg(&self, cfg: KeyRotationConfig) {
        if let Ok(mut r) = self.rotation_cfg.write() {
            *r = cfg;
        }
    }
    pub fn get_rotation_cfg(&self) -> KeyRotationConfig {
        self.rotation_cfg
            .read()
            .map(|g| g.clone())
            .unwrap_or_default()
    }
    pub fn generate_secure_key(len: usize) -> Result<String, Box<dyn Error + Send + Sync>> {
        let mut b = vec![0u8; len];
        OsRng.fill_bytes(&mut b);
        Ok(base64::engine::general_purpose::STANDARD.encode(&b))
    }
    pub fn rotate_secret(&self, t: SecretType) -> Result<u64, Box<dyn Error + Send + Sync>> {
        let cfg = self.get_rotation_cfg();
        let new = match t {
            SecretType::EncryptionKey => {
                let mut b = [0u8; 32];
                OsRng.fill_bytes(&mut b);
                hex::encode(b)
            },
            _ => Self::generate_secure_key(64)?,
        };
        let ver = {
            let mut stores = self.stores.write().map_err(|e| e.to_string())?;
            let s = stores.get_mut(&t).ok_or("unknown secret type")?;
            s.add_version(new, &cfg)
        };
        if let Ok(mut lr) = self.last_rot.write() {
            lr.insert(t, Instant::now());
        }
        info!("Secret rotated: {:?} version={}", t, ver);
        Ok(ver)
    }
    pub fn get_active_secret(&self, t: SecretType) -> Option<String> {
        self.stores
            .read()
            .ok()?
            .get(&t)?
            .active()
            .map(|v| v.secret.clone())
    }
    pub fn get_all_valid_secrets(&self, t: SecretType) -> Vec<String> {
        self.stores
            .read()
            .ok()
            .map(|s| {
                s.get(&t)
                    .map(|st| st.valid().into_iter().map(|v| v.secret.clone()).collect())
                    .unwrap_or_default()
            })
            .unwrap_or_default()
    }
    pub fn get_secret_version(&self, t: SecretType, ver: u64) -> Option<String> {
        self.stores
            .read()
            .ok()?
            .get(&t)?
            .get(ver)
            .map(|v| v.secret.clone())
    }
    pub fn get_secret_versions(&self, t: SecretType) -> Vec<SecretVersion> {
        self.stores
            .read()
            .ok()
            .map(|s| {
                s.get(&t)
                    .map(|st| st.versions.iter().cloned().collect())
                    .unwrap_or_default()
            })
            .unwrap_or_default()
    }
    pub fn check_and_rotate(&self, t: SecretType) -> Result<bool, Box<dyn Error + Send + Sync>> {
        let cfg = self.get_rotation_cfg();
        if !cfg.auto_rotate {
            return Ok(false);
        }
        let last = self.last_rot.read().map_err(|e| e.to_string())?;
        if Instant::now().duration_since(*last.get(&t).ok_or("missing last rotation time")?)
            >= cfg.rotation_period
        {
            self.rotate_secret(t)?;
            return Ok(true);
        }
        Ok(false)
    }
    pub fn check_and_rotate_all(
        &self,
    ) -> Result<Vec<(SecretType, u64)>, Box<dyn Error + Send + Sync>> {
        let mut r = Vec::new();
        for &t in &[
            SecretType::JwtSecret,
            SecretType::JwtRefreshSecret,
            SecretType::ApiInternalKey,
            SecretType::TerminalAuthKey,
            SecretType::EncryptionKey,
        ] {
            if self.check_and_rotate(t)? {
                if let Some(ver) = self.get_secret_versions(t).last().map(|v| v.version) {
                    r.push((t, ver));
                }
            }
        }
        Ok(r)
    }
    pub fn get_current_version(&self, t: SecretType) -> Option<u64> {
        self.stores
            .read()
            .ok()?
            .get(&t)?
            .active()
            .map(|v| v.version)
    }
}

impl Default for SecretManager {
    fn default() -> Self {
        match Self::new() {
            Ok(m) => m,
            Err(e) => {
                tracing::error!("SecretManager init failed: {}", e);
                SecretManager {
                    config: SecretConfig::default(),
                    stores: Arc::new(RwLock::new(std::collections::HashMap::new())),
                    rotation_cfg: Arc::new(RwLock::new(KeyRotationConfig::default())),
                    last_rot: Arc::new(RwLock::new(std::collections::HashMap::new())),
                }
            },
        }
    }
}

pub fn get_env_string(key: &str, default: &str) -> String {
    env::var(key).unwrap_or_else(|_| default.to_string())
}
pub fn get_env_optional(key: &str) -> Option<String> {
    env::var(key).ok().filter(|s| !s.is_empty())
}
pub fn get_env_int(key: &str, default: i64) -> i64 {
    env::var(key)
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(default)
}
pub fn get_env_bool(key: &str, default: bool) -> bool {
    env::var(key)
        .ok()
        .map(|s| s.to_lowercase() == "true" || s == "1")
        .unwrap_or(default)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn test_env_string() {
        assert_eq!(get_env_string("NONEXIST_12345", "x"), "x");
    }
    #[test]
    fn test_env_int() {
        assert_eq!(get_env_int("NONEXIST_12345", 42), 42);
    }
    #[test]
    fn test_env_bool() {
        assert!(get_env_bool("NONEXIST_12345", true));
    }
    #[test]
    fn test_default() {
        assert!(!SecretConfig::default().jwt_secret.is_empty());
    }
    #[test]
    fn test_masked() {
        assert!(SecretConfig::default().masked_info().contains("***"));
    }
    #[test]
    fn test_manager() {
        let m = SecretManager::new();
        assert!(m.is_ok());
    }
    #[test]
    fn test_active() {
        let m = SecretManager::new().unwrap();
        assert!(m.get_active_secret(SecretType::JwtSecret).is_some());
    }
    #[test]
    fn test_initial_ver() {
        assert_eq!(
            SecretManager::new()
                .unwrap()
                .get_current_version(SecretType::JwtSecret),
            Some(1)
        );
    }
    #[test]
    fn test_rotate() {
        let m = SecretManager::new().unwrap();
        let orig = m.get_active_secret(SecretType::JwtSecret).unwrap();
        let v1 = m.get_current_version(SecretType::JwtSecret).unwrap();
        let v2 = m.rotate_secret(SecretType::JwtSecret).unwrap();
        assert_eq!(v2, v1 + 1);
        let n = m.get_active_secret(SecretType::JwtSecret).unwrap();
        assert_ne!(orig, n);
    }
    #[test]
    fn test_rotate_key() {
        let k1 = SecretManager::generate_secure_key(32).unwrap();
        let k2 = SecretManager::generate_secure_key(32).unwrap();
        assert_ne!(k1, k2);
    }
}
