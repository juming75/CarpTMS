//! SRTP 安全模块（RFC 3711 标准实现 + 国密 SM4 扩展）
//!
//! 提供：
//! - RFC 3711 §4.3 密钥推导（AES-128-CM PRF / SM4-ECB PRF，多轮扩展）
//! - RTP 载荷加密：AES-128-CM（WebRTC/GB28181 标准套件）与 SM4-CTR（国密套件）
//! - HMAC-SHA1-80/32 完整性认证 + 防重放滑动窗口（RFC 3711 §3.3.2）
//! - SRTCP 保护：整包加密 + E-bit index 追加（RFC 3711 §3.4）
//! - SDES 密钥协商（RFC 4568）：a=crypto 行生成与解析
//! - DTLS-SRTP 指纹辅助（完整 DTLS 握手在 Phase 0.3 TLS 链路接入）

use aes::cipher::{generic_array::GenericArray, BlockEncrypt, KeyInit};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use ring::hmac;
use sha2::{Digest, Sha256};

/// RTP 固定头长度
pub const RTP_HEADER_LEN: usize = 12;
/// RTCP 固定头长度
pub const RTCP_HEADER_LEN: usize = 8;
/// SDES 密钥材料长度：master_key(16) + master_salt(14)
pub const SDES_KEY_SALT_LEN: usize = 30;

/// SRTP 加密套件
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SrtpSuite {
    /// RFC 3711 默认套件：AES 计数器模式 + HMAC-SHA1-80
    AesCm128HmacSha1_80,
    /// 同上但认证截断为 32 bit
    AesCm128HmacSha1_32,
    /// 国密扩展：SM4 计数器模式 + HMAC-SHA1-80
    Sm4CtrHmacSha1_80,
}

impl SrtpSuite {
    /// 认证标签长度（字节）
    pub fn auth_tag_len(&self) -> usize {
        match self {
            SrtpSuite::AesCm128HmacSha1_80 | SrtpSuite::Sm4CtrHmacSha1_80 => 10,
            SrtpSuite::AesCm128HmacSha1_32 => 4,
        }
    }

    /// SDES (RFC 4568) 套件名称
    pub fn sdes_name(&self) -> &'static str {
        match self {
            SrtpSuite::AesCm128HmacSha1_80 => "AES_CM_128_HMAC_SHA1_80",
            SrtpSuite::AesCm128HmacSha1_32 => "AES_CM_128_HMAC_SHA1_32",
            SrtpSuite::Sm4CtrHmacSha1_80 => "SM4_CTR_HMAC_SHA1_80",
        }
    }

    /// 从 SDES 套件名称解析
    pub fn from_sdes_name(name: &str) -> Option<Self> {
        match name {
            "AES_CM_128_HMAC_SHA1_80" => Some(SrtpSuite::AesCm128HmacSha1_80),
            "AES_CM_128_HMAC_SHA1_32" => Some(SrtpSuite::AesCm128HmacSha1_32),
            "SM4_CTR_HMAC_SHA1_80" => Some(SrtpSuite::Sm4CtrHmacSha1_80),
            _ => None,
        }
    }

    /// 是否为国密 SM4 套件
    pub fn is_sm4(&self) -> bool {
        matches!(self, SrtpSuite::Sm4CtrHmacSha1_80)
    }
}

/// 对 16 字节块做分组加密（AES-128 或 SM4）
fn block_encrypt(suite: SrtpSuite, key: &[u8; 16], input: &[u8; 16]) -> [u8; 16] {
    let mut arr = GenericArray::clone_from_slice(input);
    match suite {
        SrtpSuite::AesCm128HmacSha1_80 | SrtpSuite::AesCm128HmacSha1_32 => {
            let cipher = aes::Aes128::new_from_slice(key).expect("AES-128 key must be 16 bytes");
            cipher.encrypt_block(&mut arr);
        }
        SrtpSuite::Sm4CtrHmacSha1_80 => {
            let cipher = sm4::Sm4::new_from_slice(key).expect("SM4 key must be 16 bytes");
            cipher.encrypt_block(&mut arr);
        }
    }
    let mut out = [0u8; 16];
    out.copy_from_slice(&arr);
    out
}

/// 128-bit 大端自增（CTR 计数器递增）
fn incr_be128(counter: &mut [u8; 16]) {
    for b in counter.iter_mut().rev() {
        *b = b.wrapping_add(1);
        if *b != 0 {
            break;
        }
    }
}

/// 计数器模式加解密（原地 XOR keystream），AES-CM 与 SM4-CTR 共用
fn ctr_xor(suite: SrtpSuite, key: &[u8; 16], iv: &[u8; 16], data: &mut [u8]) {
    let mut counter = *iv;
    let mut pos = 0usize;
    while pos < data.len() {
        let ks = block_encrypt(suite, key, &counter);
        let n = (data.len() - pos).min(16);
        for i in 0..n {
            data[pos + i] ^= ks[i];
        }
        incr_be128(&mut counter);
        pos += n;
    }
}

/// 常量时间比较（防时序侧信道）
fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

// ==================== RFC 3711 §4.3 密钥推导 ====================

/// SRTP KDF 标签（RFC 3711 §4.3.1）
pub const LABEL_SRTP_ENC: u8 = 0x00;
pub const LABEL_SRTP_AUTH: u8 = 0x01;
pub const LABEL_SRTP_SALT: u8 = 0x02;
pub const LABEL_SRTCP_ENC: u8 = 0x03;
pub const LABEL_SRTCP_AUTH: u8 = 0x04;
pub const LABEL_SRTCP_SALT: u8 = 0x05;

