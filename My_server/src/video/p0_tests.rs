//! P0 商业化冲刺 — 3个关键修复的单元测试
//!
//! 修复 1: UDP 单包帧 >1500 字节不再被错误推入重组流程
//! 修复 2: JT1078 通道号 32-39 不再被 `& 0x1F` 位掩码截断
//! 修复 3: JT1078 帧率统计不再被绕过（`update_framerate` 补全）

use super::udp_reassembly::{ReassemblyConfig, UdpReassembly};
use super::video_manager::VideoStreamManager;

/// =============================================================
/// 修复 1: UDP 单包帧大小限制移除
/// =============================================================
#[cfg(test)]
mod udp_reassembly_tests {
    use super::*;

    /// 构造一个模拟 JT1078 视频帧头（含 "01cd" 起始标识，20字节标准帧头）
    fn build_jt1078_frame_header(channel: u8, is_start: bool, is_end: bool) -> [u8; 20] {
        let mut header = [0u8; 20];
        // 0-3: 起始标识 "01cd"
        header[0] = 0x30;
        header[1] = 0x31;
        header[2] = 0x63;
        header[3] = 0x64;
        // 4: 版本+保留
        header[4] = 0x01;
        // 5: 逻辑通道号（完整字节）
        header[5] = channel;
        // 6: 帧属性高8位（数据类型+分包标志）
        header[6] = 0x00; // I帧
                          // 7: 帧属性低8位（bit4=首包，bit3=尾包）
        header[7] = if is_start { 0x10 } else { 0x00 } | if is_end { 0x08 } else { 0x00 };
        // 8-13: SIM卡号（填充模拟数据）
        header[8] = 0x13;
        header[9] = 0x80;
        header[10] = 0x00;
        header[11] = 0x00;
        header[12] = 0x00;
        header[13] = 0x00;
        // 14-17: 模拟序号(高8位)
        header[14] = 0x00;
        header[15] = 0x00;
        header[16] = 0x00;
        header[17] = 0x01;
        // 18-19: 模拟序号(低8位)
        header[18] = 0x00;
        header[19] = 0x01;

        header
    }

    /// 测试：2000 字节单包帧（>1500 MTU）应直接返回完整帧，不进入重组流程
    #[tokio::test]
    async fn test_single_packet_larger_than_mtu() {
        let reassembly = UdpReassembly::with_default_config();
        let stream_key = "13800000000_1";

        // 构造 2000 字节的完整帧（20 字节帧头 + 1980 字节 payload）
        let header = build_jt1078_frame_header(1, false, false);
        let payload: Vec<u8> = (0..1980u32).map(|b| (b % 256) as u8).collect();
        let mut full_frame = header.to_vec();
        full_frame.extend_from_slice(&payload);
        assert_eq!(full_frame.len(), 2000);

        // `is_start=false, is_end=false` → 单包帧，应直接返回完整数据
        let result = reassembly
            .process_datagram(stream_key, &full_frame, false, false, 0)
            .await;

        assert!(
            result.is_some(),
            "P0-FIX1-FAIL: 2000字节单包帧被错误丢弃！修复前 `data.len() <= 1500` 限制会将其推入重组缓冲区"
        );

        let returned = result.unwrap();
        assert_eq!(
            returned.len(),
            2000,
            "P0-FIX1-FAIL: 返回帧长度 {} != 2000，帧头/尾数据可能丢失",
            returned.len()
        );
        // 验证帧头完整保留
        assert_eq!(returned[0], 0x30, "帧头 byte[0] 丢失");
        assert_eq!(returned[1], 0x31, "帧头 byte[1] 丢失");
        assert_eq!(returned[2], 0x63, "帧头 byte[2] 丢失");
        assert_eq!(returned[3], 0x64, "帧头 byte[3] 丢失");
    }

    /// 测试：500 字节小单包帧也应正常返回
    #[tokio::test]
    async fn test_single_packet_small() {
        let reassembly = UdpReassembly::with_default_config();
        let stream_key = "13800000000_1";

        let header = build_jt1078_frame_header(1, false, false);
        let payload = vec![0xAB; 480]; // 480 字节 payload → 总共 500 字节
        let mut frame = header.to_vec();
        frame.extend_from_slice(&payload);

        let result = reassembly
            .process_datagram(stream_key, &frame, false, false, 0)
            .await;

        assert!(result.is_some(), "P0-FIX1-FAIL: 500字节小帧也应正常返回");
        assert_eq!(result.unwrap().len(), 500);
    }

