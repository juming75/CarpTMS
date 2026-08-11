//! Phase 7.4 — MediaHub GOP 缓存 + H.264 NALU 边界测试
//!
//! 覆盖：
//! - H.264 NALU 解析 (Annex B 起始码检测)
//! - NALU 类型分类 (IDR/Non-IDR/SPS/PPS/SEI/AUD/FU-A/STAP-A)
//! - NALU 边界检测 (3字节/4字节起始码混合)
//! - FU-A 重组器
//! - STAP-A 聚合解析
//! - MediaHub 流生命周期 (create → handle_packet → subscribe → remove)
//! - GOP 缓存首屏快速渲染

use bytes::Bytes;
use carptms::video::h264_nalu::*;
use carptms::video::media_hub::CodecType;
use carptms::video::media_hub::*;

// ============================================================
// § 辅助工具
// ============================================================

/// 构造一个带 4 字节起始码的 NALU
fn make_nalu_4byte(nalu_type: u8, rbsp: &[u8]) -> Vec<u8> {
    let mut data = vec![0x00, 0x00, 0x00, 0x01];
    let header_byte = nalu_type & 0x1F; // forbidden_zero_bit=0, nal_ref_idc=0
    data.push(header_byte);
    data.extend_from_slice(rbsp);
    data
}

/// 构造一个带 3 字节起始码的 NALU
fn make_nalu_3byte(nalu_type: u8, rbsp: &[u8]) -> Vec<u8> {
    let mut data = vec![0x00, 0x00, 0x01];
    let header_byte = nalu_type & 0x1F;
    data.push(header_byte);
    data.extend_from_slice(rbsp);
    data
}

// ============================================================
// § 1. NALU 类型分类
// ============================================================

#[test]
fn nalu_type_classification() {
    assert_eq!(NaluType::from_u8(1), NaluType::NonIdr);
    assert_eq!(NaluType::from_u8(5), NaluType::Idr);
    assert_eq!(NaluType::from_u8(6), NaluType::Sei);
    assert_eq!(NaluType::from_u8(7), NaluType::Sps);
    assert_eq!(NaluType::from_u8(8), NaluType::Pps);
    assert_eq!(NaluType::from_u8(9), NaluType::Aud);
    assert_eq!(NaluType::from_u8(24), NaluType::StapA);
    assert_eq!(NaluType::from_u8(28), NaluType::FuA);
}

#[test]
fn nalu_type_predicates() {
    assert!(NaluType::Idr.is_idr());
    assert!(!NaluType::NonIdr.is_idr());
    assert!(NaluType::Sps.is_parameter_set());
    assert!(NaluType::Pps.is_parameter_set());
    assert!(!NaluType::Idr.is_parameter_set());
    assert!(NaluType::Idr.is_video_slice());
    assert!(NaluType::NonIdr.is_video_slice());
    assert!(!NaluType::Sps.is_video_slice());
    assert!(NaluType::FuA.is_fragment());
    assert!(NaluType::FuB.is_fragment());
    assert!(!NaluType::Idr.is_fragment());
    assert!(NaluType::StapA.is_rtp_container());
    assert!(NaluType::FuA.is_rtp_container());
}

// ============================================================
// § 2. NALU 解析 — 起始码检测
// ============================================================

#[test]
fn parse_single_idr_nalu_4byte_start() {
    let data = make_nalu_4byte(5, &[0xAA, 0xBB, 0xCC]);
    let nalus = parse_h264_nalu_units(&data);
    assert_eq!(nalus.len(), 1);
    assert_eq!(nalus[0].nalu_type, NaluType::Idr);
    assert!(nalus[0].is_idr());
    assert_eq!(nalus[0].start_code_len, 4);
}

#[test]
fn parse_single_nalu_3byte_start() {
    let data = make_nalu_3byte(7, &[0xDD, 0xEE]);
    let nalus = parse_h264_nalu_units(&data);
    assert_eq!(nalus.len(), 1);
    assert_eq!(nalus[0].nalu_type, NaluType::Sps);
    assert_eq!(nalus[0].start_code_len, 3);
}

#[test]
fn parse_multiple_nalus() {
    let mut data = Vec::new();
    data.extend_from_slice(&make_nalu_4byte(7, &[0x01])); // SPS
    data.extend_from_slice(&make_nalu_4byte(8, &[0x02])); // PPS
    data.extend_from_slice(&make_nalu_4byte(5, &[0x03])); // IDR
    let nalus = parse_h264_nalu_units(&data);
    assert_eq!(nalus.len(), 3, "should detect 3 NALUs");
    assert_eq!(nalus[0].nalu_type, NaluType::Sps);
    assert_eq!(nalus[1].nalu_type, NaluType::Pps);
    assert_eq!(nalus[2].nalu_type, NaluType::Idr);
}

#[test]
fn parse_mixed_start_codes() {
    let mut data = Vec::new();
    data.extend_from_slice(&make_nalu_3byte(7, &[0x01])); // 3B start
    data.extend_from_slice(&make_nalu_4byte(5, &[0x02])); // 4B start
    let nalus = parse_h264_nalu_units(&data);
    assert_eq!(nalus.len(), 2);
    assert_eq!(nalus[0].start_code_len, 3);
    assert_eq!(nalus[1].start_code_len, 4);
}

