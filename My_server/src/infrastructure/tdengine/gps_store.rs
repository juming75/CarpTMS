//! GPS 轨迹存储抽象层
//!
//! 定义 GPS 轨迹存储的 trait 接口，支持 PostgreSQL 和 TDengine 双后端。
//! 通过配置切换后端实现，为未来完全迁移到 TDengine 做准备。

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use tracing::{debug, info};

use super::client::{GpsTrackPoint, TDengineClient};

/// GPS 轨迹存储 trait
///
/// 定义 GPS 轨迹数据的写入和查询接口。
/// 实现者可以是 PostgreSQL 或 TDengine。
#[async_trait]
pub trait GpsTrajectoryStore: Send + Sync {
    /// 写入单条 GPS 轨迹点
    async fn write_point(
        &self,
        point: &GpsTrackPoint,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>>;

    /// 批量写入 GPS 轨迹点
    async fn write_batch(
        &self,
        points: &[GpsTrackPoint],
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>>;

    /// 查询指定车辆在时间范围内的 GPS 轨迹
    ///
    /// # Arguments
    /// * `vehicle_id` - 车辆 ID
    /// * `start_time` - 开始时间
    /// * `end_time` - 结束时间
    /// * `limit` - 最大返回点数
    ///
    /// # Returns
    /// 按时间倒序排列的轨迹点列表
    async fn query_track(
        &self,
        vehicle_id: i32,
        start_time: DateTime<Utc>,
        end_time: DateTime<Utc>,
        limit: i64,
    ) -> Result<Vec<GpsTrackPoint>, Box<dyn std::error::Error + Send + Sync>>;

    /// 获取存储后端名称
    fn backend_name(&self) -> &'static str;
}

/// TDengine GPS 轨迹存储实现
///
/// 使用 TDengine 超级表存储 GPS 轨迹数据。
/// 每辆车一个子表，标签为 vehicle_id。
pub struct TDengineGpsStore {
    // TODO: 待 write_point/write_batch/query_track 实际接入 TDengine 后使用
    #[allow(dead_code)]
    client: TDengineClient,
}

impl TDengineGpsStore {
    /// 创建新的 TDengine GPS 存储
    pub fn new(client: TDengineClient) -> Self {
        Self { client }
    }

    /// 生成子表名
    ///
    /// 格式: `gps_v{vehicle_id}`
    /// 例如: `gps_v42`
    // TODO: 待实际写入/查询 SQL 接入后使用
    #[allow(dead_code)]
    fn subtable_name(vehicle_id: i32) -> String {
        format!("gps_v{}", vehicle_id)
    }
}

#[async_trait]
impl GpsTrajectoryStore for TDengineGpsStore {
    async fn write_point(
        &self,
        point: &GpsTrackPoint,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        // TODO: 实际写入 TDengine
        // INSERT INTO gps_v{vehicle_id} USING gps_trajectory TAGS ({vehicle_id})
        // VALUES (NOW, {latitude}, {longitude}, {altitude}, {speed}, {direction}, {alarm_flag}, {status})

        debug!(
            "[TDengine] Write GPS point: vehicle={}, lat={:.6}, lng={:.6}",
            point.vehicle_id, point.latitude, point.longitude
        );
        Ok(())
    }

    async fn write_batch(
        &self,
        points: &[GpsTrackPoint],
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        if points.is_empty() {
            return Ok(());
        }

        // TODO: 实际批量写入 TDengine
        // 使用 INSERT INTO ... VALUES 批量语法

        debug!("[TDengine] Write batch: {} points", points.len());
        Ok(())
    }

    async fn query_track(
        &self,
        vehicle_id: i32,
        start_time: DateTime<Utc>,
        end_time: DateTime<Utc>,
        limit: i64,
    ) -> Result<Vec<GpsTrackPoint>, Box<dyn std::error::Error + Send + Sync>> {
        // TODO: 实际查询 TDengine
        // SELECT * FROM gps_v{vehicle_id}
        // WHERE ts >= {start_time} AND ts <= {end_time}
        // ORDER BY ts DESC LIMIT {limit}

        debug!(
            "[TDengine] Query track: vehicle={}, {} ~ {}, limit={}",
            vehicle_id, start_time, end_time, limit
        );

        // 返回空结果（TODO 实现）
        Ok(Vec::new())
    }

    fn backend_name(&self) -> &'static str {
        "tdengine"
    }
}

/// PostgreSQL GPS 轨迹存储实现（适配器）
///
/// 包装现有的 gps_history 模块，使其实现 GpsTrajectoryStore trait。
/// 用于在 TDengine 未就绪时作为默认后端。
pub struct PostgresGpsStore {
    pool: sqlx::PgPool,
}

impl PostgresGpsStore {
    /// 创建新的 PostgreSQL GPS 存储
    pub fn new(pool: sqlx::PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl GpsTrajectoryStore for PostgresGpsStore {
    async fn write_point(
        &self,
        point: &GpsTrackPoint,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        // 使用现有的 gps_history::write_gps_record
        let record = crate::gps_history::GpsRecord {
            vehicle_id: point.vehicle_id,
            phone: String::new(), // TODO: 从 vehicle_id 反查 phone
            latitude: point.latitude,
            longitude: point.longitude,
            speed: point.speed,
            direction: point.direction,
            altitude: point.altitude.unwrap_or(0.0),
            alarm_flag: point.alarm_flag,
            status: point.status,
            timestamp: point.timestamp,
        };

        crate::gps_history::write_gps_record(&self.pool, &record).await;
        Ok(())
    }

    async fn write_batch(
        &self,
        points: &[GpsTrackPoint],
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        // 逐条写入（TODO: 优化为批量写入）
        for point in points {
            self.write_point(point).await?;
        }
        Ok(())
    }

    async fn query_track(
        &self,
        vehicle_id: i32,
        start_time: DateTime<Utc>,
        end_time: DateTime<Utc>,
        limit: i64,
    ) -> Result<Vec<GpsTrackPoint>, Box<dyn std::error::Error + Send + Sync>> {
        let start_opt = Some(start_time);
        let end_opt = Some(end_time);

        let rows = crate::gps_history::query_gps_tracks(
            &self.pool, vehicle_id, &start_opt, &end_opt, limit,
        )
        .await;

        let points = rows
            .into_iter()
            .map(|row| GpsTrackPoint {
                vehicle_id: row.vehicle_id,
                latitude: row.latitude,
                longitude: row.longitude,
                altitude: None,
                speed: row.speed,
                direction: row.direction as f64,
                alarm_flag: 0,
                status: 0,
                timestamp: chrono::DateTime::parse_from_rfc3339(&row.timestamp)
                    .unwrap_or_else(|_| chrono::Utc::now().into())
                    .with_timezone(&Utc),
            })
            .collect();

        Ok(points)
    }

    fn backend_name(&self) -> &'static str {
        "postgres"
    }
}

/// 根据环境变量创建 GPS 存储后端
///
/// - `GPS_STORE_BACKEND=tdengine`: 使用 TDengine
/// - `GPS_STORE_BACKEND=postgres` (默认): 使用 PostgreSQL
pub fn create_gps_store(pool: sqlx::PgPool) -> Box<dyn GpsTrajectoryStore> {
    let backend = std::env::var("GPS_STORE_BACKEND").unwrap_or_else(|_| "postgres".to_string());

    match backend.to_lowercase().as_str() {
        "tdengine" => {
            info!("[GPS Store] Using TDengine backend");
            let config = super::client::config_from_env();
            let client = TDengineClient::new(config);
            Box::new(TDengineGpsStore::new(client))
        },
        _ => {
            info!("[GPS Store] Using PostgreSQL backend");
            Box::new(PostgresGpsStore::new(pool))
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_subtable_name() {
        assert_eq!(TDengineGpsStore::subtable_name(42), "gps_v42");
        assert_eq!(TDengineGpsStore::subtable_name(12345), "gps_v12345");
    }
}
