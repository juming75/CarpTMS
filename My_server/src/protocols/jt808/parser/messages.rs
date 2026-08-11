//! 终端通用消息解析：鉴权 / 注册 / 注销 / 通用应答 / 事件 / 提问应答 / 多媒体事件

use super::frame::{MIN_BODY_0X0001, MIN_BODY_0X0100, MIN_BODY_0X0800};
use super::models::*;
use tracing::debug;

/// 解析 0x0102 鉴权消息体中的鉴权码
///
/// JT/T 808 标准: 0x0102 消息体包含鉴权码字符串
/// 鉴权码由平台在 0x8100 注册应答中下发，终端保存后用于 0x0102 鉴权
/// 格式: auth_code[;imei;software_version]（分号分隔）
pub(super) fn parse_0x0102_auth(body: &[u8]) -> String {
    let auth_str = String::from_utf8_lossy(body).to_string();
    auth_str
        .split(|c: char| c == ' ' || c == ',' || c == ';')
        .next()
        .unwrap_or("")
        .trim()
        .to_string()
}

/// 解析0x0301事件报告消息
pub(super) fn parse_0x0301(body: &[u8]) -> Result<EventReport, ParseError> {
    debug!("Parsing 0x0301 event report");

    if body.is_empty() {
        return Err(ParseError::InvalidLength);
    }

    let event_id = body[0];
    let event_content = if body.len() > 1 {
        body[1..].to_vec()
    } else {
        Vec::new()
    };

    debug!(
        "Event report: event_id={}, content_len={}",
        event_id,
        event_content.len()
    );

    Ok(EventReport {
        event_id,
        event_content,
    })
}

/// 解析0x0302提问应答消息
pub(super) fn parse_0x0302(body: &[u8]) -> Result<QuestionAnswer, ParseError> {
    debug!("Parsing 0x0302 question answer");

    if body.len() < 2 {
        return Err(ParseError::InvalidLength);
    }

    let question_id = u16::from_be_bytes([body[0], body[1]]);
    let answer = if body.len() > 2 {
        body[2..].to_vec()
    } else {
        Vec::new()
    };

    debug!(
        "Question answer: question_id={}, answer_len={}",
        question_id,
        answer.len()
    );

    Ok(QuestionAnswer {
        question_id,
        answer,
    })
}

/// 解析0x0100终端注册消息（JT808标准消息ID）
pub(super) fn parse_0x0100(body: &[u8]) -> Result<TerminalRegister, ParseError> {
    debug!("Parsing 0x0100 terminal register");

    // 最小长度: 省(2) + 市(2) + 制造商ID(5) + 终端型号(20) + 终端ID(7) + 车牌颜色(1) + 车牌(0-25)
    if body.len() < MIN_BODY_0X0100 {
        return Err(ParseError::InvalidLength);
    }

    let mut offset = 0;

    let province_id = u16::from_be_bytes([body[offset], body[offset + 1]]);
    offset += 2;

    let city_id = u16::from_be_bytes([body[offset], body[offset + 1]]);
    offset += 2;

    let manufacturer_id = String::from_utf8_lossy(&body[offset..offset + 5])
        .trim()
        .to_string();
    offset += 5;

    let terminal_model = String::from_utf8_lossy(&body[offset..offset + 20])
        .trim()
        .to_string();
    offset += 20;

    let terminal_id = String::from_utf8_lossy(&body[offset..offset + 7])
        .trim()
        .to_string();
    offset += 7;

    let plate_color = body[offset];
    offset += 1;

    let plate_number = String::from_utf8_lossy(&body[offset..]).trim().to_string();

    debug!(
        "Terminal register: manufacturer={}, model={}, terminal_id={}, plate={}",
        manufacturer_id, terminal_model, terminal_id, plate_number
    );

    Ok(TerminalRegister {
        province_id,
        city_id,
        manufacturer_id,
        terminal_model,
        terminal_id,
        plate_color,
        plate_number,
    })
}

/// 解析0x0001通用应答消息（终端→平台）
///
/// 根据JT808标准，消息体格式为：
/// - 应答流水号（2字节）- 对应平台发送消息的流水号
/// - 应答ID（2字节）- 对应平台发送消息的消息ID
/// - 结果（1字节）- 0=成功，其他=失败
pub(super) fn parse_0x0001(body: &[u8]) -> Result<GeneralResponse, ParseError> {
    debug!("Parsing 0x0001 general response");
    if body.len() < MIN_BODY_0X0001 {
        return Err(ParseError::InvalidLength);
    }
    // 【修复】按照JT808标准：先应答流水号，后应答ID
    let resp_flow_no = u16::from_be_bytes([body[0], body[1]]);
    let resp_msg_id = u16::from_be_bytes([body[2], body[3]]);
    let result = body[4];
    debug!(
        "[GeneralResponse] resp_flow_no={}, resp_msg_id=0x{:04X}, result={}",
        resp_flow_no, resp_msg_id, result
    );
    Ok(GeneralResponse {
        resp_msg_id,
        resp_flow_no,
        result,
    })
}

/// 解析0x0800多媒体事件信息上传（P2 结构化解析）
pub(super) fn parse_media_event(body: &[u8]) -> Result<MediaEventReport, ParseError> {
    debug!("Parsing 0x0800 media event, body_len={}", body.len());
    if body.len() < MIN_BODY_0X0800 {
        return Err(ParseError::InvalidLength);
    }
    let media_id = u32::from_be_bytes([body[0], body[1], body[2], body[3]]);
    let media_type = body[4];
    let format = body[5];
    let event_id = body[6];
    let channel_id = body[7];
    let alarm_flag = if body.len() >= 16 {
        // V2019: 8字节报警标志
        u64::from_be_bytes([
            body[8], body[9], body[10], body[11], body[12], body[13], body[14], body[15],
        ])
    } else {
        // V2011/2013: 4字节报警标志
        u64::from(u32::from_be_bytes([body[8], body[9], body[10], body[11]]))
    };
    debug!(
        "[MediaEvent] id={}, type={}, format={}, event={}, ch={}, alarm={:016X}",
        media_id, media_type, format, event_id, channel_id, alarm_flag
    );
    Ok(MediaEventReport {
        media_id,
        media_type,
        format,
        event_id,
        channel_id,
        alarm_flag,
        location: None, // 位置信息后续可扩展解析
    })
}

/// 解析0x0900终端注销消息
pub(super) fn parse_0x0900(body: &[u8]) -> Result<TerminalDeregister, ParseError> {
    debug!("Parsing 0x0900 terminal deregister");

    if body.is_empty() {
        return Err(ParseError::InvalidLength);
    }

    let deregister_type = body[0];

    debug!("Terminal deregister: type={}", deregister_type);

    Ok(TerminalDeregister { deregister_type })
}