/// RFC 3711 §4.3 单轮密钥推导：
/// x = master_salt XOR (label || index)，右对齐于 112-bit salt 空间；
/// 输入块 = x*2^16 = (x || 0x0000)，再分组加密（B.3 测试向量验证）
pub fn derive_session_key(
    suite: SrtpSuite,
    master_key: &[u8; 16],
    master_salt: &[u8; 14],
    label: u8,
    index_div_kdr: u64,
) -> [u8; 16] {
    let mut x = *master_salt;
    x[7] ^= label;
    let idx = index_div_kdr.to_be_bytes();
    for i in 0..6 {
        x[8 + i] ^= idx[2 + i];
    }
    let mut input = [0u8; 16];
    input[..14].copy_from_slice(&x);
    // input[14..16] = 0x0000（x*2^16）
    block_encrypt(suite, master_key, &input)
}

/// 多块扩展推导（RFC 3711 §4.3.3 AES-CM PRF）：
/// XOR 部分不变，低 16 位计数器递增（0000, 0001, ...）
fn derive_extended(
    suite: SrtpSuite,
    master_key: &[u8; 16],
    master_salt: &[u8; 14],
    label: u8,
    len: usize,
) -> Vec<u8> {
    let mut x = *master_salt;
    x[7] ^= label;
    let mut input = [0u8; 16];
    input[..14].copy_from_slice(&x);
    let mut out = Vec::with_capacity(len);
    let mut counter = 0u16;
    while out.len() < len {
        input[14..16].copy_from_slice(&counter.to_be_bytes());
        out.extend_from_slice(&block_encrypt(suite, master_key, &input));
        counter += 1;
    }
    out.truncate(len);
    out
}

/// 会话密钥材料（RTP 方向或 RTCP 方向各一套）
#[derive(Debug, Clone)]
pub struct SrtpKeyMaterial {
    /// 加密密钥（16B）
    pub enc_key: [u8; 16],
    /// 认证密钥（20B，HMAC-SHA1 密钥）
    pub auth_key: [u8; 20],
    /// 盐（14B）
    pub salt: [u8; 14],
}

/// 从 master key/salt 推导一套会话密钥
pub fn derive_keys(
    suite: SrtpSuite,
    master_key: &[u8; 16],
    master_salt: &[u8; 14],
    srtp: bool,
) -> SrtpKeyMaterial {
    let (e, a, s) = if srtp {
        (LABEL_SRTP_ENC, LABEL_SRTP_AUTH, LABEL_SRTP_SALT)
    } else {
        (LABEL_SRTCP_ENC, LABEL_SRTCP_AUTH, LABEL_SRTCP_SALT)
    };
    let enc = derive_extended(suite, master_key, master_salt, e, 16);
    let auth = derive_extended(suite, master_key, master_salt, a, 20);
    let salt = derive_extended(suite, master_key, master_salt, s, 14);
    SrtpKeyMaterial {
        enc_key: enc[..16].try_into().expect("16 bytes"),
        auth_key: auth[..20].try_into().expect("20 bytes"),
        salt: salt[..14].try_into().expect("14 bytes"),
    }
}

// ==================== RFC 3711 SRTP 会话 ====================

/// RFC 3711 标准 SRTP 会话上下文
///
/// 一个会话绑定单一 SSRC，持有 RTP 与 RTCP 两套派生密钥。
/// - `protect_rtp` / `unprotect_rtp`：RTP 载荷加解密 + HMAC 认证 + 防重放
/// - `protect_rtcp` / `unprotect_rtcp`：SRTCP 整包保护（RFC 3711 §3.4）
///
/// 简化说明：RTP 头认证按固定 12 字节处理（CSRC/扩展头未参与认证，
/// 与既有打包器不使用 CSRC 的约束一致）。
pub struct SrtpCryptoContext {
    suite: SrtpSuite,
    rtp_keys: SrtpKeyMaterial,
    rtcp_keys: SrtpKeyMaterial,
    ssrc: u32,
    // 发送侧
    tx_roc: u32,
    tx_last_seq: Option<u16>,
    tx_rtcp_index: u32,
    // 接收侧
    rx_roc: u32,
    rx_last_seq: Option<u16>,
    rx_rtcp_index: Option<u32>,
    /// 防重放滑动窗口（RFC 3711 §3.3.2，64 bit）
    rx_window_base: u64,
    rx_window: u64,
}

impl SrtpCryptoContext {
    /// 创建 SRTP 会话上下文
    pub fn new(
        suite: SrtpSuite,
        master_key: &[u8],
        master_salt: &[u8],
        ssrc: u32,
    ) -> Result<Self, String> {
        if master_key.len() != 16 {
            return Err(format!(
                "SRTP master key must be 16 bytes, got {}",
                master_key.len()
            ));
        }
        if master_salt.len() < 14 {
            return Err(format!(
                "SRTP master salt must be at least 14 bytes, got {}",
                master_salt.len()
            ));
        }
        let mut mk = [0u8; 16];
        mk.copy_from_slice(&master_key[..16]);
        let mut ms = [0u8; 14];
        ms.copy_from_slice(&master_salt[..14]);
        Ok(Self {
            suite,
            rtp_keys: derive_keys(suite, &mk, &ms, true),
            rtcp_keys: derive_keys(suite, &mk, &ms, false),
            ssrc,
            tx_roc: 0,
            tx_last_seq: None,
            tx_rtcp_index: 0,
            rx_roc: 0,
            rx_last_seq: None,
            rx_rtcp_index: None,
            rx_window_base: 0,
            rx_window: 0,
        })
    }

