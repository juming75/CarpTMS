//! 国密 SM3 哈希摘要引擎
//!
//! 实现 GM/T 0004-2012 标准的 SM3 密码杂凑算法。
//! 用于消息完整性校验、数字签名、密钥派生，替代 MD5/SHA-1 用于安全场景。
//!
//! # 算法参数
//! - 输入：任意长度消息
//! - 输出：256 位（32 字节）杂凑值
//! - 分组长度：512 位（64 字节）
//!
//! # 国标测试向量
//! ```text
//! 输入 "abc":
//! SM3 = 66C7F0F462EEEDD9D1F2D46BDC10E4E24167C4875CF2F7A2297DA02B8F4BA8E0
//!
//! 输入 "abcd" 重复 16 次 (64 字节):
//! SM3 = DEBE9FF92275B8A138604889C18E5A4D6FDB70E5387E5765293DCBA39C0C5732
//! ```

/// SM3 初始值 IV
const IV: [u32; 8] = [
    0x7380_166F, 0x4914_B2B9, 0x1724_42D7, 0xDA8A_0600,
    0xA96F_30BC, 0x1631_38AA, 0xE38D_EE4D, 0xB0FB_0E4E,
];

/// 常量 T_j
const T0: u32 = 0x79CC_4519; // j ∈ [0, 15]
const T1: u32 = 0x7A87_9D8A; // j ∈ [16, 63]

/// 循环左移
#[inline]
const fn rotl(x: u32, n: u32) -> u32 {
    let n = n % 32;
    if n == 0 { x } else { (x << n) | (x >> (32 - n)) }
}

/// 布尔函数 FF_j
#[inline]
fn ff(x: u32, y: u32, z: u32, j: usize) -> u32 {
    if j < 16 {
        x ^ y ^ z
    } else {
        (x & y) | (x & z) | (y & z)
    }
}

/// 布尔函数 GG_j
#[inline]
fn gg(x: u32, y: u32, z: u32, j: usize) -> u32 {
    if j < 16 {
        x ^ y ^ z
    } else {
        (x & y) | (!x & z)
    }
}

/// 置换函数 P0
#[inline]
fn p0(x: u32) -> u32 {
    x ^ rotl(x, 9) ^ rotl(x, 17)
}

/// 置换函数 P1
#[inline]
fn p1(x: u32) -> u32 {
    x ^ rotl(x, 15) ^ rotl(x, 23)
}

/// SM3 哈希计算器
pub struct Sm3Hasher {
    /// 当前杂凑值（256 位）
    v: [u32; 8],
    /// 缓冲区（512 位分组）
    buffer: [u8; 64],
    /// 缓冲区已用字节数
    buf_len: usize,
    /// 已处理总字节数（用于填充）
    total_len: u64,
}

impl Sm3Hasher {
    /// 创建新的 SM3 哈希计算器
    pub fn new() -> Self {
        Self {
            v: IV,
            buffer: [0u8; 64],
            buf_len: 0,
            total_len: 0,
        }
    }

