//! Phase 7.7 — RTP fuzz 测试
//!
//! 使用 proptest 对 RTP 解析器进行属性测试：
//! - 任意字节输入不应 panic
//! - 合法构造的包 encode→decode roundtrip 应一致
//! - 头部字段值域边界测试
//! - payload 大小边界

use bytes::Bytes;
use carptms::video::rtp::*;
use proptest::prelude::*;

// ============================================================
// § 1. 任意字节输入不 panic (fuzz safety)
// ============================================================

proptest! {
    /// 任意字节序列输入不应导致 panic（crash safety）
    #[test]
    fn fuzz_arbitrary_bytes_no_panic(data in prop::collection::vec(any::<u8>(), 0..256)) {
        // from_bytes 可能返回 None，但绝不应 panic
        let _ = RtpPacket::from_bytes(&data);
    }

    /// 任意合法头部 + 任意 payload → roundtrip 一致
    #[test]
    fn fuzz_roundtrip_consistency(
        pt in 0u8..128,
        seq in any::<u16>(),
        ts in any::<u32>(),
        ssrc in any::<u32>(),
        marker in any::<bool>(),
        payload in prop::collection::vec(any::<u8>(), 0..200),
    ) {
        let pkt = RtpPacket::new(pt, seq, ts, ssrc)
            .with_marker(marker)
            .with_payload(Bytes::from(payload.clone()));
        let bytes = pkt.to_bytes();
        let parsed = RtpPacket::from_bytes(&bytes).expect("valid packet should parse");
        prop_assert_eq!(parsed.version, 2);
        prop_assert_eq!(parsed.payload_type, pt);
        prop_assert_eq!(parsed.sequence, seq);
        prop_assert_eq!(parsed.timestamp, ts);
        prop_assert_eq!(parsed.ssrc, ssrc);
        prop_assert_eq!(parsed.marker, marker);
        prop_assert_eq!(parsed.payload.as_ref(), payload.as_slice());
    }
}

// ============================================================
// § 2. 头部字段值域边界
// ============================================================

#[test]
fn boundary_payload_type_min() {
    let pkt = RtpPacket::new(0, 0, 0, 0).with_payload(Bytes::from_static(&[0x01]));
    let bytes = pkt.to_bytes();
    let parsed = RtpPacket::from_bytes(&bytes).unwrap();
    assert_eq!(parsed.payload_type, 0);
}

#[test]
fn boundary_payload_type_max() {
    let pkt = RtpPacket::new(127, 0, 0, 0).with_payload(Bytes::from_static(&[0x01]));
    let bytes = pkt.to_bytes();
    let parsed = RtpPacket::from_bytes(&bytes).unwrap();
    assert_eq!(parsed.payload_type, 127);
}

#[test]
fn boundary_sequence_zero() {
    let pkt = RtpPacket::new(96, 0, 0, 0);
    let bytes = pkt.to_bytes();
    let parsed = RtpPacket::from_bytes(&bytes).unwrap();
    assert_eq!(parsed.sequence, 0);
}

#[test]
fn boundary_sequence_max() {
    let pkt = RtpPacket::new(96, u16::MAX, 0, 0);
    let bytes = pkt.to_bytes();
    let parsed = RtpPacket::from_bytes(&bytes).unwrap();
    assert_eq!(parsed.sequence, u16::MAX);
}

#[test]
fn boundary_timestamp_zero() {
    let pkt = RtpPacket::new(96, 0, 0, 0);
    let bytes = pkt.to_bytes();
    let parsed = RtpPacket::from_bytes(&bytes).unwrap();
    assert_eq!(parsed.timestamp, 0);
}

#[test]
fn boundary_timestamp_max() {
    let pkt = RtpPacket::new(96, 0, u32::MAX, 0);
    let bytes = pkt.to_bytes();
    let parsed = RtpPacket::from_bytes(&bytes).unwrap();
    assert_eq!(parsed.timestamp, u32::MAX);
}

#[test]
fn boundary_ssrc_max() {
    let pkt = RtpPacket::new(96, 0, 0, u32::MAX);
    let bytes = pkt.to_bytes();
    let parsed = RtpPacket::from_bytes(&bytes).unwrap();
    assert_eq!(parsed.ssrc, u32::MAX);
}

// ============================================================
// § 3. 空 payload
// ============================================================

#[test]
fn empty_payload_roundtrip() {
    let pkt = RtpPacket::new(96, 1, 100, 200);
    let bytes = pkt.to_bytes();
    assert_eq!(bytes.len(), 12, "header only, no payload");
    let parsed = RtpPacket::from_bytes(&bytes).unwrap();
    assert!(parsed.payload.is_empty());
}

// ============================================================
// § 4. 大 payload 边界
// ============================================================

