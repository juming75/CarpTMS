//! CarpTMS 客户端
//!
//! 封装与 CarpTMS 后端 REST API 的交互，自动注入 JWT Bearer Token。

use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;
use std::sync::Arc;

use crate::error::{CarpTmsError, Result};
use crate::types::*;

/// CarpTMS 客户端
///
/// # 示例
/// ```no_run
/// use carptms_sdk::CarpTmsClient;
///
/// # async fn run() -> carptms_sdk::Result<()> {
/// let client = CarpTmsClient::new("http://115.231.221.70:8082");
/// let auth = client.login("admin", "password").await?;
/// println!("当前用户: {}", auth.user.username);
/// let vehicles = client.get_vehicles(1, 20).await?;
/// println!("车辆数: {}", vehicles.len());
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct CarpTmsClient {
    base_url: Arc<str>,
    token: Arc<std::sync::RwLock<Option<String>>>,
    http: reqwest::Client,
}

impl CarpTmsClient {
    /// 创建客户端（无预设令牌，需后续调用 login）
    pub fn new(base_url: &str) -> Self {
        let http = reqwest::Client::builder()
            .build()
            .expect("构建 reqwest 客户端失败");
        Self {
            base_url: base_url.trim_end_matches('/').into(),
            token: Arc::new(std::sync::RwLock::new(None)),
            http,
        }
    }

    /// 创建客户端并预设访问令牌
    pub fn with_token(base_url: &str, token: &str) -> Self {
        let client = Self::new(base_url);
        *client.token.write().unwrap() = Some(token.to_string());
        client
    }

    /// 设置访问令牌（登录后自动调用，也可手动注入）
    pub fn set_token(&self, token: impl Into<String>) {
        *self.token.write().unwrap() = Some(token.into());
    }

    /// 获取当前访问令牌的克隆
    pub fn token(&self) -> Option<String> {
        self.token.read().unwrap().clone()
    }

    /// 用户登录
    /// POST /api/auth/login
    pub async fn login(&self, username: &str, password: &str) -> Result<AuthResponse> {
        let body = LoginRequest {
            username: username.to_string(),
            password: password.to_string(),
        };
        let resp: AuthResponse = self.request("POST", "/api/auth/login", Some(to_value(&body)?)).await?;
        // 登录成功后自动保存 access_token
        if !resp.access_token.is_empty() {
            self.set_token(resp.access_token.clone());
        }
        Ok(resp)
    }

    /// 获取车辆列表（分页）
    /// GET /api/vehicles?page=&page_size=
    pub async fn get_vehicles(&self, page: i32, page_size: i32) -> Result<Vec<Vehicle>> {
        let path = format!("/api/vehicles?page={page}&page_size={page_size}");
        let resp: PaginatedResponse<Vehicle> = self.request("GET", &path, None).await?;
        Ok(resp.list)
    }

    /// 获取单个车辆详情
    /// GET /api/vehicles/{id}
    pub async fn get_vehicle(&self, id: i64) -> Result<Vehicle> {
        let path = format!("/api/vehicles/{id}");
        self.request("GET", &path, None).await
    }

    /// 更新车辆信息
    /// PUT /api/vehicles/{id}
    pub async fn update_vehicle(&self, id: i64, data: &UpdateVehicleRequest) -> Result<Vehicle> {
        let path = format!("/api/vehicles/{id}");
        self.request("PUT", &path, Some(to_value(data)?)).await
    }

    /// 获取车辆实时位置
    /// GET /api/bff/vehicles/{vehicle_id}/location
    pub async fn get_vehicle_location(&self, vehicle_id: i64) -> Result<Option<Location>> {
        let path = format!("/api/bff/vehicles/{vehicle_id}/location");
        // 位置可能不存在（车辆离线），返回 None 而非报错
        match self.request::<Location>("GET", &path, None).await {
            Ok(loc) => Ok(Some(loc)),
            Err(CarpTmsError::Server { status: 404, .. }) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// 下发 JT808 指令
    /// POST /api/jt808/command
    pub async fn send_command(&self, terminal_no: &str, command: &Jt808Command) -> Result<CommandResponse> {
        // 确保使用传入的 terminal_no
        let mut cmd = command.clone();
        cmd.terminal_no = terminal_no.to_string();
        self.request("POST", "/api/jt808/command", Some(to_value(&cmd)?)).await
    }

    /// 查询历史轨迹
    /// GET /api/trajectory/{terminal_no}?start_time=&end_time=
    pub async fn get_trajectory(
        &self,
        terminal_no: &str,
        start_time: &str,
        end_time: &str,
    ) -> Result<Vec<TrajectoryPoint>> {
        let path = format!(
            "/api/trajectory/{}?start_time={}&end_time={}",
            urlencoding(terminal_no),
            urlencoding(start_time),
            urlencoding(end_time),
        );
        let result: TrajectoryResult = self.request("GET", &path, None).await?;
        Ok(result.points)
    }

    /// 统一请求方法
    ///
    /// 自动注入 Authorization 头，并解包后端 ApiResponse 信封（{ code, message, data }）。
    /// 若响应不含信封字段，则原样反序列化返回。
    async fn request<T: DeserializeOwned>(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> Result<T> {
        let url = format!("{}{}", self.base_url, path);

        let http_method = method.parse::<reqwest::Method>().map_err(|e| CarpTmsError::Business {
            code: -1,
            message: format!("无效的 HTTP 方法: {e}"),
        })?;

        let mut req = self.http.request(http_method, &url);

        // 自动注入 JWT 令牌
        if let Some(token) = self.token() {
            req = req.bearer_auth(token);
        }

        if let Some(body) = body {
            req = req.json(&body);
        }

        let resp = req.send().await?;

        // 处理非 2xx 状态码
        if !resp.status().is_success() {
            let status = resp.status().as_u16();
            let message = resp.text().await.unwrap_or_default();
            return Err(CarpTmsError::Server { status, message });
        }

        // 先取 text 再决定是否解包信封
        let text = resp.text().await?;
        let value: Value = serde_json::from_str(&text)?;

        // 兼容 ApiResponse 信封：{ code, message, data }
        if let (Some(code), Some(data)) = (
            value.get("code").and_then(|v| v.as_i64()),
            value.get("data"),
        ) {
            if code != 200 {
                let message = value
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("未知业务错误")
                    .to_string();
                return Err(CarpTmsError::Business {
                    code: code as i32,
                    message,
                });
            }
            return Ok(serde_json::from_value(data.clone())?);
        }

        Ok(serde_json::from_value(value)?)
    }
}

/// 将可序列化结构转为 serde_json::Value
fn to_value<T: Serialize>(value: &T) -> Result<Value> {
    Ok(serde_json::to_value(value)?)
}

/// 简易 URL 编码（仅编码路径/查询中需要转义的字符）
fn urlencoding(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z' | b'-' | b'_' | b'.' | b'~' | b':' => {
                out.push(byte as char);
            }
            _ => {
                out.push_str(&format!("%{:02X}", byte));
            }
        }
    }
    out
}
