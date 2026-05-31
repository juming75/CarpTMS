//! 载重标定服务
//!
//! 提供标定表管理、传感器系数计算、重量计算等功能

use chrono::Utc;
use std::collections::HashMap;
use tracing::{info, warn};

use super::math::*;
use super::types::*;

pub struct WeightCalibrationService {
    calibration_tables: HashMap<String, VehicleCalibrationTable>,
    calibration_sheets: HashMap<String, VehicleCalibrationSheet>,
}

impl WeightCalibrationService {
    pub fn new() -> Self {
        Self {
            calibration_tables: HashMap::new(),
            calibration_sheets: HashMap::new(),
        }
    }

    // ==================== 新版标定表管理 ====================

    /// 创建新的标定表
    pub fn create_calibration_sheet(
        &mut self,
        plate_number: &str,
        rated_total_weight: f64,
        tare_weight: f64,
        axle_count: u8,
    ) -> Result<&VehicleCalibrationSheet, String> {
        if axle_count == 0 || axle_count > 6 {
            return Err("轴数必须在1-6之间".to_string());
        }

        let mut axle_records = HashMap::new();

        for axle_num in 1..=axle_count {
            let left_addr = 3754 + axle_num as u16 * 2;
            let right_addr = 3779 + axle_num as u16;

            let axle_record = AxleCalibrationRecord {
                axle_number: axle_num,
                left_wheel: WheelCalibrationRecord {
                    sensor_address: left_addr,
                    wheel_position: format!("左{}轮", axle_num),
                    calibration_points: Vec::new(),
                    calculated_coefficients: None,
                },
                right_wheel: WheelCalibrationRecord {
                    sensor_address: right_addr,
                    wheel_position: format!("右{}轮", axle_num),
                    calibration_points: Vec::new(),
                    calculated_coefficients: None,
                },
            };
            axle_records.insert(axle_num, axle_record);
        }

        let sheet = VehicleCalibrationSheet {
            plate_number: plate_number.to_string(),
            rated_total_weight,
            tare_weight,
            axle_count,
            axle_records,
            is_completed: false,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        };

        self.calibration_sheets
            .insert(plate_number.to_string(), sheet);
        info!(
            "创建车辆标定表: {}, 轴数: {}, 额定总重: {}kg",
            plate_number, axle_count, rated_total_weight
        );

        self.calibration_sheets
            .get(plate_number)
            .ok_or_else(|| format!("标定表不存在: {}", plate_number))
    }

    /// 添加标定点数据（简化版）
    pub fn add_calibration_point(&mut self, params: CalibrationPointParams) -> Result<(), String> {
        let sheet = self
            .calibration_sheets
            .get_mut(&params.plate_number)
            .ok_or_else(|| format!("标定表不存在: {}", params.plate_number))?;

        let axle_record = sheet
            .axle_records
            .get_mut(&params.axle_number)
            .ok_or_else(|| format!("轴号不存在: {}", params.axle_number))?;

        let wheel_record = if params.is_left_wheel {
            &mut axle_record.left_wheel
        } else {
            &mut axle_record.right_wheel
        };

        let sensor_address = wheel_record.sensor_address;

        if let Some(existing) = wheel_record
            .calibration_points
            .iter_mut()
            .find(|p| p.load_percentage == params.load_percentage)
        {
            existing.pa_value = params.pa_value;
            existing.pa_raw = params.pa_value * 100;
            existing.actual_weight = params.actual_weight;
            existing.temperature = params.temperature;
            existing.record_time = Utc::now();
            existing.is_manual = true;
            info!(
                "更新标定点: {} 轴{} {}%负载 Pa={}",
                params.plate_number, params.axle_number, params.load_percentage, params.pa_value
            );
        } else {
            let point = CalibrationPoint {
                sensor_address,
                calibration_time: Utc::now(),
                actual_weight: params.actual_weight,
                pa_value: params.pa_value,
                pa_raw: params.pa_value * 100,
                temperature: params.temperature,
                load_percentage: params.load_percentage,
                is_manual: true,
                record_time: Utc::now(),
            };
            wheel_record.calibration_points.push(point);
            info!(
                "添加标定点: {} 轴{} {}%负载 Pa={}",
                params.plate_number, params.axle_number, params.load_percentage, params.pa_value
            );
        }

        sheet.updated_at = Utc::now();
        Ok(())
    }