    /// 当前套件
    pub fn suite(&self) -> SrtpSuite {
        self.suite
    }

    /// 会话 SSRC
    pub fn ssrc(&self) -> u32 {
        self.ssrc
    }

    /// 构造 RTP 加解密 IV（RFC 3711 §4.1.1）：
    /// IV = (k_s * 2^16) XOR (SSRC * 2^64) XOR (i * 2^16)
    fn build_rtp_iv(&self, ssrc: u32, index: u64) -> [u8; 16] {
        let mut iv = [0u8; 16];
        iv[..14].copy_from_slice(&self.rtp_keys.salt); // k_s * 2^16
        let ssrc_be = ssrc.to_be_bytes();
        for i in 0..4 {
            iv[4 + i] ^= ssrc_be[i]; // SSRC * 2^64
        }
        let idx_be = index.to_be_bytes();
        for i in 0..6 {
            iv[8 + i] ^= idx_be[2 + i]; // i * 2^16
        }
        iv
    }

    /// 构造 SRTCP IV（RFC 3711 §4.1.1 SRTCP 变体）：
    /// IV = (k_s * 2^16) XOR (SSRC * 2^64) XOR (i * 2^16)，i 为 31-bit SRTCP index
    fn build_rtcp_iv(&self, ssrc: u32, index: u32) -> [u8; 16] {
        let mut iv = [0u8; 16];
        iv[..14].copy_from_slice(&self.rtcp_keys.salt);
        let ssrc_be = ssrc.to_be_bytes();
        for i in 0..4 {
            iv[4 + i] ^= ssrc_be[i];
        }
        let idx_be = index.to_be_bytes();
        for i in 0..4 {
            iv[10 + i] ^= idx_be[i]; // 31-bit index 右对齐于 48-bit 槽位
        }
        iv
    }