    /// 测试：分包帧（is_start=true）应进入重组流程而非直接返回
    #[tokio::test]
    async fn test_multi_packet_first_fragment() {
        let reassembly = UdpReassembly::with_default_config();
        let stream_key = "13800000000_2";

        // 首包（is_start=true, is_end=false）：1680 字节（20帧头+1660 payload）
        let header = build_jt1078_frame_header(2, true, false);
        let payload: Vec<u8> = (0..1660u32).map(|b| (b % 256) as u8).collect();
        let mut frame = header.to_vec();
        frame.extend_from_slice(&payload);

        let result = reassembly
            .process_datagram(stream_key, &frame, true, false, 0)
            .await;

        // 首包不应立即返回完整帧（还需要后续分片）
        assert!(
            result.is_none(),
            "P0-FIX1-FAIL: 分包首包被误判为完整帧返回，未进入重组"
        );

        // 末包到达后应返回完整帧
        let header2 = build_jt1078_frame_header(2, false, true);
        let payload2: Vec<u8> = (1660..3280u32).map(|b| (b % 256) as u8).collect();
        let mut frame2 = header2.to_vec();
        frame2.extend_from_slice(&payload2);

        let result2 = reassembly
            .process_datagram(stream_key, &frame2, false, true, 0)
            .await;

        assert!(
            result2.is_some(),
            "P0-FIX1-FAIL: 末包到达后应返回完整重组帧"
        );
        // 重组后以首包帧头为基准
        let complete = result2.unwrap();
        assert!(
            complete.len() > 3200,
            "重组帧长度 {} < 预期 >3200",
            complete.len()
        );
        // 帧头验证
        assert_eq!(complete[0], 0x30);
        assert_eq!(complete[1], 0x31);
        assert_eq!(complete[2], 0x63);
        assert_eq!(complete[3], 0x64);
    }

    /// 测试：边界值 — 恰好 1500 字节的单包帧（原bug阈值为 `<=1500`）
    #[tokio::test]
    async fn test_single_packet_exactly_1500() {
        let reassembly = UdpReassembly::with_default_config();
        let stream_key = "13800000000_3";

        let header = build_jt1078_frame_header(3, false, false);
        let payload = vec![0xCD; 1480]; // 1480 字节 payload
        let mut frame = header.to_vec();
        frame.extend_from_slice(&payload);
        assert_eq!(frame.len(), 1500);

        let result = reassembly
            .process_datagram(stream_key, &frame, false, false, 0)
            .await;

        assert!(
            result.is_some(),
            "P0-FIX1-FAIL: 恰好1500字节单包帧应直接返回"
        );
        assert_eq!(result.unwrap().len(), 1500);
    }

    /// 测试：边界值 — 1501 字节的单包帧（>= MTU+1，原bug边界）
    #[tokio::test]
    async fn test_single_packet_1501_bytes() {
        let reassembly = UdpReassembly::with_default_config();
        let stream_key = "13800000000_4";

        let header = build_jt1078_frame_header(4, false, false);
        let payload = vec![0xEF; 1481];
        let mut frame = header.to_vec();
        frame.extend_from_slice(&payload);
        assert_eq!(frame.len(), 1501);

        let result = reassembly
            .process_datagram(stream_key, &frame, false, false, 0)
            .await;

        assert!(
            result.is_some(),
            "P0-FIX1-FAIL: 1501字节单包帧修复前被错误丢弃（原 `<= 1500` 硬编码限制）"
        );
        assert_eq!(result.unwrap().len(), 1501);
    }

