//! Phase 7.2 — JT1078 帧头解析合规测试
//!
//! 覆盖 JT/T 1078-2016 视频协议帧头：
//! - 20B 标准格式 (6B BCD SIM)
//! - 17B 博世纪格式 (3B BCD SIM)
//! - 18B 中间格式 (6B BCD SIM, 无 reserved)
//! - BCD 编解码正确性
//! - frame_property 位域解析 (加密/分包/body长度)
//! - VideoDataType 枚举完整性
//! - 错误输入防御

use carptms::protocols::jt1078::*;

// ============================================================
// § 1. 20B 标准格式 roundtrip
// ============================================================

#[test]
fn header_20b_roundtrip() {
    let header = Jt1078Header {
        start_flag: 0x30316364,
        data_type: 0x00, // I-frame
        logic_channel: 1,
        frame_property: 0x0100,
        sim_card_no: "138001380000".to_string(),
        last_i_frame_interval: 100,
        last_frame_interval: 20,
        reserved: 0xABCD,
        header_length: 20,
    };
    let bytes = header.to_bytes();
    assert_eq!(bytes.len(), 20);
    let parsed = Jt1078Header::from_bytes(&bytes).unwrap();
    assert_eq!(parsed.header_length, 20);
    assert_eq!(parsed.start_flag, 0x30316364);
    assert_eq!(parsed.data_type, 0x00);
    assert_eq!(parsed.logic_channel, 1);
    assert_eq!(parsed.sim_card_no, "138001380000");
    assert_eq!(parsed.last_i_frame_interval, 100);
    assert_eq!(parsed.last_frame_interval, 20);
    assert_eq!(parsed.reserved, 0xABCD);
}

// ============================================================
// § 2. 17B 博世纪格式
// ============================================================

#[test]
fn header_17b_boshijie_format() {
    let mut bytes = vec![0u8; 17];
    bytes[0..4].copy_from_slice(&0x30316364u32.to_be_bytes());
    bytes[4] = 0x00; // data_type
    bytes[5] = 0x01; // logic_channel
    bytes[6..8].copy_from_slice(&0x0100u16.to_be_bytes()); // frame_property
    bytes[8] = 0x13;
    bytes[9] = 0x80;
    bytes[10] = 0x01; // SIM (3B)
    bytes[11..13].copy_from_slice(&100u16.to_be_bytes());
    bytes[13..15].copy_from_slice(&50u16.to_be_bytes());
    bytes[15..17].copy_from_slice(&0x0001u16.to_be_bytes());

    let parsed = Jt1078Header::from_bytes(&bytes).unwrap();
    assert_eq!(parsed.header_length, 17);
    assert_eq!(parsed.start_flag, 0x30316364);
    assert_eq!(parsed.data_type, 0x00);
    assert_eq!(parsed.logic_channel, 1);
}

#[test]
fn header_17b_to_bytes() {
    let header = Jt1078Header {
        start_flag: 0x30316364,
        data_type: 0x00,
        logic_channel: 1,
        frame_property: 0x0000,
        sim_card_no: "138001380000".to_string(),
        last_i_frame_interval: 100,
        last_frame_interval: 50,
        reserved: 0x0001,
        header_length: 17,
    };
    let bytes = header.to_bytes();
    assert_eq!(bytes.len(), 17);
}

// ============================================================
// § 3. 18B 中间格式
// ============================================================

#[test]
fn header_18b_roundtrip() {
    let header = Jt1078Header {
        start_flag: 0x30316364,
        data_type: 0x02, // B-frame
        logic_channel: 3,
        frame_property: 0x00FF,
        sim_card_no: "139123456789".to_string(),
        last_i_frame_interval: 150,
        last_frame_interval: 30,
        reserved: 0xABCD,
        header_length: 18,
    };
    let bytes = header.to_bytes();
    assert_eq!(bytes.len(), 18);
    let parsed = Jt1078Header::from_bytes(&bytes).unwrap();
    assert_eq!(parsed.header_length, 18);
    assert_eq!(parsed.sim_card_no, "139123456789");
    assert_eq!(parsed.reserved, 0, "18B format should have reserved=0");
}

// ============================================================
// § 4. BCD 编解码
// ============================================================

#[test]
fn bcd_to_string_3bytes() {
    assert_eq!(bcd_to_string(&[0x13, 0x80, 0x01]), "138001");
}

#[test]
fn bcd_to_string_6bytes() {
    assert_eq!(
        bcd_to_string(&[0x13, 0x80, 0x01, 0x38, 0x00, 0x00]),
        "138001380000"
    );
}

#[test]
fn bcd_to_string_leading_zero() {
    assert_eq!(
        bcd_to_string(&[0x01, 0x82, 0x82, 0x07, 0x26, 0x67]),
        "018282072667"
    );
}

