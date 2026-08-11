//! TLS 传输安全基础设施（Phase 0.3：TLS 全链路）
//!
//! 为 JT808 TCP 网关与 GB28181 SIP 服务器提供统一的 TLS 能力：
//! - rustls `ServerConfig` 构建（TLS 1.2 + 1.3，ring provider）
//! - PEM 证书/私钥解析（不引入 rustls-pemfile，手工解析 PEM 块）
//! - 自签名证书生成（rcgen，仅用于测试与本地开发）
//! - TLCP 模式占位：rustls 不支持 SM2/SM4 国密套件（RFC 8998 / GM/T 0024），
//!   真正落地 TLCP 需引入 GmSSL/OpenSSL 绑定，本模块仅保留配置入口并显式报错
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::Engine as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::ServerConfig;

/// TLS 配置错误
#[derive(Debug)]
pub enum TlsError {
    /// PEM 内容无有效证书块
    NoCertificates,
    /// PEM 内容无有效私钥块
    NoPrivateKey,
    /// base64 解码失败
    BadBase64(String),
    /// IO 错误（证书文件读取等）
    Io(io::Error),
    /// rustls 配置错误
    Rustls(String),
    /// TLCP（国密 TLS）暂不支持：rustls 无 SM2 密钥交换与 SM4 套件实现，
    /// 需引入 GmSSL/OpenSSL 绑定后实现
    TlcpNotSupported,
}

impl std::fmt::Display for TlsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoCertificates => write!(f, "PEM 内容中没有找到 CERTIFICATE 块"),
            Self::NoPrivateKey => write!(f, "PEM 内容中没有找到 PRIVATE KEY 块"),
            Self::BadBase64(msg) => write!(f, "PEM base64 解码失败: {msg}"),
            Self::Io(e) => write!(f, "TLS IO 错误: {e}"),
            Self::Rustls(msg) => write!(f, "rustls 配置错误: {msg}"),
            Self::TlcpNotSupported => write!(
                f,
                "TLCP 国密 TLS 暂不支持：rustls 未实现 SM2/SM4 套件，需引入 GmSSL/OpenSSL"
            ),
        }
    }
}

impl std::error::Error for TlsError {}

impl From<io::Error> for TlsError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

/// TLS 协议模式
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum TlsMode {
    /// 标准 TLS 1.2/1.3（rustls）
    #[default]
    Standard,
    /// TLCP 国密 TLS（GM/T 0024）——当前不支持，配置校验时显式拒绝
    Tlcp,
}

/// 服务端 TLS 设置（证书文件路径）
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct ServerTlsSettings {
    /// 证书链 PEM 文件路径
    pub cert_path: PathBuf,
    /// 私钥 PEM 文件路径（PKCS#8）
    pub key_path: PathBuf,
    /// 协议模式（Standard / Tlcp）
    #[serde(default)]
    pub mode: TlsMode,
}

impl ServerTlsSettings {
    /// 加载证书/私钥并构建 `ServerConfig`
    pub fn build_server_config(&self) -> Result<Arc<ServerConfig>, TlsError> {
        if self.mode == TlsMode::Tlcp {
            return Err(TlsError::TlcpNotSupported);
        }
        let cert_pem = std::fs::read_to_string(&self.cert_path)?;
        let key_pem = std::fs::read_to_string(&self.key_path)?;
        build_server_config(&cert_pem, &key_pem)
    }
}

/// 从 PEM 文本构建 rustls `ServerConfig`（TLS 1.2 + 1.3，无客户端认证）
pub fn build_server_config(cert_pem: &str, key_pem: &str) -> Result<Arc<ServerConfig>, TlsError> {
    let certs = parse_cert_chain(cert_pem)?;
    let key = parse_private_key(key_pem)?;
    let config = ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|e| TlsError::Rustls(e.to_string()))?;
    Ok(Arc::new(config))
}