#[test]
fn large_payload_64kb() {
    let payload = vec![0xAB; 65536];
    let pkt = RtpPacket::new(96, 1, 0, 0).with_payload(Bytes::from(payload.clone()));
    let bytes = pkt.to_bytes();
    let parsed = RtpPacket::from_bytes(&bytes).unwrap();
    assert_eq!(parsed.payload.len(), 65536);
}

// ============================================================
// § 5. version 字段验证
// ============================================================

#[test]
fn version_must_be_2() {
    let pkt = RtpPacket::new(96, 1, 0, 0);
    assert_eq!(pkt.version, 2);
    let bytes = pkt.to_bytes();
    // 第一个字节的高 2 位应为 10 (version=2)
    assert_eq!((bytes[0] >> 6) & 0x03, 2);
}

// ============================================================
// § 6. is_key_frame 与 marker 位
// ============================================================

#[test]
fn marker_bit_equals_key_frame() {
    let pkt = RtpPacket::new(96, 1, 0, 0).with_marker(true);
    assert!(pkt.is_key_frame());
    let pkt2 = RtpPacket::new(96, 1, 0, 0).with_marker(false);
    assert!(!pkt2.is_key_frame());
}

// ============================================================
// § 7. 畸形头部 fuzz (扩展 proptest)
// ============================================================

proptest! {
    /// 任意 12+ 字节输入：如果第一个字节 version != 2，解析器仍不应 panic
    #[test]
    fn fuzz_min_header_no_panic(
        b0 in any::<u8>(),
        b1 in any::<u8>(),
        rest in prop::collection::vec(any::<u8>(), 10..200),
    ) {
        let mut data = vec![b0, b1];
        data.extend_from_slice(&rest);
        let _ = RtpPacket::from_bytes(&data);
    }
}

// ============================================================
// § 8. CSRC / 扩展头路径结构化 fuzz
// ============================================================

/// 构造带 CC 与 X 标志的畸形头部，覆盖 CSRC/扩展头边界检查分支
fn build_header_with_flags(cc: u8, extension: bool, body: &[u8]) -> Vec<u8> {
    let b0: u8 = 0x80 | ((extension as u8) << 4) | (cc & 0x0F); // V=2
    let mut data = vec![b0, 0x60];
    data.extend_from_slice(&[0u8; 10]); // seq/ts/ssrc 占位
    data.extend_from_slice(body);
    data
}

proptest! {
    /// 任意 CC 值 + 任意长度尾部：CSRC 边界检查不应 panic
    #[test]
    fn fuzz_csrc_boundary_no_panic(
        cc in 0u8..16,
        body in prop::collection::vec(any::<u8>(), 0..64),
    ) {
        let data = build_header_with_flags(cc, false, &body);
        if let Some(pkt) = RtpPacket::from_bytes(&data) {
            // 解析成功时 CSRC 数量必须等于 CC 且未越界
            prop_assert_eq!(pkt.csrc.len(), cc as usize);
        }
    }

    /// 任意扩展头声明长度：扩展头边界检查不应 panic
    #[test]
    fn fuzz_extension_boundary_no_panic(
        ext_body in prop::collection::vec(any::<u8>(), 0..64),
    ) {
        // profile(2) + 声明长度(2) + 任意尾部
        let mut body = vec![0xBE, 0xEF];
        body.extend_from_slice(&ext_body);
        let data = build_header_with_flags(0, true, &body);
        let _ = RtpPacket::from_bytes(&data);
    }

    /// 合法 CSRC + 合法扩展头的完整 roundtrip
    #[test]
    fn fuzz_csrc_extension_roundtrip(
        csrc_list in prop::collection::vec(any::<u32>(), 0..4),
        ext_data in prop::collection::vec(any::<u8>(), 0..8).prop_map(|mut v| {
            v.resize((v.len() + 3) / 4 * 4, 0); // 扩展数据必须 4 字节对齐
            v
        }),
        payload in prop::collection::vec(any::<u8>(), 0..64),
    ) {
        let mut pkt = RtpPacket::new(96, 7, 700, 0x77);
        pkt.csrc = csrc_list.clone();
        pkt.csrc_count = csrc_list.len() as u8;
        if !ext_data.is_empty() {
            pkt.extension = true;
            pkt.extension_header = Some(RtpExtension { profile: 0xBEDE, data: ext_data.clone() });
        }
        let pkt = pkt.with_payload(Bytes::from(payload.clone()));
        let bytes = pkt.to_bytes();
        let parsed = RtpPacket::from_bytes(&bytes).expect("合法包应解析成功");
        prop_assert_eq!(&parsed.csrc, &csrc_list);
        prop_assert_eq!(parsed.payload.as_ref(), payload.as_slice());
        if !ext_data.is_empty() {
            let ext = parsed.extension_header.as_ref().expect("扩展头丢失");
            prop_assert_eq!(ext.profile, 0xBEDE);
            prop_assert_eq!(&ext.data, &ext_data);
        }
    }
}
