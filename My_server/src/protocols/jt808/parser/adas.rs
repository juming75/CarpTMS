//! ADAS 高级驾驶辅助报警解析（主动安全附件协议，0x0200 附加信息 ID=0x64，Phase 1.1）
//!
//! 数据格式（T/JSATL 12 主动安全附件）：
//! - 报警 ID DWORD
//! - 标志状态 BYTE
//! - 报警类型 BYTE
//! - 按报警类型的条件字段（TTA/车道偏离类型/车距等）
//! - 其余扩展字段保留原始字节
use super::models::AdasAlarm;
use tracing::debug;

/// 公共字段最小长度：报警 ID(4) + 标志状态(1) + 报警类型(1)
const MIN_ADAS_LEN: usize = 6;

/// 解析 ADAS 报警附加信息项（item_data 为附加信息 ID=0x64 的值）
pub(super) fn parse_adas_alarm(item_data: &[u8]) -> Option<AdasAlarm> {
    if item_data.len() < MIN_ADAS_LEN {
        debug!("ADAS alarm item too short: {} bytes", item_data.len());
        return None;
    }

    let alarm_id = u32::from_be_bytes([item_data[0], item_data[1], item_data[2], item_data[3]]);
    let status_flag = item_data[4];
    let alarm_type = item_data[5];
    let rest = &item_data[MIN_ADAS_LEN..];

    // 按报警类型解析条件字段（长度不足时保留到 extra）
    let mut collision_tta = None;
    let mut lane_departure_type = None;
    let mut close_distance_tta = None;
    let mut close_distance = None;
    let mut consumed = 0usize;

    match alarm_type {
        // 前向碰撞 / 行人碰撞：碰撞报警 TTA
        0 | 3 if rest.len() >= 1 => {
            collision_tta = Some(rest[0]);
            consumed = 1;
        },
        // 车道偏离：偏离类型
        1 if rest.len() >= 1 => {
            lane_departure_type = Some(rest[0]);
            consumed = 1;
        },
        // 车距过近：TTA + 报警距离
        2 if rest.len() >= 2 => {
            close_distance_tta = Some(rest[0]);
            close_distance = Some(rest[1]);
            consumed = 2;
        },
        _ => {},
    }

    let extra = rest[consumed..].to_vec();
    debug!(
        "ADAS alarm: id={} type={} status=0x{:02X} extra_len={}",
        alarm_id,
        alarm_type,
        status_flag,
        extra.len()
    );

    Some(AdasAlarm {
        alarm_id,
        status_flag,
        alarm_type,
        collision_tta,
        lane_departure_type,
        close_distance_tta,
        close_distance,
        extra,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_adas_forward_collision() {
        // 报警 ID=100，状态=0x01，类型=0（前向碰撞），TTA=15（1.5s）
        let data = [
            0x00, 0x00, 0x00, 0x64, // alarm_id=100
            0x01, // status_flag
            0x00, // alarm_type=前向碰撞
            15,   // TTA
            0xFF, // 扩展字节
        ];
        let alarm = parse_adas_alarm(&data).expect("parse ADAS");
        assert_eq!(alarm.alarm_id, 100);
        assert_eq!(alarm.status_flag, 0x01);
        assert_eq!(alarm.alarm_type, 0);
        assert_eq!(alarm.collision_tta, Some(15));
        assert_eq!(alarm.extra, vec![0xFF]);
    }

    #[test]
    fn test_parse_adas_close_distance() {
        let data = [
            0x00, 0x00, 0x00, 0x02, // alarm_id=2
            0x00, // status_flag
            0x02, // alarm_type=车距过近
            10,   // TTA
            4,    // 距离（2m）
        ];
        let alarm = parse_adas_alarm(&data).expect("parse ADAS");
        assert_eq!(alarm.close_distance_tta, Some(10));
        assert_eq!(alarm.close_distance, Some(4));
        assert!(alarm.extra.is_empty());
    }

    #[test]
    fn test_parse_adas_lane_departure() {
        let data = [
            0x00, 0x00, 0x00, 0x07, // alarm_id=7
            0x00, // status_flag
            0x01, // alarm_type=车道偏离
            2,    // 偏离类型：右侧
        ];
        let alarm = parse_adas_alarm(&data).expect("parse ADAS");
        assert_eq!(alarm.lane_departure_type, Some(2));
    }

    #[test]
    fn test_parse_adas_too_short() {
        assert!(parse_adas_alarm(&[0x00; 5]).is_none());
    }
}
