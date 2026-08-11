//! JT808 传感器/称重标定领域模型
//!
//! 包含传感器类型、标定参数、板簧重量模型、车辆校准配置等，
//! 与 JT808 帧解析逻辑无关，属于独立的称重传感器领域。

use chrono::{DateTime, Utc};

/// 传感器类型
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SensorType {
    /// 液压传感器(如SJ-1000)
    /// - 精度:2位小数
    /// - 压力值需要 /100 转换为实际值
    Hydraulic,

    /// 电感传感器
    /// - 精度:根据厂家不同(通常1-3位小数)
    Inductive,

    /// 应变片传感器
    /// - 精度:根据厂家不同(通常1-3位小数)
    StrainGauge,

    /// 其他类型
    Other,
}

impl SensorType {
    /// 获取传感器类型的精度(小数位数)
    pub fn precision(&self) -> u32 {
        match self {
            SensorType::Hydraulic => 2,   // 2位小数,如SJ-1000
            SensorType::Inductive => 1,   // 默认1位小数
            SensorType::StrainGauge => 1, // 默认1位小数
            SensorType::Other => 2,       // 默认2位小数
        }
    }

    /// 获取除数(用于将原始值转换为实际值)
    /// 例如:2位小数 -> /100,1位小数 -> /10
    pub fn divisor(&self) -> f64 {
        10f64.powi(self.precision() as i32)
    }

    /// 获取传感器类型名称
    pub fn name(&self) -> &'static str {
        match self {
            SensorType::Hydraulic => "液压传感器",
            SensorType::Inductive => "电感传感器",
            SensorType::StrainGauge => "应变片传感器",
            SensorType::Other => "其他传感器",
        }
    }
}

/// 传感器标定参数(每个传感器独立标定)
#[derive(Debug, Clone)]
pub struct SensorCalibration {
    pub address: u16,                            // 传感器编号
    pub sensor_type: SensorType,                 // 传感器类型
    pub pressure_coefficient: f64,               // 压力系数
    pub initial_value: f64,                      // 初始值/零点值
    pub calibration_date: Option<DateTime<Utc>>, // 标定日期
}

impl SensorCalibration {
    /// 创建液压传感器校准参数(如SJ-1000)
    pub fn hydraulic(address: u16, coefficient: f64, initial_value: f64) -> Self {
        Self {
            address,
            sensor_type: SensorType::Hydraulic,
            pressure_coefficient: coefficient,
            initial_value,
            calibration_date: Some(Utc::now()),
        }
    }

    /// 创建电感传感器校准参数
    pub fn inductive(address: u16, coefficient: f64, initial_value: f64) -> Self {
        Self {
            address,
            sensor_type: SensorType::Inductive,
            pressure_coefficient: coefficient,
            initial_value,
            calibration_date: Some(Utc::now()),
        }
    }

    /// 创建应变片传感器校准参数
    pub fn strain_gauge(address: u16, coefficient: f64, initial_value: f64) -> Self {
        Self {
            address,
            sensor_type: SensorType::StrainGauge,
            pressure_coefficient: coefficient,
            initial_value,
            calibration_date: Some(Utc::now()),
        }
    }

    /// 计算实际重量(根据传感器类型自动处理精度)
    ///
    /// 公式: 重量 = (P / 精度除数) * 压力系数 + 初始值
    ///
    /// 例如:
    /// - SJ-1000液压传感器:P=62324,精度2位 -> 623.24
    /// - 电感传感器:P=62324,精度1位 -> 6232.4
    pub fn calculate_weight(&self, pressure: u32) -> f64 {
        let divisor = self.sensor_type.divisor();
        (pressure as f64 / divisor) * self.pressure_coefficient + self.initial_value
    }

    /// 将原始压力值转换为实际压力值(根据传感器精度)
    ///
    /// 例如:
    /// - SJ-1000液压传感器:62324 -> 623.24
    /// - 电感传感器:62324 -> 6232.4
    pub fn raw_to_pressure(&self, raw_pressure: u32) -> f64 {
        raw_pressure as f64 / self.sensor_type.divisor()
    }
}

