use super::parser::{parse_body_data, JT808Parser};
use super::version::{normalize_terminal_no, Jt808Version};
use serial_test::serial;

#[test]
fn test_parse_0x0001_general_response_normal() {
    // 国标字段顺序: 先应答流水号(2B)，再应答消息ID(2B)，最后结果(1B)
    let body = [0x09, 0x20, 0x00, 0x01, 0x00];
    let result = JT808Parser::parse_0x0001(&body).unwrap();

    assert_eq!(result.resp_flow_no, 0x0920);
    assert_eq!(result.resp_msg_id, 0x0001);
    assert_eq!(result.result, 0x00);
}

#[test]
fn test_parse_0x0001_general_response_short_body() {
    let body = [0x09, 0x20, 0x00];
    let result = JT808Parser::parse_0x0001(&body);

    assert!(result.is_err());
}

#[test]
fn test_parse_0x0001_general_response_zero_body() {
    let body = [];
    let result = JT808Parser::parse_0x0001(&body);

    assert!(result.is_err());
}

#[test]
fn test_parse_0x0100_terminal_register_normal() {
    // 0x0100 requires min 37 bytes: 省(2)+市(2)+制造商(5)+终端型号(20)+终端ID(7)+车牌颜色(1)+车牌(>=0)
    let mut body = vec![0u8; 40];
    let mut offset = 0;
    // 省域ID (2 bytes)
    body[offset] = 0x00;
    body[offset + 1] = 0x01;
    offset += 2;
    // 市域ID (2 bytes)
    body[offset] = 0x00;
    body[offset + 1] = 0x02;
    offset += 2;
    // 制造商ID (5 bytes ASCII)
    body[offset..offset + 5].copy_from_slice(b"ABCDE");
    offset += 5;
    // 终端型号 (20 bytes ASCII, space padded)
    body[offset..offset + 20].copy_from_slice(b"MODEL               ");
    offset += 20;
    // 终端ID (7 bytes ASCII)
    body[offset..offset + 7].copy_from_slice(b"TERM01 ");
    offset += 7;
    // 车牌颜色 (1 byte)
    body[offset] = 0x01;
    offset += 1;
    // 车牌号码 (remaining bytes)
    body[offset..offset + 3].copy_from_slice(b"123");

    let result = JT808Parser::parse_0x0100(&body).unwrap();
    assert_eq!(result.plate_number, "123");
    assert_eq!(result.province_id, 1);
    assert_eq!(result.city_id, 2);
}

#[test]
fn test_parse_0x0100_terminal_register_short_body() {
    let body = [0x31, 0x33, 0x38];
    let result = JT808Parser::parse_0x0100(&body);

    assert!(result.is_err());
}

#[test]
fn test_parse_0x0200_location_report_big_endian() {
    // 0x0200 body format: alarm(4) + status(4) + lat(4) + lng(4) + alt(2) + speed(2) + dir(2) + time(6) = 28 bytes
    let lat: i32 = (39.9042 * 1_000_000.0) as i32;
    let lng: i32 = (116.4074 * 1_000_000.0) as i32;

    let mut body = vec![0u8; 28];
    body[0..4].copy_from_slice(&0u32.to_be_bytes()); // alarm_flag
    body[4..8].copy_from_slice(&0u32.to_be_bytes()); // status
    body[8..12].copy_from_slice(&lat.to_be_bytes()); // latitude
    body[12..16].copy_from_slice(&lng.to_be_bytes()); // longitude
    body[16..18].copy_from_slice(&0u16.to_be_bytes()); // altitude
    body[18..20].copy_from_slice(&0u16.to_be_bytes()); // speed
    body[20..22].copy_from_slice(&0u16.to_be_bytes()); // direction
                                                       // BCD time: 26-07-07 19:00:00
    body[22] = 0x26;
    body[23] = 0x07;
    body[24] = 0x07;
    body[25] = 0x19;
    body[26] = 0x00;
    body[27] = 0x00;

    let result = parse_body_data(0x0200, &body);
    assert!(result.is_ok());
}

#[test]
fn test_parse_0x0200_location_report_short_body() {
    let body = [0x31, 0x33, 0x38];
    let result = parse_body_data(0x0200, &body);

    assert!(result.is_err());
}

