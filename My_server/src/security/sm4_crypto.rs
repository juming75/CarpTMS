//! 国密 SM4 对称加密引擎
//!
//! 基于 RustCrypto `sm4` crate 实现 GM/T 0002-2012 标准的 SM4 分组密码算法，
//! 支持 ECB / CBC / CTR 三种工作模式。
//! 用于 JT808 消息体加解密（0x0003 加密标志）、JT1078 视频帧加密、GB28181 信令保护。
//!
//! # 算法参数
//! - 密钥长度：128 位（16 字节）
//! - 分组长度：128 位（16 字节）
//! - 轮数：32 轮
//!
//! # 国标测试向量
//! ```text
//! Key       : 0123456789ABCDEFFEDCBA9876543210
//! Plaintext : 0123456789ABCDEFFEDCBA9876543210
//! Ciphertext: 681EDF34D206965E86B3E94F536E4246
//! ```

use sm4::cipher::{BlockDecrypt, BlockEncrypt, KeyInit, generic_array::GenericArray};
use thiserror::Error;

/// SM4 加密错误
#[derive(Debug, Error)]
pub enum Sm4Error {
    #[error("Invalid key length: expected 16 bytes, got {0}")]
    InvalidKeyLength(usize),

    #[error("Invalid IV length: expected 16 bytes, got {0}")]
    InvalidIvLength(usize),

    #[error("Decryption failed: invalid PKCS7 padding")]
    InvalidPadding,

    #[error("Invalid data length: must be multiple of 16, got {0}")]
    InvalidDataLength(usize),
}

/// SM4 工作模式
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sm4Mode {
    /// 电子密码本模式（JT808 消息体加密）
    Ecb,
    /// 密码分组链接模式（通用数据加密）
    Cbc,
    /// 计数器模式（流式加密 / 视频帧）
    Ctr,
}

type Sm4Cipher = sm4::Sm4;

// ─────────────────── PKCS7 填充 ───────────────────

fn pkcs7_pad(data: &[u8]) -> Vec<u8> {
    let pad_len = 16 - (data.len() % 16);
    let mut padded = data.to_vec();
    padded.extend(std::iter::repeat(pad_len as u8).take(pad_len));
    padded
}

fn pkcs7_unpad(data: &[u8]) -> Result<Vec<u8>, Sm4Error> {
    if data.is_empty() {
        return Err(Sm4Error::InvalidDataLength(0));
    }
    let pad_len = *data.last().unwrap() as usize;
    if pad_len == 0 || pad_len > 16 || data.len() < pad_len {
        return Err(Sm4Error::InvalidPadding);
    }
    for &b in &data[data.len() - pad_len..] {
        if b as usize != pad_len {
            return Err(Sm4Error::InvalidPadding);
        }
    }
    Ok(data[..data.len() - pad_len].to_vec())
}

// ─────────────────── 公开 API ───────────────────

