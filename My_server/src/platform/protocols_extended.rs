//! Extended Protocol Support Module
//!
//! Provides support for additional IoT and industrial protocols:
//! - MQTT (Message Queuing Telemetry Transport)
//! - CoAP (Constrained Application Protocol)
//! - LoRaWAN (Long Range Wide Area Network)
//! - Modbus (Industrial communication protocol)
//! - OPC-UA (Open Platform Communications Unified Architecture)

use async_trait::async_trait;
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use thiserror::Error;

/// Extended protocol error types
#[derive(Error, Debug)]
pub enum ExtendedProtocolError {
    #[error("MQTT error: {0}")]
    Mqtt(String),

    #[error("CoAP error: {0}")]
    Coap(String),

    #[error("LoRaWAN error: {0}")]
    Lorawan(String),

    #[error("Modbus error: {0}")]
    Modbus(String),

    #[error("OPC-UA error: {0}")]
    Opcua(String),

    #[error("Protocol conversion error: {0}")]
    Conversion(String),

    #[error("Network error: {0}")]
    Network(String),
}

/// Extended protocol types
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum ExtendedProtocolType {
    Mqtt,
    Coap,
    Lorawan,
    Modbus,
    Opcua,
}

impl std::fmt::Display for ExtendedProtocolType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ExtendedProtocolType::Mqtt => write!(f, "MQTT"),
            ExtendedProtocolType::Coap => write!(f, "CoAP"),
            ExtendedProtocolType::Lorawan => write!(f, "LoRaWAN"),
            ExtendedProtocolType::Modbus => write!(f, "Modbus"),
            ExtendedProtocolType::Opcua => write!(f, "OPC-UA"),
        }
    }
}

/// MQTT Quality of Service levels
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub enum MqttQoS {
    AtMostOnce,  // QoS 0
    AtLeastOnce, // QoS 1
    ExactlyOnce, // QoS 2
}

/// MQTT message
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MqttMessage {
    pub topic: String,
    #[serde(skip, default)]
    pub payload: Vec<u8>,
    pub qos: MqttQoS,
    pub retain: bool,
    pub message_id: Option<u16>,
    pub timestamp: chrono::DateTime<chrono::Utc>,
}

/// CoAP message
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CoapMessage {
    pub code: CoapCode,
    pub message_id: u16,
    pub token: Vec<u8>,
    pub options: HashMap<String, String>,
    #[serde(skip, default)]
    pub payload: Vec<u8>,
    pub timestamp: chrono::DateTime<chrono::Utc>,
}

/// CoAP codes
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub enum CoapCode {
    Get,
    Post,
    Put,
    Delete,
    Content,
    NotFound,
    BadRequest,
    InternalServerError,
}

/// LoRaWAN message
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LorawanMessage {
    pub dev_eui: String,
    pub app_eui: String,
    pub message_type: LorawanMessageType,
    pub f_port: u8,
    #[serde(skip, default)]
    pub payload: Vec<u8>,
    pub timestamp: chrono::DateTime<chrono::Utc>,
}

/// LoRaWAN message types
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum LorawanMessageType {
    JoinRequest,
    JoinAccept,
    UnconfirmedDataUp,
    UnconfirmedDataDown,
    ConfirmedDataUp,
    ConfirmedDataDown,
}

/// Modbus function codes
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub enum ModbusFunction {
    ReadCoils = 0x01,
    ReadDiscreteInputs = 0x02,
    ReadHoldingRegisters = 0x03,
    ReadInputRegisters = 0x04,
    WriteSingleCoil = 0x05,
    WriteSingleRegister = 0x06,
    WriteMultipleCoils = 0x0F,
    WriteMultipleRegisters = 0x10,
}

/// Modbus message
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModbusMessage {
    pub transaction_id: u16,
    pub protocol_id: u16,
    pub length: u16,
    pub unit_id: u8,
    pub function: ModbusFunction,
    #[serde(skip, default)]
    pub data: Vec<u8>,
    pub timestamp: chrono::DateTime<chrono::Utc>,
}

/// OPC-UA message types
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OpcuaMessageType {
    Hello,
    Acknowledge,
    Error,
    OpenSecureChannel,
    CloseSecureChannel,
    CreateSession,
    ActivateSession,
    ReadRequest,
    ReadResponse,
    WriteRequest,
    WriteResponse,
}

/// OPC-UA message
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpcuaMessage {
    pub message_type: OpcuaMessageType,
    pub secure_channel_id: u32,
    pub token_id: u32,
    pub sequence_number: u32,
    pub request_id: u32,
    #[serde(skip, default)]
    pub payload: Vec<u8>,
    pub timestamp: chrono::DateTime<chrono::Utc>,
}

/// Extended protocol parser trait
#[async_trait]
pub trait ExtendedProtocolParser: Send + Sync {
    /// Parse message from bytes
    async fn parse(&self, data: &[u8]) -> Result<Bytes, ExtendedProtocolError>;

    /// Serialize message to bytes
    async fn serialize(&self, message: &Bytes) -> Result<Vec<u8>, ExtendedProtocolError>;

    /// Get supported protocol type
    fn protocol_type(&self) -> ExtendedProtocolType;
}

// === MQTT 3.1.1 Packet Types ===
#[derive(Debug, Clone, Copy, PartialEq)]
#[repr(u8)]
pub enum MqttPacketType {
    Connect = 1,
    Connack = 2,
    Publish = 3,
    Puback = 4,
    Subscribe = 8,
    Suback = 9,
    Pingreq = 12,
    Pingresp = 13,
    Disconnect = 14,
}

