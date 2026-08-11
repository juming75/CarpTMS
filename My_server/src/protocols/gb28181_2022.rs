//! GB/T 28181-2022 WebSocket 信令通道（Phase 1.2）
//!
//! GB/T 28181-2022 在 2016 版基础上新增基于 WebSocket 的信令传输通道
//! （适用于 Web 客户端与轻量设备接入）。本模块实现：
//! - 2022 版握手消息（设备接入鉴权）
//! - JSON 格式 MANSCDP 等价消息封装（CmdType/SN/DeviceID + 载荷）
//! - 文本帧长度前缀编解码（用于非标准 WebSocket 中间件的 TCP 兜底传输）
//!
//! 消息格式约定（JSON）：
//! ```json
//! {"CmdType": "Keepalive", "SN": 1, "DeviceID": "34020000002000000001"}
//! ```

use serde::{Deserialize, Serialize};

/// 2022 版信令通道协议标识
pub const WS_28181_2022_VERSION: &str = "GB28181-2022";

/// WebSocket 信令握手请求（设备→平台）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WsHandshakeRequest {
    /// 协议版本标识（固定 GB28181-2022）
    pub version: String,
    /// 设备 ID（20 位）
    pub device_id: String,
    /// 鉴权令牌（DIGEST 派生或预共享）
    pub auth_token: String,
}

/// WebSocket 信令握手应答（平台→设备）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WsHandshakeResponse {
    /// 是否接受接入
    pub accepted: bool,
    /// 拒绝原因（accepted=false 时填充）
    pub reason: Option<String>,
    /// 平台分配的会话 ID
    pub session_id: Option<String>,
}

/// 2022 版 WebSocket JSON 信令消息（MANSCDP 等价封装）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ws28181Message {
    /// 命令类型（Keepalive/Catalog/DeviceControl/Alarm 等）
    #[serde(rename = "CmdType")]
    pub cmd_type: String,
    /// 命令序列号
    #[serde(rename = "SN")]
    pub sn: u32,
    /// 目标设备 ID
    #[serde(rename = "DeviceID")]
    pub device_id: String,
    /// 扩展载荷（命令相关参数）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<String>,
}

impl WsHandshakeRequest {
    /// 校验握手请求合法性（版本标识 + 设备 ID 20 位数字）
    pub fn validate(&self) -> bool {
        self.version == WS_28181_2022_VERSION
            && self.device_id.len() == 20
            && self.device_id.chars().all(|c| c.is_ascii_digit())
            && !self.auth_token.is_empty()
    }
}

/// 序列化握手请求为 JSON 文本帧
pub fn build_handshake_request(req: &WsHandshakeRequest) -> Result<String, serde_json::Error> {
    serde_json::to_string(req)
}

/// 解析握手请求
pub fn parse_handshake_request(text: &str) -> Option<WsHandshakeRequest> {
    serde_json::from_str(text).ok()
}

/// 序列化握手应答为 JSON 文本帧
pub fn build_handshake_response(resp: &WsHandshakeResponse) -> Result<String, serde_json::Error> {
    serde_json::to_string(resp)
}

/// 解析握手应答
pub fn parse_handshake_response(text: &str) -> Option<WsHandshakeResponse> {
    serde_json::from_str(text).ok()
}

/// 序列化 2022 版 JSON 信令消息
pub fn build_ws_message(msg: &Ws28181Message) -> Result<String, serde_json::Error> {
    serde_json::to_string(msg)
}

/// 解析 2022 版 JSON 信令消息
pub fn parse_ws_message(text: &str) -> Option<Ws28181Message> {
    serde_json::from_str(text).ok()
}

/// 长度前缀帧编码（4 字节大端长度 + UTF-8 消息体），
/// 用于 WebSocket 不可用时的 TCP 兜底信令传输
pub fn encode_length_prefixed(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut frame = Vec::with_capacity(4 + bytes.len());
    frame.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
    frame.extend_from_slice(bytes);
    frame
}

