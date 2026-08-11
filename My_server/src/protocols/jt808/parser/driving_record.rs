//! 0x0700 行驶记录仪数据上传解析（JT/T 808 标准消息，Phase 1.1）
//!
//! 消息体格式：
//! - 数据块命令字 BYTE（0x82=采集指令响应, 0x83=事件记录, 0x84=事故记录）
//! - 数据块：GB/T 19056 定义的数据结构（原样透传，深度解析由上层业务按需处理）
use super::models::{DrivingRecordUpload, ParseError};
use tracing::debug;

/// 解析 0x0700 行驶记录仪数据上传消息体
pub(super) fn parse_0x0700(body: &[u8]) -> Result<DrivingRecordUpload, ParseError> {
    if body.is_empty() {
        debug!("0x0700 body empty");
        return Err(ParseError::InvalidLength);
    }

    let command_word = body[0];
    debug!(
        "0x0700 parsed: command_word=0x{:02X}, data_len={}",
        command_word,
        body.len() - 1
    );
    Ok(DrivingRecordUpload {
        command_word,
        data: body[1..].to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_0x0700() {
        let body = [0x82u8, 0x01, 0x02, 0x03, 0x04];
        let upload = parse_0x0700(&body).expect("parse 0x0700");
        assert_eq!(upload.command_word, 0x82);
        assert_eq!(upload.data, vec![0x01, 0x02, 0x03, 0x04]);
    }

    #[test]
    fn test_parse_0x0700_empty_body() {
        assert!(matches!(parse_0x0700(&[]), Err(ParseError::InvalidLength)));
    }

    #[test]
    fn test_parse_0x0700_command_only() {
        let upload = parse_0x0700(&[0x83]).expect("parse 0x0700 command-only");
        assert_eq!(upload.command_word, 0x83);
        assert!(upload.data.is_empty());
    }
}