/// 提取 PEM 中所有 `-----BEGIN <label>-----` 块并 base64 解码
fn extract_pem_blocks(pem: &str, labels: &[&str]) -> Result<Vec<Vec<u8>>, TlsError> {
    let b64 = base64::engine::general_purpose::STANDARD;
    let mut blocks = Vec::new();
    let mut current: Option<String> = None;
    for line in pem.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("-----BEGIN") {
            if labels.iter().any(|l| trimmed.contains(l)) {
                current = Some(String::new());
            }
            continue;
        }
        if trimmed.starts_with("-----END") {
            if let Some(buf) = current.take() {
                let bytes = b64
                    .decode(buf.as_bytes())
                    .map_err(|e| TlsError::BadBase64(e.to_string()))?;
                blocks.push(bytes);
            }
            continue;
        }
        if let Some(buf) = current.as_mut() {
            buf.push_str(trimmed);
        }
    }
    Ok(blocks)
}

/// 解析 PEM 证书链
pub fn parse_cert_chain(pem: &str) -> Result<Vec<CertificateDer<'static>>, TlsError> {
    let blocks = extract_pem_blocks(pem, &["CERTIFICATE"])?;
    if blocks.is_empty() {
        return Err(TlsError::NoCertificates);
    }
    Ok(blocks
        .into_iter()
        .map(CertificateDer::from)
        .collect())
}

/// 解析 PEM 私钥（仅支持 PKCS#8，rcgen 生成的默认格式）
pub fn parse_private_key(pem: &str) -> Result<PrivateKeyDer<'static>, TlsError> {
    let blocks = extract_pem_blocks(pem, &["PRIVATE KEY"])?;
    let Some(key_bytes) = blocks.into_iter().next() else {
        return Err(TlsError::NoPrivateKey);
    };
    Ok(PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key_bytes)))
}

/// 自签名证书（rcgen，仅用于测试与本地开发，生产必须使用正式 CA 签发证书）
#[derive(Debug, Clone)]
pub struct SelfSignedCert {
    pub cert_pem: String,
    pub key_pem: String,
    /// 证书主题通用名（同时作为 SAN）
    pub common_name: String,
}

/// 生成 ECDSA P-256 自签名证书（SAN = common_name）
pub fn generate_self_signed(common_name: &str) -> Result<SelfSignedCert, TlsError> {
    let params = rcgen::CertificateParams::new(vec![common_name.to_string()]);
    let cert = rcgen::Certificate::from_params(params)
        .map_err(|e| TlsError::Rustls(format!("rcgen 生成证书失败: {e}")))?;
    let cert_pem = cert
        .serialize_pem()
        .map_err(|e| TlsError::Rustls(format!("rcgen 序列化证书失败: {e}")))?;
    Ok(SelfSignedCert {
        cert_pem,
        key_pem: cert.serialize_private_key_pem(),
        common_name: common_name.to_string(),
    })
}

/// 便捷函数：构建 tokio-rustls `TlsAcceptor`
pub fn build_acceptor(config: Arc<ServerConfig>) -> tokio_rustls::TlsAcceptor {
    tokio_rustls::TlsAcceptor::from(config)
}

/// 便捷函数：为自签名证书构建信任该证书的客户端 `ClientConfig`（仅测试用）
pub fn build_client_config_trusting(
    cert_pem: &str,
) -> Result<Arc<rustls::ClientConfig>, TlsError> {
    let certs = parse_cert_chain(cert_pem)?;
    let mut roots = rustls::RootCertStore::empty();
    for cert in certs {
        roots
            .add(cert)
            .map_err(|e| TlsError::Rustls(format!("添加根证书失败: {e}")))?;
    }
    Ok(Arc::new(
        rustls::ClientConfig::builder()
            .with_root_certificates(roots)
            .with_no_client_auth(),
    ))
}

/// 便捷函数：从文件加载证书+私钥 PEM
pub fn load_pem_pair(cert_path: &Path, key_path: &Path) -> Result<(String, String), TlsError> {
    let cert_pem = std::fs::read_to_string(cert_path)?;
    let key_pem = std::fs::read_to_string(key_path)?;
    Ok((cert_pem, key_pem))
}

