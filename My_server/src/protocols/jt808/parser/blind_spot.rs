//! 盲区报警解析（主动安全附件协议，0x0200 附加信息 ID=0x67，Phase 1.1）
//!
//! 数据格式（T/JSATL 12 主动安全附件）：
//! - 报警 ID DWORD
//! - 标志状态 BYTE
//! - 报警类型 BYTE（1=后方接近 2=侧方接近）
//! - 按报警类型的条件字段（相对时间/相对距离等）
//! - 其余扩展字段保留原始字节
use super::models::BlindSpotAlarm;
use tracing::debug;

/// 公共字段最小长度：报警 ID(4) + 标志状态(1) + 报警类型(1)
const MIN_BLIND_SPOT_LEN: usize = 6;

/// 解析盲区报警附加信息项（item_data 为附加信息 ID=0x67 的值）
pub(super) fn parse_blind_spot_alarm(item_data: &[u8]) -> Option<BlindSpotAlarm> {
    if item_data.len() < MIN_BLIND_SPOT_LEN {
        debug!("Blind spot alarm item too short: {} bytes", item_data.len());
        return None;
    }

    let alarm_id = u32::from_be_bytes([item_data[0], item_data[1], item_data[2], item_data[3]]);
    let status_flag = item_data[4];
    let alarm_type = item_data[5];
    let rest = &item_data[MIN_BLIND_SPOT_LEN..];

    // 后方接近报警：相对时间（0.1s）+ 相对距离（0.1m）
    let mut rear_relative_time = None;
    let mut rear_relative_distance = None;
    let mut consumed = 0usize;
    if alarm_type == 1 && rest.len() >= 2 {
        rear_relative_time = Some(rest[0]);
        rear_relative_distance = Some(rest[1]);
        consumed = 2;
    }

    let extra = rest[consumed..].to_vec();
    debug!(
        "Blind spot alarm: id={} type={} status=0x{:02X} extra_len={}",
        alarm_id,
        alarm_type,
        status_flag,
        extra.len()
    );

    Some(BlindSpotAlarm {
        alarm_id,
        status_flag,
        alarm_type,
        rear_relative_time,
        rear_relative_distance,
        extra,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_blind_spot_rear_approach() {
        // 报警 ID=200，类型=1（后方接近），相对时间=12（1.2s），相对距离=30（3.0m）
        let data = [
            0x00, 0x00, 0x00, 0xC8, // alarm_id=200
            0x01, // status_flag
            0x01, // alarm_type=后方接近
            12,   // 相对时间
            30,   // 相对距离
            0xAA, // 扩展字节
        ];
        let alarm = parse_blind_spot_alarm(&data).expect("parse blind spot");
        assert_eq!(alarm.alarm_id, 200);
        assert_eq!(alarm.status_flag, 0x01);
        assert_eq!(alarm.alarm_type, 1);
        assert_eq!(alarm.rear_relative_time, Some(12));
        assert_eq!(alarm.rear_relative_distance, Some(30));
        assert_eq!(alarm.extra, vec![0xAA]);
    }

    #[test]
    fn test_parse_blind_spot_side_approach() {
        let data = [
            0x00, 0x00, 0x00, 0x05, // alarm_id=5
            0x00, // status_flag
            0x02, // alarm_type=侧方接近
        ];
        let alarm = parse_blind_spot_alarm(&data).expect("parse blind spot");
        assert_eq!(alarm.alarm_type, 2);
        assert!(alarm.rear_relative_time.is_none());
        assert!(alarm.rear_relative_distance.is_none());
        assert!(alarm.extra.is_empty());
    }

    #[test]
    fn test_parse_blind_spot_too_short() {
        assert!(parse_blind_spot_alarm(&[0x00; 5]).is_none());
    }
}