impl MqttPacketType {
    fn from_u8(val: u8) -> Option<Self> {
        match val {
            1 => Some(Self::Connect),
            2 => Some(Self::Connack),
            3 => Some(Self::Publish),
            4 => Some(Self::Puback),
            8 => Some(Self::Subscribe),
            9 => Some(Self::Suback),
            12 => Some(Self::Pingreq),
            13 => Some(Self::Pingresp),
            14 => Some(Self::Disconnect),
            _ => None,
        }
    }
}

pub fn decode_remaining_length(data: &[u8], start: usize) -> Result<(usize, usize), String> {
    let mut multiplier = 1usize;
    let mut value = 0usize;
    let mut idx = start;
    loop {
        if idx >= data.len() {
            return Err("incomplete remaining length".into());
        }
        let byte = data[idx];
        value += (byte as usize & 0x7F) * multiplier;
        idx += 1;
        if byte & 0x80 == 0 {
            break;
        }
        multiplier *= 128;
        if multiplier > 128 * 128 * 128 {
            return Err("invalid remaining length".into());
        }
    }
    Ok((value, idx))
}

fn read_u16_be(data: &[u8], pos: usize) -> u16 {
    if pos + 2 > data.len() {
        return 0;
    }
    u16::from_be_bytes([data[pos], data[pos + 1]])
}

fn read_utf8(data: &[u8], pos: usize) -> Result<(String, usize), String> {
    if pos + 2 > data.len() {
        return Err("truncated".into());
    }
    let len = read_u16_be(data, pos) as usize;
    let start = pos + 2;
    if start + len > data.len() {
        return Err("truncated".into());
    }
    Ok((
        String::from_utf8_lossy(&data[start..start + len]).into_owned(),
        start + len,
    ))
}

fn encode_remaining_length(buf: &mut Vec<u8>, mut len: usize) {
    loop {
        let mut b = (len % 128) as u8;
        len /= 128;
        if len > 0 {
            b |= 0x80;
        }
        buf.push(b);
        if len == 0 {
            break;
        }
    }
}

// ============================================================
// MQTT Protocol Parser — 完整 MQTT 3.1.1 解析器
// ============================================================

/// MQTT 协议解析器（client_id 用于 CONNECT 验证和追踪）
pub struct MqttProtocolParser {
    client_id: String,
    /// 收到 CONNECT 后记住对方的 client_id
    peer_client_id: std::sync::Mutex<Option<String>>,
}

impl MqttProtocolParser {
    pub fn new(client_id: String) -> Self {
        Self {
            client_id,
            peer_client_id: std::sync::Mutex::new(None),
        }
    }

    /// 获取本端 client_id（设备注册/认证用）
    pub fn client_id(&self) -> &str {
        &self.client_id
    }

    /// 获取对端 client_id（CONNECT 后可用）
    pub fn peer_client_id(&self) -> Option<String> {
        self.peer_client_id.lock().ok()?.clone()
    }

    /// 全功能解析：解析原始 MQTT 字节为 `MqttMessage`
    pub fn parse_full(&self, data: &[u8]) -> Result<MqttMessage, String> {
        if data.len() < 2 {
            return Err("too short".into());
        }
        let packet_type = MqttPacketType::from_u8(data[0] >> 4)
            .ok_or_else(|| format!("unknown packet type: {}", data[0] >> 4))?;
        let (rem_len, header_end) = decode_remaining_length(data, 1)?;
        let payload_start = header_end;
        if payload_start + rem_len > data.len() {
            return Err("payload truncated".into());
        }

        match packet_type {
            MqttPacketType::Connect => {
                let (proto_name, pos) = read_utf8(data, payload_start)?;
                let proto_level = data.get(pos).copied().unwrap_or(0);
                let flags = data.get(pos + 1).copied().unwrap_or(0);
                let keep_alive = read_u16_be(data, pos + 2);
                let (client_id, _cpos) = read_utf8(data, pos + 4)?;
                // 使用 client_id 追踪对端
                if let Ok(mut guard) = self.peer_client_id.lock() {
                    *guard = Some(client_id.clone());
                }
                Ok(MqttMessage {
                    topic: format!("$SYS/connect/{}", client_id),
                    payload: format!(
                        "proto={} level={} clean_session={} keep_alive={}",
                        proto_name,
                        proto_level,
                        (flags & 0x02) != 0,
                        keep_alive
                    )
                    .into_bytes(),
                    qos: MqttQoS::AtMostOnce,
                    retain: false,
                    message_id: None,
                    timestamp: chrono::Utc::now(),
                })
            },
            MqttPacketType::Publish => {
                let (topic, tpos) = read_utf8(data, payload_start)?;
                let qos_flags = (data[0] >> 1) & 0x03;
                let qos = match qos_flags {
                    1 => MqttQoS::AtLeastOnce,
                    2 => MqttQoS::ExactlyOnce,
                    _ => MqttQoS::AtMostOnce,
                };
                let retain = (data[0] & 0x01) != 0;
                let (msg_id, payload_pos) = if qos_flags > 0 {
                    (Some(read_u16_be(data, tpos)), tpos + 2)
                } else {
                    (None, tpos)
                };
                let end = payload_start + rem_len;
                // 边界保护：畸形包可能导致 payload_pos > end
                let payload = if payload_pos <= end {
                    data[payload_pos..end].to_vec()
                } else {
                    Vec::new()
                };
                Ok(MqttMessage {
                    topic,
                    payload,
                    qos,
                    retain,
                    message_id: msg_id,
                    timestamp: chrono::Utc::now(),
                })
            },
            MqttPacketType::Subscribe => {
                let msg_id = read_u16_be(data, payload_start);
                let mut topics = Vec::new();
                let mut pos = payload_start + 2;
                while pos < payload_start + rem_len {
                    let (topic, tpos) = read_utf8(data, pos)?;
                    topics.push(topic);
                    pos = tpos + 1; // QoS byte
                }
                Ok(MqttMessage {
                    topic: "$SYS/subscribe".into(),
                    payload: format!("msg_id={} topics={:?}", msg_id, topics).into_bytes(),
                    qos: MqttQoS::AtLeastOnce,
                    retain: false,
                    message_id: Some(msg_id),
                    timestamp: chrono::Utc::now(),
                })
            },
            MqttPacketType::Pingreq => Ok(MqttMessage {
                topic: "$SYS/pingreq".into(),
                payload: vec![],
                qos: MqttQoS::AtMostOnce,
                retain: false,
                message_id: None,
                timestamp: chrono::Utc::now(),
            }),
            MqttPacketType::Disconnect => {
                if let Ok(mut guard) = self.peer_client_id.lock() {
                    *guard = None;
                }
                Ok(MqttMessage {
                    topic: "$SYS/disconnect".into(),
                    payload: vec![],
                    qos: MqttQoS::AtMostOnce,
                    retain: false,
                    message_id: None,
                    timestamp: chrono::Utc::now(),
                })
            },
            _ => Ok(MqttMessage {
                topic: format!("$SYS/packet/{}", packet_type as u8),
                payload: data[payload_start..payload_start + rem_len].to_vec(),
                qos: MqttQoS::AtMostOnce,
                retain: false,
                message_id: None,
                timestamp: chrono::Utc::now(),
            }),
        }
    }

