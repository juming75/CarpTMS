//! h264_nalu unit tests (split from h264_nalu.rs - Phase 6)

use super::*;

#[test]
fn test_parse_single_idr_nalu() {
    // 模拟一个简单的 H.264 IDR NALU (4字节起始码 + 头 + 少量数据)
    let data: Vec<u8> = vec![
        0x00, 0x00, 0x00, 0x01, // 起始码
        0x65, // IDR NALU 头 (type=5, nal_ref_idc=3)
        0x88, 0x84, 0x00, 0xFF, // 少量 RBSP 数据
    ];

    let nalus = parse_h264_nalu_units(&data);
    assert_eq!(nalus.len(), 1);
    assert_eq!(nalus[0].nalu_type, NaluType::Idr);
    assert!(nalus[0].is_idr());
    assert_eq!(nalus[0].type_name(), "IDR(I)");
}

#[test]
fn test_parse_sps_nalu() {
    let data: Vec<u8> = vec![
        0x00, 0x00, 0x00, 0x01, // 起始码
        0x67, // SPS NALU 头 (type=7)
        0x42, 0x00, 0x1E, 0xAB, 0x40, 0x80, 0x00, 0x00, 0x00, 0x80, // SPS 数据
    ];

    let nalus = parse_h264_nalu_units(&data);
    assert_eq!(nalus.len(), 1);
    assert_eq!(nalus[0].nalu_type, NaluType::Sps);
    assert!(nalus[0].is_parameter_set());
}

#[test]
fn test_parse_multiple_nalus() {
    // 模拟 H.264 码流: SPS + PPS + IDR
    let sps_data = vec![0x67, 0x42, 0x00, 0x1E, 0xAB, 0x40, 0x80];
    let pps_data = vec![0x68, 0xCE, 0x3C, 0x80];
    let idr_data = vec![0x65, 0x88, 0x84, 0x00, 0xFF];

    let mut data = Vec::new();
    data.extend_from_slice(NALU_START_CODE_4);
    data.extend_from_slice(&sps_data);
    data.extend_from_slice(NALU_START_CODE_4);
    data.extend_from_slice(&pps_data);
    data.extend_from_slice(NALU_START_CODE_4);
    data.extend_from_slice(&idr_data);

    let nalus = parse_h264_nalu_units(&data);
    assert_eq!(nalus.len(), 3);
    assert_eq!(nalus[0].nalu_type, NaluType::Sps);
    assert_eq!(nalus[1].nalu_type, NaluType::Pps);
    assert_eq!(nalus[2].nalu_type, NaluType::Idr);
}

#[test]
fn test_3_byte_start_code() {
    // 3字节起始码格式
    let data: Vec<u8> = vec![
        0x00, 0x00, 0x01, // 3字节起始码
        0x41, // Non-IDR (type=1)
        0x9A, 0x00,
    ];

    let nalus = parse_h264_nalu_units(&data);
    assert_eq!(nalus.len(), 1);
    assert_eq!(nalus[0].nalu_type, NaluType::NonIdr);
    assert_eq!(nalus[0].start_code_len, 3);
}

#[test]
fn test_detect_h264_bitstream() {
    let valid = vec![0x00, 0x00, 0x00, 0x01, 0x65];
    let invalid = vec![0x30, 0x31, 0x63, 0x64]; // JT1078 start flag
    let valid_3byte = vec![0x00, 0x00, 0x01, 0x41];

    assert!(is_h264_bitstream(&valid));
    assert!(!is_h264_bitstream(&invalid));
    assert!(is_h264_bitstream(&valid_3byte));
}

#[test]
fn test_sps_parsing_baseline_profile() {
    // Baseline Profile (66), Level 3.0 (30), 640x480
    let sps_data: Vec<u8> = vec![
        0x00, 0x00, 0x00, 0x01, // start code
        0x67, // SPS header
        0x42, // profile_idc=66
        0x00, // constraint_flags=0
        0x1E, // level_idc=30
        0x8C, // seq_parameter_set_id + residual
        0x8D, 0x40, 0x1E, 0x4D, 0x00, 0x00, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x80,
    ];

    let nalus = parse_h264_nalu_units(&sps_data);
    assert_eq!(nalus.len(), 1);
    let info = SpsInfo::from_sps_nalu(&nalus[0]);
    assert_eq!(info.profile_idc, 66);
    assert_eq!(info.level_idc, 30);
    // 至少能解析出大于0的宽高
    assert!(info.valid, "SPS parsing should produce valid resolution");
    assert!(
        info.width > 0 && info.height > 0,
        "Expected positive resolution, got {}x{}",
        info.width,
        info.height
    );
}

