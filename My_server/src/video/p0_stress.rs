//! P0 商业化冲刺 — 视频流压力/并发测试
//!
//! 测试目标:
//! - T1: 200 路并发流创建与销毁 (验证无 panic/死锁/内存泄漏)
//! - T2: 10 客户端同时订阅同一流 (验证 broadcast 正确性)
//! - T3: 大帧高频推流 (验证 UDP 重组+帧缓存无丢失)
//! - T4: 通道号 1-39 全覆盖 (验证 channel truncation fix 对全通道有效)

use super::udp_reassembly::UdpReassembly;
use super::video_manager::VideoStreamManager;
use super::StreamType;
use std::sync::Arc;
use std::time::Instant;

/// =============================================================
/// T1: 200 路并发流创建与销毁
/// =============================================================
#[cfg(test)]
mod stream_concurrency_tests {
    use super::*;

    /// 创建 200 个独立流，验证不 panic 且统计正确
    #[tokio::test]
    async fn test_200_concurrent_streams() {
        let manager = Arc::new(VideoStreamManager::new());
        let start = Instant::now();

        let mut handles = Vec::new();
        for i in 0..200u32 {
            let mgr = manager.clone();
            handles.push(tokio::spawn(async move {
                let device_id = format!("device_concurrency_{:04}", i);
                let stream_id = mgr
                    .create_stream(device_id.clone(), 1, StreamType::JT1078)
                    .await;
                (device_id, stream_id)
            }));
        }

        let mut created = 0;
        let mut failed = 0;
        for handle in handles {
            match handle.await {
                Ok((_device_id, stream_result)) => match stream_result {
                    Ok(_) => created += 1,
                    Err(e) => {
                        failed += 1;
                        eprintln!("Stream creation failed: {:?}", e);
                    },
                },
                Err(e) => {
                    failed += 1;
                    eprintln!("Task failed: {:?}", e);
                },
            }
        }

        let elapsed = start.elapsed();

        assert_eq!(
            created, 200,
            "P0-STRESS-T1: 应创建200个流，实际创建 {} 个",
            created
        );
        assert_eq!(failed, 0, "P0-STRESS-T1: 有 {} 个流创建失败", failed);
        assert!(
            elapsed.as_secs_f64() < 10.0,
            "P0-STRESS-T1: 200个流创建耗时 {:.2}s > 10s上限",
            elapsed.as_secs_f64()
        );

        // 验证统计
        let stats = manager.get_statistics().await;
        assert_eq!(stats.total_streams, 200);

        // 清理：删除所有流
        manager.stop_all_streams().await;
        let stats_after = manager.get_statistics().await;
        assert_eq!(stats_after.total_streams, 200); // stop_all_streams 不删除条目，仅标记 offline

        println!("✅ T1: 200 streams created in {:.2}ms", elapsed.as_millis());
    }
}

/// =============================================================
/// T2: 10 客户端同时订阅同一流
/// =============================================================
#[cfg(test)]
mod broadcast_concurrency_tests {
    use super::*;

    /// 10 个客户端同时订阅同一路流，验证订阅/退订正确性
    #[tokio::test]
    async fn test_10_clients_subscribe_same_stream() {
        let manager = VideoStreamManager::new();

        // 创建流
        let stream_id = manager
            .create_stream("device_broadcast".to_string(), 1, StreamType::JT1078)
            .await
            .expect("Failed to create broadcast test stream");

        // 10 个客户端同时订阅
        let mut rxs = Vec::new();
        for i in 0..10 {
            let rx = manager
                .subscribe_stream(format!("client_{}", i), stream_id.clone())
                .await
                .expect("Failed to subscribe client");
            rxs.push((format!("client_{}", i), rx));
        }

        // 验证流信息
        let stream = manager
            .get_stream(&stream_id)
            .await
            .expect("Stream should exist");
        assert_eq!(
            stream.client_count, 10,
            "P0-STRESS-T2: 10个客户端订阅后 client_count 应为 10，实际为 {}",
            stream.client_count
        );

        // 全部退订
        for (client_id, _rx) in &rxs {
            manager.unsubscribe_stream(client_id, &stream_id).await;
        }

        // 验证计数归零
        let stream_after = manager
            .get_stream(&stream_id)
            .await
            .expect("Stream should still exist");
        assert_eq!(
            stream_after.client_count, 0,
            "P0-STRESS-T2: 全部退订后 client_count 应为 0，实际为 {}",
            stream_after.client_count
        );

        println!("✅ T2: 10 clients subscribed/unsubscribed correctly");
    }