/// 握手失败映射为统一的 io::Error（便于网关循环统一日志）
pub fn handshake_error(e: TlsError) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn test_generate_self_signed() {
        let cert = generate_self_signed("localhost").expect("生成自签名证书");
        assert!(cert.cert_pem.contains("-----BEGIN CERTIFICATE-----"));
        assert!(cert.key_pem.contains("-----BEGIN PRIVATE KEY-----"));
        assert_eq!(cert.common_name, "localhost");
    }

    #[test]
    fn test_build_server_config() {
        let cert = generate_self_signed("localhost").expect("生成自签名证书");
        let config = build_server_config(&cert.cert_pem, &cert.key_pem)
            .expect("构建 ServerConfig");
        // with_single_cert 成功即证明证书链+私钥均被正确解析（失败会返回 TlsError::Rustls）
        assert!(Arc::strong_count(&config) == 1);
    }

    #[test]
    fn test_bad_pem_rejected() {
        let cert = generate_self_signed("localhost").expect("生成自签名证书");
        // 无证书的 PEM
        assert!(matches!(
            build_server_config("garbage", &cert.key_pem),
            Err(TlsError::NoCertificates)
        ));
        // 无私钥的 PEM
        assert!(matches!(
            build_server_config(&cert.cert_pem, "garbage"),
            Err(TlsError::NoPrivateKey)
        ));
        // 损坏的 base64
        let bad_cert = "-----BEGIN CERTIFICATE-----\n!!!not-base64!!!\n-----END CERTIFICATE-----\n";
        assert!(matches!(
            build_server_config(bad_cert, &cert.key_pem),
            Err(TlsError::BadBase64(_))
        ));
    }

    #[test]
    fn test_tlcp_mode_rejected() {
        let settings = ServerTlsSettings {
            cert_path: PathBuf::from("unused"),
            key_path: PathBuf::from("unused"),
            mode: TlsMode::Tlcp,
        };
        assert!(matches!(
            settings.build_server_config(),
            Err(TlsError::TlcpNotSupported)
        ));
    }

    /// 端到端：TCP loopback 上完成 TLS 1.3 握手并双向传输数据
    #[tokio::test]
    async fn test_tls_handshake_loopback() {
        let cert = generate_self_signed("localhost").expect("生成自签名证书");
        let server_config =
            build_server_config(&cert.cert_pem, &cert.key_pem).expect("构建 ServerConfig");
        let client_config =
            build_client_config_trusting(&cert.cert_pem).expect("构建 ClientConfig");

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("绑定 loopback");
        let addr = listener.local_addr().expect("获取本地地址");

        // 服务端：接受连接 → TLS 握手 → 读取一帧并回显大写
        let acceptor = build_acceptor(server_config);
        let server_task = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.expect("accept");
            let mut tls = acceptor.accept(stream).await.expect("TLS 握手(服务端)");
            let mut buf = [0u8; 5];
            tls.read_exact(&mut buf).await.expect("读取");
            let upper: Vec<u8> = buf.iter().map(|b| b.to_ascii_uppercase()).collect();
            tls.write_all(&upper).await.expect("回写");
            tls.shutdown().await.expect("关闭");
            upper
        });

        // 客户端：TLS 握手 → 发送 → 接收
        let stream = tokio::net::TcpStream::connect(addr)
            .await
            .expect("connect");
        let server_name = "localhost".try_into().expect("ServerName");
        let connector = tokio_rustls::TlsConnector::from(client_config);
        let mut tls = connector
            .connect(server_name, stream)
            .await
            .expect("TLS 握手(客户端)");
        // rustls 默认优先协商 TLS 1.3
        let (_, client_conn) = tls.get_ref();
        assert_eq!(
            client_conn.protocol_version(),
            Some(rustls::version::TLS13.version),
            "应协商出 TLS 1.3"
        );
        tls.write_all(b"hello").await.expect("发送");
        let mut resp = [0u8; 5];
        tls.read_exact(&mut resp).await.expect("接收");
        assert_eq!(&resp, b"HELLO");

        let echoed = server_task.await.expect("服务端任务");
        assert_eq!(&echoed, b"HELLO");
    }
}