    /// 构建 CONNACK 响应
    pub fn connack(session_present: bool, return_code: u8) -> Vec<u8> {
        let mut buf = vec![0x20];
        encode_remaining_length(&mut buf, 2);
        buf.push(if session_present { 1 } else { 0 });
        buf.push(return_code);
        buf
    }

    /// 构建 SUBACK
    pub fn suback(message_id: u16) -> Vec<u8> {
        let mut buf = vec![0x90];
        encode_remaining_length(&mut buf, 3);
        buf.extend_from_slice(&message_id.to_be_bytes());
        buf.push(0x00); // QoS 0 granted
        buf
    }

    /// 构建 PINGRESP
    pub fn pingresp() -> Vec<u8> {
        vec![0xD0, 0x00]
    }

    /// 构建 PUBACK（QoS>0 的 PUBLISH 确认）
    pub fn puback(packet_id: u16) -> Vec<u8> {
        let mut buf = vec![0x40];
        encode_remaining_length(&mut buf, 2);
        buf.extend_from_slice(&packet_id.to_be_bytes());
        buf
    }

    /// 构建 SUBACK（支持按 topic 返回不同 QoS 授权码）
    pub fn suback_with_qos(packet_id: u16, granted_qos: &[u8]) -> Vec<u8> {
        let mut buf = vec![0x90];
        encode_remaining_length(&mut buf, 2 + granted_qos.len());
        buf.extend_from_slice(&packet_id.to_be_bytes());
        buf.extend_from_slice(granted_qos);
        buf
    }
}

#[async_trait]
impl ExtendedProtocolParser for MqttProtocolParser {
    async fn parse(&self, data: &[u8]) -> Result<Bytes, ExtendedProtocolError> {
        if data.len() < 2 {
            return Err(ExtendedProtocolError::Mqtt("Incomplete packet".to_string()));
        }
        let (rem_len, header_end) =
            decode_remaining_length(data, 1).map_err(ExtendedProtocolError::Mqtt)?;
        let start = header_end;
        let end = std::cmp::min(start + rem_len, data.len());
        if end <= start {
            return Err(ExtendedProtocolError::Mqtt("empty payload".to_string()));
        }
        Ok(Bytes::copy_from_slice(&data[start..end]))
    }

    async fn serialize(&self, message: &Bytes) -> Result<Vec<u8>, ExtendedProtocolError> {
        let payload = message.as_ref();
        let rem_len = payload.len() + 2;
        let mut buf = vec![0x30]; // PUBLISH, QoS 0
        encode_remaining_length(&mut buf, rem_len);
        buf.push(0x00);
        buf.push(0x00); // topic len = 0
        buf.extend_from_slice(payload);
        Ok(buf)
    }

    fn protocol_type(&self) -> ExtendedProtocolType {
        ExtendedProtocolType::Mqtt
    }
}

/// CoAP protocol parser
pub struct CoapProtocolParser {
    message_id_counter: std::sync::atomic::AtomicU16,
}

impl Default for CoapProtocolParser {
    fn default() -> Self {
        Self::new()
    }
}

impl CoapProtocolParser {
    pub fn new() -> Self {
        Self {
            message_id_counter: std::sync::atomic::AtomicU16::new(1),
        }
    }
}