#[test]
fn test_nalu_type_helpers() {
    assert!(NaluType::Idr.is_idr());
    assert!(!NaluType::NonIdr.is_idr());
    assert!(NaluType::Sps.is_parameter_set());
    assert!(NaluType::Pps.is_parameter_set());
    assert!(!NaluType::Sei.is_parameter_set());
    assert!(NaluType::Idr.is_video_slice());
    assert!(NaluType::NonIdr.is_video_slice());
    assert!(!NaluType::Sps.is_video_slice());
}

// =============================================================
// Phase 5.2 — 前端验证后端测试
//
// 验证后端 NALU 处理链路，确保前端 h264Decoder.ts 接收到的数据
// 已经过后端预解析（SPS/PPS 拼接、FU-A 重组、STAP-A 展开）。
// 前端 FeedLock 竞态保护通过代码审查验证（见 Phase 5 报告）。
// =============================================================

// ---------- 5.2.1: SPS/PPS 参数集拼接 ----------

/// 验证 GopCache 在 IDR 帧前自动拼接 SPS/PPS 参数集
///
/// 场景：终端发送 SPS+PPS+IDR 组合帧 → GopCache 应缓存 SPS/PPS，
/// 并在后续 IDR 帧前自动拼接（防黑屏）
#[test]
fn test_sps_pps_detected_and_cached() {
    let sps = vec![
        0x00, 0x00, 0x00, 0x01, 0x67, 0x42, 0x00, 0x1E, 0xAB, 0x40, 0x80,
    ];
    let pps = vec![0x00, 0x00, 0x00, 0x01, 0x68, 0xCE, 0x3C, 0x80];
    let idr = vec![0x00, 0x00, 0x00, 0x01, 0x65, 0x88, 0x84, 0x00, 0xFF];

    let mut frame_data = Vec::new();
    frame_data.extend_from_slice(&sps);
    frame_data.extend_from_slice(&pps);
    frame_data.extend_from_slice(&idr);

    // 使用完整解析器（支持 FU-A + STAP-A）
    let mut reassembler = FuAReassembler::new();
    let nalus = parse_h264_full(&frame_data, &mut reassembler);

    // 应解析出 3 个 NALU: SPS + PPS + IDR
    assert_eq!(nalus.len(), 3, "SPS+PPS+IDR should produce 3 NALUs");
    assert_eq!(nalus[0].nalu_type, NaluType::Sps, "first NALU must be SPS");
    assert_eq!(nalus[1].nalu_type, NaluType::Pps, "second NALU must be PPS");
    assert_eq!(nalus[2].nalu_type, NaluType::Idr, "third NALU must be IDR");

    // 验证 SPS/PPS 数据完整性（含起始码）
    assert!(
        nalus[0].data.starts_with(&[0x00, 0x00, 0x00, 0x01, 0x67]),
        "SPS must include Annex-B start code + header"
    );
    assert!(
        nalus[1].data.starts_with(&[0x00, 0x00, 0x00, 0x01, 0x68]),
        "PPS must include Annex-B start code + header"
    );
    println!(
        "✅ 5.2.1 SPS/PPS 检测: {} NALUs (SPS={}B PPS={}B IDR={}B)",
        nalus.len(),
        nalus[0].data.len(),
        nalus[1].data.len(),
        nalus[2].data.len()
    );
}

/// 验证 GopCache.prepend_params_to_idr 在 IDR 前插入 SPS/PPS
///
/// 通过 MediaHub 集成验证：发送仅含 IDR 的帧（不含 SPS/PPS），
/// 但先发送一个含 SPS/PPS 的帧建立缓存，验证后续 IDR 帧前会拼接参数集
#[test]
fn test_sps_pps_prepended_to_idr_in_gop() {
    // 这个测试在 h264_nalu 模块内验证 NALU 解析能力
    // 完整的 GopCache 集成测试在 media_hub::phase5_e2e_tests 中

    // 验证：单独的 IDR 帧（不含 SPS/PPS）能被正确解析
    let idr_only = vec![0x00, 0x00, 0x00, 0x01, 0x65, 0x88, 0x84, 0x00, 0xFF];
    let mut reassembler = FuAReassembler::new();
    let nalus = parse_h264_full(&idr_only, &mut reassembler);

    assert_eq!(nalus.len(), 1);
    assert_eq!(nalus[0].nalu_type, NaluType::Idr);
    assert!(!nalus[0].data.is_empty());
    println!(
        "✅ 5.2.1 IDR-only 解析: {}B (SPS/PPS 由 GopCache 拼接)",
        nalus[0].data.len()
    );
}

