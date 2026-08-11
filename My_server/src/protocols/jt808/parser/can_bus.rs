//! 0x0705 CAN 总线数据上传解析（JT/T 808 标准消息，Phase 1.1）
//!
//! 消息体格式：
//! - CAN 总线数据采集时间 DWORD（ms）
//! - CAN 数据组（可多组）：
//!   - CAN 通道 ID BYTE
//!   - 帧 ID DWORD：bit31=1 表示扩展格式（数据长度可变），低 29 位为 CAN 帧 ID
//!   - 数据：标准格式固定 8 字节；扩展格式为 长度 WORD + 数据
use super::models::{CanBusItem, CanBusReport, ParseError};
use tracing::debug;

/// CAN 通道 ID + 帧 ID 的最小组长（不含数据）
const MIN_ITEM_HEADER: usize = 5;
/// 标准 CAN 数据长度
const STD_CAN_DATA_LEN: usize = 8;

/// 解析 0x0705 CAN 总线数据上传消息体
pub(super) fn parse_0x0705(body: &[u8]) -> Result<CanBusReport, ParseError> {
    if body.len() < 4 + MIN_ITEM_HEADER {
        debug!("0x0705 body too short: {} bytes", body.len());
        return Err(ParseError::InvalidLength);
    }

    let collect_time_ms = u32::from_be_bytes([body[0], body[1], body[2], body[3]]);
    let mut items = Vec::new();
    let mut offset = 4usize;

    while offset + MIN_ITEM_HEADER <= body.len() {
        let channel = body[offset];
        let frame_word = u32::from_be_bytes([
            body[offset + 1],
            body[offset + 2],
            body[offset + 3],
            body[offset + 4],
        ]);
        offset += MIN_ITEM_HEADER;

        let extended = (frame_word & 0x8000_0000) != 0;
        let frame_id = frame_word & 0x1FFF_FFFF;

        if extended {
            // 扩展格式：2 字节长度 + 数据
            if offset + 2 > body.len() {
                debug!("0x0705 extended item truncated at offset {}", offset);
                break;
            }
            let data_len = u16::from_be_bytes([body[offset], body[offset + 1]]) as usize;
            offset += 2;
            if offset + data_len > body.len() {
                debug!("0x0705 extended item data truncated (need {})", data_len);
                break;
            }
            items.push(CanBusItem {
                channel,
                frame_id,
                extended: true,
                data: body[offset..offset + data_len].to_vec(),
            });
            offset += data_len;
        } else {
            // 标准格式：固定 8 字节
            if offset + STD_CAN_DATA_LEN > body.len() {
                debug!("0x0705 standard item truncated at offset {}", offset);
                break;
            }
            items.push(CanBusItem {
                channel,
                frame_id,
                extended: false,
                data: body[offset..offset + STD_CAN_DATA_LEN].to_vec(),
            });
            offset += STD_CAN_DATA_LEN;
        }
    }

    debug!(
        "0x0705 parsed: collect_time={}ms, {} CAN items",
        collect_time_ms,
        items.len()
    );
    Ok(CanBusReport {
        collect_time_ms,
        items,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_0x0705_standard_items() {
        let mut body = vec![];
        body.extend_from_slice(&12345u32.to_be_bytes()); // 采集时间
        // 第一组：通道 1，帧 ID 0x18FEF100，8 字节数据
        body.push(1);
        body.extend_from_slice(&0x18FEF100u32.to_be_bytes());
        body.extend_from_slice(&[0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88]);
        // 第二组：通道 2，帧 ID 0x0CF00400
        body.push(2);
        body.extend_from_slice(&0x0CF00400u32.to_be_bytes());
        body.extend_from_slice(&[0xAA; 8]);

        let report = parse_0x0705(&body).expect("parse 0x0705");
        assert_eq!(report.collect_time_ms, 12345);
        assert_eq!(report.items.len(), 2);
        assert_eq!(report.items[0].channel, 1);
        assert_eq!(report.items[0].frame_id, 0x18FEF100);
        assert!(!report.items[0].extended);
        assert_eq!(report.items[0].data.len(), 8);
        assert_eq!(report.items[1].channel, 2);
        assert_eq!(report.items[1].data, vec![0xAA; 8]);
    }

    #[test]
    fn test_parse_0x0705_extended_item() {
        let mut body = vec![];
        body.extend_from_slice(&500u32.to_be_bytes());
        // 扩展格式：bit31=1 + 帧 ID 0x100，长度 3，数据 3 字节
        body.push(1);
        body.extend_from_slice(&(0x8000_0000u32 | 0x100).to_be_bytes());
        body.extend_from_slice(&3u16.to_be_bytes());
        body.extend_from_slice(&[0xDE, 0xAD, 0xBE]);

        let report = parse_0x0705(&body).expect("parse 0x0705 extended");
        assert_eq!(report.items.len(), 1);
        let item = &report.items[0];
        assert!(item.extended);
        assert_eq!(item.frame_id, 0x100);
        assert_eq!(item.data, vec![0xDE, 0xAD, 0xBE]);
    }

    #[test]
    fn test_parse_0x0705_too_short() {
        assert!(matches!(parse_0x0705(&[0u8; 6]), Err(ParseError::InvalidLength)));
    }
}
