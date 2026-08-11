//! JT1078 原始帧 hex dump 离线分析工具
//! 用法: cargo run --bin jt1078_hexdump
//!
//! 用于验证 JT1078 帧头 offset 8..14 (6字节BCD) 到底存的是 SIM卡号 还是 终端手机号
//! 通过抓取实际设备报文，与 JT808 注册信息交叉对比

use std::env;

fn main() {
    // ============================================================
    // 粘贴服务器日志中 JT1078 帧的 hex dump 到这里
    // 日志格式: [UDP-JT1078] data=3031636400012C00879018263640...
    // ============================================================

    // 示例: JT1078 视频I帧, channel=1, 负载5字节
    let frames: Vec<Vec<u8>> = vec![
        // 帧1: 填入实际抓到的 hex bytes
        // hex!("30316364 00010005 00879018 26364000 00005000 00"),  // 示例
    ];

    println!("╔══════════════════════════════════════════════════════════════════════╗");
    println!("║     JT1078 原始帧 hex dump 离线分析工具                              ║");
    println!("║     验证: offset 8..14 (6字节BCD) = SIM卡号 or 终端手机号?          ║");
    println!("╚══════════════════════════════════════════════════════════════════════╝");
    println!();

    if frames.is_empty() {
        println!(">>> 无硬编码帧数据，尝试从命令行参数解析...\n");

        let args: Vec<String> = env::args().collect();
        if args.len() > 1 {
            // 支持命令行传入 hex 字符串 (空格分隔或连续)
            for (i, arg) in args.iter().skip(1).enumerate() {
                println!("--- 参数 {}: \"{}\" ---", i + 1, arg);
                if let Some(bytes) = parse_hex_arg(arg) {
                    dump_jt1078_frame(&bytes, &format!("arg[{}]", i + 1));
                } else {
                    println!("  ❌ 无法解析为 hex 字节");
                }
            }
        } else {
            println!("用法:");
            println!("  cargo run --bin jt1078_hexdump -- <hex_string>");
            println!("  例: cargo run --bin jt1078_hexdump -- 303163640001000500879018263640000000500000");
            println!();
            println!("或者: 编辑 src/bin/jt1078_hexdump.rs 的 frames 变量填入硬编码 hex bytes");
            println!();
            println!("提示: 从服务器日志复制 hex dump 后直接粘贴即可");
        }
        return;
    }

    for (i, frame) in frames.iter().enumerate() {
        dump_jt1078_frame(frame, &format!("帧{}", i + 1));
    }
}

/// 解析命令行 hex 参数（支持空格分隔或连续字符串）
fn parse_hex_arg(arg: &str) -> Option<Vec<u8>> {
    let cleaned: String = arg.chars().filter(|c| c.is_ascii_hexdigit()).collect();

    if cleaned.is_empty() || cleaned.len() % 2 != 0 {
        return None;
    }

    let bytes: Vec<u8> = (0..cleaned.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&cleaned[i..i + 2], 16).unwrap_or(0))
        .collect();

    Some(bytes)
}