    /// HMAC-SHA1 认证标签（截断至套件长度）
    fn hmac_tag(&self, auth_key: &[u8; 20], parts: &[&[u8]]) -> Vec<u8> {
        let key = hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, auth_key);
        let mut ctx = hmac::Context::with_key(&key);
        for p in parts {
            ctx.update(p);
        }
        ctx.sign().as_ref()[..self.suite.auth_tag_len()].to_vec()
    }

    /// 接收侧 ROC 猜测（RFC 3711 §3.3.1）：seq 回绕（差 > 32768）时 ROC+1
    fn update_rx_roc(&mut self, seq: u16) {
        if let Some(last) = self.rx_last_seq {
            if seq < last && (last - seq) >= 0x8000 {
                self.rx_roc = self.rx_roc.wrapping_add(1);
            }
        }
        self.rx_last_seq = Some(seq);
    }

    /// 防重放检查（RFC 3711 §3.3.2 滑动窗口）
    fn check_replay(&self, index: u64) -> Result<(), String> {
        let base = self.rx_window_base as i64;
        let diff = base - index as i64;
        if diff > 64 {
            return Err("SRTP packet too old (outside replay window)".to_string());
        }
        if diff >= 0 && diff < 64 && ((self.rx_window >> diff) & 1) == 1 {
            return Err("SRTP replay detected".to_string());
        }
        Ok(())
    }

    /// 记录已接收 index
    fn mark_replay(&mut self, index: u64) {
        if index > self.rx_window_base {
            let shift = index - self.rx_window_base;
            self.rx_window = if shift >= 64 {
                1
            } else {
                (self.rx_window << shift) | 1
            };
            self.rx_window_base = index;
        } else {
            let diff = self.rx_window_base - index;
            if diff < 64 {
                self.rx_window |= 1 << diff;
            }
        }
    }

    /// 加密 RTP 包（原地）：payload 加密 + 尾部追加认证标签
    ///
    /// 输出：[RTP头(12) || 密文 || tag]，与标准 SRTP 包格式一致
    pub fn protect_rtp(&mut self, rtp: &mut Vec<u8>) -> Result<(), String> {
        if rtp.len() < RTP_HEADER_LEN {
            return Err(format!("RTP packet too short: {} bytes", rtp.len()));
        }
        let seq = u16::from_be_bytes([rtp[2], rtp[3]]);
        let ssrc = u32::from_be_bytes([rtp[8], rtp[9], rtp[10], rtp[11]]);
        // 发送侧：seq 由打包器单调递增，回绕（差 >= 32768）时 ROC+1
        if let Some(last) = self.tx_last_seq {
            if seq < last && (last - seq) >= 0x8000 {
                self.tx_roc = self.tx_roc.wrapping_add(1);
            }
        }
        self.tx_last_seq = Some(seq);
        let index = ((self.tx_roc as u64) << 16) | seq as u64;

        let iv = self.build_rtp_iv(ssrc, index);
        ctr_xor(self.suite, &self.rtp_keys.enc_key, &iv, &mut rtp[RTP_HEADER_LEN..]);

        let roc_be = self.tx_roc.to_be_bytes();
        let tag = {
            let header = &rtp[..RTP_HEADER_LEN];
            let ciphertext = &rtp[RTP_HEADER_LEN..];
            // M = Authenticated Portion || ROC（RFC 3711 §4.2）
            self.hmac_tag(&self.rtp_keys.auth_key, &[header, ciphertext, &roc_be])
        };
        rtp.extend_from_slice(&tag);
        Ok(())
    }

    /// 解密 RTP 包（原地）：验证认证标签 → 防重放 → 解密，移除尾部 tag
    pub fn unprotect_rtp(&mut self, srtp: &mut Vec<u8>) -> Result<(), String> {
        let tag_len = self.suite.auth_tag_len();
        if srtp.len() < RTP_HEADER_LEN + tag_len {
            return Err(format!("SRTP packet too short: {} bytes", srtp.len()));
        }
        let seq = u16::from_be_bytes([srtp[2], srtp[3]]);
        let ssrc = u32::from_be_bytes([srtp[8], srtp[9], srtp[10], srtp[11]]);
        self.update_rx_roc(seq);
        let index = ((self.rx_roc as u64) << 16) | seq as u64;
        self.check_replay(index)?;

        let ciphertext = &srtp[RTP_HEADER_LEN..srtp.len() - tag_len];
        let roc_be = self.rx_roc.to_be_bytes();
        let expected =
            self.hmac_tag(&self.rtp_keys.auth_key, &[&srtp[..RTP_HEADER_LEN], ciphertext, &roc_be]);
        if !ct_eq(&expected, &srtp[srtp.len() - tag_len..]) {
            return Err("SRTP auth tag mismatch".to_string());
        }
        self.mark_replay(index);

        let payload_end = srtp.len() - tag_len;
        let iv = self.build_rtp_iv(ssrc, index);
        ctr_xor(self.suite, &self.rtp_keys.enc_key, &iv, &mut srtp[RTP_HEADER_LEN..payload_end]);
        srtp.truncate(payload_end);
        Ok(())
    }

    /// 保护 RTCP 包（RFC 3711 §3.4）：
    /// 输出：[RTCP头(8) || 密文 || SRTCP-index(4, E-bit=1) || tag]
    pub fn protect_rtcp(&mut self, rtcp: &mut Vec<u8>) -> Result<(), String> {
        if rtcp.len() < RTCP_HEADER_LEN {
            return Err(format!("RTCP packet too short: {} bytes", rtcp.len()));
        }
        let index = self.tx_rtcp_index;
        self.tx_rtcp_index = index.wrapping_add(1);
        let iv = self.build_rtcp_iv(self.ssrc, index);
        ctr_xor(self.suite, &self.rtcp_keys.enc_key, &iv, &mut rtcp[RTCP_HEADER_LEN..]);

        let idx_be = (0x8000_0000u32 | (index & 0x7FFF_FFFF)).to_be_bytes();
        let tag = self.hmac_tag(&self.rtcp_keys.auth_key, &[&rtcp[..], &idx_be]);
        rtcp.extend_from_slice(&idx_be);
        rtcp.extend_from_slice(&tag);
        Ok(())
    }

    /// 解除 SRTCP 保护：验证 tag → 解密 → 移除 index+tag
    pub fn unprotect_rtcp(&mut self, srtcp: &mut Vec<u8>) -> Result<(), String> {
        let tag_len = self.suite.auth_tag_len();
        if srtcp.len() < RTCP_HEADER_LEN + 4 + tag_len {
            return Err(format!("SRTCP packet too short: {} bytes", srtcp.len()));
        }
        let idx_off = srtcp.len() - 4 - tag_len;
        let idx_bytes: [u8; 4] = srtcp[idx_off..srtcp.len() - tag_len].try_into().expect("4 bytes");
        let index = u32::from_be_bytes(idx_bytes);
        if index & 0x8000_0000 == 0 {
            return Err("SRTCP packet not encrypted (E-bit=0)".to_string());
        }
        let index31 = index & 0x7FFF_FFFF;

        let expected = self.hmac_tag(&self.rtcp_keys.auth_key, &[&srtcp[..srtcp.len() - tag_len]]);
        if !ct_eq(&expected, &srtcp[srtcp.len() - tag_len..]) {
            return Err("SRTCP auth tag mismatch".to_string());
        }
        if let Some(last) = self.rx_rtcp_index {
            if index31 <= last {
                return Err("SRTCP replay or out-of-order packet".to_string());
            }
        }
        self.rx_rtcp_index = Some(index31);

        let iv = self.build_rtcp_iv(self.ssrc, index31);
        ctr_xor(self.suite, &self.rtcp_keys.enc_key, &iv, &mut srtcp[RTCP_HEADER_LEN..idx_off]);
        srtcp.truncate(idx_off);
        Ok(())
    }
}

// ==================== SDES 密钥协商（RFC 4568） ====================

/// SDES 协商参数
#[derive(Debug, Clone)]
pub struct SdesParams {
    /// crypto 行 tag（1-9）
    pub tag: u8,
    /// 加密套件
    pub suite: SrtpSuite,
    /// master key（16B）
    pub master_key: [u8; 16],
    /// master salt（14B）
    pub master_salt: [u8; 14],
    /// 密钥生命周期（如 "2^48"，可选）
    pub lifetime: Option<String>,
    /// MKI（可选）
    pub mki: Option<(u16, u16)>,
}

impl SdesParams {
    /// 生成 SDES crypto 行：`a=crypto:<tag> <suite> inline:<b64(key|salt)>...`
    pub fn to_sdp_line(&self) -> String {
        let key_salt: Vec<u8> = self.master_key.iter().chain(self.master_salt.iter()).copied().collect();
        let mut line = format!(
            "a=crypto:{} {} inline:{}",
            self.tag,
            self.suite.sdes_name(),
            B64.encode(&key_salt)
        );
        if let Some(l) = &self.lifetime {
            line.push('|');
            line.push_str(l);
        }
        if let Some((mki, len)) = self.mki {
            line.push_str(&format!("|{}:{}", mki, len));
        }
        line
    }

