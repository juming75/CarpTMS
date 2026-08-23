//! 双向 TLS（mTLS）支持模块
//!
//! 在标准 TLS 之上增加客户端证书验证，用于：
//! - 设备/终端与服务端的双向认证（JT808/JT1078/GB28181 接入网关）
//! - 从客户端证书 CN/O 字段提取租户信息，实现证书级租户绑定
//!
//! ## 依赖说明
//!
//! `rustls 0.22` 与 `tokio-rustls 0.25` 已在 `Cargo.toml` 中声明：
//! ```toml
//! rustls = "0.22"
//! tokio-rustls = "0.25"
//! ```
//! 若未声明，请在 `[dependencies]` 添加上述两行（本仓已存在，无需修改）。
//!
//! ## X.509 证书解析
//!
//! 本模块实现最小化的 ASN.1 DER 解析器，从证书 Subject 字段提取
//! CN（Common Name, OID 2.5.4.3）与 O（Organization, OID 2.5.4.10），
//! 避免引入额外的 X.509 解析 crate（如 `x509-cert`）。

use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use rustls::pki_types::CertificateDer;
use rustls::server::WebPkiClientVerifier;
use rustls::RootCertStore;
use rustls::ServerConfig;
use thiserror::Error;

use crate::middleware::tenant::TenantInfo;
use crate::security::tls::{parse_cert_chain, parse_private_key};