/// 长度前缀帧解码（不完整返回 None，由调用方缓冲拼接）
pub fn decode_length_prefixed(buf: &[u8]) -> Option<(String, usize)> {
    if buf.len() < 4 {
        return None;
    }
    let len = u32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
    if buf.len() < 4 + len {
        return None;
    }
    let text = String::from_utf8(buf[4..4 + len].to_vec()).ok()?;
    Some((text, 4 + len))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_handshake_roundtrip_and_validate() {
        let req = WsHandshakeRequest {
            version: WS_28181_2022_VERSION.to_string(),
            device_id: "34020000002000000001".to_string(),
            auth_token: "token-abc".to_string(),
        };
        assert!(req.validate());

        let json = build_handshake_request(&req).expect("serialize handshake");
        let parsed = parse_handshake_request(&json).expect("parse handshake");
        assert_eq!(parsed, req);
    }

    #[test]
    fn test_handshake_validate_failures() {
        let mut req = WsHandshakeRequest {
            version: WS_28181_2022_VERSION.to_string(),
            device_id: "34020000002000000001".to_string(),
            auth_token: "t".to_string(),
        };
        // 错误版本
        req.version = "GB28181-2016".to_string();
        assert!(!req.validate());
        req.version = WS_28181_2022_VERSION.to_string();
        // 设备 ID 非 20 位
        req.device_id = "123".to_string();
        assert!(!req.validate());
        req.device_id = "34020000002000000001".to_string();
        // 空令牌
        req.auth_token = String::new();
        assert!(!req.validate());
    }

    #[test]
    fn test_handshake_response_roundtrip() {
        let resp = WsHandshakeResponse {
            accepted: false,
            reason: Some("auth failed".to_string()),
            session_id: None,
        };
        let json = build_handshake_response(&resp).expect("serialize");
        assert_eq!(parse_handshake_response(&json), Some(resp));

        let ok = WsHandshakeResponse {
            accepted: true,
            reason: None,
            session_id: Some("sess-1".to_string()),
        };
        assert_eq!(
            parse_handshake_response(&build_handshake_response(&ok).unwrap()),
            Some(ok)
        );
    }

    #[test]
    fn test_ws_message_roundtrip() {
        let msg = Ws28181Message {
            cmd_type: "Keepalive".to_string(),
            sn: 7,
            device_id: "34020000002000000001".to_string(),
            payload: None,
        };
        let json = build_ws_message(&msg).expect("serialize");
        // GB28181 字段名保持大写驼峰
        assert!(json.contains("\"CmdType\":\"Keepalive\""));
        assert!(json.contains("\"SN\":7"));
        // 空 payload 不序列化
        assert!(!json.contains("payload"));

        let parsed = parse_ws_message(&json).expect("parse");
        assert_eq!(parsed, msg);

        // 带载荷
        let with_payload = Ws28181Message {
            payload: Some("A50F0100000000B5".to_string()),
            ..msg.clone()
        };
        let json2 = build_ws_message(&with_payload).expect("serialize");
        let parsed2 = parse_ws_message(&json2).expect("parse with payload");
        assert_eq!(parsed2, with_payload);
    }

    #[test]
    fn test_parse_invalid_json() {
        assert!(parse_ws_message("not json").is_none());
        assert!(parse_handshake_request("{}").is_none()); // 缺必填字段
    }

    #[test]
    fn test_length_prefixed_roundtrip() {
        let text = "{\"CmdType\":\"Alarm\",\"SN\":1,\"DeviceID\":\"34020000002000000001\"}";
        let frame = encode_length_prefixed(text);
        let (decoded, consumed) = decode_length_prefixed(&frame).expect("decode");
        assert_eq!(decoded, text);
        assert_eq!(consumed, frame.len());
    }

    #[test]
    fn test_length_prefixed_partial() {
        let frame = encode_length_prefixed("hello-28181");
        // 不完整缓冲返回 None
        assert!(decode_length_prefixed(&frame[..3]).is_none());
        assert!(decode_length_prefixed(&frame[..frame.len() - 2]).is_none());
        // 尾部有下一帧残留时正确返回 consumed
        let mut buf = frame.clone();
        buf.extend_from_slice(&[0x00, 0x00, 0x00, 0x05, b'p', b'a']);
        let (decoded, consumed) = decode_length_prefixed(&buf).expect("decode with trailing");
        assert_eq!(decoded, "hello-28181");
        assert_eq!(consumed, frame.len());
    }
}