    /// 解析 SDES crypto 行（支持 `a=crypto:` 前缀与裸 `crypto:`）
    pub fn parse(line: &str) -> Result<Self, String> {
        let line = line.trim();
        let rest = line
            .strip_prefix("a=crypto:")
            .or_else(|| line.strip_prefix("crypto:"))
            .ok_or_else(|| format!("invalid SDES line: {}", line))?;
        let mut parts = rest.split_whitespace();
        let tag: u8 = parts
            .next()
            .ok_or("missing crypto tag")?
            .parse()
            .map_err(|_| "invalid crypto tag")?;
        let suite_name = parts.next().ok_or("missing crypto suite")?;
        let suite =
            SrtpSuite::from_sdes_name(suite_name).ok_or_else(|| format!("unsupported suite: {}", suite_name))?;
        let inline = parts.next().ok_or("missing inline params")?;
        let params = inline
            .strip_prefix("inline:")
            .ok_or("expected 'inline:' in SDES params")?;
        let mut sub = params.split('|');
        let key_salt_b64 = sub.next().unwrap_or("");
        let key_salt = B64
            .decode(key_salt_b64)
            .map_err(|e| format!("SDES base64 decode failed: {}", e))?;
        if key_salt.len() != SDES_KEY_SALT_LEN {
            return Err(format!(
                "SDES key+salt must be {} bytes, got {}",
                SDES_KEY_SALT_LEN,
                key_salt.len()
            ));
        }
        let mut master_key = [0u8; 16];
        master_key.copy_from_slice(&key_salt[..16]);
        let mut master_salt = [0u8; 14];
        master_salt.copy_from_slice(&key_salt[16..]);
        let lifetime = sub.next().filter(|s| !s.is_empty()).map(|s| s.to_string());
        let mki = sub
            .next()
            .filter(|s| !s.is_empty())
            .map(|s| {
                let mut it = s.split(':');
                let m = it.next().and_then(|v| v.parse::<u16>().ok()).unwrap_or(0);
                let l = it.next().and_then(|v| v.parse::<u16>().ok()).unwrap_or(0);
                (m, l)
            });
        Ok(Self {
            tag,
            suite,
            master_key,
            master_salt,
            lifetime,
            mki,
        })
    }
}

/// 生成一个随机的 SDES 协商参数（服务端/发起方用）
pub fn generate_sdes_params(suite: SrtpSuite, tag: u8) -> Result<SdesParams, String> {
    let mut key_salt = [0u8; SDES_KEY_SALT_LEN];
    rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut key_salt);
    let mut master_key = [0u8; 16];
    master_key.copy_from_slice(&key_salt[..16]);
    let mut master_salt = [0u8; 14];
    master_salt.copy_from_slice(&key_salt[16..]);
    Ok(SdesParams {
        tag,
        suite,
        master_key,
        master_salt,
        lifetime: Some("2^48".to_string()),
        mki: None,
    })
}

/// 由 SDES 参数构建会话上下文（仅本端 SSRC；对端 SSRC 需单独上下文）
pub fn context_from_sdes(params: &SdesParams, ssrc: u32) -> Result<SrtpCryptoContext, String> {
    SrtpCryptoContext::new(params.suite, &params.master_key, &params.master_salt, ssrc)
}

// ==================== DTLS-SRTP 指纹辅助 ====================

/// DTLS-SRTP 指纹工具
///
/// WebRTC 中通过 `a=fingerprint:sha-256 <hex>` 交换证书指纹，
/// 此处提供指纹生成/解析/校验；完整 DTLS 握手在 Phase 0.3 TLS 链路接入。
pub struct DtlsFingerprint;

impl DtlsFingerprint {
    /// 由证书 DER 生成 SDP 指纹行内容（`sha-256 <hex>`）
    pub fn generate(cert_der: &[u8]) -> String {
        let digest = Sha256::digest(cert_der);
        format!("sha-256 {}", hex_lower(&digest))
    }

    /// 校验指纹是否与证书匹配（大小写不敏感）
    pub fn verify(cert_der: &[u8], fingerprint: &str) -> bool {
        let fp = fingerprint.trim().to_lowercase();
        if !fp.starts_with("sha-256 ") {
            return false;
        }
        let expected = Self::generate(cert_der);
        ct_eq(expected.as_bytes(), fp.as_bytes())
    }

    /// 解析 SDP `a=fingerprint:` 行为 (算法, 指纹hex)
    pub fn parse(line: &str) -> Option<(String, String)> {
        let rest = line.trim().strip_prefix("a=fingerprint:")?;
        let (alg, hex) = rest.split_once(' ')?;
        Some((alg.to_string(), hex.to_string()))
    }
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{:02x}", b));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- KDF 向量（RFC 3711 附录 B.3）----

    /// B.3：cipher key（label 0x00）
    #[test]
    fn test_kdf_rfc3711_b3_cipher_key() {
        let mk: [u8; 16] = hex_to_arr("E1F97A0D3E018BE0D64FA32C06DE4139");
        let ms: [u8; 14] = hex_to_arr("0EC675AD498AFEEBB6960B3AABE6");
        let key = derive_session_key(SrtpSuite::AesCm128HmacSha1_80, &mk, &ms, LABEL_SRTP_ENC, 0);
        assert_eq!(hex_lower(&key), "c61e7a93744f39ee10734afe3ff7a087");
    }

