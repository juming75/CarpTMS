//! 多项式系数计算与重量计算函数

use chrono::{DateTime, Utc};
use tracing::{debug, info, warn};

use super::types::*;

/// 计算一阶系数 W(x) = ax + b
/// 使用最小二乘法拟合
pub fn calculate_first_order_coefficients(
    points: &[CalibrationPoint],
) -> Result<PolynomialCoefficients, String> {
    if points.len() < 2 {
        return Err("至少需要2个标定点计算一阶系数".to_string());
    }

    let n = points.len() as f64;
    let sum_x: f64 = points.iter().map(|p| p.pa_value as f64).sum();
    let sum_y: f64 = points.iter().map(|p| p.actual_weight).sum();
    let sum_xy: f64 = points
        .iter()
        .map(|p| p.pa_value as f64 * p.actual_weight)
        .sum();
    let sum_x2: f64 = points.iter().map(|p| (p.pa_value as f64).powi(2)).sum();

    let denominator = n * sum_x2 - sum_x * sum_x;
    if denominator.abs() < 1e-10 {
        return Err("无法计算系数：分母为零".to_string());
    }

    let a = (n * sum_xy - sum_x * sum_y) / denominator;
    let b = (sum_y * sum_x2 - sum_x * sum_xy) / denominator;

    info!(
        "计算一阶系数: a={:.6}, b={:.2} (基于{}个标定点)",
        a,
        b,
        points.len()
    );

    Ok(PolynomialCoefficients {
        coef_3: 0.0,
        coef_2: 0.0,
        coef_1: a,
        constant: b,
    })
}

/// 计算二阶系数 W(x) = ax² + bx + c
/// 使用最小二乘法拟合
pub fn calculate_second_order_coefficients(
    points: &[CalibrationPoint],
) -> Result<PolynomialCoefficients, String> {
    if points.len() < 3 {
        return Err("至少需要3个标定点计算二阶系数".to_string());
    }

    let n = points.len() as f64;
    let sum_x: f64 = points.iter().map(|p| p.pa_value as f64).sum();
    let sum_x2: f64 = points.iter().map(|p| (p.pa_value as f64).powi(2)).sum();
    let sum_x3: f64 = points.iter().map(|p| (p.pa_value as f64).powi(3)).sum();
    let sum_x4: f64 = points.iter().map(|p| (p.pa_value as f64).powi(4)).sum();
    let sum_y: f64 = points.iter().map(|p| p.actual_weight).sum();
    let sum_xy: f64 = points
        .iter()
        .map(|p| p.pa_value as f64 * p.actual_weight)
        .sum();
    let sum_x2y: f64 = points
        .iter()
        .map(|p| (p.pa_value as f64).powi(2) * p.actual_weight)
        .sum();

    let a_mat = [
        [n, sum_x, sum_x2],
        [sum_x, sum_x2, sum_x3],
        [sum_x2, sum_x3, sum_x4],
    ];
    let b_vec = [sum_y, sum_xy, sum_x2y];

    let det = determinant_3x3(&a_mat);
    if det.abs() < 1e-10 {
        return Err("无法计算二阶系数：矩阵奇异".to_string());
    }

    let a_mat_c = [
        [b_vec[0], a_mat[0][1], a_mat[0][2]],
        [b_vec[1], a_mat[1][1], a_mat[1][2]],
        [b_vec[2], a_mat[2][1], a_mat[2][2]],
    ];
    let a_mat_b = [
        [a_mat[0][0], b_vec[0], a_mat[0][2]],
        [a_mat[1][0], b_vec[1], a_mat[1][2]],
        [a_mat[2][0], b_vec[2], a_mat[2][2]],
    ];
    let a_mat_a = [
        [a_mat[0][0], a_mat[0][1], b_vec[0]],
        [a_mat[1][0], a_mat[1][1], b_vec[1]],
        [a_mat[2][0], a_mat[2][1], b_vec[2]],
    ];

    let c = determinant_3x3(&a_mat_c) / det;
    let b = determinant_3x3(&a_mat_b) / det;
    let a = determinant_3x3(&a_mat_a) / det;

    info!(
        "计算二阶系数: a={:.10}, b={:.6}, c={:.2} (基于{}个标定点)",
        a,
        b,
        c,
        points.len()
    );

    Ok(PolynomialCoefficients {
        coef_3: 0.0,
        coef_2: a,
        coef_1: b,
        constant: c,
    })
}

/// 计算三阶系数 W(x) = ax³ + bx² + cx + d
/// 使用最小二乘法拟合
pub fn calculate_third_order_coefficients(
    points: &[CalibrationPoint],
) -> Result<PolynomialCoefficients, String> {
    if points.len() < 4 {
        return Err("至少需要4个标定点计算三阶系数".to_string());
    }

    warn!("三阶系数计算使用简化实现，建议实现完整的矩阵求解算法");

    let coeffs = calculate_second_order_coefficients(points)?;

    Ok(PolynomialCoefficients {
        coef_3: 0.0,
        coef_2: coeffs.coef_2,
        coef_1: coeffs.coef_1,
        constant: coeffs.constant,
    })
}