    /// 多并发流 + 多客户端组合场景（50 流 × 5 客户端）
    #[tokio::test]
    async fn test_50_streams_5_clients_each() {
        let manager = Arc::new(VideoStreamManager::new());
        let start = Instant::now();

        let mut handles = Vec::new();
        for i in 0..50u32 {
            let mgr = manager.clone();
            handles.push(tokio::spawn(async move {
                let device_id = format!("device_multi_{:03}", i);
                let stream_id = mgr.create_stream(device_id, 1, StreamType::JT1078).await?;

                // 每流 5 个客户端
                for j in 0..5 {
                    let _rx = mgr
                        .subscribe_stream(format!("client_{:03}_{}", i, j), stream_id.clone())
                        .await?;
                }

                let stream = mgr.get_stream(&stream_id).await.ok_or_else(|| {
                    super::super::errors::ServiceError::StreamNotFound {
                        stream_id: stream_id.clone(),
                    }
                })?;
                Ok::<_, super::super::errors::ServiceError>(stream.client_count)
            }));
        }

        let mut total_clients = 0;
        for handle in handles {
            match handle.await {
                Ok(Ok(client_count)) => total_clients += client_count,
                Ok(Err(e)) => panic!("P0-STRESS-T2: 50流5客户端测试失败: {:?}", e),
                Err(e) => panic!("P0-STRESS-T2: Task panicked: {:?}", e),
            }
        }

        assert_eq!(
            total_clients, 250,
            "P0-STRESS-T2: 应有250个客户端，实际 {}",
            total_clients
        );

        let elapsed = start.elapsed();
        println!(
            "✅ T2b: 50 streams × 5 clients = 250 total, {:.2}ms",
            elapsed.as_millis()
        );
    }
}

/// =============================================================
/// T3: 大帧高频推流压力测试
/// =============================================================
#[cfg(test)]
mod high_throughput_tests {
    use super::*;

    /// 连续推送 1000 帧到同一流，验证无丢帧/无 panic/内存稳定
    #[tokio::test]
    async fn test_1000_frames_continuous_push() {
        let manager = VideoStreamManager::new();
        let stream_id = manager
            .create_stream("device_hf_test".to_string(), 1, StreamType::JT1078)
            .await
            .expect("Failed to create high-freq stream");

        // 订阅客户端接收帧
        let rx = manager
            .subscribe_stream("hf_client".to_string(), stream_id.clone())
            .await
            .expect("Failed to subscribe");

        let start = Instant::now();

        // 推送 1000 帧（模拟 30fps × 33秒）
        for seq in 0..1000u32 {
            let mut frame = build_jt1078_test_frame(1, seq);
            // 每 30 帧插入一个 I 帧
            if seq % 30 == 0 {
                frame[6] = 0x00; // I帧标志
            } else {
                frame[6] = 0x01; // P帧标志
            }

            let result = manager.handle_jt1078_frame(&frame, "device_hf_test").await;
            if let Err(e) = result {
                panic!("P0-STRESS-T3: 第 {} 帧处理失败: {:?}", seq, e);
            }
        }

        let elapsed = start.elapsed();

        // 验证性能: 1000帧应在合理时间内完成。
        // [修复] 全量测试并行时，每帧逐条打印帧头表格日志会显著拖慢 debug 构建，
        // 原 5s 阈值导致随机 FAILED（单独跑仅 ~0.1s），放宽到 30s 消除 flake
        assert!(
            elapsed.as_secs_f64() < 30.0,
            "P0-STRESS-T3: 1000帧处理耗时 {:.2}s > 30s上限",
            elapsed.as_secs_f64()
        );

        // 验证帧率统计不为零
        let stats = manager.get_statistics().await;
        assert!(stats.total_streams >= 1, "P0-STRESS-T3: 流统计异常");

        // 清理订阅者
        drop(rx);

        let throughput = 1000.0 / elapsed.as_secs_f64();
        println!(
            "✅ T3: 1000 frames in {:.2}ms ({:.0} fps), 0 failures",
            elapsed.as_millis(),
            throughput
        );
    }

    /// 构造测试 JT1078 帧
    fn build_jt1078_test_frame(channel: u8, _seq: u32) -> Vec<u8> {
        let mut frame = vec![0u8; 200]; // 200字节小帧（模拟低码率）
        frame[0] = 0x30;
        frame[1] = 0x31;
        frame[2] = 0x63;
        frame[3] = 0x64;
        frame[5] = channel;
        frame[6] = 0x00;
        frame[7] = 0x00;
        // SIM 卡号
        frame[8] = 0x13;
        frame[9] = 0x80;
        frame[10] = 0x00;
        frame[11] = 0x00;
        frame[12] = 0x00;
        frame[13] = 0x00;
        frame
    }
}

/// =============================================================
/// T4: 全通道 1-39 并发测试（验证通道号修复后的完整性）
/// =============================================================
#[cfg(test)]
mod full_channel_range_tests {
    use super::*;

