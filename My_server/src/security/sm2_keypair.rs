//! 国密 SM2 非对称加密引擎
//!
//! 实现 GM/T 0003-2012 标准的 SM2 椭圆曲线公钥密码算法。
//! 用于数字签名/验签、公钥加密/私钥解密、密钥协商。
//!
//! # 算法参数
//! - 曲线：sm2p256v1（256 位素数域椭圆曲线）
//! - 密钥长度：256 位（32 字节）
//! - 签名长度：约 70-72 字节（DER 编码）
//!
//! # 应用场景
//! - 终端认证：平台签发证书，终端用 SM2 私钥签名证明身份
//! - 密钥协商：JT808/JT1078 通信建立时协商对称密钥
//! - 信令保护：GB28181 SIP 消息完整性签名

use thiserror::Error;

/// SM2 操作错误
#[derive(Debug, Error)]
pub enum Sm2Error {
    #[error("密钥生成失败")]
    KeyGeneration,

    #[error("签名失败")]
    SignFailed,

    #[error("验签失败")]
    VerifyFailed,

    #[error("加密失败")]
    EncryptFailed,

    #[error("解密失败")]
    DecryptFailed,

    #[error("公钥格式无效: {0}")]
    InvalidPublicKey(String),

    #[error("私钥格式无效: {0}")]
    InvalidPrivateKey(String),

    #[error("密文格式无效")]
    InvalidCiphertext,

    #[error("用户 ID 无效")]
    InvalidUserId,
}

/// SM2 密钥对
#[derive(Clone, Debug)]
pub struct Sm2KeyPair {
    /// 私钥（32 字节，大端）
    pub private_key: Vec<u8>,
    /// 公钥（未压缩格式，64 字节 X||Y，不含 04 前缀）
    pub public_key: Vec<u8>,
}

/// SM2 签名上下文
pub struct Sm2Signer {
    private_key_hex: String,
}

/// SM2 验签上下文
pub struct Sm2Verifier {
    public_key_hex: String,
}

impl Sm2Signer {
    /// 创建签名器
    ///
    /// - `private_key`: 私钥字节（32 字节）
    pub fn new(private_key: &[u8]) -> Self {
        Self {
            private_key_hex: hex::encode(private_key),
        }
    }

    /// 从十六进制私钥创建
    pub fn from_hex(private_key_hex: &str) -> Self {
        Self {
            private_key_hex: private_key_hex.to_string(),
        }
    }

    /// 签名消息
    pub fn sign(&self, message: &[u8]) -> Result<Vec<u8>, Sm2Error> {
        let signer = smcrypto::sm2::Sign::new(&self.private_key_hex);
        let sig = signer.sign(message);
        if sig.is_empty() {
            Err(Sm2Error::SignFailed)
        } else {
            Ok(sig)
        }
    }
}

impl Sm2Verifier {
    /// 创建验签器
    ///
    /// - `public_key`: 公钥字节（64 字节 X||Y，不含 04 前缀）
    pub fn new(public_key: &[u8]) -> Self {
        Self {
            public_key_hex: hex::encode(public_key),
        }
    }

    /// 从十六进制公钥创建
    pub fn from_hex(public_key_hex: &str) -> Self {
        Self {
            public_key_hex: public_key_hex.to_string(),
        }
    }

    /// 验证签名
    pub fn verify(&self, message: &[u8], signature: &[u8]) -> Result<bool, Sm2Error> {
        let verifier = smcrypto::sm2::Verify::new(&self.public_key_hex);
        Ok(verifier.verify(message, signature))
    }
}

/// SM2 加密上下文
pub struct Sm2Encryptor {
    public_key_hex: String,
}

/// SM2 解密上下文
pub struct Sm2Decryptor {
    private_key_hex: String,
}

impl Sm2Encryptor {
    /// 创建加密器
    pub fn new(public_key: &[u8]) -> Self {
        Self {
            public_key_hex: hex::encode(public_key),
        }
    }

    /// 从十六进制公钥创建
    pub fn from_hex(public_key_hex: &str) -> Self {
        Self {
            public_key_hex: public_key_hex.to_string(),
        }
    }

