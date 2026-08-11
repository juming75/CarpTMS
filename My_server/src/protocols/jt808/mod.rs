//! / JT808协议模块
//!
//! 支持 JT/T 808-2011 / 2013 / 2019 三个版本：
//! - 2011：6字节BCD手机号，12字节基本消息头
//! - 2013：增加版本号字段，支持10字节手机号
//! - 2019：16字节扩展消息头，10字节手机号，消息体加密
//!
//! 自动检测协议版本并提供版本感知的解析和编码。

pub mod command;
pub mod models;
pub mod parser;
pub mod sensor;
pub mod session;
pub mod storage;
pub mod version;

#[cfg(test)]
mod parser_test;

pub use command::{
    encode_jt808_frame, encode_jt808_response_frame, CommandError, CommandStatus, Jt808Command,
    Jt808CommandBuilder, Jt808CommandId, Jt808CommandQueue, SendCommand, TakePhotoParams,
};
pub use models::*;
// Phase5-D4: 导出统一错误类型
pub use models::IotProtocolError;
pub use parser::{parse_body, parse_body_data, parse_frame, parse_frame_with_version, JT808Parser};
// 国密 SM4 消息体加密接入（Phase 0: 安全合规）
pub use parser::encryption::{
    decrypt_body, decrypt_frame, encrypt_body, is_body_encrypted, key_from_env, parse_key_from_hex,
    resolve_decrypt_key, ENCRYPTION_FLAG_MASK, ENV_SM4_KEY,
};
pub use session::{
    AuthStatus, DeviceConnect, DeviceDisconnect, DeviceHeartbeat, GetAllSessions,
    Jt808DeviceSession, Jt808SessionManager, QuerySession, SessionError, UpdateSession,
};
pub use storage::{
    Jt808AlarmRecord, Jt808CommandRecord, Jt808DeviceSessionRecord, Jt808LocationRecord,
    Jt808Repository, Jt808StorageError,
};
pub use version::{
    normalize_terminal_no, parse_bcd_time, parse_protocol_version_str, parse_versioned_header,
    to_protocol_terminal_no, unescape, verify_checksum, Jt808Version, VersionedFrameHeader,
};

/// JT808 协议包装器（实现 base::Protocol trait，用于 ProtocolFactory）
pub struct Jt808Protocol;

impl Default for Jt808Protocol {
    fn default() -> Self {
        Self::new()
    }
}

impl Jt808Protocol {
    pub fn new() -> Self {
        Self
    }
}

impl crate::protocols::base::Protocol for Jt808Protocol {
    fn parse(
        &self,
        data: &[u8],
    ) -> Result<crate::protocols::base::ProtocolData, crate::protocols::base::ProtocolError> {
        match JT808Parser::parse_frame(data) {
            Ok(frame) => Ok(crate::protocols::base::ProtocolData::new(
                frame.phone.clone(),
                format!("{:04X}", frame.msg_id),
            )
            .with_raw_data(data.to_vec())),
            Err(e) => Err(crate::protocols::base::ProtocolError::ParsingError(
                e.to_string(),
            )),
        }
    }

    fn generate(
        &self,
        _data: &crate::protocols::base::ProtocolData,
    ) -> Result<Vec<u8>, crate::protocols::base::ProtocolError> {
        Err(crate::protocols::base::ProtocolError::UnsupportedCommand("JT808 generate not implemented at Protocol trait level; use encode_jt808_frame directly".into()))
    }

    fn name(&self) -> &str {
        "JT808"
    }

    fn version(&self) -> &str {
        "2013/2019"
    }

    fn validate(&self, data: &[u8]) -> bool {
        data.len() >= 12 && data[0] == 0x7E && data[data.len() - 1] == 0x7E
    }

    fn supported_commands(&self) -> Vec<&str> {
        vec!["0x0001", "0x0002", "0x0100", "0x0102", "0x0200", "0x0704"]
    }
}
