//! JT1078 协议单元测试

use super::*;

#[test]
fn test_parse_video_data_type() {
    // JT1078-2016 标准: 0=I帧, 1=P帧, 2=B帧, 3=音频, 4=透传
    assert_eq!(VideoDataType::from(0x00), VideoDataType::IFrame);
    assert_eq!(VideoDataType::from(0x01), VideoDataType::PFrame);
    assert_eq!(VideoDataType::from(0x02), VideoDataType::BFrame);
    assert_eq!(VideoDataType::from(0x03), VideoDataType::AudioFrame);
    assert_eq!(VideoDataType::from(0x04), VideoDataType::Transparent);
    assert_eq!(VideoDataType::from(0xFF), VideoDataType::Unknown);
}

#[test]
fn test_jt1078_header_20byte_roundtrip() {
    let header = Jt1078Header {
        start_flag: 0x30316364,
        data_type: 0x01,
        logic_channel: 5,
        frame_property: 0x2ABC,
        sim_card_no: "138001380000".to_string(),
        last_i_frame_interval: 200,
        last_frame_interval: 40,
        reserved: 0x1234,
        header_length: 20,
    };

    let bytes = header.to_bytes();
    assert_eq!(bytes.len(), 20, "20B标准格式长度应为20");

    assert_eq!(&bytes[0..4], &0x30316364u32.to_be_bytes());
    assert_eq!(bytes[4], 0x01);
    assert_eq!(bytes[5], 5);
    assert_eq!(&bytes[6..8], &0x2ABCu16.to_be_bytes());

    assert_eq!(bytes[8], 0x13);
    assert_eq!(bytes[9], 0x80);
    assert_eq!(bytes[10], 0x01);
    assert_eq!(bytes[11], 0x38);
    assert_eq!(bytes[12], 0x00);
    assert_eq!(bytes[13], 0x00);

    assert_eq!(&bytes[14..16], &200u16.to_be_bytes());
    assert_eq!(&bytes[16..18], &40u16.to_be_bytes());
    assert_eq!(&bytes[18..20], &0x1234u16.to_be_bytes());

    let parsed = Jt1078Header::from_bytes(&bytes).expect("应能解析20B帧头");
    assert_eq!(parsed.header_length, 20);
    assert_eq!(parsed.start_flag, header.start_flag);
    assert_eq!(parsed.data_type, header.data_type);
    assert_eq!(parsed.logic_channel, header.logic_channel);
    assert_eq!(parsed.frame_property, header.frame_property);
    assert_eq!(parsed.sim_card_no, header.sim_card_no);
    assert_eq!(parsed.last_i_frame_interval, header.last_i_frame_interval);
    assert_eq!(parsed.last_frame_interval, header.last_frame_interval);
    assert_eq!(parsed.reserved, header.reserved);
}

#[test]
fn test_jt1078_header_20byte_with_body() {
    let header = Jt1078Header {
        start_flag: 0x30316364,
        data_type: 0x00,
        logic_channel: 1,
        frame_property: 0x000A,
        sim_card_no: "018282072667".to_string(),
        last_i_frame_interval: 257,
        last_frame_interval: 0,
        reserved: 0x019F,
        header_length: 20,
    };

    let mut data = header.to_bytes();
    let body: Vec<u8> = (0..10).map(|i| i as u8).collect();
    data.extend_from_slice(&body);

    assert_eq!(data.len(), 30);

    let parsed = Jt1078Header::from_bytes(&data).expect("带body的数据也应能正确解析帧头");
    assert_eq!(
        parsed.header_length, 20,
        "即使包含body，也应正确识别为20B格式"
    );
    assert_eq!(parsed.sim_card_no, "018282072667");
    assert_eq!(parsed.last_i_frame_interval, 257);
    assert_eq!(parsed.frame_property, 0x000A);
    assert_eq!(parsed.get_body_length(), 10);
}

#[test]
fn test_jt1078_header_17byte_boshijie_format() {
    let mut bytes = vec![0u8; 17];
    bytes[0..4].copy_from_slice(&0x30316364u32.to_be_bytes());
    bytes[4] = 0x00;
    bytes[5] = 0x01;
    bytes[6..8].copy_from_slice(&0x0100u16.to_be_bytes());

    bytes[8] = 0x13;
    bytes[9] = 0x80;
    bytes[10] = 0x01;

    bytes[11..13].copy_from_slice(&100u16.to_be_bytes());
    bytes[13..15].copy_from_slice(&50u16.to_be_bytes());
    bytes[15..17].copy_from_slice(&0x0001u16.to_be_bytes());

    let parsed = Jt1078Header::from_bytes(&bytes).expect("17B格式应能解析");
    assert_eq!(parsed.header_length, 17);
    assert_eq!(parsed.start_flag, 0x30316364);
    assert_eq!(parsed.data_type, 0x00);
    assert_eq!(parsed.logic_channel, 1);
    assert_eq!(parsed.frame_property, 0x0100);

    assert!(
        parsed.sim_card_no.starts_with("138001"),
        "SIM卡前6位应为138001，实际={}",
        parsed.sim_card_no
    );
    assert!(
        parsed.sim_card_no.contains("------"),
        "17B格式SIM应有占位符------"
    );

    assert_eq!(parsed.last_i_frame_interval, 100);
    assert_eq!(parsed.last_frame_interval, 50);
    assert_eq!(parsed.reserved, 0x0001);
}

