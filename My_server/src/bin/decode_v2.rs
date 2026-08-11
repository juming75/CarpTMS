//! 验证修复后的解析器是否能正确处理真实报文
fn main() {
    let raw: Vec<u8> = vec![
        0x7e, 0x02, 0x00, 0x40, 0x5e, 0x01, 0x00, 0x00, 0x00, 0x00, 0x08, 0x79, 0x08, 0x18, 0x26,
        0x38, 0x06, 0x36, 0x40, 0x00, 0x00, 0x00, 0x00, 0x0c, 0x00, 0x01, 0x01, 0xd8, 0x59, 0xff,
        0x07, 0x3c, 0x37, 0xf9, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x26, 0x06, 0x27, 0x14, 0x51,
        0x29, 0x01, 0x04, 0x00, 0x00, 0x00, 0x00, 0x04, 0x02, 0x00, 0x00, 0x03, 0x02, 0x00, 0x00,
        0x14, 0x04, 0x00, 0x00, 0x00, 0x05, 0x15, 0x04, 0x00, 0x00, 0x00, 0xfe, 0x16, 0x04, 0x00,
        0x00, 0x00, 0x00, 0x17, 0x02, 0x00, 0x02, 0x18, 0x03, 0x00, 0x00, 0x00, 0x19, 0x04, 0x00,
        0x00, 0x00, 0x00, 0x25, 0x04, 0x00, 0x00, 0x00, 0x00, 0x2a, 0x02, 0x00, 0x00, 0x30, 0x01,
        0x00, 0x31, 0x01, 0x00, 0x52, 0x01, 0x00, 0x5e, 0x7e,
    ];

    let msg_attr = u16::from_be_bytes([raw[3], raw[4]]);
    let body_len = (msg_attr & 0x03FF) as usize;
    let ver_bit = (msg_attr >> 14) & 1;

    println!(
        "msg_attr=0x{:04X}, body_len={}, ver_bit={}",
        msg_attr, body_len, ver_bit
    );
    println!("frame_len={}\n", raw.len());

    // 模拟 version.rs 的逻辑：header_len=18 (新代码)
    for header_len in [12, 14, 17, 18, 19, 20] {
        let expected = header_len + body_len + 2;
        let body_start = header_len;

        if body_start >= raw.len() {
            continue;
        }

        let body = &raw[body_start..std::cmp::min(body_start + 28, raw.len())];
        if body.len() < 28 {
            continue;
        }

        let alarm = u32::from_be_bytes([body[0], body[1], body[2], body[3]]);
        let lat_raw = i32::from_be_bytes([body[8], body[9], body[10], body[11]]);
        let lng_raw = i32::from_be_bytes([body[12], body[13], body[14], body[15]]);
        let lat = lat_raw as f64 / 1_000_000.0;
        let lng = lng_raw as f64 / 1_000_000.0;
        let speed = u16::from_be_bytes([body[18], body[19]]) as f64 / 10.0;
        let time_str: String = body[22..28].iter().map(|b| format!("{:02X}", b)).collect();

        let valid = lat >= 10.0 && lat <= 55.0 && lng >= 70.0 && lng <= 140.0;
        let match_len = expected == raw.len();
        let marker = if valid && match_len {
            " ✅ MATCH!"
        } else if valid {
            " ✓ COORD"
        } else {
            ""
        };

        println!("header_len={} expected_len={} actual={} alarm=0x{:08X} lat={:.6} lng={:.6} spd={:.1} time={}{}", 
            header_len, expected, raw.len(), alarm, lat, lng, speed, time_str, marker);
    }
}