    /// 添加标定点数据（完整版，带标定时间）
    pub fn add_calibration_point_with_time(
        &mut self,
        params: CalibrationPointWithTimeParams,
    ) -> Result<(), String> {
        let sheet = self
            .calibration_sheets
            .get_mut(&params.plate_number)
            .ok_or_else(|| format!("标定表不存在: {}", params.plate_number))?;

        let axle_record = sheet
            .axle_records
            .get_mut(&params.axle_number)
            .ok_or_else(|| format!("轴号不存在: {}", params.axle_number))?;

        let wheel_record = if params.is_left_wheel {
            &mut axle_record.left_wheel
        } else {
            &mut axle_record.right_wheel
        };

        let sensor_address = wheel_record.sensor_address;
        let pa_value = CalibrationPoint::calculate_pa_from_raw(params.pa_raw);

        if let Some(existing) = wheel_record
            .calibration_points
            .iter_mut()
            .find(|p| p.load_percentage == params.load_percentage)
        {
            existing.calibration_time = params.calibration_time;
            existing.pa_raw = params.pa_raw;
            existing.pa_value = pa_value;
            existing.actual_weight = params.actual_weight;
            existing.temperature = params.temperature;
            existing.record_time = Utc::now();
            existing.is_manual = false;
            info!(
                "更新标定点: {} 轴{} {}%负载 原始Pa={} 取整Pa={}",
                params.plate_number,
                params.axle_number,
                params.load_percentage,
                params.pa_raw,
                pa_value
            );
        } else {
            let point = CalibrationPoint {
                sensor_address,
                calibration_time: params.calibration_time,
                actual_weight: params.actual_weight,
                pa_value,
                pa_raw: params.pa_raw,
                temperature: params.temperature,
                load_percentage: params.load_percentage,
                is_manual: false,
                record_time: Utc::now(),
            };
            wheel_record.calibration_points.push(point);
            info!(
                "添加标定点: {} 轴{} {}%负载 原始Pa={} 取整Pa={}",
                params.plate_number,
                params.axle_number,
                params.load_percentage,
                params.pa_raw,
                pa_value
            );
        }

        sheet.updated_at = Utc::now();
        Ok(())
    }

    /// 获取标定表
    pub fn get_calibration_sheet(&self, plate_number: &str) -> Option<&VehicleCalibrationSheet> {
        self.calibration_sheets.get(plate_number)
    }

    /// 获取所有标定表
    pub fn get_all_sheets(&self) -> &HashMap<String, VehicleCalibrationSheet> {
        &self.calibration_sheets
    }

    /// 检查标定是否完成
    pub fn check_calibration_complete(&self, plate_number: &str) -> bool {
        if let Some(sheet) = self.calibration_sheets.get(plate_number) {
            for axle_num in 1..=sheet.axle_count {
                if let Some(axle) = sheet.axle_records.get(&axle_num) {
                    if axle.left_wheel.calibration_points.len() < 2 {
                        return false;
                    }
                    if axle.right_wheel.calibration_points.len() < 2 {
                        return false;
                    }
                }
            }
            true
        } else {
            false
        }
    }

