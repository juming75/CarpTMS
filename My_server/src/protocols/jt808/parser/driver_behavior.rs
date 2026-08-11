//! 驾驶行为分析算法（Phase 1.1）
//!
//! 基于位置上报序列的纯算法分析模块，识别：
//! - 急刹车（HarshBraking）：减速度超过阈值
//! - 急加速（HarshAcceleration）：加速度超过阈值
//! - 急转弯（SharpTurn）：高速下方向变化率超过阈值
//!
//! 速度单位为 km/h，内部换算为 m/s 计算加减速度。

use serde::{Deserialize, Serialize};
use tracing::debug;

/// 速度单位换算：km/h -> m/s
const KMH_TO_MS: f64 = 1.0 / 3.6;

/// 驾驶行为分析采样点（来自 0x0200 位置上报）
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BehaviorSample {
    /// 速度（km/h）
    pub speed: f64,
    /// 方向（0-359 度）
    pub direction: f64,
    /// 纬度
    pub latitude: f64,
    /// 经度
    pub longitude: f64,
    /// 时间戳（Unix 秒）
    pub timestamp: u64,
}

/// 驾驶行为事件类型
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BehaviorEventType {
    /// 急刹车
    HarshBraking,
    /// 急加速
    HarshAcceleration,
    /// 急转弯
    SharpTurn,
}

/// 驾驶行为事件
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BehaviorEvent {
    /// 事件类型
    pub event_type: BehaviorEventType,
    /// 事件触发时刻（后一个采样点时间戳）
    pub timestamp: u64,
    /// 纬度
    pub latitude: f64,
    /// 经度
    pub longitude: f64,
    /// 强度：加/减速度事件为加速度绝对值（m/s²），急转弯为方向变化率（°/s）
    pub intensity: f64,
}

/// 驾驶行为分析阈值配置
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DrivingBehaviorConfig {
    /// 急刹车减速度阈值（m/s²，正值）
    pub harsh_braking_threshold: f64,
    /// 急加速加速度阈值（m/s²）
    pub harsh_acceleration_threshold: f64,
    /// 急转弯方向变化率阈值（°/s）
    pub sharp_turn_rate_threshold: f64,
    /// 急转弯判定的最低速度（km/h），低于此速度不计（避免怠速挪动误报）
    pub sharp_turn_min_speed: f64,
}

impl Default for DrivingBehaviorConfig {
    fn default() -> Self {
        Self {
            harsh_braking_threshold: 4.0,
            harsh_acceleration_threshold: 3.5,
            sharp_turn_rate_threshold: 30.0,
            sharp_turn_min_speed: 20.0,
        }
    }
}

/// 计算两个方向角之间的最小夹角（0-180 度，处理 359°->0° 跨越）
fn direction_delta(a: f64, b: f64) -> f64 {
    let mut d = (a - b).abs() % 360.0;
    if d > 180.0 {
        d = 360.0 - d;
    }
    d
}

