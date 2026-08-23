//! CarpTMS SDK 错误类型

use thiserror::Error;

/// SDK 统一错误类型
#[derive(Debug, Error)]
pub enum CarpTmsError {
    /// HTTP 请求失败（网络错误、超时等）
    #[error("HTTP 请求失败: {0}")]
    Http(#[from] reqwest::Error),

    /// 服务端返回非 2xx 状态码
    #[error("服务端错误 {status}: {message}")]
    Server {
        /// HTTP 状态码
        status: u16,
        /// 错误描述
        message: String,
    },

    /// 业务错误码（ApiResponse.code != 200）
    #[error("业务错误 {code}: {message}")]
    Business {
        /// 业务错误码
        code: i32,
        /// 错误描述
        message: String,
    },

    /// JSON 序列化/反序列化失败
    #[error("JSON 处理失败: {0}")]
    Json(#[from] serde_json::Error),

    /// URL 解析失败
    #[error("URL 解析失败: {0}")]
    Url(#[from] url::ParseError),

    /// 缺少访问令牌
    #[error("缺少访问令牌，请先调用 login() 或使用 with_token()")]
    MissingToken,

    /// WebSocket 错误（启用 realtime feature 时）
    #[cfg(feature = "realtime")]
    #[error("WebSocket 错误: {0}")]
    WebSocket(#[from] tokio_tungstenite::tungstenite::Error),
}

/// SDK 结果别名
pub type Result<T> = std::result::Result<T, CarpTmsError>;