    /// 计算并更新传感器系数
    pub fn calculate_sensor_coefficients(
        &mut self,
        plate_number: &str,
        axle_number: u8,
        is_left_wheel: bool,
        turning_point: f64,
    ) -> Result<SegmentCoefficients, String> {
        let sheet = self
            .calibration_sheets
            .get(plate_number)
            .ok_or_else(|| format!("标定表不存在: {}", plate_number))?;

        let axle_record = sheet
            .axle_records
            .get(&axle_number)
            .ok_or_else(|| format!("轴号不存在: {}", axle_number))?;

        let wheel_record = if is_left_wheel {
            &axle_record.left_wheel
        } else {
            &axle_record.right_wheel
        };

        if wheel_record.calibration_points.len() < 4 {
            return Err("至少需要4个标定点才能计算系数".to_string());
        }

        let mut points: Vec<_> = wheel_record.calibration_points.clone();
        points.sort_by_key(|a| a.pa_value);

        let before_turning: Vec<_> = points
            .iter()
            .filter(|p| (p.pa_value as f64) < turning_point)
            .cloned()
            .collect();

        let after_turning: Vec<_> = points
            .iter()
            .filter(|p| (p.pa_value as f64) >= turning_point)
            .cloned()
            .collect();

        let before_coeffs = if before_turning.len() >= 2 {
            calculate_first_order_coefficients(&before_turning)?
        } else {
            PolynomialCoefficients::default()
        };

        let after_coeffs = if after_turning.len() >= 2 {
            calculate_first_order_coefficients(&after_turning)?
        } else {
            PolynomialCoefficients::default()
        };

        let segment_coeffs = SegmentCoefficients {
            before_turning: before_coeffs,
            after_turning: after_coeffs,
            turning_point,
        };

        let sheet = self
            .calibration_sheets
            .get_mut(plate_number)
            .ok_or_else(|| format!("标定表不存在: {}", plate_number))?;
        let axle = sheet
            .axle_records
            .get_mut(&axle_number)
            .ok_or_else(|| format!("轴号不存在: {}", axle_number))?;
        let wheel = if is_left_wheel {
            &mut axle.left_wheel
        } else {
            &mut axle.right_wheel
        };
        wheel.calculated_coefficients = Some(segment_coeffs.clone());
        sheet.updated_at = Utc::now();

        info!(
            "计算传感器系数完成: {} 轴{} {} 转折点={}",
            plate_number,
            axle_number,
            if is_left_wheel { "左轮" } else { "右轮" },
            turning_point
        );

        Ok(segment_coeffs)
    }

    /// 为车辆所有传感器生成系数(默认一阶)
    pub fn generate_vehicle_coefficients(
        &mut self,
        plate_number: &str,
        order: PolynomialOrder,
    ) -> Result<HashMap<u16, PolynomialCoefficients>, String> {
        let sheet = self
            .calibration_sheets
            .get(plate_number)
            .ok_or_else(|| format!("标定表不存在: {}", plate_number))?;

        let mut coefficients = HashMap::new();

        for axle_num in 1..=sheet.axle_count {
            if let Some(axle) = sheet.axle_records.get(&axle_num) {
                if axle.left_wheel.calibration_points.len() >= order.required_points() {
                    let coeffs =
                        calculate_coefficients(&axle.left_wheel.calibration_points, order)?;
                    coefficients.insert(axle.left_wheel.sensor_address, coeffs);
                }

                if axle.right_wheel.calibration_points.len() >= order.required_points() {
                    let coeffs =
                        calculate_coefficients(&axle.right_wheel.calibration_points, order)?;
                    coefficients.insert(axle.right_wheel.sensor_address, coeffs);
                }
            }
        }

        info!(
            "为{}生成{}系数完成，共{}个传感器",
            plate_number,
            order.as_str(),
            coefficients.len()
        );

        Ok(coefficients)
    }

