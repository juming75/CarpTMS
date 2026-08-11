//! 路径偏离报警检测
//!
//! 当 JT808 终端上报 0x0200 位置时，检测车辆是否偏离规划路线。
//! 规划路线来源：该车辆近期历史轨迹点（logistics_tracks 表）构成路线段。
//! 算法：计算当前 GPS 点到历史路线段的垂直距离，超过阈值则触发报警。
//! 持久化：自动创建 route_deviation_alarms 表存储报警记录。

use tracing::{debug, info};

/// 偏离距离阈值（米）
const DEVIATION_THRESHOLD_METERS: f64 = 500.0;

/// 报警冷却时间（秒），同一车辆在该时间内不重复报警
const ALARM_COOLDOWN_SECS: i64 = 300;

/// 路线段端点
#[derive(Debug, Clone)]
struct RoutePoint {
    latitude: f64,
    longitude: f64,
}

/// 路径偏离检测结果
#[derive(Debug)]
pub enum DeviationResult {
    /// 未偏离（或无规划路线）
    Ok { distance_meters: Option<f64> },
    /// 偏离路线
    Deviated {
        distance_meters: f64,
        threshold: f64,
        route_point_count: usize,
    },
}

/// 检测路径偏离
///
/// 查询该车辆最近的历史轨迹点构建"常规路线段"，
/// 计算当前 GPS 点到最近路线段的垂直距离。
pub async fn check_route_deviation(
    pool: &sqlx::PgPool,
    vehicle_id: i32,
    lat: f64,
    lng: f64,
) -> DeviationResult {
    // 确保报警表存在
    let _ = ensure_alarm_table(pool).await;

    // 查询该车辆最近的历史轨迹点作为参考路线
    let route_rows: Result<Vec<(f64, f64)>, _> = sqlx::query_as(
        r#"SELECT latitude, longitude FROM logistics_tracks
           WHERE vehicle_id = $1 AND latitude IS NOT NULL AND longitude IS NOT NULL
             AND latitude != 0 AND longitude != 0
           ORDER BY track_time DESC LIMIT 50"#,
    )
    .bind(vehicle_id)
    .fetch_all(pool)
    .await;

    let route_points: Vec<RoutePoint> = match route_rows {
        Ok(rows) if rows.len() >= 2 => rows
            .into_iter()
            .map(|(la, ln)| RoutePoint {
                latitude: la,
                longitude: ln,
            })
            .collect(),
        _ => {
            // 历史轨迹不足2个点，无法构建路线，跳过检测
            return DeviationResult::Ok {
                distance_meters: None,
            };
        },
    };

    let route_count = route_points.len();

    // 构建连续线段，找当前点到所有线段的最小距离
    let current = RoutePoint {
        latitude: lat,
        longitude: lng,
    };
    let min_distance = route_points
        .windows(2)
        .map(|w| point_to_segment_distance_meters(&current, &w[0], &w[1]))
        .fold(f64::MAX, f64::min);

    debug!(
        "[ROUTE-DEVIATION] vehicle={}: current=({:.6},{:.6}) route_points={} min_distance={:.0}m threshold={}m",
        vehicle_id, lat, lng, route_count, min_distance, DEVIATION_THRESHOLD_METERS
    );

    if min_distance > DEVIATION_THRESHOLD_METERS {
        // 检查报警冷却
        let recent_alarm: Option<chrono::DateTime<chrono::Utc>> = sqlx::query_scalar(
            r#"SELECT created_at FROM route_deviation_alarms
               WHERE vehicle_id = $1
               ORDER BY created_at DESC LIMIT 1"#,
        )
        .bind(vehicle_id)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten();

        if let Some(last) = recent_alarm {
            let elapsed = (chrono::Utc::now() - last).num_seconds();
            if elapsed < ALARM_COOLDOWN_SECS {
                debug!(
                    "[ROUTE-DEVIATION] vehicle={} in cooldown ({}s < {}s), skipping",
                    vehicle_id, elapsed, ALARM_COOLDOWN_SECS
                );
                return DeviationResult::Ok {
                    distance_meters: Some(min_distance),
                };
            }
        }

        info!(
            "[ROUTE-DEVIATION] ⚠️ vehicle={} DEVIATED: distance={:.0}m > threshold={}m",
            vehicle_id, min_distance, DEVIATION_THRESHOLD_METERS
        );

        DeviationResult::Deviated {
            distance_meters: min_distance,
            threshold: DEVIATION_THRESHOLD_METERS,
            route_point_count: route_count,
        }
    } else {
        DeviationResult::Ok {
            distance_meters: Some(min_distance),
        }
    }
}

