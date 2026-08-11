//! DMS 驾驶员状态监测报警解析（主动安全附件协议，0x0200 附加信息 ID=0x65，Phase 1.1）
//!
//! 数据格式（T/JSATL 12 主动安全附件）：
//! - 报警 ID DWORD
//! - 标志状态 BYTE
//! - 报警类型 BYTE（1=疲劳驾驶 2=接打电话 3=抽烟 4=分神驾驶 5=驾驶员异常 15=超速）
//! - 按报警类型的条件字段（疲劳程度等）
//! - 其余扩展字段保留原始字节
use super::models::DmsAlarm;
use tracing::debug;

/// 公共字段最小长度：报警 ID(4) + 标志状态(1) + 报警类型(1)
const MIN_DMS_LEN: usize = 6;

/// 解析 DMS 报警附加信息项（item_data 为附加信息 ID=0x65 的值）
pub(super) fn parse_dms_alarm(item_data: &[u8]) -> Option<DmsAlarm> {
    if item_data.len() < MIN_DMS_LEN {
        debug!("DMS alarm item too short: {} bytes", item_data.len());
        return None;
    }

    let alarm_id = u32::from_be_bytes([item_data[0], item_data[1], item_data[2], item_data[3]]);
    let status_flag = item_data[4];
    let alarm_type = item_data[5];
    let rest = &item_data[MIN_DMS_LEN..];

    // 疲劳驾驶报警：疲劳程度（1-10 级）
    let mut fatigue_level = None;
    let mut consumed = 0usize;
    if alarm_type == 1 && !rest.is_empty() {
        fatigue_level = Some(rest[0]);
        consumed = 1;
    }

    let extra = rest[consumed..].to_vec();
    debug!(
        "DMS alarm: id={} type={} status=0x{:02X} fatigue={:?}",
        alarm_id, alarm_type, status_flag, fatigue_level
    );

    Some(DmsAlarm {
        alarm_id,
        status_flag,
        alarm_type,
        fatigue_level,
        extra,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_dms_fatigue() {
        // 报警 ID=50，类型=1（疲劳驾驶），疲劳程度=7
        let data = [
            0x00, 0x00, 0x00, 0x32, // alarm_id=50
            0x00, // status_flag
            0x01, // alarm_type=疲劳驾驶
            7,    // fatigue_level
            0xEE, // 扩展字节
        ];
        let alarm = parse_dms_alarm(&data).expect("parse DMS");
        assert_eq!(alarm.alarm_id, 50);
        assert_eq!(alarm.alarm_type, 1);
        assert_eq!(alarm.fatigue_level, Some(7));
        assert_eq!(alarm.extra, vec![0xEE]);
    }

    #[test]
    fn test_parse_dms_phone_call() {
        let data = [
            0x00, 0x00, 0x00, 0x01, // alarm_id=1
            0x01, // status_flag
            0x02, // alarm_type=接打电话
        ];
        let alarm = parse_dms_alarm(&data).expect("parse DMS");
        assert_eq!(alarm.alarm_type, 2);
        assert!(alarm.fatigue_level.is_none());
        assert!(alarm.extra.is_empty());
    }

    #[test]
    fn test_parse_dms_too_short() {
        assert!(parse_dms_alarm(&[0x00; 5]).is_none());
    }
}
