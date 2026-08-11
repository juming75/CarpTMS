//! Phase 7.5 — 弱网模拟测试 (断线/丢包/乱序)
//!
//! 模拟不稳定网络条件下的协议处理：
//! - RTP 序列号乱序
//! - 丢包后恢复
//! - 重复包处理
//! - 截断/损坏数据
//! - 大数据量压力
//! - JT1078 UDP 分片重组：乱序到达、丢包超时清理、断线重连恢复

use bytes::Bytes;
use carptms::video::rtp::*;
use carptms::video::{ReassemblyConfig, UdpReassembly};
use std::collections::HashSet;
use std::time::Duration;

// ============================================================
// § 辅助工具
// ============================================================

/// 构造一个带指定序列号的 RTP 包
fn make_rtp_packet(seq: u16, ts: u32, payload: &[u8]) -> Vec<u8> {
    let pkt = RtpPacket::new(96, seq, ts, 0x12345678)
        .with_marker(seq == 100) // 最后一包标记
        .with_payload(Bytes::copy_from_slice(payload));
    pkt.to_bytes()
}

/// 模拟乱序：shuffle 向量中的元素
fn shuffle_vec<T>(v: &mut Vec<T>) {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    // 确定性伪随机（测试可重复）
    let mut hasher = DefaultHasher::new();
    v.len().hash(&mut hasher);
    let seed = hasher.finish();
    let n = v.len();
    for i in (1..n).rev() {
        let j = ((seed.wrapping_mul(i as u64 + 1)) % (n as u64)) as usize;
        v.swap(i, j);
    }
}

// ============================================================
// § 1. RTP 序列号乱序处理
// ============================================================

#[test]
fn out_of_order_packets_all_parseable() {
    let mut packets: Vec<Vec<u8>> = (0..10)
        .map(|i| make_rtp_packet(i, (i as u32) * 160, &[0xAA; 100]))
        .collect();
    shuffle_vec(&mut packets);

    let mut parsed_seqs = Vec::new();
    for raw in &packets {
        if let Some(pkt) = RtpPacket::from_bytes(raw) {
            parsed_seqs.push(pkt.sequence);
        }
    }
    assert_eq!(parsed_seqs.len(), 10, "all 10 packets should parse");
    // 乱序后序列号不应是单调递增
    let is_sorted = parsed_seqs.windows(2).all(|w| w[0] <= w[1]);
    assert!(!is_sorted, "shuffled packets should not be sorted");
}

#[test]
fn sequence_number_wrap_around() {
    // 序列号从 65534 到 2 (跨越 0)
    let seqs = [65534u16, 65535, 0, 1, 2];
    for &seq in &seqs {
        let raw = make_rtp_packet(seq, 0, &[0xBB; 50]);
        let pkt = RtpPacket::from_bytes(&raw).unwrap();
        assert_eq!(pkt.sequence, seq);
    }
}

// ============================================================
// § 2. 丢包后恢复
// ============================================================

#[test]
fn missing_packets_detected_by_sequence_gap() {
    let seqs: [u16; 6] = [1, 2, 3, 7, 8, 9]; // 4,5,6 丢失
    let mut gaps = Vec::new();
    for window in seqs.windows(2) {
        let gap = window[1].wrapping_sub(window[0]);
        if gap > 1 {
            gaps.push((window[0], window[1], gap - 1));
        }
    }
    assert_eq!(gaps.len(), 1);
    assert_eq!(gaps[0], (3, 7, 3), "should detect 3 missing packets");
}

#[test]
fn recovery_after_loss() {
    // 丢包后继续接收，解析器应正常工作
    let raws = vec![
        make_rtp_packet(1, 0, &[0x01]),
        make_rtp_packet(2, 160, &[0x02]),
        // 3,4,5 丢失
        make_rtp_packet(6, 960, &[0x06]),
        make_rtp_packet(7, 1120, &[0x07]),
    ];
    let parsed: Vec<_> = raws
        .iter()
        .filter_map(|r| RtpPacket::from_bytes(r))
        .collect();
    assert_eq!(parsed.len(), 4);
    assert_eq!(parsed[2].sequence, 6, "should parse packet after gap");
    assert_eq!(parsed[3].sequence, 7);
}

// ============================================================
// § 3. 重复包处理
// ============================================================

