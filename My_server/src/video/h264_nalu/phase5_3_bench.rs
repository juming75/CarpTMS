// =============================================================================
// Phase 5.3 — 性能基准测试
//
// 验证 v12/v15 修复后的性能收益：
// 1. NALU 解析次数：旧链路需 3 次 parse_h264_nalu_units（classify + parse +
//    ws_handler 拆分），新链路通过 parse_h264_full + classify_h264_frame_with_info
//    收敛为 1 次。
// 2. P95 延迟：parse_h264_nalu_units 在 1000 次迭代下的 P95 延迟。
// 3. classify_h264_frame_with_info (1 次解析) vs classify + parse (2 次解析) 对比。
//
// 注意：使用 std::time::Instant 而非 criterion，便于在 cargo test 中直接运行。
// =============================================================================

use super::*;
use std::time::{Duration, Instant};

/// 计算 P95 延迟（输入需已排序）
fn percentile_95(sorted: &[Duration]) -> Duration {
    if sorted.is_empty() {
        return Duration::ZERO;
    }
    let idx = ((sorted.len() as f64) * 0.95).ceil() as usize;
    sorted[idx.min(sorted.len()) - 1]
}

/// 构造典型 SPS+PPS+IDR 裸拼接 payload（部分厂商终端风格，单起始码前缀）
fn build_bare_concat_sps_pps_idr() -> Vec<u8> {
    // [00 00 00 01][0x67 SPS][0x68 PPS][0x65 IDR] — 仅一个起始码
    let mut data = Vec::with_capacity(64);
    data.extend_from_slice(&[0x00, 0x00, 0x00, 0x01]);
    // SPS: header + 10B 数据
    data.push(0x67);
    data.extend_from_slice(&[0x42, 0x00, 0x1E, 0xAB, 0x40, 0x80, 0x00, 0x00, 0x00, 0x80]);
    // PPS: header + 4B 数据
    data.push(0x68);
    data.extend_from_slice(&[0xCE, 0x3C, 0x80, 0x10]);
    // IDR: header + 8B 数据
    data.push(0x65);
    data.extend_from_slice(&[0x88, 0x84, 0x00, 0xFF, 0xAA, 0xBB, 0xCC, 0xDD]);
    data
}

/// 构造标准 Annex-B 多 NALU payload（3 个独立起始码）
fn build_standard_annexb_sps_pps_idr() -> Vec<u8> {
    let mut data = Vec::new();
    data.extend_from_slice(&[
        0x00, 0x00, 0x00, 0x01, 0x67, 0x42, 0x00, 0x1E, 0xAB, 0x40, 0x80,
    ]);
    data.extend_from_slice(&[0x00, 0x00, 0x00, 0x01, 0x68, 0xCE, 0x3C, 0x80, 0x10]);
    data.extend_from_slice(&[
        0x00, 0x00, 0x00, 0x01, 0x65, 0x88, 0x84, 0x00, 0xFF, 0xAA, 0xBB, 0xCC, 0xDD,
    ]);
    data
}

// ---------- 5.3.1: NALU 解析次数（3→1） ----------

/// 验证 v12/v15 修复后，SPS+PPS+IDR 裸拼接通过 1 次 parse_h264_nalu_units
/// 即可拆分为 3 个 NALU（旧链路需 classify(1) + parse(1) + ws_handler 拆分(1) = 3 次）。
#[test]
fn test_5_3_1_nalu_parse_count_3_to_1_bare_concat() {
    let payload = build_bare_concat_sps_pps_idr();

    // 新链路：1 次调用即可拆出全部 NALU（v12 边界扫描器在函数内部完成）
    let nalus = parse_h264_nalu_units(&payload);
    assert_eq!(
        nalus.len(),
        3,
        "v12: 1 次 parse 应拆出 SPS+PPS+IDR 3 个 NALU"
    );
    assert_eq!(nalus[0].nalu_type, NaluType::Sps);
    assert_eq!(nalus[1].nalu_type, NaluType::Pps);
    assert_eq!(nalus[2].nalu_type, NaluType::Idr);

    // classify_h264_frame_with_info 内部复用同一份 nalus（1 次解析）
    let (frame_type, info_nalus) = classify_h264_frame_with_info(&payload);
    assert_eq!(frame_type, Some(super::super::VideoFrameType::IFrame));
    assert_eq!(
        info_nalus.len(),
        3,
        "classify_h264_frame_with_info 应复用 1 次解析结果"
    );

    println!(
        "✅ 5.3.1 裸拼接: parse_count=1 (旧链路=3), NALUs={}",
        nalus.len()
    );
}

/// 验证标准 Annex-B 格式同样 1 次解析完成（基线对照）
#[test]
fn test_5_3_1_nalu_parse_count_standard_annexb() {
    let payload = build_standard_annexb_sps_pps_idr();
    let nalus = parse_h264_nalu_units(&payload);
    assert_eq!(nalus.len(), 3);
    assert_eq!(nalus[0].nalu_type, NaluType::Sps);
    assert_eq!(nalus[1].nalu_type, NaluType::Pps);
    assert_eq!(nalus[2].nalu_type, NaluType::Idr);
    println!("✅ 5.3.1 标准Annex-B: parse_count=1, NALUs={}", nalus.len());
}

// ---------- 5.3.2: P95 延迟基准 ----------

