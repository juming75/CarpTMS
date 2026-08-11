//! JT808 帧级解析：起止标识、转义处理、版本感知帧头、校验和验证

use super::models::{JT808Frame, ParseError};
use super::version::{
    parse_versioned_header, parse_versioned_header_forced, unescape, verify_checksum, Jt808Version,
};
use tracing::{debug, error, warn};

// ==================== 帧常量 ====================

/// 最大帧大小限制（64KB），防止 DoS 攻击
/// JT808 正常帧通常 < 2KB，64KB 作为防御性上限
pub(super) const MAX_FRAME_SIZE: usize = 65536;

/// 帧标识符 (0x7E)
pub(super) const FRAME_DELIMITER: u8 = 0x7E;

/// 最小帧长度: 起始符(1) + 消息ID(2) + 属性(2) + 手机号(6) + 流水号(2) + 校验(1) + 结束符(1) = 15
pub(super) const MIN_FRAME_LEN: usize = 15;

/// 0x0704 批量上报数据项长度合理范围
pub(super) const BATCH_ITEM_LEN_MIN: usize = 28;
pub(super) const BATCH_ITEM_LEN_MAX: usize = 200;

/// 各消息类型最小消息体长度
pub(super) const MIN_BODY_0X0200: usize = 28;
pub(super) const MIN_BODY_0X1201: usize = 26;
pub(super) const MIN_BODY_0X0100: usize = 37;
pub(super) const MIN_BODY_0X0800: usize = 12;
pub(super) const MIN_BODY_0X0001: usize = 5;
pub(super) const MIN_BODY_0X0704: usize = 3;

/// 版本感知的 JT808 协议帧解析（对外暴露的顶层入口）
///
/// 自动检测协议版本 (V2011/V2013/V2019)。
/// 对于已知版本的设备，建议使用 [`parse_frame_with_version`] 以避免
/// V2011/V2013 在 bit14=0 时的歧义。
pub fn parse_frame(data: &[u8]) -> Result<JT808Frame, ParseError> {
    parse_frame_inner(data, None)
}

/// 强制指定版本的 JT808 帧解析
///
/// 跳过自动版本检测，直接使用指定版本的帧头布局解析。
/// 适用于：
/// - 设备已注册且版本已知（通过 DCM/DB）
/// - 设备未正确设置 bit14 导致自动检测失败
/// - 需要确保特定设备始终使用固定版本解析
pub fn parse_frame_with_version(
    data: &[u8],
    version: Jt808Version,
) -> Result<JT808Frame, ParseError> {
    parse_frame_inner(data, Some(version))
}