#[test]
fn test_detect_lat_lng_big_endian() {
    let lat: i32 = (39.9042 * 1_000_000.0) as i32;
    let lng: i32 = (116.4074 * 1_000_000.0) as i32;

    let mut data = vec![0u8; 12];
    data[0..4].copy_from_slice(&lat.to_be_bytes());
    data[4..8].copy_from_slice(&lng.to_be_bytes());

    let (result_lat, result_lng) = JT808Parser::detect_lat_lng(&data, 0, 4);

    assert!((result_lat - 39.9042).abs() < 0.0001);
    assert!((result_lng - 116.4074).abs() < 0.0001);
}

#[test]
fn test_detect_lat_lng_little_endian() {
    let lat: i32 = (39.9042 * 1_000_000.0) as i32;
    let lng: i32 = (116.4074 * 1_000_000.0) as i32;

    let mut data = vec![0u8; 12];
    data[0..4].copy_from_slice(&lat.to_le_bytes());
    data[4..8].copy_from_slice(&lng.to_le_bytes());

    let (result_lat, result_lng) = JT808Parser::detect_lat_lng(&data, 0, 4);

    assert!((result_lat - 39.9042).abs() < 0.0001);
    assert!((result_lng - 116.4074).abs() < 0.0001);
}

#[test]
fn test_detect_lat_lng_outside_china() {
    let lat: i32 = (10.0 * 1_000_000.0) as i32;
    let lng: i32 = (50.0 * 1_000_000.0) as i32;

    let mut data = vec![0u8; 12];
    data[0..4].copy_from_slice(&lat.to_be_bytes());
    data[4..8].copy_from_slice(&lng.to_be_bytes());

    let (result_lat, result_lng) = JT808Parser::detect_lat_lng(&data, 0, 4);

    assert!((result_lat - 10.0).abs() < 0.0001);
    assert!((result_lng - 50.0).abs() < 0.0001);
}

#[test]
fn test_parse_0x0102_auth_request_space_delimiter() {
    let body = b"123456 IMEI123456789012345 V1.0";
    let result = parse_body_data(0x0102, body).unwrap();

    match result {
        super::models::Jt808BodyData::AuthRequest(auth) => {
            assert_eq!(auth.auth_code, "123456");
            assert_eq!(auth.imei, Some("IMEI123456789012345".to_string()));
            assert_eq!(auth.software_version, Some("V1.0".to_string()));
        },
        _ => panic!("Expected AuthRequest"),
    }
}

#[test]
fn test_parse_0x0102_auth_request_comma_delimiter() {
    let body = b"123456,IMEI123456789012345,V1.0";
    let result = parse_body_data(0x0102, body).unwrap();

    match result {
        super::models::Jt808BodyData::AuthRequest(auth) => {
            assert_eq!(auth.auth_code, "123456");
            assert_eq!(auth.imei, Some("IMEI123456789012345".to_string()));
            assert_eq!(auth.software_version, Some("V1.0".to_string()));
        },
        _ => panic!("Expected AuthRequest"),
    }
}

#[test]
fn test_parse_0x0102_auth_request_only_auth_code() {
    let body = b"123456";
    let result = parse_body_data(0x0102, body).unwrap();

    match result {
        super::models::Jt808BodyData::AuthRequest(auth) => {
            assert_eq!(auth.auth_code, "123456");
            assert_eq!(auth.imei, None);
            assert_eq!(auth.software_version, None);
        },
        _ => panic!("Expected AuthRequest"),
    }
}

#[test]
fn test_normalize_terminal_no_v2019_11_digit() {
    // "13800000000" → strip leading zeros → "13800000000" → pad to 20 digits
    let result = normalize_terminal_no("13800000000", Jt808Version::V2019).unwrap();
    assert_eq!(result, "00000000013800000000");
}

#[test]
fn test_normalize_terminal_no_v2019_20_digit() {
    let result = normalize_terminal_no("12345678901234567890", Jt808Version::V2019).unwrap();
    assert_eq!(result, "12345678901234567890");
}

#[test]
fn test_normalize_terminal_no_v2011_11_digit() {
    // "13800000000" → strip zeros → "13800000000" → pad to 12 digits → "013800000000"
    let result = normalize_terminal_no("13800000000", Jt808Version::V2011).unwrap();
    assert_eq!(result, "013800000000");
}