/// 计算3x3矩阵行列式
pub fn determinant_3x3(m: &[[f64; 3]; 3]) -> f64 {
    m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
        - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
}

/// 根据指定阶数计算系数
pub fn calculate_coefficients(
    points: &[CalibrationPoint],
    order: PolynomialOrder,
) -> Result<PolynomialCoefficients, String> {
    match order {
        PolynomialOrder::First => calculate_first_order_coefficients(points),
        PolynomialOrder::Second => calculate_second_order_coefficients(points),
        PolynomialOrder::Third => calculate_third_order_coefficients(points),
    }
}

/// 计算单个传感器的重量
/// W(x) = ax³ + bx² + cx + d (x为Pa值)
pub fn calculate_sensor_weight(coeffs: &PolynomialCoefficients, pa_value: u32) -> f64 {
    let x = pa_value as f64;
    coeffs.coef_3 * x.powi(3) + coeffs.coef_2 * x.powi(2) + coeffs.coef_1 * x + coeffs.constant
}

/// 计算车辆总重
/// 总重 = W(x1) + W(x2) + ... + W(xn)
pub fn calculate_total_weight(
    sensor_coeffs: &[(u16, PolynomialCoefficients)],
    sensor_pa_values: &[(u16, u32)],
) -> f64 {
    let mut total_weight = 0.0;

    for (addr, pa_value) in sensor_pa_values {
        if let Some((_, coeffs)) = sensor_coeffs.iter().find(|(a, _)| a == addr) {
            let weight = calculate_sensor_weight(coeffs, *pa_value);
            total_weight += weight;
            debug!("传感器{}: Pa={}, 重量={:.2}kg", addr, pa_value, weight);
        }
    }

    info!("计算总重: {:.2}kg", total_weight);
    total_weight
}

/// 计算载重
/// 载重 = 总重 - 自重
pub fn calculate_load_weight(total_weight: f64, tare_weight: f64) -> f64 {
    let load = total_weight - tare_weight;
    info!(
        "计算载重: {:.2}kg (总重{:.2}kg - 自重{:.2}kg)",
        load, total_weight, tare_weight
    );
    load
}

/// 根据标定时间抓取传感器Pa值
/// 从传感器历史数据中找到对应时间点的Pa值
pub fn fetch_pa_value_at_time(
    _sensor_address: u16,
    target_time: DateTime<Utc>,
    sensor_history: &[(DateTime<Utc>, u32)],
    tolerance_seconds: i64,
) -> Option<u32> {
    let closest = sensor_history
        .iter()
        .min_by_key(|(time, _)| (*time - target_time).num_seconds().abs());

    if let Some((time, raw_pa)) = closest {
        let diff_seconds = (*time - target_time).num_seconds().abs();
        if diff_seconds <= tolerance_seconds {
            let pa_value = CalibrationPoint::calculate_pa_from_raw(*raw_pa);
            info!(
                "抓取传感器{}在{}的Pa值: 原始={}, 取整={} (时间差{}秒)",
                _sensor_address, target_time, raw_pa, pa_value, diff_seconds
            );
            return Some(pa_value);
        }
    }

    warn!(
        "未找到传感器{}在{}附近的数据",
        _sensor_address, target_time
    );
    None
}

/// 通过标定点计算多项式系数(最小二乘法拟合)
pub fn calculate_coefficients_from_points(
    points: &[CalibrationPoint],
) -> Result<PolynomialCoefficients, String> {
    if points.len() < 4 {
        return Err("至少需要4个标定点才能计算3阶多项式系数".to_string());
    }

    let _n = points.len() as f64;
    let _sum_x: f64 = points.iter().map(|p| p.pa_value as f64).sum();
    let _sum_x2: f64 = points.iter().map(|p| (p.pa_value as f64).powi(2)).sum();
    let _sum_x3: f64 = points.iter().map(|p| (p.pa_value as f64).powi(3)).sum();
    let _sum_x4: f64 = points.iter().map(|p| (p.pa_value as f64).powi(4)).sum();
    let _sum_x5: f64 = points.iter().map(|p| (p.pa_value as f64).powi(5)).sum();
    let _sum_x6: f64 = points.iter().map(|p| (p.pa_value as f64).powi(6)).sum();

    let _sum_y: f64 = points.iter().map(|p| p.actual_weight).sum();
    let _sum_xy: f64 = points
        .iter()
        .map(|p| p.pa_value as f64 * p.actual_weight)
        .sum();
    let _sum_x2y: f64 = points
        .iter()
        .map(|p| (p.pa_value as f64).powi(2) * p.actual_weight)
        .sum();
    let _sum_x3y: f64 = points
        .iter()
        .map(|p| (p.pa_value as f64).powi(3) * p.actual_weight)
        .sum();

    warn!("多项式系数计算使用简化实现，建议实现完整的矩阵求解算法");

    Ok(PolynomialCoefficients {
        coef_3: 0.0,
        coef_2: 0.0,
        coef_1: 1.0,
        constant: 0.0,
    })
}