    /// 获取标定进度报告
    pub fn get_calibration_progress(&self, plate_number: &str) -> Option<CalibrationProgress> {
        let sheet = self.calibration_sheets.get(plate_number)?;

        let mut total_points = 0;
        let mut completed_wheels = 0;
        let mut total_wheels = 0;

        for axle_num in 1..=sheet.axle_count {
            if let Some(axle) = sheet.axle_records.get(&axle_num) {
                total_wheels += 2;

                let left_points = axle.left_wheel.calibration_points.len();
                total_points += left_points;
                if left_points >= 2 {
                    completed_wheels += 1;
                }

                let right_points = axle.right_wheel.calibration_points.len();
                total_points += right_points;
                if right_points >= 2 {
                    completed_wheels += 1;
                }
            }
        }

        Some(CalibrationProgress {
            plate_number: plate_number.to_string(),
            axle_count: sheet.axle_count,
            total_wheels,
            completed_wheels,
            total_calibration_points: total_points,
            is_completed: completed_wheels == total_wheels,
        })
    }

    // ==================== 旧版标定表管理 ====================

    /// 创建或更新车辆标定表
    pub fn create_calibration_table(
        &mut self,
        plate_number: &str,
        rated_total_weight: f64,
        tare_weight: f64,
        axle_count: u8,
    ) -> VehicleCalibrationTable {
        let table = VehicleCalibrationTable {
            vehicle_id: format!("V{}", plate_number),
            plate_number: plate_number.to_string(),
            rated_total_weight,
            tare_weight,
            axle_count,
            sensor_calibrations: HashMap::new(),
            axle_coefficients: HashMap::new(),
            created_at: Utc::now(),
            updated_at: Utc::now(),
        };

        self.calibration_tables
            .insert(plate_number.to_string(), table.clone());
        info!(
            "创建车辆标定表: {}, 额定总重: {}kg",
            plate_number, rated_total_weight
        );
        table
    }

    /// 添加传感器标定参数
    pub fn add_sensor_calibration(
        &mut self,
        plate_number: &str,
        sensor_address: u16,
        sensor_name: &str,
        axle_number: u8,
        is_left_wheel: bool,
        coefficients: SegmentCoefficients,
    ) -> Result<(), String> {
        if let Some(table) = self.calibration_tables.get_mut(plate_number) {
            let calibration = SensorCalibration {
                sensor_address,
                sensor_name: sensor_name.to_string(),
                axle_number,
                is_left_wheel,
                coefficients,
                calibration_date: Utc::now(),
                is_calibrated: true,
            };

            table
                .sensor_calibrations
                .insert(sensor_address, calibration);
            table.updated_at = Utc::now();

            info!(
                "添加传感器标定: 车辆={}, 传感器={}, 地址={}",
                plate_number, sensor_name, sensor_address
            );
            Ok(())
        } else {
            Err(format!("车辆标定表不存在: {}", plate_number))
        }
    }

    /// 计算车辆总重(旧版)
    pub fn calculate_vehicle_weight_old(
        &self,
        plate_number: &str,
        sensor_data: &[(u16, u32, f64)],
    ) -> Option<VehicleWeightResult> {
        let table = self.calibration_tables.get(plate_number)?;
        let mut sensor_weights = Vec::new();
        let mut total_sensor_weight = 0.0;

        for (address, ad_value, temperature) in sensor_data {
            if let Some(calibration) = table.sensor_calibrations.get(address) {
                let x = *ad_value as f64;
                let coeffs = &calibration.coefficients;
                let calibrated_weight = if x < coeffs.turning_point {
                    coeffs.before_turning.calculate(x)
                } else {
                    coeffs.after_turning.calculate(x)
                };

                let result = WeightCalculationResult {
                    sensor_address: *address,
                    sensor_name: calibration.sensor_name.clone(),
                    ad_value: *ad_value,
                    raw_weight: *ad_value as f64,
                    calibrated_weight,
                    temperature: *temperature,
                };

                total_sensor_weight += calibrated_weight;
                sensor_weights.push(result);
            } else {
                warn!("传感器未标定: 车辆={}, 地址={}", plate_number, address);
            }
        }

        let total_weight = total_sensor_weight;
        let load_weight = total_weight - table.tare_weight;
        let overload = total_weight > table.rated_total_weight;
        let overload_amount = if overload {
            total_weight - table.rated_total_weight
        } else {
            0.0
        };

        Some(VehicleWeightResult {
            plate_number: plate_number.to_string(),
            timestamp: Utc::now(),
            sensor_weights,
            total_sensor_weight,
            total_weight,
            load_weight,
            rated_total_weight: table.rated_total_weight,
            overload,
            overload_amount,
        })
    }

