//! media_hub unit tests (split from media_hub.rs - Phase 6)

use super::*;
use crate::video::h264_nalu::FuAReassembler;

#[tokio::test]
async fn test_media_hub_basic_operations() {
    let hub = MediaHub::with_default_config();
    let stream_id = "test_device_1_ch1".to_string();

    // 测试handle_packet（自动创建流）
    let packet = AvPacket::new(
        stream_id.clone(),
        Bytes::from_static(b"\x00\x01\x02\x03"),
        90000, // 1秒@90kHz
        PacketType::Video(CodecType::H264),
        true,
        1,
    );

    assert!(hub.handle_packet(packet).await.is_ok());
    assert!(hub.stream_exists(&stream_id).await);

    // 测试subscribe
    let (mut rx, gop, _sub_meta) = hub.subscribe(&stream_id).await.unwrap();
    assert!(gop.is_some()); // 应该有GOP缓存

    // 测试receive：broadcast 订阅者只能收到订阅之后的包，需再发一包
    let packet2 = AvPacket::new(
        stream_id.clone(),
        Bytes::from_static(b"\x04\x05"),
        93000,
        PacketType::Video(CodecType::H264),
        true,
        2,
    );
    assert!(hub.handle_packet(packet2).await.is_ok());
    let received = tokio::time::timeout(Duration::from_secs(1), rx.recv())
        .await
        .expect("recv timed out")
        .unwrap();
    assert_eq!(received.stream_id, stream_id);
    assert!(received.is_keyframe);

    println!("✅ Basic operations test passed");
}

#[tokio::test]
async fn test_gop_cache_fast_start() {
    let hub = MediaHub::with_default_config();
    let stream_id = "test_device_2_ch1".to_string();

    // 发送多个帧构建GOP
    for i in 0..10 {
        let is_keyframe = i % 5 == 0; // 每5帧一个I帧
        let packet = AvPacket::new(
            stream_id.clone(),
            Bytes::from(vec![i as u8; 100]),
            90000 + i * 3000, // ~33ms间隔
            if is_keyframe {
                PacketType::Video(CodecType::H264)
            } else {
                PacketType::Video(CodecType::H264)
            },
            is_keyframe,
            i.try_into().unwrap(),
        );
        hub.handle_packet(packet).await.unwrap();
    }

    // 新订阅者应该能获取到最近的GOP
    let (_rx, gop, _) = hub.subscribe(&stream_id).await.unwrap();
    assert!(gop.is_some());
    let gop_frames = gop.unwrap();
    assert!(!gop_frames.is_empty()); // 至少包含最近的I帧及后续帧

    println!(
        "✅ GOP cache fast start test passed (got {} frames)",
        gop_frames.len()
    );
}

#[tokio::test]
async fn test_multi_subscriber_broadcast() {
    let hub = MediaHub::with_default_config();
    let stream_id = "test_device_3_ch1".to_string();

    // 先发一包自动创建流（subscribe 要求流已存在）
    let seed = AvPacket::new(
        stream_id.clone(),
        Bytes::from_static(b"seed"),
        87000,
        PacketType::Video(CodecType::H264),
        true,
        0,
    );
    hub.handle_packet(seed).await.unwrap();

    // 创建多个订阅者
    let (mut rx1, _, _) = hub.subscribe(&stream_id).await.unwrap();
    let (mut rx2, _, _) = hub.subscribe(&stream_id).await.unwrap();
    let (mut rx3, _, _) = hub.subscribe(&stream_id).await.unwrap();

    // 发送一个包（订阅后发送才能被接收）
    let packet = AvPacket::new(
        stream_id.clone(),
        Bytes::from_static(b"test_data"),
        90000,
        PacketType::Video(CodecType::H264),
        false,
        1,
    );
    hub.handle_packet(packet).await.unwrap();

    // 所有订阅者都应该收到
    let r1 = tokio::time::timeout(Duration::from_millis(100), rx1.recv()).await;
    let r2 = tokio::time::timeout(Duration::from_millis(100), rx2.recv()).await;
    let r3 = tokio::time::timeout(Duration::from_millis(100), rx3.recv()).await;

    assert!(r1.is_ok(), "Subscriber 1 should receive the packet");
    assert!(r2.is_ok(), "Subscriber 2 should receive the packet");
    assert!(r3.is_ok(), "Subscriber 3 should receive the packet");

    println!("✅ Multi-subscriber broadcast test passed");
}