/// 板簧重量计算模型
///
/// 理论基础:
/// - 单层板簧:y(x) = ax + b,其中x为弹簧形变(等同于传感器压力)
/// - 多层板簧:带转折点的一阶函数
/// - 老化板簧:二阶或三阶函数
///
/// 注意:此模型支持不同类型的传感器(液压/电感/应变片),
/// 通过sensor_type自动处理不同的精度要求
#[derive(Debug, Clone)]
pub enum LeafSpringModel {
    /// 线性模型(单层板簧)
    /// 公式: 重量 = (压力 - 零点) / 精度除数 × 系数 + 常数
    Linear {
        sensor_type: SensorType, // 传感器类型(决定精度)
        zero_point: f64,         // 零点压力值
        coefficient: f64,        // 校准系数
        constant: f64,           // 压力常数
    },

    /// 分段线性模型(多层板簧,带转折点)
    /// 公式: 重量 = (压力 - 零点) / 精度除数 × 系数 + 常数(根据压力范围选择不同系数)
    PiecewiseLinear {
        sensor_type: SensorType,      // 传感器类型(决定精度)
        zero_point: f64,              // 零点压力值
        segments: Vec<LinearSegment>, // 分段线性区间
    },

    /// 二阶多项式模型(老化板簧)
    /// 公式: 重量 = a×x² + b×x + c,其中x = (压力-零点)/精度除数
    Quadratic {
        sensor_type: SensorType, // 传感器类型(决定精度)
        zero_point: f64,         // 零点压力值
        a: f64,                  // 二次项系数
        b: f64,                  // 一次项系数
        c: f64,                  // 常数项
    },

    /// 三阶多项式模型(严重老化板簧)
    /// 公式: 重量 = a×x³ + b×x² + c×x + d,其中x = (压力-零点)/精度除数
    Cubic {
        sensor_type: SensorType, // 传感器类型(决定精度)
        zero_point: f64,         // 零点压力值
        a: f64,                  // 三次项系数
        b: f64,                  // 二次项系数
        c: f64,                  // 一次项系数
        d: f64,                  // 常数项
    },
}

/// 线性分段区间
#[derive(Debug, Clone)]
pub struct LinearSegment {
    pub pressure_min: f64, // 压力范围最小值
    pub pressure_max: f64, // 压力范围最大值
    pub coefficient: f64,  // 该区间校准系数
    pub constant: f64,     // 该区间常数
}

impl LeafSpringModel {
    /// 创建单层板簧线性模型(液压传感器SJ-1000,2位小数)
    pub fn linear_hydraulic(zero_point: f64, coefficient: f64, constant: f64) -> Self {
        LeafSpringModel::Linear {
            sensor_type: SensorType::Hydraulic,
            zero_point,
            coefficient,
            constant,
        }
    }

    /// 创建单层板簧线性模型(电感传感器,1位小数)
    pub fn linear_inductive(zero_point: f64, coefficient: f64, constant: f64) -> Self {
        LeafSpringModel::Linear {
            sensor_type: SensorType::Inductive,
            zero_point,
            coefficient,
            constant,
        }
    }

    /// 创建单层板簧线性模型(应变片传感器,1位小数)
    pub fn linear_strain_gauge(zero_point: f64, coefficient: f64, constant: f64) -> Self {
        LeafSpringModel::Linear {
            sensor_type: SensorType::StrainGauge,
            zero_point,
            coefficient,
            constant,
        }
    }

    /// 创建单层板簧线性模型(指定传感器类型)
    pub fn linear(
        sensor_type: SensorType,
        zero_point: f64,
        coefficient: f64,
        constant: f64,
    ) -> Self {
        LeafSpringModel::Linear {
            sensor_type,
            zero_point,
            coefficient,
            constant,
        }
    }

    /// 创建多层板簧分段线性模型
    pub fn piecewise_linear(
        sensor_type: SensorType,
        zero_point: f64,
        segments: Vec<LinearSegment>,
    ) -> Self {
        LeafSpringModel::PiecewiseLinear {
            sensor_type,
            zero_point,
            segments,
        }
    }

