//! / 传感器服务模块
// 提供传感器数据的存储、查询、异常检测和推送功能

pub mod aggregator;
pub mod detector;
pub mod service;

pub use aggregator::{AggregatedSensorData, AggregationMethod, SensorAggregator};
pub use detector::{AnomalyDetectionMethod, AnomalyDetector, AnomalyRecord};
pub use service::{SensorData, SensorQueryParams, SensorService, SensorStatistics, SensorType};