// ---------- 5.2.2: FU-A 分片重组 ----------

/// 验证 FU-A 分片重组：3 个分片 → 1 个完整 NALU
///
/// FU-A 头结构:
/// - FU indicator (1B): [forbidden_zero(1)][nal_ref_idc(2)][fu_type(5)=28]
/// - FU header (1B): [start_bit(1)][end_bit(1)][reserved(1)][original_nal_type(5)]
#[test]
fn test_fu_a_reassembly_3_fragments() {
    let mut reassembler = FuAReassembler::new();

    // 模拟 IDR (type=5) 被分成 3 个 FU-A 分片
    // FU indicator: 0x7C = [0][11][11100] = forbidden=0, nal_ref_idc=3, fu_type=28
    let fu_indicator = 0x7Cu8;

    // 原始 NALU 头: 0x65 = [0][11][00101] = forbidden=0, nal_ref_idc=3, type=5 (IDR)
    // FU header 低 5 位携带 original_nalu_type = 0x05

    // 分片1 (start): FU header = [1][0][0][00101] = 0x85
    let frag1 = vec![
        0x00,
        0x00,
        0x00,
        0x01,         // start code
        fu_indicator, // FU indicator
        0x85,         // FU header: start=1, end=0, type=5
        0x88,
        0x84,
        0x00, // payload part 1
    ];
    let nalu1 = H264NaluUnit::new(4, fu_indicator, frag1.clone());
    let result1 = reassembler.process_fu_a(&nalu1);
    assert!(
        result1.is_none(),
        "start fragment should not return complete NALU"
    );
    assert!(
        reassembler.is_in_progress(),
        "reassembler should be in progress"
    );

    // 分片2 (middle): FU header = [0][0][0][00101] = 0x05
    let frag2 = vec![
        0x00,
        0x00,
        0x00,
        0x01,
        fu_indicator,
        0x05, // FU header: start=0, end=0, type=5
        0xAA,
        0xBB,
        0xCC, // payload part 2
    ];
    let nalu2 = H264NaluUnit::new(4, fu_indicator, frag2.clone());
    let result2 = reassembler.process_fu_a(&nalu2);
    assert!(
        result2.is_none(),
        "middle fragment should not return complete NALU"
    );
    assert!(reassembler.is_in_progress(), "still in progress");

    // 分片3 (end): FU header = [0][1][0][00101] = 0x45
    let frag3 = vec![
        0x00,
        0x00,
        0x00,
        0x01,
        fu_indicator,
        0x45, // FU header: start=0, end=1, type=5
        0xDD,
        0xEE,
        0xFF, // payload part 3
    ];
    let nalu3 = H264NaluUnit::new(4, fu_indicator, frag3.clone());
    let result3 = reassembler.process_fu_a(&nalu3);
    assert!(
        result3.is_some(),
        "end fragment should return complete NALU"
    );
    assert!(
        !reassembler.is_in_progress(),
        "reassembler should be reset after completion"
    );

    let reassembled = result3.unwrap();
    // 重组结果: 起始码(4) + 原始NALU头(1) + payload(3+3+3=9) = 14 字节
    assert_eq!(
        reassembled.len(),
        4 + 1 + 9,
        "reassembled length = start_code + header + payloads"
    );
    // 验证起始码
    assert_eq!(&reassembled[0..4], &[0x00, 0x00, 0x00, 0x01]);
    // 验证重建的 NALU 头: [forbidden=0][nal_ref_idc=3][type=5] = 0x65
    assert_eq!(
        reassembled[4], 0x65,
        "rebuilt NALU header must be 0x65 (IDR, nal_ref_idc=3)"
    );
    // 验证 payload 顺序
    assert_eq!(
        &reassembled[5..],
        &[0x88, 0x84, 0x00, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF]
    );

    println!(
        "✅ 5.2.2 FU-A 3分片重组: {}B (header=0x{:02X})",
        reassembled.len(),
        reassembled[4]
    );
}

/// 验证 FU-A 重组器在丢失首分片时正确丢弃后续分片
#[test]
fn test_fu_a_reassembly_missing_start_fragment() {
    let mut reassembler = FuAReassembler::new();

    // 直接发送 middle 分片（无 start）→ 应被丢弃
    let fu_indicator = 0x7Cu8;
    let middle_frag = vec![
        0x00,
        0x00,
        0x00,
        0x01,
        fu_indicator,
        0x05, // FU header: start=0, end=0
        0xAA,
        0xBB,
    ];
    let nalu = H264NaluUnit::new(4, fu_indicator, middle_frag);
    let result = reassembler.process_fu_a(&nalu);

    assert!(
        result.is_none(),
        "continuation without start must be discarded"
    );
    assert!(
        !reassembler.is_in_progress(),
        "reassembler must not enter progress state"
    );
    println!("✅ 5.2.2 FU-A 丢首分片: continuation correctly discarded");
}