    /// B.3：cipher salt（label 0x02，取前 14 字节）
    #[test]
    fn test_kdf_rfc3711_b3_cipher_salt() {
        let mk: [u8; 16] = hex_to_arr("E1F97A0D3E018BE0D64FA32C06DE4139");
        let ms: [u8; 14] = hex_to_arr("0EC675AD498AFEEBB6960B3AABE6");
        let keys = derive_keys(SrtpSuite::AesCm128HmacSha1_80, &mk, &ms, true);
        assert_eq!(hex_lower(&keys.salt), "30cbbc08863d8c85d49db34a9ae1");
    }

    /// B.3：auth key 多块推导（label 0x01，计数器递增；前 20 字节）
    #[test]
    fn test_kdf_rfc3711_b3_auth_key() {
        let mk: [u8; 16] = hex_to_arr("E1F97A0D3E018BE0D64FA32C06DE4139");
        let ms: [u8; 14] = hex_to_arr("0EC675AD498AFEEBB6960B3AABE6");
        let keys = derive_keys(SrtpSuite::AesCm128HmacSha1_80, &mk, &ms, true);
        // B.3 auth key 前 20 字节 = block0(16B) + block1 前 4B
        assert_eq!(
            hex_lower(&keys.auth_key),
            "cebe321f6ff7716b6fd4ab49af256a156d38baa4"
        );
    }

    /// B.2：AES-CM keystream 向量（SSRC=0, ROC=0, SEQ=0 → IV = salt*2^16）
    #[test]
    fn test_keystream_rfc3711_b2() {
        let key: [u8; 16] = hex_to_arr("2B7E151628AED2A6ABF7158809CF4F3C");
        // Session Salt（已移位）：salt(14B) 占高 112 位，低 16 位为 0
        let iv: [u8; 16] = hex_to_arr("F0F1F2F3F4F5F6F7F8F9FAFBFCFD0000");
        // block 0：计数器 IV
        let ks0 = block_encrypt(SrtpSuite::AesCm128HmacSha1_80, &key, &iv);
        assert_eq!(hex_lower(&ks0), "e03ead0935c95e80e166b16dd92b4eb4");
        // block 1：计数器 IV+1
        let mut iv1 = iv;
        incr_be128(&mut iv1);
        let ks1 = block_encrypt(SrtpSuite::AesCm128HmacSha1_80, &key, &iv1);
        assert_eq!(hex_lower(&ks1), "d23513162b02d0f72a43a2fe4a5f97ab");
        // ctr_xor 对零缓冲应产出 keystream
        let mut buf = [0u8; 32];
        ctr_xor(SrtpSuite::AesCm128HmacSha1_80, &key, &iv, &mut buf);
        assert_eq!(hex_lower(&buf), "e03ead0935c95e80e166b16dd92b4eb4d23513162b02d0f72a43a2fe4a5f97ab");
    }

    // ---- RTP 加解密 ----

    #[test]
    fn test_rtp_roundtrip() {
        let mk = [0x2Bu8; 16];
        let ms = [0xF9u8; 14];
        let mut tx = SrtpCryptoContext::new(SrtpSuite::AesCm128HmacSha1_80, &mk, &ms, 0x1234).unwrap();
        let mut rx = SrtpCryptoContext::new(SrtpSuite::AesCm128HmacSha1_80, &mk, &ms, 0x1234).unwrap();

        for seq in [0u16, 1, 2, 1000, 65535, 0] {
            let mut pkt = build_rtp(seq, 0x1234, b"hello srtp payload");
            let plain = pkt.clone();
            tx.protect_rtp(&mut pkt).unwrap();
            assert!(pkt.len() == plain.len() + 10, "tag appended");
            assert_ne!(&pkt[12..pkt.len() - 10], &plain[12..], "payload encrypted");
            rx.unprotect_rtp(&mut pkt).unwrap();
            assert_eq!(pkt, plain, "roundtrip must restore plaintext");
        }
    }

    #[test]
    fn test_rtp_tamper_rejected() {
        let mk = [0x2Bu8; 16];
        let ms = [0xF9u8; 14];
        let mut tx = SrtpCryptoContext::new(SrtpSuite::AesCm128HmacSha1_80, &mk, &ms, 0x1234).unwrap();
        let mut rx = SrtpCryptoContext::new(SrtpSuite::AesCm128HmacSha1_80, &mk, &ms, 0x1234).unwrap();
        let mut pkt = build_rtp(7, 0x1234, b"secret video data");
        tx.protect_rtp(&mut pkt).unwrap();
        // 篡改密文
        pkt[12] ^= 0xFF;
        assert!(rx.unprotect_rtp(&mut pkt).is_err(), "tampered payload must fail auth");
        // 篡改 tag
        let mut pkt2 = build_rtp(8, 0x1234, b"other data");
        tx.protect_rtp(&mut pkt2).unwrap();
        let last = pkt2.len() - 1;
        pkt2[last] ^= 0x01;
        assert!(rx.unprotect_rtp(&mut pkt2).is_err(), "tampered tag must fail auth");
    }

    #[test]
    fn test_wrong_key_rejected() {
        let mk_a = [0x2Bu8; 16];
        let mk_b = [0x3Cu8; 16];
        let ms = [0xF9u8; 14];
        let mut tx = SrtpCryptoContext::new(SrtpSuite::AesCm128HmacSha1_80, &mk_a, &ms, 0x1234).unwrap();
        let mut rx = SrtpCryptoContext::new(SrtpSuite::AesCm128HmacSha1_80, &mk_b, &ms, 0x1234).unwrap();
        let mut pkt = build_rtp(1, 0x1234, b"key mismatch");
        tx.protect_rtp(&mut pkt).unwrap();
        assert!(rx.unprotect_rtp(&mut pkt).is_err());
    }