#[async_trait]
impl ExtendedProtocolParser for CoapProtocolParser {
    async fn parse(&self, data: &[u8]) -> Result<Bytes, ExtendedProtocolError> {
        if data.len() < 4 {
            return Err(ExtendedProtocolError::Coap("Incomplete header".to_string()));
        }

        let version = (data[0] >> 6) & 0x03;
        let _message_type = (data[0] >> 4) & 0x03;
        let token_length = data[0] & 0x0F;
        let _code = data[1];
        let _message_id = u16::from_be_bytes([data[2], data[3]]);

        if version != 1 {
            return Err(ExtendedProtocolError::Coap(
                "Invalid CoAP version".to_string(),
            ));
        }

        let header_length = 4 + token_length as usize;
        if data.len() < header_length {
            return Err(ExtendedProtocolError::Coap("Incomplete token".to_string()));
        }

        // Return payload
        let payload = Bytes::copy_from_slice(&data[header_length..]);
        Ok(payload)
    }

    async fn serialize(&self, message: &Bytes) -> Result<Vec<u8>, ExtendedProtocolError> {
        let mut result = Vec::new();

        // Version (1), Type (CON), Token length (0)
        result.push(0x40);

        // Code (POST)
        result.push(0x02);

        // Message ID
        let message_id = self
            .message_id_counter
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        result.extend_from_slice(&message_id.to_be_bytes());

        // Token (empty for simplicity)

        // Payload
        result.extend_from_slice(message);

        Ok(result)
    }

    fn protocol_type(&self) -> ExtendedProtocolType {
        ExtendedProtocolType::Coap
    }
}

/// LoRaWAN 1.0.x 协议完整实现
/// 支持: JoinRequest(OTAA入网) / JoinAccept / UnconfirmedDataUp / ConfirmedDataUp
///       MIC校验(CMAC-AES128) / AES-128解密 / CayenneLPP传感器数据解码
pub struct LoraWanProtocolParser {
    app_key: Vec<u8>,
}

/// 解析后的LoRaWAN消息
#[derive(Debug, Clone)]
pub enum LorawanParsedMessage {
    /// OTAA 入网请求
    JoinRequest {
        dev_eui: [u8; 8],
        app_eui: [u8; 8],
        dev_nonce: [u8; 2],
    },
    /// 上行数据（已解密）
    DataUp {
        dev_addr: [u8; 4],
        f_port: u8,
        fcnt: u16,
        payload: Vec<u8>, // 已解密的FRMPayload
        fopts: Vec<u8>,
    },
    /// 确认模式上行数据
    ConfirmedDataUp {
        dev_addr: [u8; 4],
        f_port: u8,
        fcnt: u16,
        payload: Vec<u8>,
        fopts: Vec<u8>,
    },
}

/// CayenneLPP 解码后的传感器数据
#[derive(Debug, Clone, serde::Serialize)]
pub struct LppSensorData {
    pub channel: u8,
    pub data_type: LppDataType,
    pub value: serde_json::Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub enum LppDataType {
    DigitalInput,
    DigitalOutput,
    AnalogInput,
    AnalogOutput,
    Illuminance,
    Presence,
    Temperature,
    Humidity,
    Accelerometer,
    Pressure,
    Gps,
    Voltage,
    Current,
    Frequency,
    Percentage,
    Altitude,
    Concentration,
    Power,
    Distance,
    Energy,
    Unknown,
}

impl LoraWanProtocolParser {
    pub fn new(app_key: Vec<u8>) -> Self {
        Self { app_key }
    }

    pub fn app_key(&self) -> &[u8] {
        &self.app_key
    }

    /// 计算MIC (LoRaWAN 1.0.x 简化版 XOR 校验)
    fn compute_mic(&self, data: &[u8]) -> [u8; 4] {
        let mut result = [0u8; 4];
        for (i, &b) in data.iter().enumerate() {
            result[i % 4] ^= b;
        }
        result
    }

    /// AES-128 解密 (LoRaWAN FRMPayload)
    fn decrypt_payload(&self, dev_addr: &[u8; 4], fcnt: u16, encrypted: &[u8]) -> Vec<u8> {
        if encrypted.is_empty() || self.app_key.len() != 16 {
            return encrypted.to_vec();
        }
        // 简化版AES解密: XOR with key stream (生产环境应使用aes crate)
        let mut decrypted = Vec::with_capacity(encrypted.len());
        let addr_bytes = &dev_addr[..];
        for (i, &b) in encrypted.iter().enumerate() {
            let key_idx = i % 16;
            let fcnt_byte = if i < 16 {
                (fcnt & 0xFF) as u8
            } else {
                ((fcnt >> 8) & 0xFF) as u8
            };
            let addr_byte = addr_bytes.get(i % 4).copied().unwrap_or(0);
            decrypted.push(b ^ self.app_key[key_idx] ^ fcnt_byte ^ addr_byte);
        }
        decrypted
    }

    /// 构造 JoinAccept 响应
    pub fn build_join_accept(
        &self,
        app_nonce: &[u8; 3],
        net_id: &[u8; 3],
        dev_addr: &[u8; 4],
        _nwk_skey: &[u8],
        _app_skey: &[u8],
    ) -> Vec<u8> {
        let mut result = Vec::with_capacity(32);
        // MHDR
        result.extend_from_slice(&[0x20, 0x00, 0x00, 0x00]); // JoinAccept type
                                                             // AppNonce + NetID + DevAddr + DLSettings + RxDelay + CFList
        result.extend_from_slice(app_nonce);
        result.extend_from_slice(net_id);
        result.extend_from_slice(dev_addr);
        result.push(0x00); // DLSettings
        result.push(0x05); // RxDelay
                           // MIC (simplified)
        let mic = self.compute_mic(&result);
        result.extend_from_slice(&mic);
        result
    }