/// 持久化路径偏离报警
pub async fn persist_deviation_alarm(
    pool: &sqlx::PgPool,
    vehicle_id: i32,
    distance_meters: f64,
    threshold: f64,
    lat: f64,
    lng: f64,
) -> Result<i64, sqlx::Error> {
    let alarm_id: i64 = sqlx::query_scalar(
        r#"INSERT INTO route_deviation_alarms
           (vehicle_id, distance_meters, threshold_meters, latitude, longitude, created_at)
           VALUES ($1, $2, $3, $4, $5, NOW())
           RETURNING id"#,
    )
    .bind(vehicle_id)
    .bind(distance_meters)
    .bind(threshold)
    .bind(lat)
    .bind(lng)
    .fetch_one(pool)
    .await?;

    Ok(alarm_id)
}

/// 确保报警表存在
async fn ensure_alarm_table(pool: &sqlx::PgPool) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"CREATE TABLE IF NOT EXISTS route_deviation_alarms (
            id BIGSERIAL PRIMARY KEY,
            vehicle_id INTEGER NOT NULL,
            distance_meters DOUBLE PRECISION NOT NULL,
            threshold_meters DOUBLE PRECISION NOT NULL,
            latitude DOUBLE PRECISION NOT NULL,
            longitude DOUBLE PRECISION NOT NULL,
            created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
        )"#,
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// 计算点到线段的最短距离（米）
fn point_to_segment_distance_meters(
    point: &RoutePoint,
    seg_start: &RoutePoint,
    seg_end: &RoutePoint,
) -> f64 {
    if seg_start.latitude == seg_end.latitude && seg_start.longitude == seg_end.longitude {
        return haversine(
            point.latitude,
            point.longitude,
            seg_start.latitude,
            seg_start.longitude,
        );
    }

    const LAT_M_PER_DEG: f64 = 111_320.0;
    let lng_m_per_deg = 111_320.0 * point.latitude.to_radians().cos();

    let px = point.longitude * lng_m_per_deg;
    let py = point.latitude * LAT_M_PER_DEG;
    let ax = seg_start.longitude * lng_m_per_deg;
    let ay = seg_start.latitude * LAT_M_PER_DEG;
    let bx = seg_end.longitude * lng_m_per_deg;
    let by = seg_end.latitude * LAT_M_PER_DEG;

    let abx = bx - ax;
    let aby = by - ay;
    let apx = px - ax;
    let apy = py - ay;

    let ab_sq = abx * abx + aby * aby;
    let ap_dot_ab = apx * abx + apy * aby;

    let t = if ab_sq > 0.0 {
        (ap_dot_ab / ab_sq).clamp(0.0, 1.0)
    } else {
        0.0
    };

    let qx = ax + t * abx;
    let qy = ay + t * aby;

    let dx = px - qx;
    let dy = py - qy;
    (dx * dx + dy * dy).sqrt()
}

/// haversine 距离（米）
fn haversine(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    const R: f64 = 6_371_000.0;
    let dlat = (lat2 - lat1).to_radians();
    let dlon = (lon2 - lon1).to_radians();
    let a = (dlat / 2.0).sin().powi(2)
        + lat1.to_radians().cos() * lat2.to_radians().cos() * (dlon / 2.0).sin().powi(2);
    let c = 2.0 * a.sqrt().asin();
    R * c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_point_on_line() {
        let start = RoutePoint {
            latitude: 30.0,
            longitude: 120.0,
        };
        let end = RoutePoint {
            latitude: 30.1,
            longitude: 120.1,
        };
        let point = RoutePoint {
            latitude: 30.05,
            longitude: 120.05,
        };
        let dist = point_to_segment_distance_meters(&point, &start, &end);
        assert!(
            dist < 50.0,
            "point on line distance should be near 0, got {:.1}m",
            dist
        );
    }

    #[test]
    fn test_point_off_line() {
        let start = RoutePoint {
            latitude: 30.0,
            longitude: 120.0,
        };
        let end = RoutePoint {
            latitude: 30.1,
            longitude: 120.0,
        };
        let point = RoutePoint {
            latitude: 30.05,
            longitude: 120.005,
        };
        let dist = point_to_segment_distance_meters(&point, &start, &end);
        assert!(
            dist > 400.0 && dist < 600.0,
            "deviation should be ~500m, got {:.1}m",
            dist
        );
    }

    #[test]
    fn test_haversine() {
        let dist = haversine(31.23, 121.47, 30.27, 120.15);
        assert!(
            dist > 150_000.0 && dist < 200_000.0,
            "SH-HZ should be ~170km, got {:.0}m",
            dist
        );
    }
}
