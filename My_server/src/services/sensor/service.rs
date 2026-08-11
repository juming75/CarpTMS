//! / 传感器服务
// 处理传感器数据的存储、查询和推送

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use tracing::{debug, info, warn};

use super::aggregator::SensorAggregator;
use super::detector::AnomalyDetector;

/// 传感器类型
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum SensorType {
    /// 温度
    Temperature,
    /// 油耗
    Fuel,
    /// 转速
    RPM,
    /// 速度
    Speed,
    /// 电压
    Voltage,
    /// 其他
    Other(String),
}

/// 传感器数据
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SensorData {
    pub id: Option<i64>,
    pub terminal_no: String,
    pub sensor_type: String,
    pub sensor_value: f64,
    pub unit: Option<String>,
    pub timestamp: DateTime<Utc>,
    pub metadata: Option<serde_json::Value>,
    pub is_anomaly: bool,
}

/// 传感器查询参数
#[derive(Debug, Clone, Deserialize)]
pub struct SensorQueryParams {
    pub terminal_no: Option<String>,
    pub sensor_type: Option<String>,
    pub start_time: Option<DateTime<Utc>>,
    pub end_time: Option<DateTime<Utc>>,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
}

/// 传感器统计
#[derive(Debug, Clone, Serialize)]
pub struct SensorStatistics {
    pub sensor_type: String,
    pub terminal_no: String,
    pub count: i64,
    pub min_value: f64,
    pub max_value: f64,
    pub avg_value: f64,
    pub total_value: f64,
    pub anomaly_count: i64,
}

/// 传感器服务
pub struct SensorService {
    db_pool: PgPool,
    anomaly_detector: AnomalyDetector,
    aggregator: SensorAggregator,
}

impl SensorService {
    pub fn new(db_pool: PgPool) -> Self {
        info!("Creating sensor service");

        Self {
            db_pool,
            anomaly_detector: AnomalyDetector::new(),
            aggregator: SensorAggregator::new(),
        }
    }

    /// 获取传感器聚合器引用
    pub fn aggregator(&self) -> &SensorAggregator {
        &self.aggregator
    }
    pub async fn save_sensor_data(&self, data: SensorData) -> Result<i64, String> {
        debug!(
            "Saving sensor data for device {}: {} = {}",
            data.terminal_no, data.sensor_type, data.sensor_value
        );

        // 检测异常
        let is_anomaly = self.anomaly_detector.detect(&data).await;

        let query = r#"
            INSERT INTO device_sensors (
                device_id, sensor_type, sensor_value, unit, timestamp, metadata, is_anomaly
            ) VALUES ($1, $2, $3, $4, $5, $6, $7)
            RETURNING id
        "#;

        let id = sqlx::query_scalar::<_, i64>(query)
            .bind(&data.terminal_no)
            .bind(&data.sensor_type)
            .bind(data.sensor_value)
            .bind(&data.unit)
            .bind(data.timestamp)
            .bind(&data.metadata)
            .bind(is_anomaly)
            .fetch_one(&self.db_pool)
            .await
            .map_err(|e| format!("Database error: {}", e))?;

        // 如果检测到异常,记录并通知
        if is_anomaly {
            warn!(
                "Anomaly detected for device {}: {} = {}",
                data.terminal_no, data.sensor_type, data.sensor_value
            );
            let anomaly_key = format!("sensor:anomaly:{}", data.terminal_no);
            let anomaly_data = serde_json::json!({
                "terminal_no": &data.terminal_no,
                "sensor_type": &data.sensor_type,
                "sensor_value": data.sensor_value,
                "unit": &data.unit,
                "detected_at": data.timestamp.to_rfc3339(),
            });
            if let Err(e) = crate::redis::set_cache(&anomaly_key, &anomaly_data, 300).await {
                warn!("传感器异常数据缓存写入失败: {}", e);
            }
        }

        info!("Sensor data saved with ID: {}", id);
        Ok(id)
    }

    /// 批量保存传感器数据
    pub async fn save_sensor_batch(&self, data_batch: Vec<SensorData>) -> Result<usize, String> {
        info!("Saving {} sensor data records", data_batch.len());

        let mut saved_count = 0;

        for data in data_batch {
            if let Ok(_) = self.save_sensor_data(data).await {
                saved_count += 1;
            }
        }

        info!("Saved {} sensor data records", saved_count);
        Ok(saved_count)
    }