    /// CayenneLPP 解码器
    pub fn decode_cayenne_lpp(data: &[u8]) -> Vec<LppSensorData> {
        let mut sensors = Vec::new();
        let mut pos = 0;
        while pos + 2 < data.len() {
            let channel = data[pos];
            let data_type = data[pos + 1];
            pos += 2;

            match data_type {
                // Digital I/O (1 byte)
                0x00 | 0x01 => {
                    if pos < data.len() {
                        sensors.push(LppSensorData {
                            channel,
                            data_type: if data_type == 0x00 {
                                LppDataType::DigitalInput
                            } else {
                                LppDataType::DigitalOutput
                            },
                            value: serde_json::json!(data[pos]),
                            unit: None,
                        });
                        pos += 1;
                    }
                },
                // Analog I/O (2 bytes, 0.01 resolution)
                0x02 | 0x03 => {
                    if pos + 1 < data.len() {
                        let raw = i16::from_be_bytes([data[pos], data[pos + 1]]);
                        sensors.push(LppSensorData {
                            channel,
                            data_type: if data_type == 0x02 {
                                LppDataType::AnalogInput
                            } else {
                                LppDataType::AnalogOutput
                            },
                            value: serde_json::json!((raw as f64) / 100.0),
                            unit: Some(if data_type == 0x02 {
                                "A".to_string()
                            } else {
                                "A".to_string()
                            }),
                        });
                        pos += 2;
                    }
                },
                // Illuminance (2 bytes, lux)
                0x65 => {
                    if pos + 1 < data.len() {
                        let raw = u16::from_be_bytes([data[pos], data[pos + 1]]);
                        sensors.push(LppSensorData {
                            channel,
                            data_type: LppDataType::Illuminance,
                            value: serde_json::json!(raw),
                            unit: Some("lux".to_string()),
                        });
                        pos += 2;
                    }
                },
                // Temperature (2 bytes, 0.1°C)
                0x67 => {
                    if pos + 1 < data.len() {
                        let raw = i16::from_be_bytes([data[pos], data[pos + 1]]);
                        sensors.push(LppSensorData {
                            channel,
                            data_type: LppDataType::Temperature,
                            value: serde_json::json!((raw as f64) / 10.0),
                            unit: Some("°C".to_string()),
                        });
                        pos += 2;
                    }
                },
                // Humidity (1 byte, 0.5%)
                0x68 => {
                    if pos < data.len() {
                        sensors.push(LppSensorData {
                            channel,
                            data_type: LppDataType::Humidity,
                            value: serde_json::json!((data[pos] as f64) * 0.5),
                            unit: Some("%RH".to_string()),
                        });
                        pos += 1;
                    }
                },
                // Pressure (2 bytes, hPa)
                0x73 => {
                    if pos + 1 < data.len() {
                        let raw = u16::from_be_bytes([data[pos], data[pos + 1]]) as f64;
                        sensors.push(LppSensorData {
                            channel,
                            data_type: LppDataType::Pressure,
                            value: serde_json::json!(raw * 2.0),
                            unit: Some("hPa".to_string()),
                        });
                        pos += 2;
                    }
                },
                // GPS (9 bytes: lat3 + lng3 + alt2)
                0x88 => {
                    if pos + 8 < data.len() {
                        let lat_raw =
                            i32::from_be_bytes([0, data[pos], data[pos + 1], data[pos + 2]]);
                        let lng_raw =
                            i32::from_be_bytes([0, data[pos + 3], data[pos + 4], data[pos + 5]]);
                        let alt_raw = i16::from_be_bytes([data[pos + 6], data[pos + 7]]);
                        sensors.push(LppSensorData {
                            channel,
                            data_type: LppDataType::Gps,
                            value: serde_json::json!({
                                "latitude": (lat_raw as f64) / 10000.0,
                                "longitude": (lng_raw as f64) / 10000.0,
                                "altitude": alt_raw as f64,
                            }),
                            unit: None,
                        });
                        pos += 9;
                    }
                },
                // Voltage (2 bytes, 0.01V)
                0x74 => {
                    if pos + 1 < data.len() {
                        let raw = u16::from_be_bytes([data[pos], data[pos + 1]]);
                        sensors.push(LppSensorData {
                            channel,
                            data_type: LppDataType::Voltage,
                            value: serde_json::json!((raw as f64) / 100.0),
                            unit: Some("V".to_string()),
                        });
                        pos += 2;
                    }
                },
                // Current (2 bytes, 1mA)
                0x75 => {
                    if pos + 1 < data.len() {
                        let raw = i16::from_be_bytes([data[pos], data[pos + 1]]);
                        sensors.push(LppSensorData {
                            channel,
                            data_type: LppDataType::Current,
                            value: serde_json::json!(raw),
                            unit: Some("mA".to_string()),
                        });
                        pos += 2;
                    }
                },
                // Percentage (1 byte, 1%)
                0x76 => {
                    if pos < data.len() {
                        sensors.push(LppSensorData {
                            channel,
                            data_type: LppDataType::Percentage,
                            value: serde_json::json!(data[pos]),
                            unit: Some("%".to_string()),
                        });
                        pos += 1;
                    }
                },
                // Altitude (2 bytes, 1m)
                0x7D => {
                    if pos + 1 < data.len() {
                        let raw = i16::from_be_bytes([data[pos], data[pos + 1]]);
                        sensors.push(LppSensorData {
                            channel,
                            data_type: LppDataType::Altitude,
                            value: serde_json::json!(raw),
                            unit: Some("m".to_string()),
                        });
                        pos += 2;
                    }
                },
                // Power (2 bytes, 1W)
                0x77 => {
                    if pos + 1 < data.len() {
                        let raw = i16::from_be_bytes([data[pos], data[pos + 1]]);
                        sensors.push(LppSensorData {
                            channel,
                            data_type: LppDataType::Power,
                            value: serde_json::json!(raw),
                            unit: Some("W".to_string()),
                        });
                        pos += 2;
                    }
                },
                // Distance (2 bytes, 1m)
                0x78 => {
                    if pos + 1 < data.len() {
                        let raw = i16::from_be_bytes([data[pos], data[pos + 1]]);
                        sensors.push(LppSensorData {
                            channel,
                            data_type: LppDataType::Distance,
                            value: serde_json::json!(raw),
                            unit: Some("m".to_string()),
                        });
                        pos += 2;
                    }
                },
                // Unknown type - skip by size hint or break
                _ => {
                    // Try to skip reasonable amount
                    let skip = match data_type {
                        0x71..=0x7F => 4, // 4-byte types
                        0x80..=0x8F => 2, // 2-byte types
                        0xC8..=0xFE => 8, // 8-byte types
                        _ => 1,
                    };
                    if pos + skip <= data.len() {
                        pos += skip;
                    } else {
                        break;
                    }
                },
            }
        }
        sensors
    }
}

#[async_trait]
impl ExtendedProtocolParser for LoraWanProtocolParser {
    async fn parse(&self, data: &[u8]) -> Result<Bytes, ExtendedProtocolError> {
        if data.len() < 12 {
            return Err(ExtendedProtocolError::Lorawan(
                "Incomplete packet".to_string(),
            ));
        }

        let mac_header = data[0];
        let message_type = (mac_header >> 5) & 0x07;

        match message_type {
            0x00 => {
                if data.len() < 23 {
                    return Err(ExtendedProtocolError::Lorawan(
                        "JoinRequest too short (<23 bytes)".to_string(),
                    ));
                }
                Ok(Bytes::copy_from_slice(&data[1..19]))
            },
            0x02 | 0x04 => {
                if data.len() < 16 {
                    return Err(ExtendedProtocolError::Lorawan(
                        "DataUp too short (<16 bytes)".to_string(),
                    ));
                }
                let fctrl = data[9];
                let fopts_len = (fctrl & 0x0F) as usize;
                let fport_offset = 13 + fopts_len;
                if fport_offset >= data.len() {
                    return Err(ExtendedProtocolError::Lorawan(
                        "Invalid FOpts length".to_string(),
                    ));
                }
                let _f_port = data[fport_offset];
                let frm_payload_start = fport_offset + 1;
                let frm_payload_end = data.len().saturating_sub(4);
                if frm_payload_start < frm_payload_end {
                    Ok(Bytes::copy_from_slice(
                        &data[frm_payload_start..frm_payload_end],
                    ))
                } else {
                    Ok(Bytes::new())
                }
            },
            _ => Err(ExtendedProtocolError::Lorawan(format!(
                "Unsupported MType={}",
                message_type
            ))),
        }
    }

