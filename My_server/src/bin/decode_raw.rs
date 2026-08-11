//! JT808 原始报文解析工具 - 本地解码服务器日志中的 hex dump
//! 用法: cargo run --bin decode_raw

fn main() {
    // 报文1: 114 bytes, 0x0200 单条位置上报
    let raw1: Vec<u8> = vec![
        0x7e, 0x02, 0x00, 0x40, 0x5e, 0x01, 0x00, 0x00, 0x00, 0x00, 0x08, 0x79, 0x08, 0x18, 0x26,
        0x38, 0x06, 0x36, 0x40, 0x00, 0x00, 0x00, 0x00, 0x0c, 0x00, 0x01, 0x01, 0xd8, 0x59, 0xff,
        0x07, 0x3c, 0x37, 0xf9, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x26, 0x06, 0x27, 0x14, 0x51,
        0x29, 0x01, 0x04, 0x00, 0x00, 0x00, 0x00, 0x04, 0x02, 0x00, 0x00, 0x03, 0x02, 0x00, 0x00,
        0x14, 0x04, 0x00, 0x00, 0x00, 0x05, 0x15, 0x04, 0x00, 0x00, 0x00, 0xfe, 0x16, 0x04, 0x00,
        0x00, 0x00, 0x00, 0x17, 0x02, 0x00, 0x02, 0x18, 0x03, 0x00, 0x00, 0x00, 0x19, 0x04, 0x00,
        0x00, 0x00, 0x00, 0x25, 0x04, 0x00, 0x00, 0x00, 0x00, 0x2a, 0x02, 0x00, 0x00, 0x30, 0x01,
        0x00, 0x31, 0x01, 0x00, 0x52, 0x01, 0x00, 0x5e, 0x7e,
    ];

    println!("=== JT808 原始报文分析 ===");
    println!("总长度: {} bytes", raw1.len());

    // 帧头解析
    let msg_id = u16::from_be_bytes([raw1[1], raw1[2]]);
    let msg_attr = u16::from_be_bytes([raw1[3], raw1[4]]);
    let body_len = (msg_attr & 0x03FF) as usize;
    let ver_bit = (msg_attr >> 14) & 1;

    println!(
        "msg_id=0x{:04X}, attr=0x{:04X}, body_len={}, ver_bit={}",
        msg_id, msg_attr, body_len, ver_bit
    );

    // 手机号 BCD 解析 (位置5-14, 10字节)
    let phone_bcd: String = raw1[5..15].iter().map(|b| format!("{:02X}", b)).collect();
    println!("phone BCD={}", phone_bcd);
    println!("phone stripped={}", phone_bcd.trim_start_matches('0'));

    // 流水号
    let flow_no = u16::from_be_bytes([raw1[15], raw1[16]]);
    println!("flow_no={}", flow_no);

    // ============ 消息体解析 (从位置17开始, 共body_len=94字节) ============
    let body = &raw1[17..17 + body_len];
    println!("\n--- 消息体 ({} bytes) ---", body.len());
    println!("hex: {:02x?}", &body[..std::cmp::min(36, body.len())]);

    // 按 0x0200 标准格式解析:
    // alarm(4) + status(4) + lat(4) + lng(4) + altitude(2) + speed(2) + direction(2) + time(6) = 28
    let alarm = u32::from_be_bytes([body[0], body[1], body[2], body[3]]);
    let status = u32::from_be_bytes([body[4], body[5], body[6], body[7]]);

    // 经纬度 - 有两种可能: DWORD (1/1000000度) 或 DWORD 大端序
    let lat_raw = i32::from_be_bytes([body[8], body[9], body[10], body[11]]);
    let lng_raw = i32::from_be_bytes([body[12], body[13], body[14], body[15]]);
    let lat = lat_raw as f64 / 1_000_000.0;
    let lng = lng_raw as f64 / 1_000_000.0;

    println!("\n--- 0x0200 标准位置 (offset 0) ---");
    println!("alarm=0x{:08X}, status=0x{:08X}", alarm, status);
    println!("lat_raw=0x{:08X} ({}) -> lat={:.6}", lat_raw, lat_raw, lat);
    println!("lng_raw=0x{:08X} ({}) -> lng={:.6}", lng_raw, lng_raw, lng);

    let alt = u16::from_be_bytes([body[16], body[17]]);
    let speed = u16::from_be_bytes([body[18], body[19]]);
    let dir = u16::from_be_bytes([body[20], body[21]]);
    let time_str: String = body[22..28].iter().map(|b| format!("{:02X}", b)).collect();

    println!(
        "alt={}m, speed={:.1}km/h, dir={}deg",
        alt,
        speed as f64 / 10.0,
        dir
    );
    println!("time_bytes={:02x?}", &body[22..28]);
    println!("time BCD={}", time_str);

    // === 多偏移量经纬度检测 ===
    // 某些厂商私有格式（如W909）在0x0200消息体前多加了字段，导致标准偏移解析出错。
    // 尝试不同的 body 起始偏移，找出产生合理中国境内坐标的偏移量。
    println!("\n--- 多偏移量经纬度检测 (诊断厂商私有格式) ---");
    let offsets = [0usize, 2, 4, 6, 8];
    let mut best_offset: Option<usize> = None;
    for &off in &offsets {
        if off + 28 > body.len() {
            continue;
        }
        let lat_o =
            i32::from_be_bytes([body[off + 8], body[off + 9], body[off + 10], body[off + 11]])
                as f64
                / 1_000_000.0;
        let lng_o = i32::from_be_bytes([
            body[off + 12],
            body[off + 13],
            body[off + 14],
            body[off + 15],
        ]) as f64
            / 1_000_000.0;
        let in_china = (18.0..=54.0).contains(&lat_o) && (73.0..=136.0).contains(&lng_o);
        let marker = if in_china { "✅" } else { "  " };
        println!(
            "  {} offset={}: lat={:.6}, lng={:.6} {}",
            marker,
            off,
            lat_o,
            lng_o,
            if in_china { "(中国境内)" } else { "" }
        );
        if in_china && best_offset.is_none() {
            best_offset = Some(off);
        }
    }

    match best_offset {
        Some(0) => {
            println!("\n  ✅ 诊断结论: 标准偏移(offset=0)坐标合理，无厂商私有格式偏差");
        },
        Some(off) => {
            println!("\n  ⚠️ 诊断结论: body 起始偏移 {} 字节时坐标合理", off);
            println!(
                "     该终端可能使用厂商私有格式，在0x0200消息体前多加了 {} 字节",
                off
            );
            println!(
                "     主解析器 parse_versioned_header 已通过帧总长度反推 header_len 处理此情况"
            );
        },
        None => {
            println!("\n  ❌ 诊断结论: 所有偏移量均未产生合理坐标");
            println!("     可能原因: 终端GPS未定位 / 字节序问题 / 帧头长度判断错误");
        },
    }

    // 附加数据解析（从 offset 28 开始）
    if body.len() >= 30 {
        println!("\n--- 附加数据 (从 offset 28 开始) ---");
        let mut off = 28;
        while off + 2 <= body.len() {
            let id = body[off];
            let len = body[off + 1] as usize;
            let val = if off + 2 + len <= body.len() {
                &body[off + 2..off + 2 + len]
            } else {
                break;
            };
            let val_hex: String = val.iter().map(|b| format!("{:02X}", b)).collect();

            let name = match id {
                0x01 => "里程",
                0x02 => "油量",
                0x03 => "速度",
                0x04 => "报警",
                0x14 => "载重",
                0x15 => "称重传感器",
                0x16 => "货物重量",
                0x17 => "采集时间",
                0x18 => "载重状态",
                0x19 => "载重车辆总重",
                0x25 => "载重轴数",
                0x2a => "IO状态",
                0x30 => "胎压",
                0x31 => "温度",
                _ => "未知",
            };
            println!("  ID=0x{:02X} ({}) len={} val={}", id, name, len, val_hex);
            off += 2 + len;
        }
    }

    // === 结论 ===
    println!("\n=== 结论 ===");
    if lat_raw == 0 && lng_raw == 0 {
        println!("❌ 经纬度全为 0 — 终端上报了**无效定位**");
        println!("   原因: GPS 未定位 (alarm_flag 可能指示天线开路/未搜星)");
    } else if (10.0..=55.0).contains(&lat) && (70.0..=140.0).contains(&lng) {
        println!("✅ 坐标在合理范围内 (中国境内)");
        println!("   lat={:.6}, lng={:.6}", lat, lng);
    } else {
        println!("⚠️ 坐标异常: lat={:.6}, lng={:.6}", lat, lng);
        println!("   可能是解析偏移量错误或终端格式非标准");
    }

    // 报警标志分析
    println!("\n报警标志 alarm_flag=0x{:08X}:", alarm);
    let alarm_names = [
        (0, "紧急报警"),
        (1, "超速报警"),
        (2, "疲劳驾驶"),
        (3, "预警"),
        (4, "GNSS模块故障"),
        (5, "GNSS天线开路"),
        (6, "GNSS天线短路"),
        (7, "主电源欠压"),
        (8, "主电源掉电"),
        (9, "LCD故障"),
        (10, "TTS故障"),
        (11, "摄像头故障"),
        (18, "GNSS未定位"),
    ];
    for (bit, name) in alarm_names {
        if alarm & (1u32 << bit) != 0 {
            println!("  bit{} {} = 1 ❌", bit, name);
        }
    }
    if alarm == 0 {
        println!("  (无报警)");
    }
}