#[test]
fn test_normalize_terminal_no_v2011_12_digit() {
    let result = normalize_terminal_no("138000000000", Jt808Version::V2011).unwrap();
    assert_eq!(result, "138000000000");
}

#[test]
fn test_normalize_terminal_no_all_zero() {
    let result = normalize_terminal_no("00000000000", Jt808Version::V2019).unwrap();
    assert_eq!(result, "00000000000000000000");
}

#[test]
fn test_normalize_terminal_no_empty() {
    let result = normalize_terminal_no("", Jt808Version::V2019);
    assert!(result.is_err());
}

#[test]
fn test_normalize_terminal_no_non_digit() {
    let result = normalize_terminal_no("1380000000a", Jt808Version::V2019);
    assert!(result.is_err());
}

#[test]
fn test_parse_0x0002_heartbeat() {
    let body = [];
    let result = parse_body_data(0x0002, &body).unwrap();

    match result {
        super::models::Jt808BodyData::Heartbeat => {},
        _ => panic!("Expected Heartbeat"),
    }
}

#[test]
fn test_parse_0x0002_heartbeat_with_body() {
    let body = [0x00, 0x00];
    let result = parse_body_data(0x0002, &body).unwrap();

    match result {
        super::models::Jt808BodyData::Heartbeat => {},
        _ => panic!("Expected Heartbeat"),
    }
}

#[test]
fn test_parse_body_data_unknown_msg_id() {
    let body = [0x00, 0x00];
    let result = parse_body_data(0xFFFF, &body).unwrap();

    match result {
        super::models::Jt808BodyData::Raw(data) => {
            assert_eq!(data, vec![0x00, 0x00]);
        },
        _ => panic!("Expected Raw"),
    }
}

// ==================== 厂商偏移检测边界情况测试 ====================

#[test]
fn test_detect_vendor_offset_standard_format() {
    // detect_vendor_offset reads lat from body[8..12], lng from body[12..16]
    // Standard 0x0200 body: alarm(4) + status(4) + lat(4) + lng(4) + ...
    let lat: i32 = (39.9042 * 1_000_000.0) as i32;
    let lng: i32 = (116.4074 * 1_000_000.0) as i32;

    let mut body = vec![0u8; 29];
    body[0..4].copy_from_slice(&0u32.to_be_bytes()); // alarm_flag
    body[4..8].copy_from_slice(&0u32.to_be_bytes()); // status
    body[8..12].copy_from_slice(&lat.to_be_bytes()); // latitude (standard position)
    body[12..16].copy_from_slice(&lng.to_be_bytes()); // longitude (standard position)

    let offset = JT808Parser::detect_vendor_offset(&body);
    assert_eq!(offset, 0);
}

#[test]
fn test_detect_vendor_offset_vendor_prefix() {
    // Vendor prefix: 1 extra byte before alarm_flag shifts lat to body[9..13], lng to body[13..17]
    // detect_vendor_offset checks: std at body[8..12]/body[12..16], offset+1 at body[9..13]/body[13..17]
    let lat: i32 = (39.9042 * 1_000_000.0) as i32;
    let lng: i32 = (116.4074 * 1_000_000.0) as i32;

    let mut body = vec![0u8; 30];
    body[0] = 0xFF; // vendor private prefix byte
    body[1..5].copy_from_slice(&0u32.to_be_bytes()); // alarm_flag (shifted)
    body[5..9].copy_from_slice(&0u32.to_be_bytes()); // status (shifted)
    body[9..13].copy_from_slice(&lat.to_be_bytes()); // latitude at offset+1
    body[13..17].copy_from_slice(&lng.to_be_bytes()); // longitude at offset+1

    let offset = JT808Parser::detect_vendor_offset(&body);
    assert_eq!(offset, 1);
}

#[test]
fn test_detect_vendor_offset_invalid_coords() {
    // All zeros: lat=0, lng=0 → not in China range → returns 0 (fallback)
    let body = vec![0u8; 29];

    let offset = JT808Parser::detect_vendor_offset(&body);
    assert_eq!(offset, 0);
}

// ==================== 0x0704批量上报测试 ====================