#[test]
fn test_jt1078_header_to_bytes_17byte() {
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
    assert_eq!(bytes.len(), 17, "17B格式输出应为17字节");

    assert_eq!(&bytes[0..4], &[0x30, 0x31, 0x63, 0x64]);
    assert_eq!(bytes[4], 0x00);
    assert_eq!(bytes[5], 1);

    assert_eq!(bytes[8], 0x13, "SIM字节0=13");
    assert_eq!(bytes[9], 0x80, "SIM字节1=80");
    assert_eq!(bytes[10], 0x01, "SIM字节2=01（对应138001的01）");

    assert_eq!(&bytes[11..13], &100u16.to_be_bytes());
    assert_eq!(&bytes[13..15], &50u16.to_be_bytes());
    assert_eq!(&bytes[15..17], &0x0001u16.to_be_bytes());

    let parsed = Jt1078Header::from_bytes(&bytes).expect("反向解析应成功");
    assert_eq!(parsed.header_length, 17);
    assert_eq!(parsed.last_i_frame_interval, 100);
    assert_eq!(parsed.last_frame_interval, 50);
}

#[test]
fn test_jt1078_header_18byte_roundtrip() {
    let header = Jt1078Header {
        start_flag: 0x30316364,
        data_type: 0x02,
        logic_channel: 3,
        frame_property: 0x00FF,
        sim_card_no: "139123456789".to_string(),
        last_i_frame_interval: 150,
        last_frame_interval: 30,
        reserved: 0xABCD,
        header_length: 18,
    };

    let bytes = header.to_bytes();
    assert_eq!(bytes.len(), 18, "18B格式不应包含保留字段");

    assert_eq!(bytes[8], 0x13);
    assert_eq!(bytes[9], 0x91);
    assert_eq!(bytes[10], 0x23);
    assert_eq!(bytes[11], 0x45);
    assert_eq!(bytes[12], 0x67);
    assert_eq!(bytes[13], 0x89);

    assert_eq!(&bytes[14..16], &150u16.to_be_bytes());
    assert_eq!(&bytes[16..18], &30u16.to_be_bytes());

    let parsed = Jt1078Header::from_bytes(&bytes).expect("应能解析18B帧头");
    assert_eq!(parsed.header_length, 18);
    assert_eq!(parsed.sim_card_no, "139123456789");
    assert_eq!(parsed.last_i_frame_interval, 150);
    assert_eq!(parsed.last_frame_interval, 30);
    assert_eq!(parsed.reserved, 0, "18B格式reserved应为0");
}

#[test]
fn test_frame_property_body_length() {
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
    assert!(!header.is_fragmented());
}

#[test]
fn test_frame_property_fragmented() {
    let header = Jt1078Header {
        start_flag: 0x30316364,
        data_type: 0x00,
        logic_channel: 1,
        frame_property: 0x2000 | 0x0500,
        sim_card_no: "138001380000".to_string(),
        last_i_frame_interval: 0,
        last_frame_interval: 0,
        reserved: 0,
        header_length: 20,
    };

    assert!(header.is_fragmented(), "bit13=1应表示分包");
    assert_eq!(header.get_body_length(), 0x0500);

    let flags = header.parse_frame_flags();
    assert!(!flags.encrypted);
}

#[test]
fn test_frame_property_max_body_length() {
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

    assert_eq!(header.get_body_length(), 4095, "12位最大body长度为4095");
}

#[test]
fn test_bcd_to_string() {
    assert_eq!(bcd_to_string(&[0x13, 0x80, 0x01]), "138001");
    assert_eq!(
        bcd_to_string(&[0x13, 0x80, 0x01, 0x38, 0x00, 0x00]),
        "138001380000"
    );
    assert_eq!(
        bcd_to_string(&[0x01, 0x82, 0x82, 0x07, 0x26, 0x67]),
        "018282072667"
    );
}

#[test]
fn test_is_valid_bcd() {
    assert!(Jt1078Header::is_valid_bcd(&[0x13, 0x80, 0x01]));
    assert!(Jt1078Header::is_valid_bcd(&[0x99, 0x99]));
    assert!(!Jt1078Header::is_valid_bcd(&[0xA0, 0x00]));
    assert!(!Jt1078Header::is_valid_bcd(&[0x00, 0x0F]));
}

#[test]
fn test_jt1078_frame_roundtrip() {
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

    let parsed = Jt1078Frame::from_bytes(&bytes).expect("应能解析完整帧");
    assert_eq!(parsed.header.sim_card_no, "138001380000");
    assert_eq!(parsed.payload, payload);
    assert_eq!(parsed.header.get_body_length(), 5);
}