/// dump 单帧 JT1078 头
fn dump_jt1078_frame(data: &[u8], label: &str) {
    println!("╔══════════════════════════════════════════════════════════════════╗");
    println!("║  {}  │ total_len={} bytes", label, data.len());
    println!("╠══════════════════════════════════════════════════════════════════╣");

    if data.len() < 4 {
        println!("║  ❌ 数据太短 ({} bytes)，无法解析 JT1078 帧", data.len());
        println!("╚══════════════════════════════════════════════════════════════════╝");
        return;
    }

    // 起始标识符
    let start_flag = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
    let start_str = String::from_utf8_lossy(&data[0..4]);

    println!("║  StartFlag: 0x{:08X} (\"{}\")", start_flag, start_str);

    let is_jt1078 = data[0..4] == [0x30, 0x31, 0x63, 0x64];
    if !is_jt1078 {
        println!("║  ⚠️ 起始标识不是 JT1078 (0x30316364)，可能不是JT1078帧");
        println!("╚══════════════════════════════════════════════════════════════════╝");
        return;
    }

    if data.len() < 20 {
        println!(
            "║  ⚠️ 帧长 {} < 20字节（标准JT1078帧头至少20字节）",
            data.len()
        );
        println!("║  仅解析可用字段:");
    }

    // 数据类型 (V字段: 低4位)
    let v_field = data[4] & 0x0F;
    let p_field = (data[4] >> 4) & 0x01;
    let t_field = (data[4] >> 5) & 0x01;
    let type_name = match v_field {
        0 => "I帧 (关键帧)",
        1 => "P帧 (预测帧)",
        2 => "B帧 (双向预测)",
        3 => "音频帧",
        4 => "透传数据",
        _ => "未知/保留",
    };
    println!(
        "║  DataType: 0x{:02X} → V={} ({}), P={}, T={}",
        data[4], v_field, type_name, p_field, t_field
    );

    // 逻辑通道号
    let channel = data[5];
    println!("║  Channel: {} (0x{:02X})", channel, channel);

    // 帧属性 (2字节)
    if data.len() >= 8 {
        let frame_prop = u16::from_be_bytes([data[6], data[7]]);
        let body_len = frame_prop & 0x3FF;
        let pkg_flag = (frame_prop >> 10) & 0x03;
        let encrypt = (frame_prop >> 12) & 0x07;
        let has_sub = (frame_prop >> 13) & 0x01;
        let pkg_type = match pkg_flag {
            0 => "不分包",
            1 => "首包",
            2 => "中包",
            3 => "尾包",
            _ => "未知",
        };
        println!("║  FrameProp: 0x{:04X}", frame_prop);
        println!("║    ├─ body_len={}", body_len);
        println!(
            "║    ├─ 分包: {} ({})",
            pkg_type,
            if has_sub != 0 { "是" } else { "否" }
        );
        println!("║    └─ 加密: {}", encrypt);
    }

    // ================================================================
    // 🔍 关键验证点: offset 8..14 (6字节BCD)
    // ================================================================
    if data.len() >= 14 {
        let bcd_raw = &data[8..14];
        let bcd_hex: String = bcd_raw
            .iter()
            .map(|b| format!("{:02X}", b))
            .collect::<Vec<_>>()
            .join(" ");
        let bcd_decoded = bcd_to_string(bcd_raw);

        println!("╠══════════════════════════════════════════════════════════════════╣");
        println!("║  🔍 关键验证字段: offset 8..14 (6字节BCD)                        ║");
        println!("╠══════════════════════════════════════════════════════════════════╣");
        println!(
            "║  Raw hex:    {}                                  ║",
            bcd_hex
        );
        println!(
            "║  BCD decode: \"{}\"                                              ║",
            bcd_decoded
        );

        // 去前导0
        let bcd_stripped = bcd_decoded.trim_start_matches('0');
        println!("║  Stripped:   \"{}\"", bcd_stripped);

        // 判断是否为11位手机号格式
        let digit_count = bcd_decoded.chars().filter(|c| c.is_ascii_digit()).count();
        if digit_count == 11 && bcd_stripped.len() == 11 {
            println!("║  ✅ 恰好11位数字 → 可能是手机号 (非20位SIM卡号)");
        } else if digit_count == 12 && bcd_decoded.len() == 12 {
            println!("║  ℹ️  12位BCD → 可能是20位IMEI的前6字节 (完整IMEI需另4字节)");
        } else if digit_count == 6 && bcd_stripped.len() == 6 {
            println!("║  ℹ️  6位数字 → 可能是截断的SIM卡号");
        } else if bcd_decoded.starts_with("89860") || bcd_decoded.starts_with("89861") {
            println!("║  ℹ️  以89860/89861开头 → 符合中国电信SIM卡前缀");
        } else {
            println!("║  ℹ️  {}位数字", digit_count);
        }

        // 与常见设备 terminal_no 比较（修改这里为实际设备 terminal_no）
        let known_phones: [(&str, &str); 0] = [
            // 在此填入已知设备的 JT808 注册 terminal_no，例如:
            // ("13800138000", "设备A"),
            // ("18912345678", "设备B"),
        ];
        if !known_phones.is_empty() {
            println!("╟──────────────────────────────────────────────────────────────────╢");
            println!("║  与已知设备 terminal_no 交叉对比:                                   ║");
            for (phone, name) in known_phones {
                let phone_stripped = phone.trim_start_matches('0');
                if bcd_stripped == phone_stripped {
                    println!(
                        "║  ✅ MATCH: BCD=\"{}\" == terminal_no=\"{}\" ({}), JT1078存的是手机号!",
                        bcd_stripped, phone, name
                    );
                } else if bcd_decoded == phone {
                    println!(
                        "║  ✅ FULL MATCH: BCD=\"{}\" == terminal_no=\"{}\" ({})",
                        bcd_decoded, phone, name
                    );
                } else {
                    println!(
                        "║  ❌ MISMATCH: BCD=\"{}\" != terminal_no=\"{}\" ({})",
                        bcd_stripped, phone, name
                    );
                }
            }
        }
    }

    // 上一I帧间隔 / 上一帧间隔
    if data.len() >= 18 {
        let last_i = u16::from_be_bytes([data[14], data[15]]);
        let last_f = u16::from_be_bytes([data[16], data[17]]);
        println!("╟──────────────────────────────────────────────────────────────────╢");
        println!("║  LastIFrameInterval:  {} ms (0x{:04X})", last_i, last_i);
        println!("║  LastFrameInterval:   {} ms (0x{:04X})", last_f, last_f);
    }

    // 保留字段
    if data.len() >= 20 {
        let reserved = u16::from_be_bytes([data[18], data[19]]);
        println!("║  Reserved: 0x{:04X}", reserved);
    }

    // 负载
    if data.len() > 20 {
        let payload = &data[20..];
        println!("╟──────────────────────────────────────────────────────────────────╢");
        println!("║  Payload: {} bytes", payload.len());
        println!(
            "║  Hex (前32B): {:02X?}",
            &payload[..std::cmp::min(32, payload.len())]
        );
    }

    println!("╚══════════════════════════════════════════════════════════════════╝");
    println!();
}