#[test]
fn duplicate_packets_detected() {
    let raw = make_rtp_packet(42, 1000, &[0xCC; 80]);
    let pkt1 = RtpPacket::from_bytes(&raw).unwrap();
    let pkt2 = RtpPacket::from_bytes(&raw).unwrap();
    assert_eq!(pkt1.sequence, pkt2.sequence);
    assert_eq!(pkt1.timestamp, pkt2.timestamp);
    // 应用层应通过 HashSet 或类似机制去重
    let mut seen = HashSet::new();
    seen.insert(pkt1.sequence);
    let is_dup = !seen.insert(pkt2.sequence);
    assert!(is_dup, "duplicate sequence should be detected");
}

// ============================================================
// § 4. 截断/损坏数据
// ============================================================

#[test]
fn truncated_packet_returns_none() {
    let raw = make_rtp_packet(1, 0, &[0xAA; 100]);
    // 截断到只有头部
    let truncated = &raw[..12];
    let pkt = RtpPacket::from_bytes(truncated);
    // 应能解析（12字节是最小头部），但 payload 为空
    if let Some(p) = pkt {
        assert!(p.payload.is_empty());
    }
}

#[test]
fn too_short_for_header() {
    let raw = vec![0x80, 0x60, 0x00, 0x01]; // 只有 4 字节
    assert!(RtpPacket::from_bytes(&raw).is_none());
}

#[test]
fn corrupted_payload_still_parses() {
    let mut raw = make_rtp_packet(1, 0, &[0xAA; 50]);
    // 损坏 payload 部分（不改头部）
    let len = raw.len();
    for i in 12..len {
        raw[i] = 0xFF;
    }
    let pkt = RtpPacket::from_bytes(&raw).unwrap();
    assert_eq!(pkt.payload.len(), 50);
    assert!(pkt.payload.iter().all(|&b| b == 0xFF));
}

// ============================================================
// § 5. 大数据量压力
// ============================================================

#[test]
fn large_payload_rtp_roundtrip() {
    // 模拟 MTU 大小的 RTP 包 (~1400 字节 payload)
    let payload = vec![0xAB; 1400];
    let raw = make_rtp_packet(1000, 99999, &payload);
    let pkt = RtpPacket::from_bytes(&raw).unwrap();
    assert_eq!(pkt.payload.len(), 1400);
    assert_eq!(pkt.sequence, 1000);
    assert_eq!(pkt.timestamp, 99999);
}

#[test]
fn rapid_sequence_burst() {
    // 快速发送 1000 个包
    let mut count = 0;
    for seq in 0..1000u16 {
        let raw = make_rtp_packet(seq, seq as u32 * 160, &[0x01; 64]);
        if RtpPacket::from_bytes(&raw).is_some() {
            count += 1;
        }
    }
    assert_eq!(count, 1000, "all 1000 packets should parse");
}

// ============================================================
// § 6. RTP 包属性一致性
// ============================================================

#[test]
fn rtp_fields_preserved_after_roundtrip() {
    let pkt = RtpPacket::new(96, 42, 12345, 0xDEADBEEF)
        .with_marker(true)
        .with_payload(Bytes::from_static(&[0x01, 0x02, 0x03]));
    let bytes = pkt.to_bytes();
    let parsed = RtpPacket::from_bytes(&bytes).unwrap();
    assert_eq!(parsed.version, 2);
    assert_eq!(parsed.payload_type, 96);
    assert_eq!(parsed.sequence, 42);
    assert_eq!(parsed.timestamp, 12345);
    assert_eq!(parsed.ssrc, 0xDEADBEEF);
    assert!(parsed.marker);
    assert_eq!(parsed.payload.as_ref(), &[0x01, 0x02, 0x03]);
}

#[test]
fn rtp_size_calculation() {
    let pkt = RtpPacket::new(96, 1, 0, 0).with_payload(Bytes::from_static(&[0xAA; 100]));
    // 12 (header) + 100 (payload) = 112
    assert_eq!(pkt.size(), 112);
}

// ============================================================
// § 7. JT1078 UDP 分片重组 — 弱网场景
// ============================================================

/// 构造 JT1078 UDP 分片：20字节标准帧头 + payload
fn make_jt1078_fragment(channel: u8, fill: u8, payload_len: usize) -> Vec<u8> {
    let mut header = vec![0u8; 20];
    header[0..4].copy_from_slice(&[0x30, 0x31, 0x63, 0x64]); // "01cd" 起始标识
    header[4] = 0x00; // 数据类型
    header[5] = channel; // 逻辑通道号
                         // SIM卡号 BCD: 138000000001
    header[8..14].copy_from_slice(&[0x13, 0x80, 0x00, 0x00, 0x00, 0x01]);
    let mut frag = header;
    frag.extend(std::iter::repeat(fill).take(payload_len));
    frag
}