    /// 创建老化板簧二阶模型
    pub fn quadratic(sensor_type: SensorType, zero_point: f64, a: f64, b: f64, c: f64) -> Self {
        LeafSpringModel::Quadratic {
            sensor_type,
            zero_point,
            a,
            b,
            c,
        }
    }

    /// 创建严重老化板簧三阶模型
    pub fn cubic(sensor_type: SensorType, zero_point: f64, a: f64, b: f64, c: f64, d: f64) -> Self {
        LeafSpringModel::Cubic {
            sensor_type,
            zero_point,
            a,
            b,
            c,
            d,
        }
    }

    /// 获取传感器类型
    pub fn sensor_type(&self) -> SensorType {
        match self {
            LeafSpringModel::Linear { sensor_type, .. } => *sensor_type,
            LeafSpringModel::PiecewiseLinear { sensor_type, .. } => *sensor_type,
            LeafSpringModel::Quadratic { sensor_type, .. } => *sensor_type,
            LeafSpringModel::Cubic { sensor_type, .. } => *sensor_type,
        }
    }

    /// 计算重量
    ///
    /// 参数:
    /// - pressure: 传感器压力原始值
    ///
    /// 返回:
    /// - 计算后的重量(kg)
    ///
    /// 注意:根据传感器类型自动处理精度
    /// - 液压传感器(SJ-1000):/100(2位小数)
    /// - 电感传感器:/10(1位小数)
    /// - 应变片传感器:/10(1位小数)
    pub fn calculate_weight(&self, pressure: u32) -> f64 {
        let pressure_f = pressure as f64;

        match self {
            LeafSpringModel::Linear {
                sensor_type,
                zero_point,
                coefficient,
                constant,
            } => {
                // 单层板簧线性模型
                // 重量 = (压力 - 零点) / 精度除数 × 系数 + 常数
                let x = (pressure_f - zero_point) / sensor_type.divisor();
                x * coefficient + constant
            },

            LeafSpringModel::PiecewiseLinear {
                sensor_type,
                zero_point,
                segments,
            } => {
                // 多层板簧分段线性模型
                let x = (pressure_f - zero_point) / sensor_type.divisor();

                // 找到对应的分段
                for segment in segments {
                    if x >= segment.pressure_min && x <= segment.pressure_max {
                        return x * segment.coefficient + segment.constant;
                    }
                }

                // 如果没有找到对应分段,使用最后一个分段
                if let Some(last) = segments.last() {
                    x * last.coefficient + last.constant
                } else {
                    0.0
                }
            },

            LeafSpringModel::Quadratic {
                sensor_type,
                zero_point,
                a,
                b,
                c,
            } => {
                // 老化板簧二阶模型
                // 重量 = a×x² + b×x + c,其中x = (压力-零点)/精度除数
                let x = (pressure_f - zero_point) / sensor_type.divisor();
                a * x * x + b * x + c
            },

            LeafSpringModel::Cubic {
                sensor_type,
                zero_point,
                a,
                b,
                c,
                d,
            } => {
                // 严重老化板簧三阶模型
                // 重量 = a×x³ + b×x² + c×x + d,其中x = (压力-零点)/精度除数
                let x = (pressure_f - zero_point) / sensor_type.divisor();
                a * x * x * x + b * x * x + c * x + d
            },
        }
    }

    /// 获取模型类型描述
    pub fn model_type(&self) -> &'static str {
        match self {
            LeafSpringModel::Linear { .. } => "单层板簧线性模型",
            LeafSpringModel::PiecewiseLinear { .. } => "多层板簧分段线性模型",
            LeafSpringModel::Quadratic { .. } => "老化板簧二阶模型",
            LeafSpringModel::Cubic { .. } => "严重老化板簧三阶模型",
        }
    }
}