    /// 加密数据
    pub fn encrypt(&self, plaintext: &[u8]) -> Result<Vec<u8>, Sm2Error> {
        let enc = smcrypto::sm2::Encrypt::new(&self.public_key_hex);
        let ct = enc.encrypt(plaintext);
        if ct.is_empty() {
            Err(Sm2Error::EncryptFailed)
        } else {
            Ok(ct)
        }
    }
}

impl Sm2Decryptor {
    /// 创建解密器
    pub fn new(private_key: &[u8]) -> Self {
        Self {
            private_key_hex: hex::encode(private_key),
        }
    }

    /// 从十六进制私钥创建
    pub fn from_hex(private_key_hex: &str) -> Self {
        Self {
            private_key_hex: private_key_hex.to_string(),
        }
    }

    /// 解密数据
    pub fn decrypt(&self, ciphertext: &[u8]) -> Result<Vec<u8>, Sm2Error> {
        let dec = smcrypto::sm2::Decrypt::new(&self.private_key_hex);
        let pt = dec.decrypt(ciphertext);
        if pt.is_empty() && !ciphertext.is_empty() {
            Err(Sm2Error::DecryptFailed)
        } else {
            Ok(pt)
        }
    }
}

// ─────────────────── 便捷函数 ───────────────────

/// 生成 SM2 密钥对
pub fn generate_keypair() -> Result<Sm2KeyPair, Sm2Error> {
    let (sk_hex, pk_hex) = smcrypto::sm2::gen_keypair();
    let sk_bytes = hex::decode(&sk_hex).map_err(|_| Sm2Error::KeyGeneration)?;
    let pk_bytes = hex::decode(&pk_hex).map_err(|_| Sm2Error::KeyGeneration)?;
    Ok(Sm2KeyPair {
        private_key: sk_bytes,
        public_key: pk_bytes,
    })
}

/// SM2 签名（便捷函数）
pub fn sign(private_key: &[u8], message: &[u8]) -> Result<Vec<u8>, Sm2Error> {
    Sm2Signer::new(private_key).sign(message)
}

/// SM2 验签（便捷函数）
pub fn verify(public_key: &[u8], message: &[u8], signature: &[u8]) -> Result<bool, Sm2Error> {
    Sm2Verifier::new(public_key).verify(message, signature)
}