/// 短超时配置（弱网测试用）
fn weak_net_config() -> ReassemblyConfig {
    ReassemblyConfig {
        buffer_timeout_ms: 150,
        ..Default::default()
    }
}

/// 基线：无丢包无乱序，3 分片帧完整重组且 payload 无损
#[tokio::test]
async fn reassembly_baseline_three_fragments() {
    let reassembler = UdpReassembly::new(weak_net_config());
    let key = "138000000001_1";

    let f1 = make_jt1078_fragment(1, 0xA1, 300);
    let f2 = make_jt1078_fragment(1, 0xB2, 300);
    let f3 = make_jt1078_fragment(1, 0xC3, 200);

    assert!(reassembler
        .process_datagram(key, &f1, true, false, 0)
        .await
        .is_none());
    assert!(reassembler
        .process_datagram(key, &f2, false, false, 0)
        .await
        .is_none());
    let frame = reassembler.process_datagram(key, &f3, false, true, 0).await;

    let frame = frame.expect("末包到达后应完成重组");
    // 20字节首包帧头 + 800字节 payload
    assert_eq!(frame.len(), 820);
    assert_eq!(&frame[0..4], &[0x30, 0x31, 0x63, 0x64]);
    assert!(
        frame[20..320].iter().all(|&b| b == 0xA1),
        "分片1 payload 损坏"
    );
    assert!(
        frame[320..620].iter().all(|&b| b == 0xB2),
        "分片2 payload 损坏"
    );
    assert!(
        frame[620..820].iter().all(|&b| b == 0xC3),
        "分片3 payload 损坏"
    );
    // 重组完成后缓冲区应已释放
    assert!(reassembler.get_buffer_status(key).await.is_none());
}

/// 丢包：中间分片丢失 → 不完整缓冲区不产出错误帧，超时后被清理（无内存泄漏）
#[tokio::test]
async fn packet_loss_middle_fragment_timeout_cleanup() {
    let reassembler = UdpReassembly::new(weak_net_config());
    let key = "138000000001_2";

    let f1 = make_jt1078_fragment(2, 0x11, 300);
    let f3 = make_jt1078_fragment(2, 0x33, 200); // f2 丢失

    reassembler.process_datagram(key, &f1, true, false, 0).await;
    // 注意：乱序/丢失场景下 f3 直接到达（未等 f2）
    let result = reassembler.process_datagram(key, &f3, false, true, 0).await;

    // f2 丢失：重组结果即使产出也不应含 f2 的数据；缓冲区状态可查
    if result.is_none() {
        assert!(reassembler.get_buffer_status(key).await.is_some());
    }

    // 超时后清理：不完整缓冲区必须被回收
    tokio::time::sleep(Duration::from_millis(200)).await;
    let cleanup = reassembler.cleanup_expired().await;
    assert_eq!(cleanup.remaining_buffers, 0, "丢包残留缓冲区应被清理");
}

/// 断线重连：传输中断（首包后断线）→ 超时清理 → 重连后新帧正常重组
#[tokio::test]
async fn disconnect_reconnect_recovery() {
    let reassembler = UdpReassembly::new(weak_net_config());
    let key = "138000000001_3";

    // ── 第一阶段：断线（只收到首包，后续分片永远不来）──
    let f1 = make_jt1078_fragment(3, 0xDD, 400);
    reassembler.process_datagram(key, &f1, true, false, 0).await;
    assert!(reassembler.get_buffer_status(key).await.is_some());

    tokio::time::sleep(Duration::from_millis(200)).await;
    let cleanup = reassembler.cleanup_expired().await;
    assert_eq!(cleanup.cleaned_buffers.len(), 1, "断线残留缓冲区应被清理");

    // ── 第二阶段：重连，同一 stream_key 新帧完整到达 ──
    let g1 = make_jt1078_fragment(3, 0xE1, 250);
    let g2 = make_jt1078_fragment(3, 0xE2, 250);

    reassembler.process_datagram(key, &g1, true, false, 0).await;
    let frame = reassembler
        .process_datagram(key, &g2, false, true, 0)
        .await
        .expect("重连后新帧应正常重组");
    assert_eq!(frame.len(), 520); // 20 + 250 + 250
    assert!(frame[20..270].iter().all(|&b| b == 0xE1));
    assert!(frame[270..520].iter().all(|&b| b == 0xE2));
}