/// 分析驾驶行为事件
///
/// 输入按时间升序排列的采样点序列，返回检出的行为事件列表。
/// 相邻采样点时间间隔非正（乱序/重复）时跳过该区间。
pub fn analyze(samples: &[BehaviorSample], config: &DrivingBehaviorConfig) -> Vec<BehaviorEvent> {
    let mut events = Vec::new();
    if samples.len() < 2 {
        return events;
    }

    for pair in samples.windows(2) {
        let (prev, cur) = (&pair[0], &pair[1]);
        let dt = cur.timestamp as f64 - prev.timestamp as f64;
        if dt <= 0.0 {
            debug!(
                "behavior analyze: skip non-increasing interval at ts={}",
                cur.timestamp
            );
            continue;
        }

        // 加减速度判定
        let accel = (cur.speed - prev.speed) * KMH_TO_MS / dt;
        if accel <= -config.harsh_braking_threshold {
            events.push(BehaviorEvent {
                event_type: BehaviorEventType::HarshBraking,
                timestamp: cur.timestamp,
                latitude: cur.latitude,
                longitude: cur.longitude,
                intensity: accel.abs(),
            });
        } else if accel >= config.harsh_acceleration_threshold {
            events.push(BehaviorEvent {
                event_type: BehaviorEventType::HarshAcceleration,
                timestamp: cur.timestamp,
                latitude: cur.latitude,
                longitude: cur.longitude,
                intensity: accel,
            });
        }

        // 急转弯判定（高速下方向变化率超阈值）
        if cur.speed >= config.sharp_turn_min_speed && prev.speed >= config.sharp_turn_min_speed {
            let turn_rate = direction_delta(prev.direction, cur.direction) / dt;
            if turn_rate >= config.sharp_turn_rate_threshold {
                events.push(BehaviorEvent {
                    event_type: BehaviorEventType::SharpTurn,
                    timestamp: cur.timestamp,
                    latitude: cur.latitude,
                    longitude: cur.longitude,
                    intensity: turn_rate,
                });
            }
        }
    }

    events
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(speed: f64, direction: f64, ts: u64) -> BehaviorSample {
        BehaviorSample {
            speed,
            direction,
            latitude: 22.5,
            longitude: 114.0,
            timestamp: ts,
        }
    }

    #[test]
    fn test_detect_harsh_braking() {
        // 80 km/h -> 30 km/h 用时 2s ≈ 6.94 m/s² 减速度
        let samples = vec![sample(80.0, 90.0, 0), sample(30.0, 90.0, 2)];
        let events = analyze(&samples, &DrivingBehaviorConfig::default());
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_type, BehaviorEventType::HarshBraking);
        assert!((events[0].intensity - 6.944).abs() < 0.01);
    }

    #[test]
    fn test_detect_harsh_acceleration() {
        // 10 km/h -> 60 km/h 用时 2s ≈ 6.94 m/s² 加速度
        let samples = vec![sample(10.0, 90.0, 0), sample(60.0, 90.0, 2)];
        let events = analyze(&samples, &DrivingBehaviorConfig::default());
        assert_eq!(events.len(), 1);
        assert_eq!(
            events[0].event_type,
            BehaviorEventType::HarshAcceleration
        );
    }

    #[test]
    fn test_detect_sharp_turn() {
        // 40 km/h 下 1s 内方向变化 90°
        let samples = vec![sample(40.0, 0.0, 0), sample(40.0, 90.0, 1)];
        let events = analyze(&samples, &DrivingBehaviorConfig::default());
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_type, BehaviorEventType::SharpTurn);
        assert!((events[0].intensity - 90.0).abs() < 0.001);
    }

    #[test]
    fn test_sharp_turn_low_speed_ignored() {
        // 低速挪动下的方向变化不计入
        let samples = vec![sample(5.0, 0.0, 0), sample(5.0, 180.0, 1)];
        let events = analyze(&samples, &DrivingBehaviorConfig::default());
        assert!(events.is_empty());
    }

    #[test]
    fn test_direction_wraparound() {
        // 350° -> 10° 跨越 0°，实际变化 20°
        let samples = vec![sample(40.0, 350.0, 0), sample(40.0, 10.0, 1)];
        let events = analyze(&samples, &DrivingBehaviorConfig::default());
        assert!(events.is_empty());
    }

    #[test]
    fn test_normal_driving_no_events() {
        let samples = vec![
            sample(60.0, 90.0, 0),
            sample(62.0, 91.0, 1),
            sample(58.0, 92.0, 2),
        ];
        let events = analyze(&samples, &DrivingBehaviorConfig::default());
        assert!(events.is_empty());
    }

    #[test]
    fn test_non_increasing_timestamp_skipped() {
        let samples = vec![sample(80.0, 90.0, 10), sample(30.0, 90.0, 10)];
        let events = analyze(&samples, &DrivingBehaviorConfig::default());
        assert!(events.is_empty());
    }

    #[test]
    fn test_single_sample_no_events() {
        let events = analyze(&[sample(80.0, 90.0, 0)], &DrivingBehaviorConfig::default());
        assert!(events.is_empty());
    }
}