    /// 查询传感器数据
    pub async fn query_sensor_data(
        &self,
        params: SensorQueryParams,
    ) -> Result<Vec<SensorData>, String> {
        debug!("Querying sensor data with params: {:?}", params);

        let mut query = "SELECT id, device_id, sensor_type, sensor_value, unit, timestamp, metadata, is_anomaly FROM device_sensors WHERE 1=1".to_string();

        if let Some(terminal_no) = &params.terminal_no {
            query.push_str(&format!(" AND device_id = '{}'", terminal_no));
        }

        if let Some(sensor_type) = &params.sensor_type {
            query.push_str(&format!(" AND sensor_type = '{}'", sensor_type));
        }

        if let Some(start_time) = &params.start_time {
            query.push_str(&format!(
                " AND timestamp >= '{}'",
                start_time.format("%Y-%m-%d %H:%M:%S")
            ));
        }

        if let Some(end_time) = &params.end_time {
            query.push_str(&format!(
                " AND timestamp <= '{}'",
                end_time.format("%Y-%m-%d %H:%M:%S")
            ));
        }

        query.push_str(" ORDER BY timestamp DESC");

        if let Some(limit) = &params.limit {
            query.push_str(&format!(" LIMIT {}", limit));
        }

        if let Some(offset) = &params.offset {
            query.push_str(&format!(" OFFSET {}", offset));
        }

        let result = sqlx::query_as::<
            _,
            (
                i64,
                String,
                String,
                f64,
                Option<String>,
                DateTime<Utc>,
                Option<serde_json::Value>,
                bool,
            ),
        >(&query)
        .fetch_all(&self.db_pool)
        .await
        .map_err(|e| format!("Database error: {}", e))?;

        let sensors: Vec<SensorData> = result
            .into_iter()
            .map(
                |(id, terminal_no, sensor_type, value, unit, ts, meta, is_anomaly)| SensorData {
                    id: Some(id),
                    terminal_no,
                    sensor_type,
                    sensor_value: value,
                    unit,
                    timestamp: ts,
                    metadata: meta,
                    is_anomaly,
                },
            )
            .collect();

        info!("Found {} sensor records", sensors.len());
        Ok(sensors)
    }

    /// 获取传感器统计
    pub async fn get_statistics(
        &self,
        params: SensorQueryParams,
    ) -> Result<Vec<SensorStatistics>, String> {
        debug!("Querying sensor statistics");

        let mut query = r#"
            SELECT
                sensor_type,
                device_id,
                COUNT(*) as count,
                MIN(sensor_value) as min_value,
                MAX(sensor_value) as max_value,
                AVG(sensor_value) as avg_value,
                SUM(sensor_value) as total_value,
                SUM(CASE WHEN is_anomaly = true THEN 1 ELSE 0 END) as anomaly_count
            FROM device_sensors
            WHERE 1=1
        "#
        .to_string();

        if let Some(ref terminal_no) = params.terminal_no {
            query.push_str(&format!(
                " AND device_id = '{}'",
                terminal_no.replace('\'', "''")
            ));
        }
        if let Some(ref sensor_type) = params.sensor_type {
            query.push_str(&format!(
                " AND sensor_type = '{}'",
                sensor_type.replace('\'', "''")
            ));
        }
        if let Some(start) = params.start_time {
            query.push_str(&format!(
                " AND timestamp >= '{}'",
                start.format("%Y-%m-%d %H:%M:%S")
            ));
        }
        if let Some(end) = params.end_time {
            query.push_str(&format!(
                " AND timestamp <= '{}'",
                end.format("%Y-%m-%d %H:%M:%S")
            ));
        }
        query.push_str(" GROUP BY sensor_type, device_id");
        if let Some(limit) = params.limit {
            query.push_str(&format!(" LIMIT {}", limit));
        }

        let result = sqlx::query_as::<
            _,
            (
                String,
                String,
                i64,
                Option<f64>,
                Option<f64>,
                Option<f64>,
                Option<f64>,
                Option<i64>,
            ),
        >(&query)
        .fetch_all(&self.db_pool)
        .await
        .map_err(|e| format!("Database error: {}", e))?;

        let stats = result
            .into_iter()
            .map(
                |(
                    sensor_type,
                    terminal_no,
                    count,
                    min_val,
                    max_val,
                    avg_val,
                    total_val,
                    anomaly_cnt,
                )| {
                    SensorStatistics {
                        sensor_type,
                        terminal_no,
                        count,
                        min_value: min_val.unwrap_or(0.0),
                        max_value: max_val.unwrap_or(0.0),
                        avg_value: avg_val.unwrap_or(0.0),
                        total_value: total_val.unwrap_or(0.0),
                        anomaly_count: anomaly_cnt.unwrap_or(0),
                    }
                },
            )
            .collect();

        Ok(stats)
    }