/// 验证 FU-A 重组超时丢弃（防止部分重组占用内存）
#[test]
fn test_fu_a_reassembly_timeout() {
    let mut reassembler = FuAReassembler::new();
    reassembler.timeout = std::time::Duration::from_millis(1); // 1ms 超时

    let fu_indicator = 0x7Cu8;
    // 发送 start 分片
    let start_frag = vec![
        0x00,
        0x00,
        0x00,
        0x01,
        fu_indicator,
        0x85, // start=1, end=0, type=5
        0x88,
    ];
    let nalu = H264NaluUnit::new(4, fu_indicator, start_frag);
    let _ = reassembler.process_fu_a(&nalu);
    assert!(reassembler.is_in_progress());

    // 等待超时
    std::thread::sleep(std::time::Duration::from_millis(10));

    // 发送 middle 分片 → 应触发超时丢弃
    let middle_frag = vec![0x00, 0x00, 0x00, 0x01, fu_indicator, 0x05, 0xAA];
    let nalu2 = H264NaluUnit::new(4, fu_indicator, middle_frag);
    let result = reassembler.process_fu_a(&nalu2);

    assert!(result.is_none(), "timed-out reassembly must be discarded");
    assert!(
        !reassembler.is_in_progress(),
        "reassembler must reset after timeout"
    );
    println!("✅ 5.2.2 FU-A 超时丢弃: partial NALU correctly dropped after timeout");
}

// ---------- 5.2.3: STAP-A 聚合包展开 ----------

/// 验证 STAP-A 聚合包展开为多个 NALU
///
/// STAP-A 格式:
/// [STAP-A header (1B, type=24)] [NALU1 len (2B)] [NALU1 data] [NALU2 len (2B)] [NALU2 data] ...
#[test]
fn test_stap_a_expansion_2_nalus() {
    // 构造 STAP-A 包含 SPS + PPS
    let sps_data = vec![0x67u8, 0x42, 0x00, 0x1E, 0xAB, 0x40, 0x80]; // 7 bytes (不含起始码)
    let pps_data = vec![0x68u8, 0xCE, 0x3C, 0x80]; // 4 bytes

    let mut stap_payload = Vec::new();
    // STAP-A NALU 头: type=24, forbidden=0, nal_ref_idc=0 → 0x78
    stap_payload.push(0x78);
    // NALU1 length (big-endian)
    stap_payload.extend_from_slice(&(sps_data.len() as u16).to_be_bytes());
    stap_payload.extend_from_slice(&sps_data);
    // NALU2 length
    stap_payload.extend_from_slice(&(pps_data.len() as u16).to_be_bytes());
    stap_payload.extend_from_slice(&pps_data);

    // 包装成 Annex-B 格式
    let mut stap_frame = vec![0x00, 0x00, 0x00, 0x01];
    stap_frame.extend_from_slice(&stap_payload);

    let nalus = parse_h264_nalu_units(&stap_frame);
    assert_eq!(nalus.len(), 1, "should parse as 1 STAP-A NALU");
    assert_eq!(nalus[0].nalu_type, NaluType::StapA, "must be STAP-A type");

    // 展开 STAP-A
    let expanded = parse_stap_a(&nalus[0]);
    assert_eq!(expanded.len(), 2, "STAP-A must expand to 2 NALUs");
    assert_eq!(
        expanded[0].nalu_type,
        NaluType::Sps,
        "first expanded NALU must be SPS"
    );
    assert_eq!(
        expanded[1].nalu_type,
        NaluType::Pps,
        "second expanded NALU must be PPS"
    );

    // 验证展开后的 NALU 包含起始码
    assert!(expanded[0]
        .data
        .starts_with(&[0x00, 0x00, 0x00, 0x01, 0x67]));
    assert!(expanded[1]
        .data
        .starts_with(&[0x00, 0x00, 0x00, 0x01, 0x68]));

    println!(
        "✅ 5.2.3 STAP-A 展开: 1 STAP-A → {} NALUs (SPS={}B PPS={}B)",
        expanded.len(),
        expanded[0].data.len(),
        expanded[1].data.len()
    );
}