    /// 获取车辆标定表
    pub fn get_calibration_table(&self, plate_number: &str) -> Option<&VehicleCalibrationTable> {
        self.calibration_tables.get(plate_number)
    }

    /// 获取所有标定表
    pub fn get_all_tables(&self) -> &HashMap<String, VehicleCalibrationTable> {
        &self.calibration_tables
    }
}

impl Default for WeightCalibrationService {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    #[test]
    fn test_polynomial_calculation() {
        let coeffs = PolynomialCoefficients {
            coef_3: 0.0,
            coef_2: 0.0,
            coef_1: 0.1,
            constant: 0.0,
        };

        assert_eq!(coeffs.calculate(100.0), 10.0);
        assert_eq!(coeffs.calculate(50000.0), 5000.0);
    }

    #[test]
    fn test_segment_coefficients() {
        let segment = SegmentCoefficients {
            before_turning: PolynomialCoefficients {
                coef_3: 0.0,
                coef_2: 0.0,
                coef_1: 0.1,
                constant: 0.0,
            },
            after_turning: PolynomialCoefficients {
                coef_3: 0.0,
                coef_2: 0.0,
                coef_1: 0.08,
                constant: 1000.0,
            },
            turning_point: 50000.0,
        };

        let x1 = 40000.0;
        let y1 = if x1 < segment.turning_point {
            segment.before_turning.calculate(x1)
        } else {
            segment.after_turning.calculate(x1)
        };
        assert_eq!(y1, 4000.0);

        let x2 = 60000.0;
        let y2 = if x2 < segment.turning_point {
            segment.before_turning.calculate(x2)
        } else {
            segment.after_turning.calculate(x2)
        };
        assert_eq!(y2, 5800.0);
    }

    #[test]
    fn test_calibration_sheet() {
        let mut service = WeightCalibrationService::new();

        let sheet = service
            .create_calibration_sheet(
                "川J53757",
                32000.0,
                12000.0,
                2,
            )
            .expect("Calibration sheet creation should succeed");

        assert_eq!(sheet.axle_count, 2);
        assert_eq!(sheet.axle_records.len(), 2);

        service
            .add_calibration_point(CalibrationPointParams {
                plate_number: "川J53757".to_string(),
                axle_number: 1,
                is_left_wheel: true,
                pa_value: 581,
                actual_weight: 0.0,
                temperature: 14.11,
                load_percentage: 0,
            })
            .expect("Adding calibration point should succeed");

        service
            .add_calibration_point(CalibrationPointParams {
                plate_number: "川J53757".to_string(),
                axle_number: 1,
                is_left_wheel: false,
                pa_value: 574,
                actual_weight: 0.0,
                temperature: 14.11,
                load_percentage: 0,
            })
            .expect("Adding calibration point should succeed");

        service
            .add_calibration_point(CalibrationPointParams {
                plate_number: "川J53757".to_string(),
                axle_number: 1,
                is_left_wheel: true,
                pa_value: 700,
                actual_weight: 8000.0,
                temperature: 15.0,
                load_percentage: 100,
            })
            .expect("Adding calibration point should succeed");

        service
            .add_calibration_point(CalibrationPointParams {
                plate_number: "川J53757".to_string(),
                axle_number: 1,
                is_left_wheel: false,
                pa_value: 690,
                actual_weight: 8000.0,
                temperature: 15.0,
                load_percentage: 100,
            })
            .expect("Adding calibration point should succeed");

        let progress = service.get_calibration_progress("川J53757").expect("Calibration progress should exist");
        println!("标定进度: {:?}", progress);
        assert_eq!(progress.total_wheels, 4);
        assert_eq!(progress.total_calibration_points, 4);

        let coeffs = service
            .generate_vehicle_coefficients("川J53757", PolynomialOrder::First)
            .expect("Coefficient generation should succeed");
        println!("生成的一阶系数: {:?}", coeffs);
        assert_eq!(coeffs.len(), 2);

        let left_addr = service
            .get_calibration_sheet("川J53757")
            .and_then(|s| s.axle_records.get(&1))
            .map(|a| a.left_wheel.sensor_address)
            .expect("Left wheel sensor address should exist");
        let right_addr = service
            .get_calibration_sheet("川J53757")
            .and_then(|s| s.axle_records.get(&1))
            .map(|a| a.right_wheel.sensor_address)
            .expect("Right wheel sensor address should exist");

        let sensor_coeffs: Vec<_> = coeffs.iter().map(|(addr, c)| (*addr, c.clone())).collect();
        let sensor_pa = vec![
            (left_addr, 650),
            (right_addr, 640),
        ];
        let total_weight =
            calculate_total_weight(&sensor_coeffs, &sensor_pa);
        println!("计算总重: {:.2}kg", total_weight);

        let load = calculate_load_weight(total_weight, 12000.0);
        println!("计算载重: {:.2}kg", load);
    }