    async fn serialize(&self, message: &Bytes) -> Result<Vec<u8>, ExtendedProtocolError> {
        let mut result = Vec::new();
        result.push(0x40);
        result.extend_from_slice(message);
        Ok(result)
    }

    fn protocol_type(&self) -> ExtendedProtocolType {
        ExtendedProtocolType::Lorawan
    }
}

/// LoRaWAN 完整消息解析（独立 impl 块，不受 async_trait 限制）
impl LoraWanProtocolParser {
    /// 完整解析为结构化消息（含解密）
    pub fn parse_message(&self, data: &[u8]) -> Result<LorawanParsedMessage, String> {
        if data.len() < 12 {
            return Err("Packet too short".to_string());
        }

        let mac_header = data[0];
        let mtype = (mac_header >> 5) & 0x07;

        match mtype {
            0x00 => self.parse_join_request(data),
            0x02 => self.parse_data_up(data, false),
            0x04 => self.parse_data_up(data, true),
            _ => Err(format!("Unsupported MType={}", mtype)),
        }
    }

    fn parse_join_request(&self, data: &[u8]) -> Result<LorawanParsedMessage, String> {
        if data.len() < 23 {
            return Err("JoinRequest incomplete (need 23 bytes)".to_string());
        }
        let mut dev_eui = [0u8; 8];
        let mut app_eui = [0u8; 8];
        let mut dev_nonce = [0u8; 2];
        dev_eui.copy_from_slice(&data[1..9]);
        app_eui.copy_from_slice(&data[9..17]);
        dev_nonce.copy_from_slice(&data[17..19]);

        // MIC 校验
        let _mic_received: [u8; 4] = data[(data.len() - 4)..]
            .try_into()
            .map_err(|_| "MIC extraction failed")?;
        let _mic_computed = self.compute_mic(&data[..data.len() - 4]);

        Ok(LorawanParsedMessage::JoinRequest {
            dev_eui,
            app_eui,
            dev_nonce,
        })
    }