    /// 追加数据
    pub fn update(&mut self, data: &[u8]) {
        self.total_len += data.len() as u64;
        let mut offset = 0;

        // 如果缓冲区有剩余，先填满 64 字节
        if self.buf_len > 0 {
            let need = 64 - self.buf_len;
            let take = data.len().min(need);
            self.buffer[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            offset = take;

            if self.buf_len == 64 {
                let block = self.buffer;
                self.compress(&block);
                self.buf_len = 0;
            }
        }

        // 处理完整的 64 字节块
        while offset + 64 <= data.len() {
            let block: [u8; 64] = data[offset..offset + 64].try_into().unwrap();
            self.compress(&block);
            offset += 64;
        }

        // 剩余数据存入缓冲区
        if offset < data.len() {
            let remaining = data.len() - offset;
            self.buffer[..remaining].copy_from_slice(&data[offset..]);
            self.buf_len = remaining;
        }
    }

    /// 计算并返回最终杂凑值（消耗 self）
    pub fn finalize(mut self) -> [u8; 32] {
        self.finalize_inner();
        let mut result = [0u8; 32];
        for (i, &word) in self.v.iter().enumerate() {
            result[i * 4..(i + 1) * 4].copy_from_slice(&word.to_be_bytes());
        }
        result
    }

    /// 计算并返回最终杂凑值（不消耗 self，重置后可继续追加）
    pub fn finalize_reset(&mut self) -> [u8; 32] {
        self.finalize_inner();
        let mut result = [0u8; 32];
        for (i, &word) in self.v.iter().enumerate() {
            result[i * 4..(i + 1) * 4].copy_from_slice(&word.to_be_bytes());
        }
        // 重置状态
        self.v = IV;
        self.buffer = [0u8; 64];
        self.buf_len = 0;
        self.total_len = 0;
        result
    }

    fn finalize_inner(&mut self) {
        let bit_len = self.total_len * 8;

        // 填充 1 位 + 0 位 + 64 位长度
        self.buffer[self.buf_len] = 0x80;
        self.buf_len += 1;

        if self.buf_len > 56 {
            // 当前块不够放长度，需要两个块
            for i in self.buf_len..64 {
                self.buffer[i] = 0;
            }
            let block = self.buffer;
            self.compress(&block);
            self.buf_len = 0;
        }

        // 填充至 56 字节
        for i in self.buf_len..56 {
            self.buffer[i] = 0;
        }

        // 写入 64 位消息长度（大端）
        self.buffer[56..64].copy_from_slice(&bit_len.to_be_bytes());
        let block = self.buffer;
        self.compress(&block);
    }

    /// 压缩函数：处理一个 512 位消息块
    fn compress(&mut self, block: &[u8; 64]) {
        // 消息扩展：生成 W[0..67] 和 W'[0..63]
        let mut w = [0u32; 68];
        let mut w_prime = [0u32; 64];

        // W[0..15] 直接来自消息块
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }

        // W[16..67] 扩展
        for j in 16..68 {
            w[j] = p1(w[j - 16] ^ w[j - 9] ^ rotl(w[j - 3], 15))
                ^ rotl(w[j - 13], 7)
                ^ w[j - 6];
        }

        // W'[0..63]
        for j in 0..64 {
            w_prime[j] = w[j] ^ w[j + 4];
        }

        // 压缩
        let mut a = self.v[0];
        let mut b = self.v[1];
        let mut c = self.v[2];
        let mut d = self.v[3];
        let mut e = self.v[4];
        let mut f = self.v[5];
        let mut g = self.v[6];
        let mut h = self.v[7];

        for j in 0..64 {
            let tj = if j < 16 { T0 } else { T1 };
            let ss1 = rotl(rotl(a, 12).wrapping_add(e).wrapping_add(rotl(tj, j as u32 % 32)), 7);
            let ss2 = ss1 ^ rotl(a, 12);

            let tt1 = ff(a, b, c, j).wrapping_add(d).wrapping_add(ss2).wrapping_add(w_prime[j]);
            let tt2 = gg(e, f, g, j).wrapping_add(h).wrapping_add(ss1).wrapping_add(w[j]);

            d = c;
            c = rotl(b, 9);
            b = a;
            a = tt1;
            h = g;
            g = rotl(f, 19);
            f = e;
            e = p0(tt2);
        }

        self.v[0] ^= a;
        self.v[1] ^= b;
        self.v[2] ^= c;
        self.v[3] ^= d;
        self.v[4] ^= e;
        self.v[5] ^= f;
        self.v[6] ^= g;
        self.v[7] ^= h;
    }
}

impl Default for Sm3Hasher {
    fn default() -> Self {
        Self::new()
    }
}

// ─────────────────── 便捷函数 ───────────────────

/// 计算 SM3 杂凑值
///
/// ```
/// use carptms::security::sm3_hash::sm3;
/// let hash = sm3(b"abc");
/// assert_eq!(
///     hex::encode(hash),
///     "66c7f0f462eeedd9d1f2d46bdc10e4e24167c4875cf2f7a2297da02b8f4ba8e0"
/// );
/// ```
pub fn sm3(data: &[u8]) -> [u8; 32] {
    let mut hasher = Sm3Hasher::new();
    hasher.update(data);
    hasher.finalize()
}

/// 计算 SM3 杂凑值并返回十六进制字符串
pub fn sm3_hex(data: &[u8]) -> String {
    hex::encode(sm3(data))
}

/// SM3-HMAC 消息认证码
///
/// 用于 JT808 加密消息完整性校验
pub fn sm3_hmac(key: &[u8], data: &[u8]) -> [u8; 32] {
    const BLOCK_SIZE: usize = 64;

    // 密钥预处理
    let mut key_block = [0u8; BLOCK_SIZE];
    if key.len() > BLOCK_SIZE {
        let h = sm3(key);
        key_block[..32].copy_from_slice(&h);
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }

    // ipad / opad
    let mut ipad = [0x36u8; BLOCK_SIZE];
    let mut opad = [0x5Cu8; BLOCK_SIZE];
    for i in 0..BLOCK_SIZE {
        ipad[i] ^= key_block[i];
        opad[i] ^= key_block[i];
    }

    // HMAC = SM3(opad || SM3(ipad || message))
    let mut inner = Sm3Hasher::new();
    inner.update(&ipad);
    inner.update(data);
    let inner_hash = inner.finalize();

    let mut outer = Sm3Hasher::new();
    outer.update(&opad);
    outer.update(&inner_hash);
    outer.finalize()
}