/// BCD 字节解码为字符串
fn bcd_to_string(bcd: &[u8]) -> String {
    bcd.iter()
        .map(|&b| {
            let high = (b >> 4) & 0x0F;
            let low = b & 0x0F;
            format!("{}{}", high, low)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_bcd_decode_phone() {
        // 模拟手机号 13800138000 的 BCD 编码
        // 0x13 0x80 0x01 0x38 0x00 0x00
        let bcd = vec![0x13, 0x80, 0x01, 0x38, 0x00, 0x00];
        let decoded = bcd_to_string(&bcd);
        assert_eq!(decoded, "138001380000");
        assert_eq!(decoded.trim_start_matches('0'), "138001380000");
    }

    #[test]
    fn test_bcd_decode_sim() {
        // 模拟 SIM 卡号 89860123816345123456 的前6字节
        // 0x89 0x86 0x01 0x23 0x81 0x63
        let bcd = vec![0x89, 0x86, 0x01, 0x23, 0x81, 0x63];
        let decoded = bcd_to_string(&bcd);
        assert_eq!(decoded, "898601238163");
    }

    #[test]
    fn test_parse_hex_arg() {
        let bytes = parse_hex_arg("303163640001000500879018263640000000500000").unwrap();
        assert_eq!(bytes.len(), 23);
        assert_eq!(&bytes[0..4], &[0x30, 0x31, 0x63, 0x64]);
    }
}
