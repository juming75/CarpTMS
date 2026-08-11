//! 载重标定数据类型定义

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// 多项式系数（3阶）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PolynomialCoefficients {
    pub coef_3: f64,
    pub coef_2: f64,
    pub coef_1: f64,
    pub constant: f64,
}

impl PolynomialCoefficients {
    /// 计算多项式值: y = coef_3 * x^3 + coef_2 * x^2 + coef_1 * x + constant
    pub fn calculate(&self, x: f64) -> f64 {
        self.coef_3 * x.powi(3) + self.coef_2 * x.powi(2) + self.coef_1 * x + self.constant
    }
}

impl Default for PolynomialCoefficients {
    fn default() -> Self {
        Self {
            coef_3: 0.0,
            coef_2: 0.0,
            coef_1: 1.0,
            constant: 0.0,
        }
    }
}

/// 分段系数（转折前/后）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SegmentCoefficients {
    pub before_turning: PolynomialCoefficients,
    pub after_turning: PolynomialCoefficients,
    pub turning_point: f64,
}

impl Default for SegmentCoefficients {
    fn default() -> Self {
        Self {
            before_turning: PolynomialCoefficients::default(),
            after_turning: PolynomialCoefficients::default(),
            turning_point: 50000.0,
        }
    }
}

/// 标定点数据参数（简化版）
#[derive(Debug, Clone)]
pub struct CalibrationPointParams {
    pub plate_number: String,
    pub axle_number: u8,
    pub is_left_wheel: bool,
    pub pa_value: u32,
    pub actual_weight: f64,
    pub temperature: f64,
    pub load_percentage: u8,
}

/// 标定点数据参数（完整版，带标定时间）
#[derive(Debug, Clone)]
pub struct CalibrationPointWithTimeParams {
    pub plate_number: String,
    pub axle_number: u8,
    pub is_left_wheel: bool,
    pub calibration_time: DateTime<Utc>,
    pub pa_raw: u32,
    pub actual_weight: f64,
    pub temperature: f64,
    pub load_percentage: u8,
}

/// 轴传感器系数（左右轮）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AxleSensorCoefficients {
    pub axle_number: u8,
    pub left_wheel: SegmentCoefficients,
    pub right_wheel: SegmentCoefficients,
}

/// 传感器标定参数
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SensorCalibration {
    pub sensor_address: u16,
    pub sensor_name: String,
    pub axle_number: u8,
    pub is_left_wheel: bool,
    pub coefficients: SegmentCoefficients,
    pub calibration_date: DateTime<Utc>,
    pub is_calibrated: bool,
}

/// 车辆标定表
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VehicleCalibrationTable {
    pub vehicle_id: String,
    pub plate_number: String,
    pub rated_total_weight: f64,
    pub tare_weight: f64,
    pub axle_count: u8,
    pub sensor_calibrations: HashMap<u16, SensorCalibration>,
    pub axle_coefficients: HashMap<u8, AxleSensorCoefficients>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// 标定点数据(用于计算系数)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CalibrationPoint {
    pub sensor_address: u16,
    pub calibration_time: DateTime<Utc>,
    pub actual_weight: f64,
    pub pa_value: u32,
    pub pa_raw: u32,
    pub temperature: f64,
    pub load_percentage: u8,
    pub is_manual: bool,
    pub record_time: DateTime<Utc>,
}

impl CalibrationPoint {
    pub fn calculate_pa_from_raw(raw_pa: u32) -> u32 {
        (raw_pa as f64 / 100.0).round() as u32
    }

    pub fn set_pa_auto(&mut self, raw_pa: u32) {
        self.pa_raw = raw_pa;
        self.pa_value = Self::calculate_pa_from_raw(raw_pa);
        self.is_manual = false;
    }

    pub fn set_pa_manual(&mut self, pa_value: u32) {
        self.pa_value = pa_value;
        self.is_manual = true;
    }
}

/// 多项式阶数
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PolynomialOrder {
    First = 1,
    Second = 2,
    Third = 3,
}

impl PolynomialOrder {
    pub fn as_str(&self) -> &'static str {
        match self {
            PolynomialOrder::First => "一阶",
            PolynomialOrder::Second => "二阶",
            PolynomialOrder::Third => "三阶",
        }
    }

    pub fn required_points(&self) -> usize {
        match self {
            PolynomialOrder::First => 2,
            PolynomialOrder::Second => 3,
            PolynomialOrder::Third => 4,
        }
    }
}

/// 标定阶段
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CalibrationStage {
    Empty = 0,
    Load25 = 25,
    Load50 = 50,
    Load75 = 75,
    Load100 = 100,
    Additional = 255,
}

impl CalibrationStage {
    pub fn from_percentage(pct: u8) -> Self {
        match pct {
            0 => CalibrationStage::Empty,
            25 => CalibrationStage::Load25,
            50 => CalibrationStage::Load50,
            75 => CalibrationStage::Load75,
            100 => CalibrationStage::Load100,
            _ => CalibrationStage::Additional,
        }
    }

    pub fn as_percentage(&self) -> u8 {
        match self {
            CalibrationStage::Empty => 0,
            CalibrationStage::Load25 => 25,
            CalibrationStage::Load50 => 50,
            CalibrationStage::Load75 => 75,
            CalibrationStage::Load100 => 100,
            CalibrationStage::Additional => 255,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            CalibrationStage::Empty => "空车轮重",
            CalibrationStage::Load25 => "25%满载",
            CalibrationStage::Load50 => "50%满载",
            CalibrationStage::Load75 => "75%满载",
            CalibrationStage::Load100 => "100%满载",
            CalibrationStage::Additional => "增补数据",
        }
    }
}

/// 轮子标定记录(单轮)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WheelCalibrationRecord {
    pub sensor_address: u16,
    pub wheel_position: String,
    pub calibration_points: Vec<CalibrationPoint>,
    pub calculated_coefficients: Option<SegmentCoefficients>,
}

/// 轴标定记录(左右轮)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AxleCalibrationRecord {
    pub axle_number: u8,
    pub left_wheel: WheelCalibrationRecord,
    pub right_wheel: WheelCalibrationRecord,
}

/// 车辆完整标定表
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VehicleCalibrationSheet {
    pub plate_number: String,
    pub rated_total_weight: f64,
    pub tare_weight: f64,
    pub axle_count: u8,
    pub axle_records: HashMap<u8, AxleCalibrationRecord>,
    pub is_completed: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// 标定进度报告
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CalibrationProgress {
    pub plate_number: String,
    pub axle_count: u8,
    pub total_wheels: u8,
    pub completed_wheels: u8,
    pub total_calibration_points: usize,
    pub is_completed: bool,
}

/// 载重计算结果
#[derive(Debug, Clone)]
pub struct WeightCalculationResult {
    pub sensor_address: u16,
    pub sensor_name: String,
    pub ad_value: u32,
    pub raw_weight: f64,
    pub calibrated_weight: f64,
    pub temperature: f64,
}

/// 车辆总重计算结果
#[derive(Debug, Clone)]
pub struct VehicleWeightResult {
    pub plate_number: String,
    pub timestamp: DateTime<Utc>,
    pub sensor_weights: Vec<WeightCalculationResult>,
    pub total_sensor_weight: f64,
    pub total_weight: f64,
    pub load_weight: f64,
    pub rated_total_weight: f64,
    pub overload: bool,
    pub overload_amount: f64,
}