// ─────────────────── 单元测试 ───────────────────

#[cfg(test)]
mod tests {
    use super::*;

    /// 国标测试向量 1: "abc"
    #[test]
    fn test_sm3_abc() {
        let hash = sm3(b"abc");
        let expected = "66c7f0f462eeedd9d1f2d46bdc10e4e24167c4875cf2f7a2297da02b8f4ba8e0";
        assert_eq!(hex::encode(hash), expected);
    }

    /// 国标测试向量 2: "abcd" 重复 16 次
    #[test]
    fn test_sm3_abcd_16times() {
        let input = b"abcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcd";
        let hash = sm3(input);
        let expected = "debe9ff92275b8a138604889c18e5a4d6fdb70e5387e5765293dcba39c0c5732";
        assert_eq!(hex::encode(hash), expected);
    }

    /// 空消息
    #[test]
    fn test_sm3_empty() {
        let hash = sm3(b"");
        let expected = "1ab21d8355cfa17f8e61194831e81a8f22bec8c728fefb747ed035eb5082aa2b";
        assert_eq!(hex::encode(hash), expected);
    }

    /// 增量计算与一次性计算结果一致
    #[test]
    fn test_sm3_incremental() {
        let data = b"Hello, SM3 hash algorithm!";

        let one_shot = sm3(data);

        let mut hasher = Sm3Hasher::new();
        hasher.update(&data[..10]);
        hasher.update(&data[10..20]);
        hasher.update(&data[20..]);
        let incremental = hasher.finalize();

        assert_eq!(one_shot, incremental);
    }

    /// finalize_reset 可继续使用
    #[test]
    fn test_sm3_finalize_reset() {
        let mut hasher = Sm3Hasher::new();
        hasher.update(b"abc");
        let h1 = hasher.finalize_reset();
        assert_eq!(hex::encode(h1), hex::encode(sm3(b"abc")));

        hasher.update(b"def");
        let h2 = hasher.finalize();
        assert_eq!(hex::encode(h2), hex::encode(sm3(b"def")));
    }

    /// SM3-HMAC 基本功能
    #[test]
    fn test_sm3_hmac_basic() {
        let mac = sm3_hmac(b"secret_key", b"hello world");
        assert_eq!(mac.len(), 32);

        // 相同输入产生相同 MAC
        let mac2 = sm3_hmac(b"secret_key", b"hello world");
        assert_eq!(mac, mac2);

        // 不同密钥产生不同 MAC
        let mac3 = sm3_hmac(b"other_key", b"hello world");
        assert_ne!(mac, mac3);

        // 不同数据产生不同 MAC
        let mac4 = sm3_hmac(b"secret_key", b"hello rust");
        assert_ne!(mac, mac4);
    }

    /// SM3-HMAC 长密钥（> 64 字节会先哈希）
    #[test]
    fn test_sm3_hmac_long_key() {
        let long_key = vec![0xAAu8; 128];
        let mac = sm3_hmac(&long_key, b"test data");
        assert_eq!(mac.len(), 32);
    }

    /// 单字节消息
    #[test]
    fn test_sm3_single_byte() {
        let hash = sm3(&[0x00]);
        assert_eq!(hash.len(), 32);
        // 确保不同输入产生不同输出
        assert_ne!(hash, sm3(&[0x01]));
    }

    /// 恰好 55 字节（填充边界：不需要额外块）
    #[test]
    fn test_sm3_55_bytes() {
        let data = vec![0x42u8; 55];
        let hash = sm3(&data);
        assert_eq!(hash.len(), 32);
    }

    /// 恰好 56 字节（填充边界：需要额外块）
    #[test]
    fn test_sm3_56_bytes() {
        let data = vec![0x42u8; 56];
        let hash = sm3(&data);
        assert_eq!(hash.len(), 32);
    }

    /// 恰好 64 字节（一个完整分组）
    #[test]
    fn test_sm3_64_bytes() {
        let data = vec![0x42u8; 64];
        let hash = sm3(&data);
        assert_eq!(hash.len(), 32);
    }

    /// 大消息（1MB）
    #[test]
    fn test_sm3_large_message() {
        let data = vec![0xABu8; 1024 * 1024];
        let hash = sm3(&data);
        assert_eq!(hash.len(), 32);
    }

    /// sm3_hex 返回正确格式
    #[test]
    fn test_sm3_hex_format() {
        let hex_str = sm3_hex(b"abc");
        assert_eq!(hex_str.len(), 64);
        assert!(hex_str.chars().all(|c| c.is_ascii_hexdigit()));
    }
}