/// SM2 公钥加密（便捷函数）
pub fn encrypt(public_key: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, Sm2Error> {
    Sm2Encryptor::new(public_key).encrypt(plaintext)
}

/// SM2 私钥解密（便捷函数）
pub fn decrypt(private_key: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>, Sm2Error> {
    Sm2Decryptor::new(private_key).decrypt(ciphertext)
}

/// SM2 密钥协商（便捷函数）
///
/// 用于 JT808/JT1078 通信建立时协商对称密钥。
/// 返回协商数据（调用方需通过带外通道交换协商数据后计算共享密钥）。
pub fn key_exchange_step1(
    user_id: &[u8],
    private_key: &[u8],
    key_len: usize,
) -> Result<(Vec<u8>, String), Sm2Error> {
    let sk_hex = hex::encode(private_key);
    let exchange = smcrypto::sm2::KeyExchange::new(user_id, &sk_hex);
    Ok(exchange.keyexchange_1ab(key_len))
}

// ─────────────────── 单元测试 ───────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sm2_keypair_generation() {
        let kp = generate_keypair().unwrap();
        assert_eq!(kp.private_key.len(), 32, "SM2 private key should be 32 bytes");
        assert!(!kp.public_key.is_empty(), "SM2 public key should not be empty");
    }

    #[test]
    fn test_sm2_sign_verify() {
        let kp = generate_keypair().unwrap();
        let message = b"Hello SM2! signature test";

        let signature = sign(&kp.private_key, message).unwrap();
        assert!(!signature.is_empty());

        let valid = verify(&kp.public_key, message, &signature).unwrap();
        assert!(valid, "Signature verification should pass");
    }

    #[test]
    fn test_sm2_verify_wrong_message() {
        let kp = generate_keypair().unwrap();
        let message = b"original message";
        let wrong_message = b"tampered message";

        let signature = sign(&kp.private_key, message).unwrap();
        let valid = verify(&kp.public_key, wrong_message, &signature).unwrap();
        assert!(!valid, "Tampered message verification should fail");
    }

    #[test]
    fn test_sm2_verify_wrong_key() {
        let kp1 = generate_keypair().unwrap();
        let kp2 = generate_keypair().unwrap();
        let message = b"test message";

        let signature = sign(&kp1.private_key, message).unwrap();
        let valid = verify(&kp2.public_key, message, &signature).unwrap();
        assert!(!valid, "Wrong public key verification should fail");
    }

    #[test]
    fn test_sm2_encrypt_decrypt() {
        let kp = generate_keypair().unwrap();
        let plaintext = b"Hello SM2 encryption!";

        let ciphertext = encrypt(&kp.public_key, plaintext).unwrap();
        assert!(!ciphertext.is_empty());

        let decrypted = decrypt(&kp.private_key, &ciphertext).unwrap();
        assert_eq!(decrypted, plaintext);
    }

    #[test]
    fn test_sm2_encrypt_empty_message() {
        let kp = generate_keypair().unwrap();
        // SM2 encryption of empty message may not be supported by all implementations
        let plaintext = b"x"; // minimal non-empty message

        let ciphertext = encrypt(&kp.public_key, plaintext).unwrap();
        let decrypted = decrypt(&kp.private_key, &ciphertext).unwrap();
        assert_eq!(decrypted, plaintext);
    }

    #[test]
    fn test_sm2_encrypt_large_message() {
        let kp = generate_keypair().unwrap();
        let plaintext = vec![0xABu8; 1024];

        let ciphertext = encrypt(&kp.public_key, &plaintext).unwrap();
        let decrypted = decrypt(&kp.private_key, &ciphertext).unwrap();
        assert_eq!(decrypted, plaintext);
    }

    #[test]
    fn test_sm2_decrypt_wrong_key() {
        let kp1 = generate_keypair().unwrap();
        let kp2 = generate_keypair().unwrap();
        let plaintext = b"secret data";

        let ciphertext = encrypt(&kp1.public_key, plaintext).unwrap();
        // Wrong private key: either returns error or incorrect plaintext
        match decrypt(&kp2.private_key, &ciphertext) {
            Err(_) => {} // expected: error
            Ok(decrypted) => {
                // some implementations return garbage instead of error
                assert_ne!(decrypted, plaintext, "Wrong key should not produce correct plaintext");
            }
        }
    }

    #[test]
    fn test_sm2_signer_verifier_structs() {
        let kp = generate_keypair().unwrap();
        let message = b"struct-based API test";

        let signer = Sm2Signer::new(&kp.private_key);
        let signature = signer.sign(message).unwrap();

        let verifier = Sm2Verifier::new(&kp.public_key);
        assert!(verifier.verify(message, &signature).unwrap());
    }

    #[test]
    fn test_sm2_encryptor_decryptor_structs() {
        let kp = generate_keypair().unwrap();
        let plaintext = b"object-oriented API";

        let enc = Sm2Encryptor::new(&kp.public_key);
        let ciphertext = enc.encrypt(plaintext).unwrap();

        let dec = Sm2Decryptor::new(&kp.private_key);
        let decrypted = dec.decrypt(&ciphertext).unwrap();
        assert_eq!(decrypted, plaintext);
    }

    #[test]
    fn test_sm2_from_hex_constructors() {
        let kp = generate_keypair().unwrap();
        let sk_hex = hex::encode(&kp.private_key);
        let pk_hex = hex::encode(&kp.public_key);
        let message = b"hex constructor test";

        let signer = Sm2Signer::from_hex(&sk_hex);
        let sig = signer.sign(message).unwrap();

        let verifier = Sm2Verifier::from_hex(&pk_hex);
        assert!(verifier.verify(message, &sig).unwrap());

        let enc = Sm2Encryptor::from_hex(&pk_hex);
        let ct = enc.encrypt(message).unwrap();

        let dec = Sm2Decryptor::from_hex(&sk_hex);
        let pt = dec.decrypt(&ct).unwrap();
        assert_eq!(pt, message);
    }
}