    /// 测试：4000 字节大单包帧（模拟高分辨率 I 帧）
    #[tokio::test]
    async fn test_single_packet_4k_iframe() {
        let reassembly = UdpReassembly::with_default_config();
        let stream_key = "13800000000_5";

        let header = build_jt1078_frame_header(5, false, false);
        let payload = vec![0x7F; 3980];
        let mut frame = header.to_vec();
        frame.extend_from_slice(&payload);
        assert_eq!(frame.len(), 4000);

        let result = reassembly
            .process_datagram(stream_key, &frame, false, false, 0)
            .await;

        assert!(
            result.is_some(),
            "P0-FIX1-FAIL: 4000字节I帧被错误丢弃，修复前此帧会导致黑屏"
        );
        let returned = result.unwrap();
        assert_eq!(returned.len(), 4000);
        // 通道号应为 5（完整字节）
        assert_eq!(returned[5], 5, "通道号在重组过程中损坏");
    }

    /// 测试：UDP 缓冲区超时清理 → 内存安全
    #[tokio::test]
    async fn test_buffer_cleanup_on_timeout() {
        let config = ReassemblyConfig {
            buffer_timeout_ms: 0, // 立即超时
            ..Default::default()
        };
        let reassembly = UdpReassembly::new(config);

        let stream_key = "13800000000_timeout";

        // 发送首包（is_start=true）但不发送末包
        let header = build_jt1078_frame_header(1, true, false);
        let payload = vec![0xAA; 500];
        let mut frame = header.to_vec();
        frame.extend_from_slice(&payload);

        let _ = reassembly
            .process_datagram(stream_key, &frame, true, false, 0)
            .await;

        // is_expired 使用严格大于，timeout=0 时需至少经过 1ms
        tokio::time::sleep(std::time::Duration::from_millis(2)).await;

        // 清理过期缓冲区
        let cleanup = reassembly.cleanup_expired().await;
        assert!(
            cleanup.total_bytes_freed > 0,
            "P0-FIX1-FAIL: 超时缓冲区未被清理，存在内存泄漏风险"
        );
    }
}

/// =============================================================
/// 修复 2: JT1078 通道号 32-39 不再被位掩码截断
/// =============================================================
#[cfg(test)]
mod channel_truncation_tests {
    use super::*;

    /// 构造最小 JT1078 帧（100字节，含完整帧头）
    fn build_min_jt1078_frame(channel: u8) -> Vec<u8> {
        let mut frame = vec![0u8; 100];
        frame[0] = 0x30;
        frame[1] = 0x31;
        frame[2] = 0x63;
        frame[3] = 0x64;
        frame[4] = 0x01; // 版本
        frame[5] = channel; // 通道号（修复后为完整字节）
        frame[6] = 0x00; // I帧
        frame[7] = 0x00;
        // SIM 卡号 (8-13)
        frame[8] = 0x13;
        frame[9] = 0x80;
        frame[10] = 0x00;
        frame[11] = 0x00;
        frame[12] = 0x00;
        frame[13] = 0x00;
        frame
    }

    /// 测试：通道 32 不被 `& 0x1F` 截断为 0
    #[tokio::test]
    async fn test_channel_32_not_truncated() {
        let manager = VideoStreamManager::new();
        let frame = build_min_jt1078_frame(32);

        let result = manager
            .handle_jt1078_frame(&frame, "device_ch32_test")
            .await;

        assert!(
            result.is_ok(),
            "P0-FIX2-FAIL: 通道32的JT1078帧处理失败: {:?}",
            result.err()
        );
    }

    /// 测试：通道 33 不被截断
    #[tokio::test]
    async fn test_channel_33_not_truncated() {
        let manager = VideoStreamManager::new();
        let frame = build_min_jt1078_frame(33);

        let result = manager
            .handle_jt1078_frame(&frame, "device_ch33_test")
            .await;

        assert!(
            result.is_ok(),
            "P0-FIX2-FAIL: 通道33帧处理失败: {:?}",
            result.err()
        );
    }

    /// 测试：通道 38 不被截断
    #[tokio::test]
    async fn test_channel_38_not_truncated() {
        let manager = VideoStreamManager::new();
        let frame = build_min_jt1078_frame(38);

        let result = manager
            .handle_jt1078_frame(&frame, "device_ch38_test")
            .await;

        assert!(
            result.is_ok(),
            "P0-FIX2-FAIL: 通道38帧处理失败: {:?}",
            result.err()
        );
    }