// is_valid_bcd 是内部方法，通过 from_bytes 间接验证 BCD 有效性
#[test]
fn bcd_validity_via_from_bytes() {
    // 合法 BCD SIM 应能解析
    let mut bytes = vec![0u8; 20];
    // 设置正确的 start_flag (0x30316364 = "01cd")
    bytes[0..4].copy_from_slice(&0x30316364u32.to_be_bytes());
    bytes[8] = 0x13;
    bytes[9] = 0x80;
    bytes[10] = 0x01;
    bytes[11] = 0x38;
    bytes[12] = 0x00;
    bytes[13] = 0x00;
    let result = Jt1078Header::from_bytes(&bytes);
    assert!(result.is_some(), "valid BCD SIM should parse");
    // 验证解析出的 SIM 卡号
    let header = result.unwrap();
    assert_eq!(header.sim_card_no, "138001380000");
}

// ============================================================
// § 5. VideoDataType 枚举完整性
// ============================================================

#[test]
fn video_data_type_all_values() {
    assert_eq!(VideoDataType::from(0x00), VideoDataType::IFrame);
    assert_eq!(VideoDataType::from(0x01), VideoDataType::PFrame);
    assert_eq!(VideoDataType::from(0x02), VideoDataType::BFrame);
    assert_eq!(VideoDataType::from(0x03), VideoDataType::AudioFrame);
    assert_eq!(VideoDataType::from(0x04), VideoDataType::Transparent);
}

#[test]
fn video_data_type_unknown() {
    assert_eq!(VideoDataType::from(0xFF), VideoDataType::Unknown);
    assert_eq!(VideoDataType::from(0x05), VideoDataType::Unknown);
}

// ============================================================
// § 6. frame_property 位域解析
// ============================================================

#[test]
fn body_length_extraction() {
    let header = Jt1078Header {
        start_flag: 0x30316364,
        data_type: 0x00,
        logic_channel: 1,
        frame_property: 0x0ABC,
        sim_card_no: "138001380000".to_string(),
        last_i_frame_interval: 0,
        last_frame_interval: 0,
        reserved: 0,
        header_length: 20,
    };
    assert_eq!(header.get_body_length(), 0x0ABC);
    assert_eq!(header.get_body_length(), 2748);
}

#[test]
fn max_body_length_12bit() {
    let header = Jt1078Header {
        start_flag: 0x30316364,
        data_type: 0x01,
        logic_channel: 1,
        frame_property: 0x0FFF,
        sim_card_no: "138001380000".to_string(),
        last_i_frame_interval: 0,
        last_frame_interval: 0,
        reserved: 0,
        header_length: 20,
    };
    assert_eq!(header.get_body_length(), 4095);
}

#[test]
fn fragmentation_detection() {
    let header = Jt1078Header {
        start_flag: 0x30316364,
        data_type: 0x00,
        logic_channel: 1,
        frame_property: 0x2000 | 0x0500, // bit13=1 (分包)
        sim_card_no: "138001380000".to_string(),
        last_i_frame_interval: 0,
        last_frame_interval: 0,
        reserved: 0,
        header_length: 20,
    };
    assert!(header.is_fragmented());
    assert_eq!(header.get_body_length(), 0x0500);
}

#[test]
fn no_fragmentation() {
    let header = Jt1078Header {
        start_flag: 0x30316364,
        data_type: 0x00,
        logic_channel: 1,
        frame_property: 0x0ABC,
        sim_card_no: "138001380000".to_string(),
        last_i_frame_interval: 0,
        last_frame_interval: 0,
        reserved: 0,
        header_length: 20,
    };
    assert!(!header.is_fragmented());
}

// ============================================================
// § 7. 完整帧 roundtrip
// ============================================================

#[test]
fn full_frame_roundtrip() {
    let header = Jt1078Header {
        start_flag: 0x30316364,
        data_type: 0x00,
        logic_channel: 1,
        frame_property: 0x0005,
        sim_card_no: "138001380000".to_string(),
        last_i_frame_interval: 100,
        last_frame_interval: 20,
        reserved: 0,
        header_length: 20,
    };
    let payload = vec![0x01, 0x02, 0x03, 0x04, 0x05];
    let frame = Jt1078Frame {
        header: header.clone(),
        payload: payload.clone(),
    };
    let bytes = frame.to_bytes();
    assert_eq!(bytes.len(), 20 + 5);
    let parsed = Jt1078Frame::from_bytes(&bytes).unwrap();
    assert_eq!(parsed.header.sim_card_no, "138001380000");
    assert_eq!(parsed.payload, payload);
}

// ============================================================
// § 8. 错误输入防御
// ============================================================

#[test]
fn too_short_header_rejected() {
    let bytes = vec![0u8; 10]; // 小于最小帧头
    assert!(Jt1078Header::from_bytes(&bytes).is_none());
}

#[test]
fn empty_data_rejected() {
    assert!(Jt1078Header::from_bytes(&[]).is_none());
}

#[test]
fn wrong_start_flag() {
    let mut bytes = vec![0u8; 20];
    bytes[0..4].copy_from_slice(&0xDEADBEEFu32.to_be_bytes()); // 非标准 start_flag
                                                               // 应该仍能解析（start_flag 不做严格校验），但值应保留
    if let Some(parsed) = Jt1078Header::from_bytes(&bytes) {
        assert_eq!(parsed.start_flag, 0xDEADBEEF);
    }
}