#[tokio::test]
async fn test_cleanup_expired_streams() {
    let config = MediaHubConfig {
        stream_config: StreamConfig {
            timeout_secs: 1, // 1秒超时（测试用）
            ..Default::default()
        },
        ..Default::default()
    };
    let hub = MediaHub::new(config);
    let stream_id = "test_device_4_ch1".to_string();

    // 创建流
    hub.handle_packet(AvPacket::new(
        stream_id.clone(),
        Bytes::from_static(b"data"),
        90000,
        PacketType::Video(CodecType::H264),
        true,
        1,
    ))
    .await
    .unwrap();

    assert!(hub.stream_exists(&stream_id).await);

    // 等待超时（is_expired 要求 elapsed.as_secs() > timeout_secs，需 ≥2s）
    tokio::time::sleep(Duration::from_millis(2100)).await;

    // 清理
    let result = hub.cleanup_expired_streams().await;
    assert_eq!(result.removed_streams.len(), 1);
    assert!(!hub.stream_exists(&stream_id).await);

    println!("✅ Cleanup expired streams test passed");
}

#[tokio::test]
async fn test_av_packet_from_jt1078_compatibility() {
    // 测试JT1078兼容层转换
    let packet = AvPacket::from_jt1078(
        "device123",
        2,
        Bytes::from_static(&[0x00, 0x01, 0x02]),
        VideoDataType::IFrame,
        42,
        90000, // jts_pts: 1秒 @ 90kHz或ms单位
    );

    assert_eq!(packet.stream_id, "device123_ch2");
    assert!(packet.is_keyframe);
    assert!(matches!(
        packet.packet_type,
        PacketType::Video(CodecType::H264)
    ));
    assert_eq!(packet.sequence, 42);
    assert_eq!(packet.pts, 90000);

    println!("✅ JT1078 compatibility test passed");
}

// ========== [xiaoyu移植 v1.1] 服务端 FU-A 跨帧重组测试 ==========

#[test]
fn test_fu_a_reassembly_cross_frame() {
    // 模拟一个完整 IDR NAL: [0x65][100B payload]
    let mut original: Vec<u8> = vec![0x65u8];
    original.extend_from_slice(&vec![0xAAu8; 100]);

    // 按 RFC 6184 切成 3 片 FU-A（裸 NAL，无起始码）:
    // 片1: [FU indicator 0x7C][FU header 0x85 (S=1,E=0,type=5)][payload 40B]
    // 片2: [0x7C][0x05 (S=0,E=0,type=5)][payload 40B]
    // 片3: [0x7C][0x45 (S=0,E=1,type=5)][payload 20B]
    let payload = &original[1..];
    let mut f1 = vec![0x7Cu8, 0x85u8];
    f1.extend_from_slice(&payload[0..40]);
    let mut f2 = vec![0x7Cu8, 0x05u8];
    f2.extend_from_slice(&payload[40..80]);
    let mut f3 = vec![0x7Cu8, 0x45u8];
    f3.extend_from_slice(&payload[80..100]);

    // 跨 3 个"JT1078包"逐帧喂入（每个包内只有一片）
    let mut fu = FuAReassembler::new();
    assert!(reassemble_fu_a_fragments(vec![f1.clone()], &mut fu).is_empty(), "未完成的分片不得外泄");
    assert!(reassemble_fu_a_fragments(vec![f2.clone()], &mut fu).is_empty(), "未完成的分片不得外泄");
    let out3 = reassemble_fu_a_fragments(vec![f3.clone()], &mut fu);
    assert_eq!(out3.len(), 1, "尾片到达应输出完整 NAL");
    assert_eq!(out3[0], original, "重组结果必须与原始 NAL 逐字节一致");

    // 非分片 NAL 原样透传 + 混合场景（普通P帧 + FU-A分片）
    let mut fu2 = FuAReassembler::new();
    let p_nal = vec![0x41u8; 30]; // type=1 普通 P 帧
    let out = reassemble_fu_a_fragments(vec![p_nal.clone(), f1], &mut fu2);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0], p_nal, "非分片 NAL 必须原样通过");

    // 跨包完整链路：SPS(完整) + FU-A 分片 IDR 拆两包
    let mut fu3 = FuAReassembler::new();
    let sps = vec![0x67u8, 0x42, 0xC0, 0x1E, 0xDA, 0x02, 0x80, 0x80];
    let idr: Vec<u8> = std::iter::once(0x65u8)
        .chain(std::iter::repeat(0xBBu8).take(64))
        .collect();
    let mut i1 = vec![0x7Cu8, 0x85u8];
    i1.extend_from_slice(&idr[1..40]);
    let mut i2 = vec![0x7Cu8, 0x45u8];
    i2.extend_from_slice(&idr[40..]);
    let first = reassemble_fu_a_fragments(vec![sps.clone(), i1], &mut fu3);
    assert_eq!(first.len(), 1, "SPS 应透传，IDR 首片被吞");
    assert_eq!(first[0], sps);
    let second = reassemble_fu_a_fragments(vec![i2], &mut fu3);
    assert_eq!(second.len(), 1, "IDR 尾片到达输出完整 NAL");
    assert_eq!(second[0], idr);

    println!("✅ FU-A cross-frame reassembly test passed");
}