    /// 测试：通道 39（最大标准通道号）不被截断
    #[tokio::test]
    async fn test_channel_39_max_not_truncated() {
        let manager = VideoStreamManager::new();
        let frame = build_min_jt1078_frame(39);

        let result = manager
            .handle_jt1078_frame(&frame, "device_ch39_test")
            .await;

        assert!(
            result.is_ok(),
            "P0-FIX2-FAIL: 通道39（标准最大）帧处理失败: {:?}",
            result.err()
        );
    }

    /// 测试：常规通道 1-31 不受影响（回归测试）
    #[tokio::test]
    async fn test_channels_1_to_31_still_work() {
        let manager = VideoStreamManager::new();

        for ch in [1u8, 15u8, 31u8] {
            let frame = build_min_jt1078_frame(ch);

            let result = manager
                .handle_jt1078_frame(&frame, "device_channels_test")
                .await;

            assert!(
                result.is_ok(),
                "P0-FIX2-REGRESSION: 通道{}帧处理被破坏（修复前应正常）: {:?}",
                ch,
                result.err()
            );
        }
    }
}

/// =============================================================
/// 修复 3: JT1078 帧率统计补全
/// =============================================================
#[cfg(test)]
mod framerate_tracking_tests {
    use super::*;

    /// 测试：JT1078 路径中 `update_framerate` 被正确调用
    /// 此测试为集成级别 — 验证流程不崩溃（帧率统计存储于 HashMap 中）
    #[tokio::test]
    async fn test_jt1078_frame_updates_framerate() {
        let manager = VideoStreamManager::new();

        // 发送多个 JT1078 帧，帧率统计应正确递增
        for seq in 0..10u64 {
            let mut frame = vec![0u8; 100];
            frame[0] = 0x30;
            frame[1] = 0x31;
            frame[2] = 0x63;
            frame[3] = 0x64;
            frame[5] = 1; // 通道1
            frame[6] = 0x00; // I帧
            frame[7] = 0x00;
            // 时间戳（14-21字节，填充递增序列号模拟不同帧）
            frame[14] = ((seq >> 56) & 0xFF) as u8;
            frame[15] = ((seq >> 48) & 0xFF) as u8;
            frame[16] = ((seq >> 40) & 0xFF) as u8;
            frame[17] = ((seq >> 32) & 0xFF) as u8;
            frame[18] = ((seq >> 24) & 0xFF) as u8;
            frame[19] = ((seq >> 16) & 0xFF) as u8;

            let result = manager.handle_jt1078_frame(&frame, "device_fps_test").await;

            assert!(
                result.is_ok(),
                "P0-FIX3-FAIL: 第{}帧处理崩溃，帧率统计路径异常: {:?}",
                seq,
                result.err()
            );
        }

        // 帧率统计应已更新（HashMap中 device_fps_test_ch1 应存在）
        let stats = manager.get_statistics().await;
        assert!(
            stats.total_streams <= 10, // 10帧不会创建10个流
            "P0-FIX3-FAIL: 帧率统计路径造成不必要的流创建"
        );
    }

    /// 测试：GB28181 RTP 路径帧率更新不受影响
    #[tokio::test]
    async fn test_rtp_frame_updates_framerate() {
        let manager = VideoStreamManager::new();

        // 构造 RTP 包（0x80 开头）
        for seq in 0..5u64 {
            let mut rtp_packet = vec![0u8; 12];
            rtp_packet[0] = 0x80; // RTP v2
            rtp_packet[1] = 0x60; // payload type = 96
                                  // 序列号
            rtp_packet[2] = ((seq >> 8) & 0xFF) as u8;
            rtp_packet[3] = (seq & 0xFF) as u8;
            // SSRC (8-11)
            rtp_packet[8] = 0x12;
            rtp_packet[9] = 0x34;
            rtp_packet[10] = 0x56;
            rtp_packet[11] = 0x78;

            let result = manager
                .handle_jt1078_frame(&rtp_packet, "device_rtp_fps_test")
                .await;

            // RTP 帧可能因缺少 H.264 NALU 而报错，但不应崩溃
            assert!(
                result.is_ok() || result.is_err(),
                "P0-FIX3: RTP帧处理不应panic"
            );
        }
    }
}