/// mTLS 配置错误
#[derive(Debug, Error)]
pub enum MtlsError {
    /// IO 错误（证书文件读取等）
    #[error("mTLS IO 错误: {0}")]
    Io(#[from] io::Error),
    /// TLS 基础设施错误（PEM 解析等，复用 security::tls::TlsError）
    #[error("mTLS TLS 错误: {0}")]
    Tls(#[from] crate::security::tls::TlsError),
    /// rustls 配置构建失败
    #[error("rustls 配置错误: {0}")]
    Rustls(String),
    /// 客户端证书验证失败
    #[error("客户端证书验证失败: {0}")]
    ClientCertVerify(String),
    /// 证书中未找到租户信息
    #[error("证书中未找到租户标识（CN/O 均为空）")]
    NoTenantInCert,
}

/// mTLS 配置 — 服务端证书、私钥、CA 证书路径及客户端验证开关
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct MtlsConfig {
    /// 服务端证书链 PEM 文件路径
    pub server_cert_path: PathBuf,
    /// 服务端私钥 PEM 文件路径（PKCS#8）
    pub server_key_path: PathBuf,
    /// 受信任 CA 证书 PEM 文件路径（用于验证客户端证书）
    pub ca_cert_path: PathBuf,
    /// 是否强制验证客户端证书（false 时允许无证书客户端接入）
    #[serde(default = "default_verify_client")]
    pub verify_client_cert: bool,
}

fn default_verify_client() -> bool {
    true
}

impl MtlsConfig {
    /// 从文件加载 PEM 内容
    pub fn load_pem_files(&self) -> Result<(String, String, String), MtlsError> {
        let server_cert = std::fs::read_to_string(&self.server_cert_path)?;
        let server_key = std::fs::read_to_string(&self.server_key_path)?;
        let ca_cert = std::fs::read_to_string(&self.ca_cert_path)?;
        Ok((server_cert, server_key, ca_cert))
    }
}

/// 构建 rustls `ServerConfig`（启用 mTLS 客户端证书验证）
///
/// - 当 `verify_client_cert == true` 时，客户端必须提供由 `ca_cert_path` 签发的证书
/// - 当 `verify_client_cert == false` 时，允许无证书客户端接入（降级为普通 TLS）
pub fn build_rustls_server_config(config: &MtlsConfig) -> Result<Arc<ServerConfig>, MtlsError> {
    let (server_cert_pem, server_key_pem, ca_cert_pem) = config.load_pem_files()?;

    // 解析服务端证书链与私钥（复用 security::tls 已有实现）
    let server_certs = parse_cert_chain(&server_cert_pem)?;
    let server_key = parse_private_key(&server_key_pem)?;

    // 加载 CA 证书到根证书存储
    let ca_certs = parse_cert_chain(&ca_cert_pem)?;
    let mut roots = RootCertStore::empty();
    for cert in ca_certs {
        roots
            .add(cert)
            .map_err(|e| MtlsError::Rustls(format!("添加 CA 根证书失败: {e}")))?;
    }

    // 构建客户端证书验证器（rustls 0.22 要求 Arc<RootCertStore>）
    let roots = Arc::new(roots);
    let verifier = if config.verify_client_cert {
        WebPkiClientVerifier::builder(roots.clone())
            .build()
            .map_err(|e| MtlsError::Rustls(format!("构建客户端验证器失败: {e}")))?
    } else {
        WebPkiClientVerifier::builder(roots)
            .allow_unauthenticated()
            .build()
            .map_err(|e| MtlsError::Rustls(format!("构建客户端验证器失败: {e}")))?
    };

    let server_config = ServerConfig::builder()
        .with_client_cert_verifier(verifier)
        .with_single_cert(server_certs, server_key)
        .map_err(|e| MtlsError::Rustls(e.to_string()))?;

    Ok(Arc::new(server_config))
}

/// 从客户端证书中提取租户信息
///
/// 解析 X.509 证书 DER 中的 Subject 字段：
/// - **CN（Common Name）** → 租户名称来源
/// - **O（Organization）** → 备用租户名称
///
/// 租户 ID 从 CN 中解析数字部分（如 `tenant-42` → 42），
/// 无法解析时回退到默认租户 ID=1。
pub fn verify_client_cert(cert: &CertificateDer<'_>) -> Result<TenantInfo, MtlsError> {
    let der = cert.as_ref();
    let (cn, o) = extract_cn_o_from_der(der);

    let cn = cn.ok_or(MtlsError::NoTenantInCert)?;
    let tenant_name = o.unwrap_or_else(|| cn.clone());

    // 尝试从 CN 中解析数字作为租户 ID（如 "tenant-42" → 42）
    let tenant_id = cn
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .next()
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(1);

    Ok(TenantInfo {
        tenant_id,
        tenant_name,
        plan: crate::middleware::tenant::TenantPlan::default(),
        max_devices: 100,
    })
}

/// 便捷函数：从 PEM 文件加载单个证书 DER
pub fn load_cert_from_pem_file(path: &std::path::Path) -> Result<CertificateDer<'static>, MtlsError> {
    let pem = std::fs::read_to_string(path)?;
    let mut certs = parse_cert_chain(&pem)?;
    certs
        .pop()
        .ok_or(MtlsError::ClientCertVerify("PEM 文件中无证书".to_string()))
}

/// 从 DER 字节中提取 CN（OID 2.5.4.3）与 O（OID 2.5.4.10）字段值
///
/// ASN.1 OID 编码：
/// - CN: `06 03 55 04 03`
/// - O:  `06 03 55 04 0a`
///
/// 使用反向查找（rposition）定位 Subject 字段（位于 Issuer 之后），
/// 避免误取 Issuer 字段中的同名字段。
fn extract_cn_o_from_der(der: &[u8]) -> (Option<String>, Option<String>) {
    let cn_oid: &[u8] = &[0x06, 0x03, 0x55, 0x04, 0x03];
    let o_oid: &[u8] = &[0x06, 0x03, 0x55, 0x04, 0x0a];

    let cn = find_oid_value(der, cn_oid);
    let o = find_oid_value(der, o_oid);
    (cn, o)
}

/// 在 DER 字节中查找指定 OID 对应的值字符串
///
/// OID 之后紧跟 tag（12=UTF8String/13=PrintableString/16=IA5String）+ 长度 + 值
fn find_oid_value(der: &[u8], oid: &[u8]) -> Option<String> {
    // 反向查找（Subject 在 Issuer 之后，取最后一次匹配）
    let pos = der.windows(oid.len()).rposition(|w| w == oid)?;
    let value_start = pos + oid.len();

    let mut idx = value_start;
    // 跳过 0x31 (SET) 和 0x30 (SEQUENCE) 包装标签
    while idx < der.len() && (der[idx] == 0x31 || der[idx] == 0x30) {
        idx += 1;
        if idx < der.len() {
            let len_byte = der[idx] as usize;
            idx += 1;
            if len_byte > 0x80 {
                idx += len_byte & 0x7f;
            }
        }
    }

    if idx + 2 > der.len() {
        return None;
    }

    let tag = der[idx];
    let len = der[idx + 1] as usize;
    let str_start = idx + 2;

    if str_start + len > der.len() {
        return None;
    }

    // 接受常见字符串标签：UTF8String(0x0c) / PrintableString(0x0d) / IA5String(0x10) / BMPString(0x16)
    if matches!(tag, 0x0c | 0x0d | 0x10 | 0x16) {
        let bytes = &der[str_start..str_start + len];
        if tag == 0x16 {
            // BMPString (UTF-16BE)：取每两字节中的低字节做 ASCII 近似
            let ascii: String = bytes
                .chunks_exact(2)
                .map(|pair| char::from(pair[1]).to_ascii_lowercase())
                .collect();
            Some(ascii)
        } else {
            String::from_utf8(bytes.to_vec()).ok()
        }
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_find_oid_value_cn() {
        // 构造最小 DER 片段：OID(CN) + PrintableString("tenant-42")
        let mut der = vec![0x06, 0x03, 0x55, 0x04, 0x03]; // OID
        der.push(0x0d); // PrintableString tag
        der.push(0x09); // 长度=9
        der.extend_from_slice(b"tenant-42");

        let val = find_oid_value(&der, &[0x06, 0x03, 0x55, 0x04, 0x03]);
        assert_eq!(val.as_deref(), Some("tenant-42"));
    }

    #[test]
    fn test_extract_cn_o_from_der() {
        // 构造包含 CN 和 O 的 DER 片段
        let mut der = Vec::new();
        // CN
        der.extend_from_slice(&[0x06, 0x03, 0x55, 0x04, 0x03, 0x0c, 0x05]);
        der.extend_from_slice(b"acme1");
        // O
        der.extend_from_slice(&[0x06, 0x03, 0x55, 0x04, 0x0a, 0x0c, 0x03]);
        der.extend_from_slice(b"acme");

        let (cn, o) = extract_cn_o_from_der(&der);
        assert_eq!(cn.as_deref(), Some("acme1"));
        assert_eq!(o.as_deref(), Some("acme"));
    }

    #[test]
    fn test_verify_client_cert_extracts_tenant_id() {
        let mut der = Vec::new();
        der.extend_from_slice(&[0x06, 0x03, 0x55, 0x04, 0x03, 0x0c, 0x09]);
        der.extend_from_slice(b"tenant-42");
        der.extend_from_slice(&[0x06, 0x03, 0x55, 0x04, 0x0a, 0x0c, 0x05]);
        der.extend_from_slice(b"acme-co");

        let cert = CertificateDer::from(der);
        let info = verify_client_cert(&cert).expect("提取租户信息");
        assert_eq!(info.tenant_id, 42);
        assert_eq!(info.tenant_name, "acme-co");
    }

    #[test]
    fn test_verify_client_cert_no_tenant() {
        let der: Vec<u8> = vec![0x30, 0x00]; // 空 SEQUENCE
        let cert = CertificateDer::from(der);
        assert!(verify_client_cert(&cert).is_err());
    }

    #[test]
    fn test_mtls_config_default() {
        let config = MtlsConfig::default();
        assert!(config.verify_client_cert);
    }
}