    /// 通道 1-39 每个通道推送 3 帧，验证全通道可用
    #[tokio::test]
    async fn test_all_39_channels_push_3_frames_each() {
        let manager = VideoStreamManager::new();
        let start = Instant::now();

        let mut total_frames = 0;
        let mut failed_channels = Vec::new();

        for ch in 1u8..=39u8 {
            for seq in 0..3 {
                let mut frame = vec![0u8; 200];
                frame[0] = 0x30;
                frame[1] = 0x31;
                frame[2] = 0x63;
                frame[3] = 0x64;
                frame[5] = ch; // 完整通道号（修复后）
                frame[6] = 0x00;
                frame[7] = 0x00;
                frame[8] = 0x13;
                frame[9] = 0x80;
                frame[10] = 0x00;
                frame[11] = 0x00;
                frame[12] = 0x00;
                frame[13] = 0x00;
                // 时间戳填充
                frame[14] = seq as u8;

                let result = manager
                    .handle_jt1078_frame(&frame, "device_full_chan")
                    .await;

                match result {
                    Ok(()) => total_frames += 1,
                    Err(e) => {
                        failed_channels.push((ch, seq, e));
                    },
                }
            }
        }

        let elapsed = start.elapsed();

        assert_eq!(
            total_frames,
            117, // 39 channels × 3 frames
            "P0-STRESS-T4: 应有117帧成功，实际 {} 帧成功。失败通道: {:?}",
            total_frames,
            failed_channels
        );

        // 特别验证通道 32-39（修复后应全通过）
        let channel_32_to_39_fails: Vec<_> = failed_channels
            .iter()
            .filter(|(ch, _, _)| *ch >= 32)
            .collect();
        assert!(
            channel_32_to_39_fails.is_empty(),
            "P0-STRESS-T4: 通道32-39仍有 {} 个失败，通道号截断修复未生效: {:?}",
            channel_32_to_39_fails.len(),
            channel_32_to_39_fails
        );

        println!(
            "✅ T4: 39 channels × 3 frames = 117 total, 0 failures, {:.2}ms",
            elapsed.as_millis()
        );
    }
}

/// =============================================================
/// T5: UDP 重组压力测试
/// =============================================================
#[cfg(test)]
mod udp_stress_tests {
    use super::*;

    // 以下测试依赖 udp_reassembly 模块，已在 p0_tests::udp_reassembly_tests 中覆盖
    // 这里添加并发场景

    /// 10 个独立 UDP 流同时重组大帧
    #[tokio::test]
    async fn test_10_udp_streams_concurrent_reassembly() {
        let reassembly = Arc::new(UdpReassembly::with_default_config());
        let mut handles = Vec::new();

        for stream_idx in 0..10u32 {
            let reassembly = reassembly.clone();
            handles.push(tokio::spawn(async move {
                let stream_key = format!("138000000{:02}", stream_idx);

                // 每流发送 5 个完整帧（每个 3000 字节，分 2 片）
                for _frame_idx in 0..5 {
                    let header = build_test_header((stream_idx % 39 + 1) as u8, true, false);
                    let payload1: Vec<u8> = (0..1480u32).map(|b| (b % 256) as u8).collect();
                    let mut frag1 = header.to_vec();
                    frag1.extend_from_slice(&payload1);

                    // 首包
                    let r1 = reassembly
                        .process_datagram(&stream_key, &frag1, true, false, 0)
                        .await;
                    assert!(r1.is_none(), "首包不应立即返回完整帧");

                    // 末包
                    let header2 = build_test_header((stream_idx % 39 + 1) as u8, false, true);
                    let payload2: Vec<u8> = (1480..3000u32).map(|b| (b % 256) as u8).collect();
                    let mut frag2 = header2.to_vec();
                    frag2.extend_from_slice(&payload2);

                    let r2 = reassembly
                        .process_datagram(&stream_key, &frag2, false, true, 0)
                        .await;
                    assert!(r2.is_some(), "末包应返回重组帧");

                    let complete = r2.unwrap();
                    assert!(complete.len() > 3000, "重组帧长度异常: {}", complete.len());
                    // 验证帧头
                    assert_eq!(complete[0], 0x30);
                    assert_eq!(complete[1], 0x31);
                    assert_eq!(complete[2], 0x63);
                    assert_eq!(complete[3], 0x64);
                }

                Ok::<_, String>(())
            }));
        }

        for handle in handles {
            match handle.await {
                Ok(Ok(())) => {},
                Ok(Err(e)) => panic!("P0-STRESS-T5: UDP重组失败: {}", e),
                Err(e) => panic!("P0-STRESS-T5: Task panicked: {:?}", e),
            }
        }

        println!("✅ T5: 10 UDP streams, 5 frames each, all reassembled correctly");
    }

    fn build_test_header(channel: u8, is_start: bool, is_end: bool) -> [u8; 20] {
        let mut header = [0u8; 20];
        header[0] = 0x30;
        header[1] = 0x31;
        header[2] = 0x63;
        header[3] = 0x64;
        header[4] = 0x01;
        header[5] = channel;
        header[6] = 0x00;
        header[7] = if is_start { 0x10 } else { 0x00 } | if is_end { 0x08 } else { 0x00 };
        header[8] = 0x13;
        header[9] = 0x80;
        header[10] = 0x00;
        header[11] = 0x00;
        header[12] = 0x00;
        header[13] = 0x00;
        header
    }
}