    #[test]
    fn test_replay_rejected() {
        let mk = [0x2Bu8; 16];
        let ms = [0xF9u8; 14];
        let mut tx = SrtpCryptoContext::new(SrtpSuite::AesCm128HmacSha1_80, &mk, &ms, 0x1234).unwrap();
        let mut rx = SrtpCryptoContext::new(SrtpSuite::AesCm128HmacSha1_80, &mk, &ms, 0x1234).unwrap();
        let mut pkt = build_rtp(42, 0x1234, b"once only");
        tx.protect_rtp(&mut pkt).unwrap();
        let mut dup = pkt.clone();
        rx.unprotect_rtp(&mut pkt).unwrap();
        assert!(rx.unprotect_rtp(&mut dup).is_err(), "replay must be rejected");
        // 超老窗口的包（index 差 > 64）也拒绝
        let mut old = build_rtp(1, 0x1234, b"too old");
        tx.protect_rtp(&mut old).unwrap();
        for s in 43..110u16 {
            let mut p = build_rtp(s, 0x1234, b"filler");
            tx.protect_rtp(&mut p).unwrap();
            rx.unprotect_rtp(&mut p).unwrap();
        }
        assert!(rx.unprotect_rtp(&mut old).is_err(), "old packet outside window must be rejected");
    }

    #[test]
    fn test_roc_rollover() {
        let mk = [0x2Bu8; 16];
        let ms = [0xF9u8; 14];
        let mut tx = SrtpCryptoContext::new(SrtpSuite::AesCm128HmacSha1_80, &mk, &ms, 0x5678).unwrap();
        let mut rx = SrtpCryptoContext::new(SrtpSuite::AesCm128HmacSha1_80, &mk, &ms, 0x5678).unwrap();
        for seq in [65534u16, 65535, 0, 1, 2] {
            let mut pkt = build_rtp(seq, 0x5678, b"rollover test");
            let plain = pkt.clone();
            tx.protect_rtp(&mut pkt).unwrap();
            rx.unprotect_rtp(&mut pkt).unwrap();
            assert_eq!(pkt, plain, "seq {} roundtrip failed", seq);
        }
        assert_eq!(tx.tx_roc, 1, "tx ROC must roll once");
        assert_eq!(rx.rx_roc, 1, "rx ROC must roll once");
    }

    #[test]
    fn test_sm4_roundtrip() {
        let mk = [0x2Bu8; 16];
        let ms = [0xF9u8; 14];
        let mut tx = SrtpCryptoContext::new(SrtpSuite::Sm4CtrHmacSha1_80, &mk, &ms, 0xABCD).unwrap();
        let mut rx = SrtpCryptoContext::new(SrtpSuite::Sm4CtrHmacSha1_80, &mk, &ms, 0xABCD).unwrap();
        let mut pkt = build_rtp(9, 0xABCD, b"sm4 srtp payload");
        let plain = pkt.clone();
        tx.protect_rtp(&mut pkt).unwrap();
        assert_eq!(pkt.len(), plain.len() + 10);
        rx.unprotect_rtp(&mut pkt).unwrap();
        assert_eq!(pkt, plain);
        // SM4 与 AES 密文应不同
        let mut tx_aes = SrtpCryptoContext::new(SrtpSuite::AesCm128HmacSha1_80, &mk, &ms, 0xABCD).unwrap();
        let mut pkt_aes = build_rtp(9, 0xABCD, b"sm4 srtp payload");
        tx_aes.protect_rtp(&mut pkt_aes).unwrap();
        assert_ne!(&pkt_aes[12..pkt_aes.len() - 10], &pkt[12..pkt.len() - 10]);
    }

    // ---- SRTCP ----

    #[test]
    fn test_srtcp_roundtrip() {
        let mk = [0x2Bu8; 16];
        let ms = [0xF9u8; 14];
        let mut tx = SrtpCryptoContext::new(SrtpSuite::AesCm128HmacSha1_80, &mk, &ms, 0x1111).unwrap();
        let mut rx = SrtpCryptoContext::new(SrtpSuite::AesCm128HmacSha1_80, &mk, &ms, 0x1111).unwrap();
        let mut sr = build_sr(0x1111, 100, 2000, 50, 12345);
        let plain = sr.clone();
        tx.protect_rtcp(&mut sr).unwrap();
        assert_eq!(sr.len(), plain.len() + 4 + 10, "index+tag appended");
        // E-bit 必须为 1
        let idx_off = sr.len() - 10 - 4;
        assert_ne!(sr[idx_off] & 0x80, 0, "E-bit must be set");
        rx.unprotect_rtcp(&mut sr).unwrap();
        assert_eq!(sr, plain, "SRTCP roundtrip must restore plaintext");
    }