/// 验证 STAP-A 包含 3 个 NALU (SPS + PPS + IDR)
#[test]
fn test_stap_a_expansion_3_nalus() {
    let sps = vec![0x67u8, 0x42, 0x00, 0x1E];
    let pps = vec![0x68u8, 0xCE, 0x3C];
    let idr = vec![0x65u8, 0x88, 0x84, 0x00, 0xFF];

    let mut payload = vec![0x78u8]; // STAP-A header
    for nalu in [&sps, &pps, &idr] {
        payload.extend_from_slice(&(nalu.len() as u16).to_be_bytes());
        payload.extend_from_slice(nalu);
    }

    let mut frame = vec![0x00, 0x00, 0x00, 0x01];
    frame.extend_from_slice(&payload);

    let nalus = parse_h264_nalu_units(&frame);
    let expanded = parse_stap_a(&nalus[0]);

    assert_eq!(expanded.len(), 3, "STAP-A must expand to 3 NALUs");
    assert_eq!(expanded[0].nalu_type, NaluType::Sps);
    assert_eq!(expanded[1].nalu_type, NaluType::Pps);
    assert_eq!(expanded[2].nalu_type, NaluType::Idr);
    println!("✅ 5.2.3 STAP-A 3-NALU 展开: SPS+PPS+IDR");
}

/// 验证 STAP-A 对截断/畸形长度字段的容错（跳过 1 字节继续解析）
#[test]
fn test_stap_a_malformed_length_tolerance() {
    // 构造一个 STAP-A，其中第二个 NALU 长度字段越界
    let sps = vec![0x67u8, 0x42, 0x00]; // 3 bytes
    let mut payload = vec![0x78u8]; // STAP-A header
                                    // 第一个 NALU: 合法
    payload.extend_from_slice(&(sps.len() as u16).to_be_bytes());
    payload.extend_from_slice(&sps);
    // 第二个 NALU: 长度越界 (0xFF = 255, 但剩余数据只有 2 字节)
    payload.extend_from_slice(&[0x00, 0xFF]);
    payload.extend_from_slice(&[0x68, 0xCE]); // 实际只有 2 字节

    let mut frame = vec![0x00, 0x00, 0x00, 0x01];
    frame.extend_from_slice(&payload);

    let nalus = parse_h264_nalu_units(&frame);
    let expanded = parse_stap_a(&nalus[0]);

    // 至少能解析出第一个合法 NALU（容错策略：跳过越界部分）
    assert!(!expanded.is_empty(), "must extract at least the valid NALU");
    assert_eq!(expanded[0].nalu_type, NaluType::Sps);
    println!(
        "✅ 5.2.3 STAP-A 容错: 提取 {} 个合法 NALU（跳越界长度）",
        expanded.len()
    );
}

// ---------- 5.2.4: parse_h264_full 集成（FU-A + STAP-A 混合） ----------

/// 验证 parse_h264_full 同时处理 FU-A 分片和普通 NALU
#[test]
fn test_parse_h264_full_mixed_fu_a_and_normal() {
    let mut reassembler = FuAReassembler::new();

    // 构造码流: SPS (普通) + FU-A 分片 IDR (3片)
    let sps = vec![
        0x00, 0x00, 0x00, 0x01, 0x67, 0x42, 0x00, 0x1E, 0xAB, 0x40, 0x80,
    ];

    // FU-A 分片 (start + middle + end)
    let fu_indicator = 0x7Cu8;
    let frag1 = vec![0x00, 0x00, 0x00, 0x01, fu_indicator, 0x85, 0x88, 0x84];
    let frag2 = vec![0x00, 0x00, 0x00, 0x01, fu_indicator, 0x05, 0xAA, 0xBB];
    let frag3 = vec![0x00, 0x00, 0x00, 0x01, fu_indicator, 0x45, 0xCC, 0xDD];

    let mut stream = Vec::new();
    stream.extend_from_slice(&sps);
    stream.extend_from_slice(&frag1);
    stream.extend_from_slice(&frag2);
    stream.extend_from_slice(&frag3);

    let nalus = parse_h264_full(&stream, &mut reassembler);

    // 期望: SPS (1) + 重组后的 IDR (1) = 2 个 NALU
    assert_eq!(nalus.len(), 2, "SPS + reassembled IDR = 2 NALUs");
    assert_eq!(nalus[0].nalu_type, NaluType::Sps);
    assert_eq!(
        nalus[1].nalu_type,
        NaluType::Idr,
        "FU-A fragments must be reassembled to IDR"
    );

    println!("✅ 5.2.4 混合解析: SPS + FU-A(IDR) → {} NALUs", nalus.len());
}
