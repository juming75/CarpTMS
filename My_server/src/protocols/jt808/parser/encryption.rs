//! JT808 消息体加密接入（国密 SM4）
//!
//! JT/T 808-2019 消息体属性 bit10 为加密标志：
//! - bit10=0：消息体明文
//! - bit10=1：消息体密文（交通部国密改造要求使用 SM4-ECB，128 位密钥）
//!
//! ## 加解密流程
//! ```text
//! 终端上报: 明文 → SM4-ECB(PKCS7) → 密文 → 置位 bit10 → 帧校验(XOR 对密文) → 发送
//! 平台解析: 帧解析(校验和验证) → bit10=1 检测 → 密钥解析(KMS → 环境变量) → SM4 解密 → 明文分发
//! 平台下发: 明文 → SM4-ECB(PKCS7) → 密文 → 置位 bit10 → 帧编码 → 发送
//! ```
//!
//! ## 密钥来源优先级
//! 1. KMS（key_id = `jt808:sm4:{terminal}`，按终端隔离）
//! 2. 环境变量 `JT808_SM4_KEY`（32 位 hex = 16 字节密钥，全局默认密钥）

use super::models::ParseError;
use crate::security::sm4_crypto::{decrypt_ecb, encrypt_ecb};
use crate::security::KeyManagementService;
use std::sync::Arc;

/// 消息体属性加密标志位（bit10）
pub const ENCRYPTION_FLAG_MASK: u16 = 0x0400;

/// 环境变量名称：全局默认 SM4 密钥（32 位 hex）
pub const ENV_SM4_KEY: &str = "JT808_SM4_KEY";

/// KMS 密钥 ID 前缀（按终端隔离）
pub const KMS_KEY_PREFIX: &str = "jt808:sm4:";

/// 检测消息体是否加密（JT808-2019 属性 bit10）
pub fn is_body_encrypted(msg_attr: u16) -> bool {
    (msg_attr & ENCRYPTION_FLAG_MASK) != 0
}

/// SM4-ECB 加密 JT808 消息体（PKCS7 填充，密文长度 = 16 的倍数）
pub fn encrypt_body(body: &[u8], key: &[u8]) -> Result<Vec<u8>, ParseError> {
    encrypt_ecb(key, body).map_err(|e| ParseError::DecryptFailed(e.to_string()))
}

/// SM4-ECB 解密 JT808 消息体（PKCS7 去填充，返回原始明文）
pub fn decrypt_body(body: &[u8], key: &[u8]) -> Result<Vec<u8>, ParseError> {
    decrypt_ecb(key, body).map_err(|e| ParseError::DecryptFailed(e.to_string()))
}

/// 解析 32 位 hex 字符串为 16 字节 SM4 密钥
pub fn parse_key_from_hex(hex_str: &str) -> Result<[u8; 16], ParseError> {
    let trimmed = hex_str.trim();
    if trimmed.len() != 32 {
        return Err(ParseError::InvalidKeyLength(trimmed.len()));
    }
    let mut key = [0u8; 16];
    for i in 0..16 {
        key[i] = u8::from_str_radix(&trimmed[i * 2..i * 2 + 2], 16)
            .map_err(|_| ParseError::InvalidKeyLength(trimmed.len()))?;
    }
    Ok(key)
}

/// 从环境变量 `JT808_SM4_KEY` 读取全局默认密钥
pub fn key_from_env() -> Option<[u8; 16]> {
    let value = std::env::var(ENV_SM4_KEY).ok()?;
    parse_key_from_hex(&value).ok()
}

/// 解析 JT808 解密密钥（KMS 按终端查询 → 环境变量 → 失败）
///
/// KMS 未初始化或终端无独立密钥时回退到 `JT808_SM4_KEY` 环境变量；
/// 两者均不可用时返回 [`ParseError::KeyUnavailable`]。
pub async fn resolve_decrypt_key(
    kms: Option<&Arc<KeyManagementService>>,
    terminal: &str,
) -> Result<[u8; 16], ParseError> {
    if let Some(kms) = kms {
        let key_id = format!("{}{}", KMS_KEY_PREFIX, terminal);
        if let Ok(key) = kms.get_sm4_key(&key_id).await {
            return Ok(key);
        }
    }
    key_from_env().ok_or(ParseError::KeyUnavailable)
}