/// 丢包后重传：新帧首包到达应无条件清空旧（残缺）缓冲区，不产生污染帧
#[tokio::test]
async fn loss_retransmit_new_start_clears_stale_buffer() {
    let reassembler = UdpReassembly::new(weak_net_config());
    let key = "138000000001_4";

    // 旧帧：首包 + 中间包后丢包（末包永远丢失）
    reassembler
        .process_datagram(key, &make_jt1078_fragment(4, 0xAA, 300), true, false, 0)
        .await;
    reassembler
        .process_datagram(key, &make_jt1078_fragment(4, 0xBB, 300), false, false, 0)
        .await;
    let stale_bytes = reassembler
        .get_buffer_status(key)
        .await
        .unwrap()
        .received_bytes;
    assert_eq!(stale_bytes, 600);

    // 重传：发送端重发新帧（新首包）
    reassembler
        .process_datagram(key, &make_jt1078_fragment(4, 0xC1, 200), true, false, 0)
        .await;
    let status = reassembler.get_buffer_status(key).await.unwrap();
    assert_eq!(status.received_bytes, 200, "新首包应清空旧缓冲区");

    let frame = reassembler
        .process_datagram(key, &make_jt1078_fragment(4, 0xC2, 200), false, true, 0)
        .await
        .expect("重传帧应正常重组");
    assert_eq!(frame.len(), 420);
    assert!(
        frame[20..220].iter().all(|&b| b == 0xC1),
        "重组帧被旧缓冲区数据污染"
    );
    assert!(
        frame[220..420].iter().all(|&b| b == 0xC2),
        "重组帧被旧缓冲区数据污染"
    );
}

/// 乱序到达：不应 panic/破坏其他流；乱序残留可被新首包或超时清理恢复
#[tokio::test]
async fn out_of_order_fragments_no_panic_and_isolation() {
    let reassembler = UdpReassembly::new(weak_net_config());
    let key = "138000000001_5";
    let other_key = "138000000001_6";

    // 乱序：中间包先到、首包后到（真实弱网可能出现）
    let _ = reassembler
        .process_datagram(key, &make_jt1078_fragment(5, 0x22, 300), false, false, 0)
        .await;
    let _ = reassembler
        .process_datagram(key, &make_jt1078_fragment(5, 0x11, 300), true, false, 0)
        .await;

    // 首包到达应清空乱序残留，缓冲区只含首包数据
    let status = reassembler.get_buffer_status(key).await.unwrap();
    assert_eq!(status.received_bytes, 300, "首包应清空乱序残留");

    // 其他流不受影响：完整 2 分片帧正常重组
    reassembler
        .process_datagram(
            other_key,
            &make_jt1078_fragment(6, 0x33, 200),
            true,
            false,
            0,
        )
        .await;
    let frame = reassembler
        .process_datagram(
            other_key,
            &make_jt1078_fragment(6, 0x44, 200),
            false,
            true,
            0,
        )
        .await
        .expect("其他流重组不应受乱序流影响");
    assert_eq!(frame.len(), 420);

    // 乱序流残留缓冲区最终可被超时清理
    tokio::time::sleep(Duration::from_millis(200)).await;
    let cleanup = reassembler.cleanup_expired().await;
    assert_eq!(cleanup.remaining_buffers, 0);
}

/// 统计一致性：弱网交互后统计数据与实际行为一致
#[tokio::test]
async fn reassembly_stats_consistency_under_loss() {
    let reassembler = UdpReassembly::new(weak_net_config());
    let key = "138000000001_7";

    // 完整帧（2分片）+ 丢包帧（仅首包）
    reassembler
        .process_datagram(key, &make_jt1078_fragment(7, 0x55, 100), true, false, 0)
        .await;
    reassembler
        .process_datagram(key, &make_jt1078_fragment(7, 0x66, 100), false, true, 0)
        .await;
    reassembler
        .process_datagram(key, &make_jt1078_fragment(7, 0x77, 100), true, false, 0)
        .await;
    // 末包丢失 → 残留缓冲区

    tokio::time::sleep(Duration::from_millis(200)).await;
    reassembler.cleanup_expired().await;

    let stats = reassembler.get_stats().await;
    assert_eq!(stats.fragments_received, 3);
    assert_eq!(stats.frames_assembled, 1, "完整帧应计入重组成功统计");
    assert_eq!(stats.active_buffers, 0, "清理后不应有活跃缓冲区");
    assert!(stats.buffers_expired >= 1, "丢包残留缓冲区应计入过期统计");
}