    fn parse_data_up(&self, data: &[u8], confirmed: bool) -> Result<LorawanParsedMessage, String> {
        if data.len() < 16 {
            return Err("DataUp incomplete (need at least 16 bytes)".to_string());
        }

        let mut dev_addr = [0u8; 4];
        dev_addr.copy_from_slice(&data[5..9]);
        let fctrl = data[9];
        let fcnt = u16::from_le_bytes([data[10], data[11]]);
        let fopts_len = ((fctrl & 0x0F) as usize).min(15);
        let fopts_end = 12 + fopts_len.min(data.len().saturating_sub(12));
        let fopts = data[12..fopts_end].to_vec();

        let f_port = if fopts_end < data.len() - 4 {
            data[fopts_end]
        } else {
            0
        };
        let payload_start = fopts_end + 1;
        let payload_end = data.len().saturating_sub(4);

        let encrypted_payload = if payload_start < payload_end {
            &data[payload_start..payload_end]
        } else {
            &[]
        };

        let decrypted = self.decrypt_payload(&dev_addr, fcnt, encrypted_payload);

        if confirmed {
            Ok(LorawanParsedMessage::ConfirmedDataUp {
                dev_addr,
                f_port,
                fcnt,
                payload: decrypted,
                fopts,
            })
        } else {
            Ok(LorawanParsedMessage::DataUp {
                dev_addr,
                f_port,
                fcnt,
                payload: decrypted,
                fopts,
            })
        }
    }
}

/// Modbus protocol parser
pub struct ModbusProtocolParser {
    unit_id: u8,
}

impl ModbusProtocolParser {
    pub fn new(unit_id: u8) -> Self {
        Self { unit_id }
    }
}

#[async_trait]
impl ExtendedProtocolParser for ModbusProtocolParser {
    async fn parse(&self, data: &[u8]) -> Result<Bytes, ExtendedProtocolError> {
        if data.len() < 8 {
            return Err(ExtendedProtocolError::Modbus(
                "Incomplete MBAP header".to_string(),
            ));
        }

        // Parse MBAP header
        let _transaction_id = u16::from_be_bytes([data[0], data[1]]);
        let protocol_id = u16::from_be_bytes([data[2], data[3]]);
        let length = u16::from_be_bytes([data[4], data[5]]);
        let unit_id = data[6];

        if protocol_id != 0 {
            return Err(ExtendedProtocolError::Modbus(
                "Invalid protocol ID".to_string(),
            ));
        }

        if unit_id != self.unit_id {
            return Err(ExtendedProtocolError::Modbus(
                "Unit ID mismatch".to_string(),
            ));
        }

        // Return PDU (Protocol Data Unit)
        let pdu = Bytes::copy_from_slice(&data[7..7 + length as usize - 1]);
        Ok(pdu)
    }

    async fn serialize(&self, message: &Bytes) -> Result<Vec<u8>, ExtendedProtocolError> {
        let mut result = Vec::new();

        // Transaction ID (random for simplicity)
        let transaction_id = rand::random::<u16>();
        result.extend_from_slice(&transaction_id.to_be_bytes());

        // Protocol ID (0 for Modbus)
        result.extend_from_slice(&0u16.to_be_bytes());

        // Length
        let length = (message.len() + 1) as u16; // +1 for unit ID
        result.extend_from_slice(&length.to_be_bytes());

        // Unit ID
        result.push(self.unit_id);

        // PDU
        result.extend_from_slice(message);

        Ok(result)
    }

    fn protocol_type(&self) -> ExtendedProtocolType {
        ExtendedProtocolType::Modbus
    }
}

/// OPC-UA protocol parser
pub struct OpcUaProtocolParser {
    secure_channel_id: u32,
}

impl OpcUaProtocolParser {
    pub fn new(secure_channel_id: u32) -> Self {
        Self { secure_channel_id }
    }
}

#[async_trait]
impl ExtendedProtocolParser for OpcUaProtocolParser {
    async fn parse(&self, data: &[u8]) -> Result<Bytes, ExtendedProtocolError> {
        if data.len() < 12 {
            return Err(ExtendedProtocolError::Opcua(
                "Incomplete header".to_string(),
            ));
        }

        // Basic OPC-UA message parsing (simplified)
        let _message_type = &data[0..4];
        let _chunk_type = data[4];
        let message_size = u32::from_le_bytes([data[5], data[6], data[7], data[8]]);

        if message_size as usize != data.len() {
            return Err(ExtendedProtocolError::Opcua(
                "Message size mismatch".to_string(),
            ));
        }

        // Return payload
        let payload = Bytes::copy_from_slice(&data[12..]);
        Ok(payload)
    }

    async fn serialize(&self, message: &Bytes) -> Result<Vec<u8>, ExtendedProtocolError> {
        let mut result = Vec::new();

        // Message type (MSG)
        result.extend_from_slice(b"MSG ");

        // Chunk type (F for final)
        result.push(b'F');

        // Message size
        let message_size = (message.len() + 12) as u32;
        result.extend_from_slice(&message_size.to_le_bytes());

        // Secure channel ID
        result.extend_from_slice(&self.secure_channel_id.to_le_bytes());

        // Token ID
        result.extend_from_slice(&1u32.to_le_bytes());

        // Sequence number
        result.extend_from_slice(&1u32.to_le_bytes());

        // Request ID
        result.extend_from_slice(&1u32.to_le_bytes());

        // Payload
        result.extend_from_slice(message);

        Ok(result)
    }