    #[test]
    fn test_first_order_coefficient_calculation() {
        let points = vec![
            CalibrationPoint {
                sensor_address: 3756,
                calibration_time: Utc::now(),
                actual_weight: 0.0,
                pa_value: 581,
                pa_raw: 58100,
                temperature: 14.11,
                load_percentage: 0,
                is_manual: false,
                record_time: Utc::now(),
            },
            CalibrationPoint {
                sensor_address: 3756,
                calibration_time: Utc::now(),
                actual_weight: 8000.0,
                pa_value: 700,
                pa_raw: 70000,
                temperature: 15.0,
                load_percentage: 100,
                is_manual: false,
                record_time: Utc::now(),
            },
        ];

        let coeffs = calculate_first_order_coefficients(&points).expect("First order coefficient calculation should succeed");
        println!("一阶系数: a={:.6}, b={:.2}", coeffs.coef_1, coeffs.constant);

        assert!(coeffs.coef_1 > 0.0);

        let weight_at_640 = coeffs.calculate(640.0);
        println!("Pa=640时重量: {:.2}kg", weight_at_640);
        assert!(weight_at_640 > 0.0 && weight_at_640 < 8000.0);
    }

    #[test]
    fn test_pa_value_calculation() {
        assert_eq!(CalibrationPoint::calculate_pa_from_raw(58100), 581);
        assert_eq!(CalibrationPoint::calculate_pa_from_raw(57356), 574);
        assert_eq!(CalibrationPoint::calculate_pa_from_raw(50000), 500);
        assert_eq!(CalibrationPoint::calculate_pa_from_raw(49999), 500);
    }

    #[test]
    fn test_weight_calculation_formula() {
        let coeffs1 = PolynomialCoefficients {
            coef_3: 0.0,
            coef_2: 0.0,
            coef_1: 67.23,
            constant: -39060.0,
        };

        let coeffs2 = PolynomialCoefficients {
            coef_3: 0.0,
            coef_2: 0.0,
            coef_1: 68.0,
            constant: -39000.0,
        };

        let pa1 = 640u32;
        let pa2 = 650u32;

        let weight1 = calculate_sensor_weight(&coeffs1, pa1);
        let weight2 = calculate_sensor_weight(&coeffs2, pa2);

        println!("传感器1 (Pa={}): {:.2}kg", pa1, weight1);
        println!("传感器2 (Pa={}): {:.2}kg", pa2, weight2);

        let total = weight1 + weight2;
        println!("总重: {:.2}kg", total);

        let tare = 12000.0;
        let load = calculate_load_weight(total, tare);
        println!("载重: {:.2}kg", load);

        assert!(total > 0.0);
        assert!(load < total);
    }
}