/// SM4-ECB 加密（PKCS7 填充）
///
/// 用于 JT808 消息体加密（0x0003 加密标志，ECB 模式）
pub fn encrypt_ecb(key: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, Sm4Error> {
    if key.len() != 16 {
        return Err(Sm4Error::InvalidKeyLength(key.len()));
    }
    let cipher = Sm4Cipher::new_from_slice(key).map_err(|_| Sm4Error::InvalidKeyLength(key.len()))?;
    let padded = pkcs7_pad(plaintext);
    let mut ciphertext = Vec::with_capacity(padded.len());

    for chunk in padded.chunks_exact(16) {
        let mut block = GenericArray::clone_from_slice(chunk);
        cipher.encrypt_block(&mut block);
        ciphertext.extend_from_slice(block.as_slice());
    }

    Ok(ciphertext)
}

/// SM4-ECB 解密（PKCS7 去填充）
pub fn decrypt_ecb(key: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>, Sm4Error> {
    if key.len() != 16 {
        return Err(Sm4Error::InvalidKeyLength(key.len()));
    }
    if ciphertext.is_empty() || ciphertext.len() % 16 != 0 {
        return Err(Sm4Error::InvalidDataLength(ciphertext.len()));
    }
    let cipher = Sm4Cipher::new_from_slice(key).map_err(|_| Sm4Error::InvalidKeyLength(key.len()))?;
    let mut plaintext = Vec::with_capacity(ciphertext.len());

    for chunk in ciphertext.chunks_exact(16) {
        let mut block = GenericArray::clone_from_slice(chunk);
        cipher.decrypt_block(&mut block);
        plaintext.extend_from_slice(block.as_slice());
    }

    pkcs7_unpad(&plaintext)
}

/// SM4-CBC 加密（PKCS7 填充）
///
/// 用于通用数据加密、JT1078 视频帧加密
pub fn encrypt_cbc(key: &[u8], iv: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, Sm4Error> {
    if key.len() != 16 {
        return Err(Sm4Error::InvalidKeyLength(key.len()));
    }
    if iv.len() != 16 {
        return Err(Sm4Error::InvalidIvLength(iv.len()));
    }
    let cipher = Sm4Cipher::new_from_slice(key).map_err(|_| Sm4Error::InvalidKeyLength(key.len()))?;
    let padded = pkcs7_pad(plaintext);
    let mut ciphertext = Vec::with_capacity(padded.len());
    let mut prev: [u8; 16] = iv.try_into().unwrap();

    for chunk in padded.chunks_exact(16) {
        let mut block = [0u8; 16];
        for j in 0..16 {
            block[j] = chunk[j] ^ prev[j];
        }
        let mut ga = GenericArray::clone_from_slice(&block);
        cipher.encrypt_block(&mut ga);
        let encrypted: [u8; 16] = ga.as_slice().try_into().unwrap();
        ciphertext.extend_from_slice(&encrypted);
        prev = encrypted;
    }

    Ok(ciphertext)
}

/// SM4-CBC 解密（PKCS7 去填充）
pub fn decrypt_cbc(key: &[u8], iv: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>, Sm4Error> {
    if key.len() != 16 {
        return Err(Sm4Error::InvalidKeyLength(key.len()));
    }
    if iv.len() != 16 {
        return Err(Sm4Error::InvalidIvLength(iv.len()));
    }
    if ciphertext.is_empty() || ciphertext.len() % 16 != 0 {
        return Err(Sm4Error::InvalidDataLength(ciphertext.len()));
    }
    let cipher = Sm4Cipher::new_from_slice(key).map_err(|_| Sm4Error::InvalidKeyLength(key.len()))?;
    let mut plaintext = Vec::with_capacity(ciphertext.len());
    let mut prev: [u8; 16] = iv.try_into().unwrap();

    for chunk in ciphertext.chunks_exact(16) {
        let block: [u8; 16] = chunk.try_into().unwrap();
        let mut ga = GenericArray::clone_from_slice(&block);
        cipher.decrypt_block(&mut ga);
        let mut plain_block = [0u8; 16];
        for j in 0..16 {
            plain_block[j] = ga[j] ^ prev[j];
        }
        plaintext.extend_from_slice(&plain_block);
        prev = block;
    }

    pkcs7_unpad(&plaintext)
}

/// SM4-CTR 加密（流模式，无需填充）
///
/// 用于视频流加密、实时通信加密
pub fn encrypt_ctr(key: &[u8], iv: &[u8], data: &[u8]) -> Result<Vec<u8>, Sm4Error> {
    if key.len() != 16 {
        return Err(Sm4Error::InvalidKeyLength(key.len()));
    }
    if iv.len() != 16 {
        return Err(Sm4Error::InvalidIvLength(iv.len()));
    }
    let cipher = Sm4Cipher::new_from_slice(key).map_err(|_| Sm4Error::InvalidKeyLength(key.len()))?;
    let mut counter: [u8; 16] = iv.try_into().unwrap();
    let mut output = Vec::with_capacity(data.len());

    for chunk in data.chunks(16) {
        let mut ga = GenericArray::clone_from_slice(&counter);
        cipher.encrypt_block(&mut ga);
        for (i, &b) in chunk.iter().enumerate() {
            output.push(b ^ ga[i]);
        }
        ctr_increment(&mut counter);
    }

    Ok(output)
}

/// SM4-CTR 解密（与加密对称）
pub fn decrypt_ctr(key: &[u8], iv: &[u8], data: &[u8]) -> Result<Vec<u8>, Sm4Error> {
    encrypt_ctr(key, iv, data)
}

/// 计数器递增（大端 128 位）
fn ctr_increment(counter: &mut [u8; 16]) {
    for byte in counter.iter_mut().rev() {
        if let Some(val) = byte.checked_add(1) {
            *byte = val;
            return;
        }
        *byte = 0;
    }
}

/// 生成随机 SM4 密钥（16 字节）
pub fn generate_key() -> [u8; 16] {
    use rand::RngCore;
    let mut key = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut key);
    key
}

/// 生成随机 IV（16 字节）
pub fn generate_iv() -> [u8; 16] {
    use rand::RngCore;
    let mut iv = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut iv);
    iv
}

// ─────────────────── 单元测试 ───────────────────

#[cfg(test)]
mod tests {
    use super::*;

    /// 国标测试向量验证（GM/T 0002-2012 附录 A）
    #[test]
    fn test_sm4_ecb_national_standard_vector() {
        let key: [u8; 16] = [
            0x01, 0x23, 0x45, 0x67, 0x89, 0xAB, 0xCD, 0xEF,
            0xFE, 0xDC, 0xBA, 0x98, 0x76, 0x54, 0x32, 0x10,
        ];
        let plaintext: [u8; 16] = [
            0x01, 0x23, 0x45, 0x67, 0x89, 0xAB, 0xCD, 0xEF,
            0xFE, 0xDC, 0xBA, 0x98, 0x76, 0x54, 0x32, 0x10,
        ];
        let expected: [u8; 16] = [
            0x68, 0x1E, 0xDF, 0x34, 0xD2, 0x06, 0x96, 0x5E,
            0x86, 0xB3, 0xE9, 0x4F, 0x53, 0x6E, 0x42, 0x46,
        ];

        // 单块加密验证
        let cipher = Sm4Cipher::new_from_slice(&key).unwrap();
        let mut block = GenericArray::clone_from_slice(&plaintext);
        cipher.encrypt_block(&mut block);
        assert_eq!(&block.as_slice()[..], &expected[..], "SM4 encryption mismatch");

        // 解密验证
        cipher.decrypt_block(&mut block);
        assert_eq!(&block.as_slice()[..], &plaintext[..], "SM4 decryption mismatch");
    }

    /// 国标百万次迭代测试
    #[test]
    fn test_sm4_million_iterations() {
        let key: [u8; 16] = [
            0x01, 0x23, 0x45, 0x67, 0x89, 0xAB, 0xCD, 0xEF,
            0xFE, 0xDC, 0xBA, 0x98, 0x76, 0x54, 0x32, 0x10,
        ];
        let mut y: [u8; 16] = [
            0x01, 0x23, 0x45, 0x67, 0x89, 0xAB, 0xCD, 0xEF,
            0xFE, 0xDC, 0xBA, 0x98, 0x76, 0x54, 0x32, 0x10,
        ];
        let expected_after_1m: [u8; 16] = [
            0x59, 0x52, 0x98, 0xC7, 0xC6, 0xFD, 0x27, 0x1F,
            0x04, 0x02, 0xF8, 0x04, 0xC3, 0x3D, 0x3F, 0x66,
        ];

        let cipher = Sm4Cipher::new_from_slice(&key).unwrap();
        for _ in 0..1_000_000 {
            let mut block = GenericArray::clone_from_slice(&y);
            cipher.encrypt_block(&mut block);
            y.copy_from_slice(block.as_slice());
        }

        assert_eq!(y, expected_after_1m, "SM4 million iterations mismatch");
    }

    #[test]
    fn test_sm4_ecb_encrypt_decrypt() {
        let key = generate_key();
        let plaintext = b"Hello SM4!";

        let ciphertext = encrypt_ecb(&key, plaintext).unwrap();
        let decrypted = decrypt_ecb(&key, &ciphertext).unwrap();
        assert_eq!(decrypted, plaintext);
    }

    #[test]
    fn test_sm4_cbc_encrypt_decrypt() {
        let key = generate_key();
        let iv = generate_iv();
        let plaintext = b"CBC mode test data - CarpTMS";

        let ciphertext = encrypt_cbc(&key, &iv, plaintext).unwrap();
        let decrypted = decrypt_cbc(&key, &iv, &ciphertext).unwrap();
        assert_eq!(decrypted, plaintext);
    }

    #[test]
    fn test_sm4_ctr_encrypt_decrypt() {
        let key = generate_key();
        let iv = generate_iv();
        let plaintext = b"CTR stream mode test - no padding";

        let ciphertext = encrypt_ctr(&key, &iv, plaintext).unwrap();
        assert_eq!(ciphertext.len(), plaintext.len());

        let decrypted = decrypt_ctr(&key, &iv, &ciphertext).unwrap();
        assert_eq!(decrypted, plaintext);
    }

    #[test]
    fn test_sm4_ecb_different_iv_produces_different_cbc() {
        let key = generate_key();
        let iv1 = generate_iv();
        let iv2 = generate_iv();
        let plaintext = b"same plaintext for different IVs";

        let ct1 = encrypt_cbc(&key, &iv1, plaintext).unwrap();
        let ct2 = encrypt_cbc(&key, &iv2, plaintext).unwrap();
        assert_ne!(ct1, ct2);
    }

    #[test]
    fn test_sm4_invalid_key_length() {
        let key = [0u8; 15];
        assert!(encrypt_ecb(&key, b"test").is_err());
        assert!(encrypt_cbc(&key, &[0u8; 16], b"test").is_err());
        assert!(encrypt_ctr(&key, &[0u8; 16], b"test").is_err());
    }

    #[test]
    fn test_sm4_invalid_iv_length() {
        let key = generate_key();
        let bad_iv = [0u8; 15];
        assert!(encrypt_cbc(&key, &bad_iv, b"test").is_err());
        assert!(encrypt_ctr(&key, &bad_iv, b"test").is_err());
    }

    #[test]
    fn test_sm4_ecb_empty_input() {
        let key = generate_key();
        let ct = encrypt_ecb(&key, b"").unwrap();
        assert_eq!(ct.len(), 16);
        let pt = decrypt_ecb(&key, &ct).unwrap();
        assert!(pt.is_empty());
    }

    #[test]
    fn test_sm4_ecb_exact_block() {
        let key = generate_key();
        let plaintext = [0x42u8; 16];
        let ct = encrypt_ecb(&key, &plaintext).unwrap();
        assert_eq!(ct.len(), 32);
        let pt = decrypt_ecb(&key, &ct).unwrap();
        assert_eq!(pt.to_vec(), plaintext.to_vec());
    }

    #[test]
    fn test_sm4_cbc_decrypt_invalid_data() {
        let key = generate_key();
        let iv = generate_iv();
        assert!(decrypt_cbc(&key, &iv, &[0u8; 15]).is_err());
        assert!(decrypt_cbc(&key, &iv, &[]).is_err());
    }

    #[test]
    fn test_sm4_ctr_non_aligned() {
        let key = generate_key();
        let iv = generate_iv();
        let plaintext = b"short";
        let ct = encrypt_ctr(&key, &iv, plaintext).unwrap();
        assert_eq!(ct.len(), plaintext.len());
        let pt = decrypt_ctr(&key, &iv, &ct).unwrap();
        assert_eq!(pt, plaintext);
    }

    #[test]
    fn test_pkcs7_pad_unpad_roundtrip() {
        for len in 0..=32 {
            let data = vec![0xABu8; len];
            let padded = pkcs7_pad(&data);
            assert_eq!(padded.len() % 16, 0);
            let unpadded = pkcs7_unpad(&padded).unwrap();
            assert_eq!(unpadded, data);
        }
    }

    #[test]
    fn test_ctr_increment() {
        let mut counter = [0u8; 16];
        counter[15] = 0xFF;
        ctr_increment(&mut counter);
        assert_eq!(counter[14], 1);
        assert_eq!(counter[15], 0);

        let mut overflow = [0xFFu8; 16];
        ctr_increment(&mut overflow);
        assert_eq!(overflow, [0u8; 16]);
    }
}