#[test]
fn test_parse_0x0704_batch_single_item() {
    let lat: i32 = (39.9042 * 1_000_000.0) as i32;
    let lng: i32 = (116.4074 * 1_000_000.0) as i32;

    let mut body = vec![0u8; 31];
    body[0..2].copy_from_slice(&1u16.to_be_bytes()); // item_count = 1
    body[2] = 0x00; // location_type

    // Item data starts at offset=3
    body[3..7].copy_from_slice(&0u32.to_be_bytes()); // alarm_flag
    body[7..11].copy_from_slice(&0u32.to_be_bytes()); // status
    body[11..15].copy_from_slice(&lat.to_be_bytes());
    body[15..19].copy_from_slice(&lng.to_be_bytes());
    body[19..21].copy_from_slice(&0u16.to_be_bytes()); // altitude
    body[21..23].copy_from_slice(&0u16.to_be_bytes()); // speed
    body[23..25].copy_from_slice(&0u16.to_be_bytes()); // direction
                                                       // BCD time: 26-07-07 19:00:00
    body[25] = 0x26;
    body[26] = 0x07;
    body[27] = 0x07;
    body[28] = 0x19;
    body[29] = 0x00;
    body[30] = 0x00;

    let result = JT808Parser::parse_0x0704_batch(&body);
    assert!(result.is_ok());
    let reports = result.unwrap();
    assert_eq!(reports.len(), 1);
}

#[test]
fn test_parse_0x0704_batch_multiple_items() {
    // Use V2019 format with 2-byte length prefix per item for reliable multi-item parsing
    let lat1: i32 = (39.0 * 1_000_000.0) as i32;
    let lng1: i32 = (116.0 * 1_000_000.0) as i32;
    let lat2: i32 = (40.0 * 1_000_000.0) as i32;
    let lng2: i32 = (117.0 * 1_000_000.0) as i32;

    let item_len: u16 = 28;
    // Header: item_count(2) + location_type(1) = 3
    // Per item: length_prefix(2) + item_data(28) = 30
    // Total: 3 + 30*2 = 63
    let mut body = vec![0u8; 65];
    body[0..2].copy_from_slice(&2u16.to_be_bytes()); // item_count = 2
    body[2] = 0x00; // location_type

    // Item 1 at offset=3
    body[3..5].copy_from_slice(&item_len.to_be_bytes()); // length prefix
    let off1 = 5;
    body[off1..off1 + 4].copy_from_slice(&0u32.to_be_bytes()); // alarm
    body[off1 + 4..off1 + 8].copy_from_slice(&0u32.to_be_bytes()); // status
    body[off1 + 8..off1 + 12].copy_from_slice(&lat1.to_be_bytes());
    body[off1 + 12..off1 + 16].copy_from_slice(&lng1.to_be_bytes());
    body[off1 + 16..off1 + 18].copy_from_slice(&0u16.to_be_bytes()); // altitude
    body[off1 + 18..off1 + 20].copy_from_slice(&0u16.to_be_bytes()); // speed
    body[off1 + 20..off1 + 22].copy_from_slice(&0u16.to_be_bytes()); // direction
    body[off1 + 22] = 0x26;
    body[off1 + 23] = 0x07;
    body[off1 + 24] = 0x07;
    body[off1 + 25] = 0x19;
    body[off1 + 26] = 0x00;
    body[off1 + 27] = 0x00;

    // Item 2 at offset=35
    body[35..37].copy_from_slice(&item_len.to_be_bytes()); // length prefix
    let off2 = 37;
    body[off2..off2 + 4].copy_from_slice(&0u32.to_be_bytes());
    body[off2 + 4..off2 + 8].copy_from_slice(&0u32.to_be_bytes());
    body[off2 + 8..off2 + 12].copy_from_slice(&lat2.to_be_bytes());
    body[off2 + 12..off2 + 16].copy_from_slice(&lng2.to_be_bytes());
    body[off2 + 16..off2 + 18].copy_from_slice(&0u16.to_be_bytes());
    body[off2 + 18..off2 + 20].copy_from_slice(&0u16.to_be_bytes());
    body[off2 + 20..off2 + 22].copy_from_slice(&0u16.to_be_bytes());
    body[off2 + 22] = 0x26;
    body[off2 + 23] = 0x07;
    body[off2 + 24] = 0x07;
    body[off2 + 25] = 0x19;
    body[off2 + 26] = 0x00;
    body[off2 + 27] = 0x00;

    let result = JT808Parser::parse_0x0704_batch_with_version(&body, Jt808Version::V2019);
    assert!(result.is_ok());
    let reports = result.unwrap();
    assert_eq!(reports.len(), 2);
}