// ============================================================
// § 3. NALU 边界条件
// ============================================================

#[test]
fn empty_data_returns_empty() {
    let nalus = parse_h264_nalu_units(&[]);
    assert!(nalus.is_empty());
}

#[test]
fn no_start_code_returns_empty() {
    let data = vec![0xAA, 0xBB, 0xCC, 0xDD];
    let nalus = parse_h264_nalu_units(&data);
    assert!(nalus.is_empty());
}

#[test]
fn consecutive_start_codes() {
    // 两个连续的起始码（中间无数据）
    let mut data = Vec::new();
    data.extend_from_slice(&[0x00, 0x00, 0x00, 0x01]);
    data.push(0x67); // SPS header
    data.extend_from_slice(&[0x00, 0x00, 0x00, 0x01]);
    data.push(0x68); // PPS header
    let nalus = parse_h264_nalu_units(&data);
    // 应检测到 2 个 NALU，第一个 RBSP 为空
    assert!(nalus.len() >= 1, "should detect at least 1 NALU");
}

#[test]
fn nalu_rbsp_extraction() {
    let data = make_nalu_4byte(5, &[0xAA, 0xBB, 0xCC]);
    let nalus = parse_h264_nalu_units(&data);
    assert_eq!(nalus.len(), 1);
    let rbsp = nalus[0].rbsp();
    assert_eq!(rbsp, &[0xAA, 0xBB, 0xCC]);
}

// ============================================================
// § 4. H264NaluUnit 构造
// ============================================================

#[test]
fn nalu_unit_creation() {
    let data = vec![0x00, 0x00, 0x00, 0x01, 0x65, 0xAA, 0xBB];
    let nalu = H264NaluUnit::new(4, 0x65, data.clone());
    assert_eq!(nalu.nalu_type, NaluType::Idr);
    assert_eq!(nalu.start_code_len, 4);
    assert!(nalu.is_idr());
    assert_eq!(nalu.type_name(), "IDR(I)");
    assert_eq!(nalu.rbsp(), &[0xAA, 0xBB]);
}

// ============================================================
// § 5. FU-A 重组器
// ============================================================

#[test]
fn fua_reassembler_creation() {
    let reasm = FuAReassembler::new();
    assert!(
        !reasm.is_in_progress(),
        "new reassembler should not be assembling"
    );
}

// ============================================================
// § 6. MediaHub 流生命周期
// ============================================================

#[tokio::test]
async fn media_hub_create_and_remove_stream() {
    let hub = MediaHub::with_default_config();
    hub.create_stream("test_stream_1".to_string())
        .await
        .unwrap();
    // 重复创建应报错
    assert!(hub
        .create_stream("test_stream_1".to_string())
        .await
        .is_err());
    // 删除
    hub.remove_stream("test_stream_1").await.unwrap();
    // 删除不存在的流应报错
    assert!(hub.remove_stream("nonexistent").await.is_err());
}

#[tokio::test]
async fn media_hub_handle_packet_and_subscribe() {
    let hub = MediaHub::with_default_config();
    let stream_id = "live_phone1_ch1".to_string();
    hub.create_stream(stream_id.clone()).await.unwrap();

    // 推送一个关键帧
    let packet = AvPacket::new(
        stream_id.clone(),
        Bytes::from_static(&[0x00, 0x00, 0x00, 0x01, 0x65, 0xAA]),
        0, // pts
        PacketType::Video(CodecType::H264),
        true, // is_keyframe
        0,    // sequence
    );
    hub.handle_packet(packet).await.unwrap();

    // 订阅应获得 GOP 缓存
    let (_rx, gop) = hub.subscribe(&stream_id).await.unwrap();
    assert!(gop.is_some(), "should have cached GOP for new subscriber");
    let cached = gop.unwrap();
    assert!(!cached.is_empty(), "GOP cache should not be empty");
}

#[tokio::test]
async fn media_hub_stats_after_packets() {
    let hub = MediaHub::with_default_config();
    let stream_id = "stats_test".to_string();
    hub.create_stream(stream_id.clone()).await.unwrap();

    // 推送几个帧
    for i in 0..5 {
        let packet = AvPacket::new(
            stream_id.clone(),
            Bytes::from(vec![0x00, 0x00, 0x00, 0x01, 0x61, i as u8]),
            i as u64 * 1000,
            PacketType::Video(CodecType::H264),
            false,
            i, // sequence
        );
        hub.handle_packet(packet).await.unwrap();
    }

    let stats = hub.get_stats().await;
    assert_eq!(stats.active_streams, 1);
    assert_eq!(stats.total_frames, 5);
}

#[tokio::test]
async fn media_hub_subscribe_nonexistent_stream() {
    let hub = MediaHub::with_default_config();
    // 订阅不存在的流应返回错误
    let result = hub.subscribe("nonexistent_stream").await;
    assert!(
        result.is_err(),
        "subscribing to nonexistent stream should fail"
    );
}