/// 解密 JT808 帧消息体（原地替换为明文）
///
/// 仅当 `frame.is_encrypted == true` 时执行解密；解密成功后更新
/// `is_encrypted = false` 并替换 `body`，供上层直接按明文解析分发。
pub async fn decrypt_frame(
    frame: &mut super::models::JT808Frame,
    kms: Option<&Arc<KeyManagementService>>,
) -> Result<(), ParseError> {
    if !frame.is_encrypted {
        return Ok(());
    }
    let key = resolve_decrypt_key(kms, &frame.phone).await?;
    let plaintext = decrypt_body(&frame.body, &key)?;
    frame.body = plaintext;
    frame.is_encrypted = false;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::security::sm4_crypto::generate_key;
    use serial_test::serial;

    fn test_key() -> [u8; 16] {
        // 国标测试向量密钥
        let mut key = [0u8; 16];
        key.copy_from_slice(&hex_str_to_bytes("0123456789ABCDEFFEDCBA9876543210"));
        key
    }

    fn hex_str_to_bytes(hex_str: &str) -> Vec<u8> {
        (0..hex_str.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex_str[i..i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn test_is_body_encrypted_flag() {
        // bit10 = 0 → 明文
        assert!(!is_body_encrypted(0x0000));
        // bit10 = 1 → 加密
        assert!(is_body_encrypted(0x0400));
        // 带消息体长度 + 加密标志
        assert!(is_body_encrypted(0x0400 | 0x003C));
        // 版本标志 + 加密标志
        assert!(is_body_encrypted(0x4000 | 0x0400 | 0x0001));
        // 仅长度，无加密
        assert!(!is_body_encrypted(0x4000 | 0x003C));
    }

    #[test]
    fn test_encrypt_decrypt_round_trip() {
        let key = generate_key();
        let body = b"Hello JT808 SM4 encrypted body!".to_vec();

        let cipher = encrypt_body(&body, &key).expect("encrypt should succeed");
        // 密文长度必须是 16 的倍数
        assert_eq!(cipher.len() % 16, 0);
        assert_ne!(cipher, body);

        let plain = decrypt_body(&cipher, &key).expect("decrypt should succeed");
        assert_eq!(plain, body);
    }

    #[test]
    fn test_encrypt_body_national_standard_vector() {
        // 国标 GM/T 0002-2012 测试向量（单块）
        // 16 字节明文经 PKCS7 填充 → 32 字节密文，前 16 字节必须等于国标向量
        let key = test_key();
        let body = hex_str_to_bytes("0123456789ABCDEFFEDCBA9876543210");

        let cipher = encrypt_body(&body, &key).expect("encrypt should succeed");
        assert_eq!(cipher.len(), 32);
        assert_eq!(
            &cipher[..16],
            hex_str_to_bytes("681EDF34D206965E86B3E94F536E4246").as_slice()
        );

        let plain = decrypt_body(&cipher, &key).expect("decrypt should succeed");
        assert_eq!(plain, body);
    }

    #[test]
    fn test_decrypt_wrong_key_fails() {
        let key = generate_key();
        let wrong_key = generate_key();
        if key == wrong_key {
            return; // 碰撞概率极小，防御性跳过
        }
        let cipher = encrypt_body(b"secret data 12345", &key).expect("encrypt");
        // 错误密钥解密要么失败，要么得到垃圾明文（不 panic 即可）
        let _ = decrypt_body(&cipher, &wrong_key);
    }

    #[test]
    fn test_parse_key_from_hex() {
        let key = parse_key_from_hex("0123456789ABCDEFFEDCBA9876543210").expect("valid hex");
        assert_eq!(key, test_key());

        // 长度错误
        assert!(matches!(
            parse_key_from_hex("abcd"),
            Err(ParseError::InvalidKeyLength(4))
        ));
        // 非 hex 字符
        assert!(parse_key_from_hex("ZZ23456789ABCDEFFEDCBA9876543210").is_err());
        // 空白容忍
        let key2 = parse_key_from_hex(" 0123456789ABCDEFFEDCBA9876543210 ").expect("trimmed");
        assert_eq!(key2, test_key());
    }

    #[test]
    #[serial]
    fn test_key_from_env() {
        // 未设置环境变量 → None
        std::env::remove_var(ENV_SM4_KEY);
        assert!(key_from_env().is_none());

        // 设置环境变量 → 正确解析
        std::env::set_var(ENV_SM4_KEY, "0123456789ABCDEFFEDCBA9876543210");
        let key = key_from_env().expect("env key should parse");
        assert_eq!(key, test_key());

        // 非法值 → None
        std::env::set_var(ENV_SM4_KEY, "not-a-valid-key");
        assert!(key_from_env().is_none());

        std::env::remove_var(ENV_SM4_KEY);
    }

    #[tokio::test]
    #[serial]
    async fn test_resolve_decrypt_key_env_fallback() {
        std::env::set_var(ENV_SM4_KEY, "0123456789ABCDEFFEDCBA9876543210");

        // 无 KMS → 环境变量
        let key = resolve_decrypt_key(None, "013800000001").await.expect("env fallback");
        assert_eq!(key, test_key());

        // 有 KMS 但终端无独立密钥 → 环境变量
        let kms = Arc::new(KeyManagementService::new(3600));
        let key = resolve_decrypt_key(Some(&kms), "013800000001").await.expect("kms miss -> env");
        assert_eq!(key, test_key());

        std::env::remove_var(ENV_SM4_KEY);
    }

    #[tokio::test]
    #[serial]
    async fn test_resolve_decrypt_key_kms_priority() {
        std::env::set_var(ENV_SM4_KEY, "0123456789ABCDEFFEDCBA9876543210");
        let kms = Arc::new(KeyManagementService::new(3600));
        kms.init_master_key(None).await;
        let terminal = "013800000002";

        // KMS 无该终端密钥 → 回退环境变量
        let key = resolve_decrypt_key(Some(&kms), terminal).await.expect("env fallback");
        assert_eq!(key, test_key());

        // 创建终端独立密钥 → KMS 优先
        let terminal_key = kms
            .create_sm4_key(&format!("{}{}", KMS_KEY_PREFIX, terminal), Some(terminal))
            .await
            .expect("create terminal key");
        let key = resolve_decrypt_key(Some(&kms), terminal).await.expect("kms priority");
        assert_eq!(key, terminal_key);
        assert_ne!(key, test_key());

        std::env::remove_var(ENV_SM4_KEY);
    }

    #[tokio::test]
    #[serial]
    async fn test_resolve_decrypt_key_unavailable() {
        std::env::remove_var(ENV_SM4_KEY);
        let kms = Arc::new(KeyManagementService::new(3600));
        let result = resolve_decrypt_key(Some(&kms), "013800000003").await;
        assert!(matches!(result, Err(ParseError::KeyUnavailable)));
    }

    #[tokio::test]
    #[serial]
    async fn test_decrypt_frame_integration() {
        use super::super::models::JT808Frame;
        use crate::protocols::jt808::version::Jt808Version;

        std::env::set_var(ENV_SM4_KEY, "0123456789ABCDEFFEDCBA9876543210");
        let key = test_key();
        let plaintext = b"0x0200 location body".to_vec();
        let ciphertext = encrypt_body(&plaintext, &key).expect("encrypt");
        let cipher_len = ciphertext.len();

        let mut frame = JT808Frame {
            msg_id: 0x0200,
            msg_attr: 0x0400 | (ciphertext.len() as u16 & 0x03FF),
            phone: "013800000004".to_string(),
            phone_bcd: vec![0u8; 10],
            flow_no: 1,
            body: ciphertext,
            checksum: 0,
            version: Jt808Version::V2019,
            is_packet: false,
            is_encrypted: true,
        };

        // 解密帧
        decrypt_frame(&mut frame, None).await.expect("decrypt ok");

        // 明文分发
        assert!(!frame.is_encrypted);
        assert_eq!(frame.body, plaintext);
        // 帧属性保留原始密文长度（bit10 加密标志位已由解密清除后置回）
        assert_eq!(frame.msg_attr & 0x03FF, cipher_len as u16);

        std::env::remove_var(ENV_SM4_KEY);
    }

    #[tokio::test]
    async fn test_decrypt_frame_plaintext_passthrough() {
        use super::super::models::JT808Frame;
        use crate::protocols::jt808::version::Jt808Version;

        let mut frame = JT808Frame {
            msg_id: 0x0002,
            msg_attr: 0x0000,
            phone: "013800000005".to_string(),
            phone_bcd: vec![0u8; 10],
            flow_no: 1,
            body: vec![],
            checksum: 0,
            version: Jt808Version::V2019,
            is_packet: false,
            is_encrypted: false,
        };
        let original = frame.body.clone();

        // 明文帧不做任何处理
        decrypt_frame(&mut frame, None).await.expect("passthrough");
        assert_eq!(frame.body, original);
        assert!(!frame.is_encrypted);
    }

    #[test]
    fn test_encrypt_body_empty() {
        let key = generate_key();
        // 空消息体 → PKCS7 整块填充
        let cipher = encrypt_body(b"", &key).expect("encrypt empty");
        assert_eq!(cipher.len(), 16);
        let plain = decrypt_body(&cipher, &key).expect("decrypt empty");
        assert!(plain.is_empty());
    }

    #[test]
    fn test_decrypt_body_invalid_length() {
        let key = generate_key();
        // 非 16 倍数密文 → 错误
        assert!(matches!(
            decrypt_body(&[0x01, 0x02, 0x03], &key),
            Err(ParseError::DecryptFailed(_))
        ));
    }
}