#[test]
fn test_parse_0x0704_batch_empty() {
    let mut body = vec![0u8; 3];
    body[0..2].copy_from_slice(&0u16.to_be_bytes()); // item_count = 0
    body[2] = 0x00;

    let result = JT808Parser::parse_0x0704_batch(&body);
    assert!(result.is_err());
}

// ==================== 字节序自动检测测试 ====================

#[test]
fn test_detect_lat_lng_mixed_endian() {
    // Mixed endianness: big-endian lat + little-endian lng
    // This is an invalid scenario in real JT808 protocol, but test robustness
    let lat: i32 = (39.9042 * 1_000_000.0) as i32;
    let lng: i32 = (116.4074 * 1_000_000.0) as i32;

    let mut data = vec![0u8; 12];
    data[0..4].copy_from_slice(&lat.to_be_bytes()); // BE lat
    data[4..8].copy_from_slice(&lng.to_le_bytes()); // LE lng (wrong for BE parser)

    // Function should not panic even with invalid mixed-endian data
    let _result = JT808Parser::detect_lat_lng(&data, 0, 4);
    // Return value may be (0.0, 0.0) when no valid interpretation is found
}

#[test]
fn test_detect_lat_lng_boundary_coords() {
    // Min boundary: lat=18.0, lng=73.0
    let lat_min: i32 = (18.0 * 1_000_000.0) as i32;
    let lng_min: i32 = (73.0 * 1_000_000.0) as i32;

    let mut data = vec![0u8; 12];
    data[0..4].copy_from_slice(&lat_min.to_be_bytes());
    data[4..8].copy_from_slice(&lng_min.to_be_bytes());

    let (result_lat, result_lng) = JT808Parser::detect_lat_lng(&data, 0, 4);
    assert!((result_lat - 18.0).abs() < 0.0001);
    assert!((result_lng - 73.0).abs() < 0.0001);

    // Max boundary: lat=54.0, lng=136.0
    let lat_max: i32 = (54.0 * 1_000_000.0) as i32;
    let lng_max: i32 = (136.0 * 1_000_000.0) as i32;

    data[0..4].copy_from_slice(&lat_max.to_be_bytes());
    data[4..8].copy_from_slice(&lng_max.to_be_bytes());

    let (result_lat, result_lng) = JT808Parser::detect_lat_lng(&data, 0, 4);
    assert!((result_lat - 54.0).abs() < 0.0001);
    assert!((result_lng - 136.0).abs() < 0.0001);
}

// ============================================================
// Phase 0.1: JT808 国密 SM4 消息加密端到端链路
// ============================================================