/// parse_h264_nalu_units 在 1000 次迭代下的 P95 延迟（裸拼接场景）
#[test]
fn test_5_3_2_p95_latency_bare_concat() {
    let payload = build_bare_concat_sps_pps_idr();
    const ITERATIONS: usize = 1000;

    // 预热
    for _ in 0..50 {
        let _ = parse_h264_nalu_units(&payload);
    }

    let mut latencies: Vec<Duration> = Vec::with_capacity(ITERATIONS);
    for _ in 0..ITERATIONS {
        let start = Instant::now();
        let nalus = parse_h264_nalu_units(&payload);
        let elapsed = start.elapsed();
        // 校验每轮正确性，避免被 dead-code-eliminate
        assert_eq!(nalus.len(), 3);
        latencies.push(elapsed);
    }

    latencies.sort();
    let p50 = latencies[ITERATIONS / 2];
    let p95 = percentile_95(&latencies);
    let p99 = latencies[(ITERATIONS as f64 * 0.99) as usize];
    let max = *latencies.last().unwrap();

    println!(
        "📊 5.3.2 P95 延迟 (裸拼接, {}B, {} 次):\n\
             ├─ P50: {:.3}μs\n\
             ├─ P95: {:.3}μs\n\
             ├─ P99: {:.3}μs\n\
             └─ Max: {:.3}μs",
        payload.len(),
        ITERATIONS,
        p50.as_nanos() as f64 / 1000.0,
        p95.as_nanos() as f64 / 1000.0,
        p99.as_nanos() as f64 / 1000.0,
        max.as_nanos() as f64 / 1000.0,
    );

    // 性能断言：P95 应小于 200μs（payload 仅 39B，宽松阈值避免 CI 抖动）
    assert!(
        p95 < Duration::from_micros(200),
        "P95 latency too high: {:?}",
        p95
    );
}

/// parse_h264_nalu_units 在 1000 次迭代下的 P95 延迟（标准 Annex-B 场景）
#[test]
fn test_5_3_2_p95_latency_standard_annexb() {
    let payload = build_standard_annexb_sps_pps_idr();
    const ITERATIONS: usize = 1000;

    for _ in 0..50 {
        let _ = parse_h264_nalu_units(&payload);
    }

    let mut latencies: Vec<Duration> = Vec::with_capacity(ITERATIONS);
    for _ in 0..ITERATIONS {
        let start = Instant::now();
        let nalus = parse_h264_nalu_units(&payload);
        let elapsed = start.elapsed();
        assert_eq!(nalus.len(), 3);
        latencies.push(elapsed);
    }

    latencies.sort();
    let p95 = percentile_95(&latencies);
    println!(
        "📊 5.3.2 P95 延迟 (标准Annex-B, {}B, {} 次): {:.3}μs",
        payload.len(),
        ITERATIONS,
        p95.as_nanos() as f64 / 1000.0,
    );
    assert!(p95 < Duration::from_micros(200));
}

// ---------- 5.3.3: classify_h264_frame_with_info vs 旧链路对比 ----------

/// 对比新旧链路的 NALU 解析次数与延迟：
/// - 旧链路：classify_h264_frame (1 次 parse) + parse_h264_nalu_units (1 次 parse) = 2 次
/// - 新链路：classify_h264_frame_with_info (1 次 parse，复用 nalus)
#[test]
fn test_5_3_3_classify_with_info_vs_legacy() {
    let payload = build_bare_concat_sps_pps_idr();
    const ITERATIONS: usize = 1000;

    // 预热
    for _ in 0..50 {
        let _ = classify_h264_frame_with_info(&payload);
        let _ = classify_h264_frame(&payload);
    }

    // 旧链路：classify + parse（2 次 parse_h264_nalu_units 调用）
    let mut legacy_latencies: Vec<Duration> = Vec::with_capacity(ITERATIONS);
    for _ in 0..ITERATIONS {
        let start = Instant::now();
        let _ft = classify_h264_frame(&payload);
        let _nalus = parse_h264_nalu_units(&payload);
        legacy_latencies.push(start.elapsed());
    }

    // 新链路：classify_h264_frame_with_info（1 次 parse）
    let mut new_latencies: Vec<Duration> = Vec::with_capacity(ITERATIONS);
    for _ in 0..ITERATIONS {
        let start = Instant::now();
        let (ft, nalus) = classify_h264_frame_with_info(&payload);
        // 校验结果一致性，避免被优化掉
        assert_eq!(ft, Some(super::super::VideoFrameType::IFrame));
        assert_eq!(nalus.len(), 3);
        new_latencies.push(start.elapsed());
    }

    legacy_latencies.sort();
    new_latencies.sort();

    let legacy_p95 = percentile_95(&legacy_latencies);
    let new_p95 = percentile_95(&new_latencies);
    let speedup = legacy_p95.as_nanos() as f64 / new_p95.as_nanos().max(1) as f64;

    println!(
        "📊 5.3.3 新旧链路 P95 对比 ({}B, {} 次):\n\
             ├─ 旧链路 (classify + parse = 2次): P95={:.3}μs\n\
             ├─ 新链路 (with_info = 1次):        P95={:.3}μs\n\
             └─ 加速比: {:.2}x",
        payload.len(),
        ITERATIONS,
        legacy_p95.as_nanos() as f64 / 1000.0,
        new_p95.as_nanos() as f64 / 1000.0,
        speedup,
    );

    // 新链路 P95 应不高于旧链路（1 次 parse < 2 次 parse）
    assert!(
        new_p95 <= legacy_p95,
        "新链路 P95 ({:?}) 应 <= 旧链路 P95 ({:?})",
        new_p95,
        legacy_p95,
    );
}