/// 内部实现：可选强制版本的帧解析
fn parse_frame_inner(
    data: &[u8],
    forced_version: Option<Jt808Version>,
) -> Result<JT808Frame, ParseError> {
    debug!("[JT808-PARSER] === parse_frame() START ===");
    debug!(
        "[JT808-PARSER] Input: {} bytes, hex={:02x?}",
        data.len(),
        data
    );

    // DoS 防御：拒绝超过 MAX_FRAME_SIZE 的超大帧
    debug!(
        "[JT808-PARSER] Checking frame size: {} bytes vs MAX_FRAME_SIZE {}",
        data.len(),
        MAX_FRAME_SIZE
    );
    if data.len() > MAX_FRAME_SIZE {
        error!(
            "[JT808-PARSER] Frame size {} exceeds MAX_FRAME_SIZE {} bytes, rejecting for DoS prevention",
            data.len(), MAX_FRAME_SIZE
        );
        return Err(ParseError::InvalidLength);
    }

    // 去除转义字符（JT808标准规则：0x7D 0x01 → 0x7D, 0x7D 0x02 → 0x7E）
    // 注意：如果数据已经被 Jt808Codec.decode() 转义过，这里不会重复转义（因为转义后不再包含转义序列）
    let unescaped = match unescape(data) {
        Ok(u) => {
            debug!("[JT808-PARSER] Unescape OK: {} bytes", u.len());
            u
        },
        Err(_) => {
            error!("[JT808-PARSER] Unescape FAILED!");
            return Err(ParseError::InvalidEscape);
        },
    };

    // 验证起始和结束标识
    if unescaped.is_empty()
        || unescaped[0] != FRAME_DELIMITER
        || unescaped.last() != Some(&FRAME_DELIMITER)
    {
        error!(
            "[JT808-PARSER] Invalid frame markers: start=0x{:02x}, end=0x{:02x}",
            if unescaped.is_empty() {
                0
            } else {
                unescaped[0]
            },
            unescaped.last().copied().unwrap_or(0)
        );
        return Err(ParseError::InvalidFrameHeader);
    }

    // 最小帧长度: 起始符(1) + 消息ID(2) + 属性(2) + 手机号(6) + 流水号(2) + 校验(1) + 结束符(1) = 15
    if unescaped.len() < MIN_FRAME_LEN {
        error!(
            "[JT808-PARSER] Frame too short: {} < {}",
            unescaped.len(),
            MIN_FRAME_LEN
        );
        return Err(ParseError::InvalidLength);
    }

    // 使用版本感知的帧头解析（自动检测或强制指定）
    let header = match forced_version {
        Some(ver) => match parse_versioned_header_forced(&unescaped, ver) {
            Ok(h) => {
                debug!("[JT808-PARSER] Header parsed (forced {:?}): msg_id=0x{:04X}, body_len={}, phone={}, header_len={}",
                          ver, h.msg_id, h.body_len, h.phone, h.header_len);
                h
            },
            Err(e) => {
                error!(
                    "[JT808-PARSER] parse_versioned_header_forced({:?}) FAILED: {}",
                    ver, e
                );
                return Err(ParseError::InvalidFrameHeader);
            },
        },
        None => match parse_versioned_header(&unescaped) {
            Ok(h) => {
                debug!("[JT808-PARSER] Header parsed (auto): msg_id=0x{:04X}, body_len={}, version={:?}, phone={}, header_len={}",
                          h.msg_id, h.body_len, h.version, h.phone, h.header_len);
                h
            },
            Err(e) => {
                error!("[JT808-PARSER] parse_versioned_header FAILED: {}", e);
                return Err(ParseError::InvalidFrameHeader);
            },
        },
    };

    // 计算消息体位置
    // [P1 BugFix] body_start = header_len + 1 因为位置0是起始标志0x7E
    // 之前 body_start = header_len 导致body多包含1字节(flow_no低位)
    // 对于0x0200帧，vendor offset检测(>=29字节)补偿了此偏移
    // 但对于0x0001等短帧，body偏移错误导致ACK解析异常
    let body_start = header.header_len + 1;
    let body_end = body_start + header.body_len;

    debug!(
        "[JT808-PARSER] Body position: start={}, end={}, frame_len={}",
        body_start,
        body_end,
        unescaped.len()
    );

    // 帧结构: [start(1)] [header(header_len-1)] [body(body_len)] [checksum(1)] [end(1)]
    // 总长度 = 1 + (header_len-1) + body_len + 1 + 1 = header_len + body_len + 2
    // 但部分终端的 body_len 可能多算1字节，需要容错处理
    // 可用body最大长度 = unescaped.len() - body_start - 1(校验) - 1(结束符)
    let max_body_len = if unescaped.len() >= body_start + 2 {
        unescaped.len() - body_start - 2
    } else {
        0
    };

    // [BUGFIX] 当 body_len=0 时（如心跳帧0x0002），max_body_len=0 是正确的
    // JT808-2011心跳帧格式：7e + msg_id(2) + body_attrs(2, body_len=0) + phone(6) + flow_no(2) + checksum(1) + 7e = 15字节
    // 此时 max_body_len = 15 - 13 - 2 = 0，这是正常情况，不应报错
    if max_body_len == 0 && header.body_len > 0 {
        error!("[JT808-PARSER] Frame too short for body: frame_len={}, header_len={}, declared_body_len={}", unescaped.len(), body_start, header.body_len);
        return Err(ParseError::InvalidLength);
    }

    let actual_body_end = body_start + max_body_len;

    if header.body_len > max_body_len {
        warn!(
            "[JT808-PARSER] Body length mismatch: declared={}, available={}, clamping to available",
            header.body_len, max_body_len
        );
    }

    let body = &unescaped[body_start..actual_body_end];

    // 验证校验码 (校验范围: 起始符后到正文结束)
    let crc_pos = actual_body_end;
    let checksum = unescaped[crc_pos];

    if !verify_checksum(&unescaped[1..crc_pos], checksum) {
        error!(
            "[JT808-PARSER] CHECKSUM MISMATCH! frame_crc=0x{:02X} at pos={}",
            checksum, crc_pos
        );
        error!(
            "[JT808-PARSER] Data being checked ({} bytes): {:02x?}",
            crc_pos - 1,
            &unescaped[1..crc_pos]
        );
        return Err(ParseError::ChecksumError);
    }

    debug!("[JT808-PARSER] Checksum OK (0x{:02X})", checksum);
    debug!("[JT808-PARSER] === parse_frame() SUCCESS ===");

    Ok(JT808Frame {
        msg_id: header.msg_id,
        msg_attr: header.msg_attr,
        phone: header.phone,
        phone_bcd: header.phone_bcd,
        flow_no: header.flow_no,
        body: body.to_vec(),
        checksum,
        version: header.version,
        is_packet: header.is_packet,
        // JT808-2019 属性 bit10=1 表示消息体加密（国密 SM4-ECB）
        is_encrypted: (header.msg_attr & super::encryption::ENCRYPTION_FLAG_MASK) != 0,
    })
}