/// 端到端：加密帧编码 → 帧解析(bit10 检测) → SM4 解密 → 明文消息体解析
///
/// 覆盖协议全链路：平台下发加密指令 / 终端上报加密帧均走同一路径。
#[serial]
#[tokio::test]
async fn test_encrypted_frame_end_to_end() {
    use super::command::encode_jt808_frame_encrypted;
    use super::parser::encryption::{
        decrypt_frame, is_body_encrypted, parse_key_from_hex, ENV_SM4_KEY,
    };

    // 构造 0x0200 位置消息体（28 字节国标布局）
    let mut body = vec![0u8; 28];
    body[0..4].copy_from_slice(&0u32.to_be_bytes()); // 报警标志
    body[4..8].copy_from_slice(&0x00000002u32.to_be_bytes()); // 状态
    body[8..12].copy_from_slice(&22543100i32.to_be_bytes()); // 纬度 22.5431
    body[12..16].copy_from_slice(&114057900i32.to_be_bytes()); // 经度 114.0579
    body[16..18].copy_from_slice(&50u16.to_be_bytes()); // 高程
    body[18..20].copy_from_slice(&655u16.to_be_bytes()); // 速度 65.5
    body[20..22].copy_from_slice(&180u16.to_be_bytes()); // 方向
    body[22..28].copy_from_slice(&[0x26, 0x01, 0x18, 0x10, 0x30, 0x00]); // 时间

    // 国标测试向量密钥
    let key_hex = "0123456789ABCDEFFEDCBA9876543210";
    let key = parse_key_from_hex(key_hex).unwrap();

    // 1) 平台下发加密帧（V2019，bit10=1）
    let frame_bytes = encode_jt808_frame_encrypted(
        "013800000001",
        1,
        0x0200,
        &body,
        Jt808Version::V2019,
        &key,
    )
    .expect("encode encrypted frame");

    // 2) 接收端帧解析：自动识别 bit10 加密标志（密文参与校验和验证）
    let frame = JT808Parser::parse_frame(&frame_bytes).expect("parse encrypted frame");
    assert!(frame.is_encrypted);
    assert!(is_body_encrypted(frame.msg_attr));
    assert_eq!(frame.msg_id, 0x0200);
    assert_eq!(frame.version, Jt808Version::V2019);
    assert_eq!(frame.body.len() % 16, 0);
    assert_ne!(frame.body, body);

    // 3) 密钥解析（KMS → 环境变量）→ SM4 解密（与 handler 同路径）
    std::env::set_var(ENV_SM4_KEY, key_hex);
    let mut frame = frame;
    decrypt_frame(&mut frame, None)
        .await
        .expect("decrypt via env key");
    assert!(!frame.is_encrypted);
    assert_eq!(frame.body, body);

    // 4) 明文消息体分发解析
    match parse_body_data(0x0200, &frame.body).expect("parse decrypted body") {
        super::models::Jt808BodyData::LocationReport(report) => {
            assert!((report.latitude - 22.5431).abs() < 0.0001);
            assert!((report.longitude - 114.0579).abs() < 0.0001);
            assert_eq!(report.speed, 65.5);
        },
        other => panic!(
            "expected LocationReport, got {:?}",
            std::mem::discriminant(&other)
        ),
    }

    std::env::remove_var(ENV_SM4_KEY);
}

/// 错误密钥解密失败：密文保持原样，拒绝分发（防伪造）
#[serial]
#[tokio::test]
async fn test_encrypted_frame_wrong_key_rejected() {
    use super::command::encode_jt808_frame_encrypted;
    use super::parser::encryption::{decrypt_frame, parse_key_from_hex, ENV_SM4_KEY};

    let key = parse_key_from_hex("0123456789ABCDEFFEDCBA9876543210").unwrap();
    let body = b"0x0200 sensitive location".to_vec();

    // 用密钥 A 加密
    let frame_bytes = encode_jt808_frame_encrypted(
        "013800000002",
        2,
        0x0200,
        &body,
        Jt808Version::V2019,
        &key,
    )
    .expect("encode");
    let frame = JT808Parser::parse_frame(&frame_bytes).expect("parse");
    assert!(frame.is_encrypted);

    // 配置密钥 B 解密 → 必须失败（密钥不匹配）
    std::env::set_var(
        ENV_SM4_KEY,
        "FEDCBA98765432100123456789ABCDEF",
    );
    let mut frame = frame;
    let result = decrypt_frame(&mut frame, None).await;
    assert!(result.is_err(), "wrong key must be rejected");

    std::env::remove_var(ENV_SM4_KEY);
}

/// 明文帧不受加密路径影响（向后兼容）
#[test]
fn test_plaintext_frame_no_encryption_path() {
    use super::command::encode_jt808_frame;
    use super::parser::encryption::is_body_encrypted;

    let mut body = vec![0u8; 28];
    body[8..12].copy_from_slice(&22543100i32.to_be_bytes());
    body[12..16].copy_from_slice(&114057900i32.to_be_bytes());

    let frame_bytes =
        encode_jt808_frame("013800000003", 3, 0x0200, &body, Jt808Version::V2019)
            .expect("encode plaintext frame");
    let frame = JT808Parser::parse_frame(&frame_bytes).expect("parse plaintext frame");

    assert!(!frame.is_encrypted);
    assert!(!is_body_encrypted(frame.msg_attr));
    assert_eq!(frame.body, body);
}