/// 车辆重量校准配置(包含所有传感器的校准参数)
#[derive(Debug, Clone)]
pub struct VehicleWeightCalibration {
    pub vehicle_id: String,                        // 车辆ID/车牌号
    pub plate_number: String,                      // 车牌号
    pub sensor_models: Vec<(u8, LeafSpringModel)>, // 传感器校准模型列表 (传感器地址, 模型)
    pub total_weight_formula: TotalWeightFormula,  // 总重量计算公式
    pub calibration_date: DateTime<Utc>,           // 校准日期
    pub valid_until: Option<DateTime<Utc>>,        // 有效期至
}

/// 总重量计算公式
#[derive(Debug, Clone)]
pub enum TotalWeightFormula {
    /// 简单求和
    Sum,
    /// 加权平均
    WeightedAverage(Vec<f64>), // 各传感器的权重
    /// 自定义公式
    Custom(fn(&[f64]) -> f64),
}

impl VehicleWeightCalibration {
    /// 计算单颗传感器的重量
    pub fn calculate_sensor_weight(&self, sensor_address: u8, pressure: u32) -> Option<f64> {
        for (addr, model) in &self.sensor_models {
            if *addr == sensor_address {
                return Some(model.calculate_weight(pressure));
            }
        }
        None
    }

    /// 计算车辆总重量
    pub fn calculate_total_weight(&self, sensor_pressures: &[(u8, u32)]) -> f64 {
        let mut weights = Vec::new();

        for (addr, pressure) in sensor_pressures {
            if let Some(weight) = self.calculate_sensor_weight(*addr, *pressure) {
                weights.push(weight);
            }
        }

        match &self.total_weight_formula {
            TotalWeightFormula::Sum => weights.iter().sum(),
            TotalWeightFormula::WeightedAverage(coefficients) => {
                if weights.len() == coefficients.len() {
                    weights
                        .iter()
                        .zip(coefficients.iter())
                        .map(|(w, c)| w * c)
                        .sum()
                } else {
                    weights.iter().sum()
                }
            },
            TotalWeightFormula::Custom(func) => func(&weights),
        }
    }
}

/// 称重传感器文本数据(格式: Addr=3755,T=1926,P=64390)
///
/// 字段说明:
/// - address: 传感器编号/地址
/// - temperature: 传感器温度,单位0.01度(如1411表示14.11度)
/// - pressure: 传感器压力值(AD值),非直接重量
///
/// 重量计算公式(待标定):
/// 重量 = (P / 100) * 压力系数 + 初始值
/// 其中压力系数和初始值需要通过标定计算得到
#[derive(Debug, Clone)]
pub struct WeightTextSensor {
    pub address: u16,     // 传感器编号
    pub temperature: u16, // 温度值(单位0.01度)
    pub pressure: u32,    // 压力值(AD值,需转换)
}

/// 称重传感器数据结构1(18字节,川J53757格式)
///
/// 数据格式:
/// - 字节0: 传感器序号
/// - 字节1-3: 压力原始值 (3字节大端)
/// - 字节4-6: 温度值 (3字节大端,单位0.01℃)
/// - 字节7-8: X轴加速度 (mg)
/// - 字节9-10: Y轴加速度 (mg)
/// - 字节11-12: Z轴加速度 (mg)
/// - 字节13-14: 水平倾斜角 (0.01度)
/// - 字节15-16: 垂直倾斜角 (0.01度)
/// - 字节17: 分隔符 ';' (0x3B)
#[derive(Debug, Clone)]
pub struct WeightSensorV2 {
    pub address: u8,          // 传感器序号 (2-7)
    pub pressure: u32,        // 压力原始值 (3字节大端)
    pub temperature: u32,     // 温度值 (3字节大端,单位0.01℃)
    pub accel_x: u16,         // X轴加速度 (mg)
    pub accel_y: u16,         // Y轴加速度 (mg)
    pub accel_z: u16,         // Z轴加速度 (mg)
    pub tilt_horizontal: u16, // 水平倾斜角 (0.01度)
    pub tilt_vertical: u16,   // 垂直倾斜角 (0.01度)
}

/// 称重扩展信息(0xE8)
#[derive(Debug, Clone)]
pub struct WeightExtension {
    pub sensor_positions: u16, // 传感器位置位图
    pub received_sensors: u16, // 接收到的传感器位图
}
