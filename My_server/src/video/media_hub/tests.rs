//! media_hub unit tests (split from media_hub.rs - Phase 6)

use super::*;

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
    let (mut rx, gop) = hub.subscribe(&stream_id).await.unwrap();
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
    let (_rx, gop) = hub.subscribe(&stream_id).await.unwrap();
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
    let (mut rx1, _) = hub.subscribe(&stream_id).await.unwrap();
    let (mut rx2, _) = hub.subscribe(&stream_id).await.unwrap();
    let (mut rx3, _) = hub.subscribe(&stream_id).await.unwrap();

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