    #[test]
    fn test_srtcp_tamper_and_replay_rejected() {
        let mk = [0x2Bu8; 16];
        let ms = [0xF9u8; 14];
        let mut tx = SrtpCryptoContext::new(SrtpSuite::AesCm128HmacSha1_80, &mk, &ms, 0x2222).unwrap();
        let mut rx = SrtpCryptoContext::new(SrtpSuite::AesCm128HmacSha1_80, &mk, &ms, 0x2222).unwrap();
        let mut sr = build_sr(0x2222, 1, 2, 3, 4);
        tx.protect_rtcp(&mut sr).unwrap();
        let mut dup = sr.clone();
        // 篡改
        sr[8] ^= 0x01;
        assert!(rx.unprotect_rtcp(&mut sr).is_err(), "tampered SRTCP must fail");
        // 正常接收后重放同一包必须拒绝
        rx.unprotect_rtcp(&mut dup).unwrap();
        assert!(rx.unprotect_rtcp(&mut dup).is_err(), "replayed SRTCP must be rejected");
        // 更新的 index 正常接受
        let mut sr2 = build_sr(0x2222, 1, 2, 3, 4);
        tx.protect_rtcp(&mut sr2).unwrap();
        rx.unprotect_rtcp(&mut sr2).expect("newer SRTCP index must be accepted");
    }

    // ---- SDES ----

    #[test]
    fn test_sdes_generate_parse_roundtrip() {
        let params = generate_sdes_params(SrtpSuite::AesCm128HmacSha1_80, 1).unwrap();
        let line = params.to_sdp_line();
        assert!(line.starts_with("a=crypto:1 AES_CM_128_HMAC_SHA1_80 inline:"));
        let parsed = SdesParams::parse(&line).unwrap();
        assert_eq!(parsed.tag, params.tag);
        assert_eq!(parsed.suite, params.suite);
        assert_eq!(parsed.master_key, params.master_key);
        assert_eq!(parsed.master_salt, params.master_salt);
        assert_eq!(parsed.lifetime, params.lifetime);
    }

    #[test]
    fn test_sdes_parse_bad_inputs() {
        assert!(SdesParams::parse("a=crypto:1 BOGUS_SUITE inline:AAAA").is_err());
        assert!(SdesParams::parse("not a crypto line").is_err());
        // base64 长度错误（非 30 字节）
        assert!(SdesParams::parse("a=crypto:1 AES_CM_128_HMAC_SHA1_80 inline:AAAA").is_err());
    }

    #[test]
    fn test_sdes_sm4_negotiation() {
        let params = generate_sdes_params(SrtpSuite::Sm4CtrHmacSha1_80, 2).unwrap();
        let line = params.to_sdp_line();
        assert!(line.contains("SM4_CTR_HMAC_SHA1_80"));
        let parsed = SdesParams::parse(&line).unwrap();
        assert_eq!(parsed.suite, SrtpSuite::Sm4CtrHmacSha1_80);
        // 用协商结果构建 SM4 会话并加解密
        let mut a = context_from_sdes(&params, 0xA1).unwrap();
        let mut b = context_from_sdes(&parsed, 0xB2).unwrap();
        let mut pkt = build_rtp(3, 0xA1, b"sdes sm4");
        a.protect_rtp(&mut pkt).unwrap();
        b.unprotect_rtp(&mut pkt).unwrap();
        assert_eq!(&pkt[12..], b"sdes sm4");
    }

    // ---- DTLS 指纹 ----

    #[test]
    fn test_fingerprint_roundtrip() {
        let der = b"fake-cert-der-1234567890";
        let fp = DtlsFingerprint::generate(der);
        assert!(fp.starts_with("sha-256 "));
        assert!(DtlsFingerprint::verify(der, &fp));
        assert!(!DtlsFingerprint::verify(b"other-der", &fp));
        // SDP 行解析
        let line = format!("a=fingerprint:{}", fp);
        let (alg, hex) = DtlsFingerprint::parse(&line).expect("parse");
        assert_eq!(alg, "sha-256");
        assert_eq!(hex, fp.strip_prefix("sha-256 ").unwrap());
    }

    // ---- 工具 ----

    fn hex_to_arr<const N: usize>(hex: &str) -> [u8; N] {
        assert_eq!(hex.len(), N * 2, "hex length");
        let mut out = [0u8; N];
        for i in 0..N {
            out[i] = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap();
        }
        out
    }

    fn build_rtp(seq: u16, ssrc: u32, payload: &[u8]) -> Vec<u8> {
        let mut pkt = Vec::with_capacity(12 + payload.len());
        pkt.push(0x80); // V=2, P=0, X=0, CC=0
        pkt.push(0x60); // M=0, PT=96
        pkt.extend_from_slice(&seq.to_be_bytes());
        pkt.extend_from_slice(&0u32.to_be_bytes()); // timestamp
        pkt.extend_from_slice(&ssrc.to_be_bytes());
        pkt.extend_from_slice(payload);
        pkt
    }

    fn build_sr(ssrc: u32, ntp_sec: u32, ntp_frac: u32, rtp_ts: u32, pkt_count: u32) -> Vec<u8> {
        // RTCP SR：header(8) + sender info(20)
        let mut pkt = Vec::with_capacity(28);
        pkt.push(0x80); // V=2, P=0, RC=0
        pkt.push(200); // SR
        pkt.push(0); // length 占位
        pkt.push(6); // (28/4 - 1) = 6
        pkt.extend_from_slice(&ssrc.to_be_bytes());
        pkt.extend_from_slice(&ntp_sec.to_be_bytes());
        pkt.extend_from_slice(&ntp_frac.to_be_bytes());
        pkt.extend_from_slice(&rtp_ts.to_be_bytes());
        pkt.extend_from_slice(&pkt_count.to_be_bytes());
        pkt.extend_from_slice(&0u32.to_be_bytes()); // octet count
        pkt
    }
}