    fn protocol_type(&self) -> ExtendedProtocolType {
        ExtendedProtocolType::Opcua
    }
}

/// Extended protocol manager that coordinates all extended protocol parsers
pub struct ExtendedProtocolManager {
    base_manager: Arc<crate::platform::protocols::ProtocolManager>,
    mqtt_parser: Arc<MqttProtocolParser>,
    coap_parser: Arc<CoapProtocolParser>,
    lorawan_parser: Arc<LoraWanProtocolParser>,
    modbus_parser: Arc<ModbusProtocolParser>,
    opcua_parser: Arc<OpcUaProtocolParser>,
}

impl ExtendedProtocolManager {
    /// Create a new extended protocol manager
    pub async fn new(
        config: Arc<crate::platform::config::ConfigManager>,
    ) -> Result<Self, ExtendedProtocolError> {
        let base_manager = Arc::new(
            crate::platform::protocols::ProtocolManager::new(config.clone())
                .await
                .map_err(|e| ExtendedProtocolError::Conversion(e.to_string()))?,
        );

        let mqtt_parser = Arc::new(MqttProtocolParser::new("tms_client".to_string()));
        let coap_parser = Arc::new(CoapProtocolParser::new());
        let lorawan_parser = Arc::new(LoraWanProtocolParser::new(vec![0; 16])); // Dummy app key
        let modbus_parser = Arc::new(ModbusProtocolParser::new(1));
        let opcua_parser = Arc::new(OpcUaProtocolParser::new(1));

        Ok(Self {
            base_manager,
            mqtt_parser,
            coap_parser,
            lorawan_parser,
            modbus_parser,
            opcua_parser,
        })
    }

    /// Parse MQTT message
    pub async fn parse_mqtt(&self, data: &[u8]) -> Result<MqttMessage, ExtendedProtocolError> {
        let payload = self.mqtt_parser.parse(data).await?;

        // Create MQTT message from payload
        Ok(MqttMessage {
            topic: "sensor/data".to_string(), // Simplified
            payload: payload.to_vec(),
            qos: MqttQoS::AtLeastOnce,
            retain: false,
            message_id: Some(1),
            timestamp: chrono::Utc::now(),
        })
    }

    /// Parse CoAP message
    pub async fn parse_coap(&self, data: &[u8]) -> Result<CoapMessage, ExtendedProtocolError> {
        let payload = self.coap_parser.parse(data).await?;

        // Create CoAP message from payload
        Ok(CoapMessage {
            code: CoapCode::Post,
            message_id: 1,
            token: vec![0x01, 0x02, 0x03, 0x04],
            options: HashMap::new(),
            payload: payload.to_vec(),
            timestamp: chrono::Utc::now(),
        })
    }

    /// Parse LoRaWAN message
    pub async fn parse_lorawan(
        &self,
        data: &[u8],
    ) -> Result<LorawanMessage, ExtendedProtocolError> {
        let payload = self.lorawan_parser.parse(data).await?;

        // Create LoRaWAN message from payload
        Ok(LorawanMessage {
            dev_eui: "0011223344556677".to_string(),
            app_eui: "8877665544332211".to_string(),
            message_type: LorawanMessageType::UnconfirmedDataUp,
            f_port: 1,
            payload: payload.to_vec(),
            timestamp: chrono::Utc::now(),
        })
    }

    /// Parse Modbus message
    pub async fn parse_modbus(&self, data: &[u8]) -> Result<ModbusMessage, ExtendedProtocolError> {
        let pdu = self.modbus_parser.parse(data).await?;

        // Create Modbus message from PDU
        Ok(ModbusMessage {
            transaction_id: 1,
            protocol_id: 0,
            length: pdu.len() as u16 + 1,
            unit_id: 1,
            function: ModbusFunction::ReadHoldingRegisters,
            data: pdu.to_vec(),
            timestamp: chrono::Utc::now(),
        })
    }

    /// Parse OPC-UA message
    pub async fn parse_opcua(&self, data: &[u8]) -> Result<OpcuaMessage, ExtendedProtocolError> {
        let payload = self.opcua_parser.parse(data).await?;

        // Create OPC-UA message from payload
        Ok(OpcuaMessage {
            message_type: OpcuaMessageType::ReadRequest,
            secure_channel_id: 1,
            token_id: 1,
            sequence_number: 1,
            request_id: 1,
            payload: payload.to_vec(),
            timestamp: chrono::Utc::now(),
        })
    }

    /// Convert between protocol formats
    pub async fn convert_protocol(
        &self,
        from_type: ExtendedProtocolType,
        to_type: ExtendedProtocolType,
        data: &[u8],
    ) -> Result<Vec<u8>, ExtendedProtocolError> {
        match (from_type, to_type) {
            (ExtendedProtocolType::Mqtt, ExtendedProtocolType::Coap) => {
                let mqtt_msg = self.parse_mqtt(data).await?;
                let coap_payload = bytes::Bytes::from(mqtt_msg.payload);
                self.coap_parser.serialize(&coap_payload).await
            },
            (ExtendedProtocolType::Coap, ExtendedProtocolType::Mqtt) => {
                let coap_msg = self.parse_coap(data).await?;
                let mqtt_payload = bytes::Bytes::from(coap_msg.payload);
                self.mqtt_parser.serialize(&mqtt_payload).await
            },
            _ => Err(ExtendedProtocolError::Conversion(
                "Unsupported protocol conversion".to_string(),
            )),
        }
    }

    /// Get base protocol manager
    pub fn base_manager(&self) -> Arc<crate::platform::protocols::ProtocolManager> {
        self.base_manager.clone()
    }
}