    /// 聚合传感器数据
    pub async fn aggregate_sensor_data(
        &self,
        terminal_no: &str,
        sensor_type: &str,
        start_time: DateTime<Utc>,
        end_time: DateTime<Utc>,
        interval: i64, // 聚合间隔(秒)
    ) -> Result<Vec<SensorData>, String> {
        debug!(
            "Aggregating sensor data for device {}: {}, interval={}s",
            terminal_no, sensor_type, interval
        );

        let query = r#"
            SELECT
                device_id,
                sensor_type,
                AVG(sensor_value) as sensor_value,
                unit,
                timestamp
            FROM device_sensors
            WHERE device_id = $1
              AND sensor_type = $2
              AND timestamp >= $3
              AND timestamp <= $4
            GROUP BY device_id, sensor_type, unit,
                     FLOOR(EXTRACT(EPOCH FROM timestamp) / $5)
            ORDER BY timestamp ASC
        "#;

        let result =
            sqlx::query_as::<_, (String, String, f64, Option<String>, DateTime<Utc>)>(query)
                .bind(terminal_no)
                .bind(sensor_type)
                .bind(start_time)
                .bind(end_time)
                .bind(interval)
                .fetch_all(&self.db_pool)
                .await
                .map_err(|e| format!("Database error: {}", e))?;

        let aggregated: Vec<SensorData> = result
            .into_iter()
            .map(|(terminal_no, sensor_type, value, unit, ts)| SensorData {
                id: None,
                terminal_no,
                sensor_type,
                sensor_value: value,
                unit,
                timestamp: ts,
                metadata: None,
                is_anomaly: false,
            })
            .collect();

        info!("Aggregated {} sensor records", aggregated.len());
        Ok(aggregated)
    }

    /// 获取异常数据
    pub async fn get_anomalies(
        &self,
        params: SensorQueryParams,
    ) -> Result<Vec<SensorData>, String> {
        debug!("Querying sensor anomalies");

        let mut query = "SELECT id, device_id, sensor_type, sensor_value, unit, timestamp, metadata, is_anomaly FROM device_sensors WHERE is_anomaly = true".to_string();

        if let Some(terminal_no) = &params.terminal_no {
            query.push_str(&format!(" AND device_id = '{}'", terminal_no));
        }

        if let Some(sensor_type) = &params.sensor_type {
            query.push_str(&format!(" AND sensor_type = '{}'", sensor_type));
        }

        query.push_str(" ORDER BY timestamp DESC");

        if let Some(limit) = &params.limit {
            query.push_str(&format!(" LIMIT {}", limit));
        }

        let result = sqlx::query_as::<
            _,
            (
                i64,
                String,
                String,
                f64,
                Option<String>,
                DateTime<Utc>,
                Option<serde_json::Value>,
                bool,
            ),
        >(&query)
        .fetch_all(&self.db_pool)
        .await
        .map_err(|e| format!("Database error: {}", e))?;

        let anomalies: Vec<SensorData> = result
            .into_iter()
            .map(
                |(id, terminal_no, sensor_type, value, unit, ts, meta, is_anomaly)| SensorData {
                    id: Some(id),
                    terminal_no,
                    sensor_type,
                    sensor_value: value,
                    unit,
                    timestamp: ts,
                    metadata: meta,
                    is_anomaly,
                },
            )
            .collect();

        info!("Found {} sensor anomalies", anomalies.len());
        Ok(anomalies)
    }
}
