use std::collections::BTreeMap;
use std::sync::Arc;

use chrono::{Local, NaiveDate, NaiveDateTime, NaiveTime, Utc};
use md5::compute;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use tracing::{error, info, warn};

use crate::domain::entities::openapi_platform::OpenapiPlatform;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PushPayload {
    pub event_type: String,
    pub data: serde_json::Value,
    pub timestamp: String,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PushResult {
    pub platform_id: i32,
    pub platform_name: String,
    pub success: bool,
    pub status_code: Option<u16>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PullRequest {
    pub endpoint: String,
    pub method: String,
    pub headers: Option<std::collections::HashMap<String, String>>,
    pub body: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PullResult {
    pub success: bool,
    pub status_code: Option<u16>,
    pub data: Option<serde_json::Value>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeliveryInfoPayload {
    pub id: String,
    pub operating_company: String,
    pub car_no: String,
    pub street_town: String,
    pub delivery_point: String,
    pub delivery_date: String,
    pub delivery_weight: Option<f64>,
    pub bucket_count: Option<i32>,
    pub collection_point_date: Option<String>,
    pub collection_point_name: Option<String>,
    pub net_weight: Option<f64>,
    pub tare_weight: Option<f64>,
    pub gross_weight: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GarbageCollectionData {
    pub id: i64,
    pub operating_company: String,
    pub car_no: String,
    /// 所属街镇（从车辆 location 字段获取）
    pub street_town: String,
    pub collection_time: String,
    pub collection_point_name: String,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    pub net_weight: Option<f64>,
    pub gross_weight: Option<f64>,
    pub tare_weight: Option<f64>,
    pub bucket_count: Option<i32>,
}

#[derive(Clone)]
pub struct PlatformIntegrationService {
    pool: Arc<PgPool>,
    client: reqwest::Client,
}

impl PlatformIntegrationService {
    pub fn new(pool: Arc<PgPool>) -> Self {
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .unwrap_or_default();
        Self { pool, client }
    }

    pub async fn get_active_platforms(&self) -> AppResult<Vec<OpenapiPlatform>> {
        let platforms = sqlx::query_as::<_, OpenapiPlatform>(
            "SELECT * FROM openapi_platforms WHERE status = 'active' ORDER BY id",
        )
        .fetch_all(self.pool.as_ref())
        .await
        .map_err(|e| {
            error!("Failed to fetch active platforms: {}", e);
            AppError::db_error("Failed to fetch active platforms", Some(&e.to_string()))
        })?;

        Ok(platforms)
    }

    pub async fn get_platform_by_id(&self, id: i32) -> AppResult<Option<OpenapiPlatform>> {
        let platform =
            sqlx::query_as::<_, OpenapiPlatform>("SELECT * FROM openapi_platforms WHERE id = $1")
                .bind(id)
                .fetch_optional(self.pool.as_ref())
                .await
                .map_err(|e| {
                    error!("Failed to fetch platform by id: {}", e);
                    AppError::db_error("Failed to fetch platform by id", Some(&e.to_string()))
                })?;

        Ok(platform)
    }

    pub async fn update_platform_push_status(&self, id: i32, push_status: &str) -> AppResult<()> {
        sqlx::query("UPDATE openapi_platforms SET push_status = $1, updated_at = $2 WHERE id = $3")
            .bind(push_status)
            .bind(Utc::now().naive_utc())
            .bind(id)
            .execute(self.pool.as_ref())
            .await
            .map_err(|e| {
                error!("Failed to update push status: {}", e);
                AppError::db_error("Failed to update push status", Some(&e.to_string()))
            })?;

        Ok(())
    }

    pub async fn update_platform_last_push_time(
        &self,
        id: i32,
        last_push_time: NaiveDateTime,
    ) -> AppResult<()> {
        sqlx::query(
            "UPDATE openapi_platforms SET last_push_time = $1, updated_at = $2 WHERE id = $3",
        )
        .bind(last_push_time)
        .bind(Utc::now().naive_utc())
        .bind(id)
        .execute(self.pool.as_ref())
        .await
        .map_err(|e| {
            error!("Failed to update last push time: {}", e);
            AppError::db_error("Failed to update last push time", Some(&e.to_string()))
        })?;

        Ok(())
    }

    pub async fn update_platform_test_end_date(
        &self,
        id: i32,
        test_end_date: NaiveDate,
    ) -> AppResult<()> {
        sqlx::query(
            "UPDATE openapi_platforms SET test_end_date = $1, updated_at = $2 WHERE id = $3",
        )
        .bind(test_end_date)
        .bind(Utc::now().naive_utc())
        .bind(id)
        .execute(self.pool.as_ref())
        .await
        .map_err(|e| {
            error!("Failed to update test end date: {}", e);
            AppError::db_error("Failed to update test end date", Some(&e.to_string()))
        })?;

        Ok(())
    }

    pub async fn fetch_garbage_collection_data(
        &self,
        vehicle_ids: &[i32],
        start_time: NaiveDateTime,
        end_time: NaiveDateTime,
    ) -> AppResult<Vec<GarbageCollectionData>> {
        info!(
            "Fetching garbage collection data for vehicles {:?} from {} to {}",
            vehicle_ids, start_time, end_time
        );

        let mut conditions = Vec::new();
        let mut params: Vec<(i32, NaiveDateTime, NaiveDateTime)> = Vec::new();

        if !vehicle_ids.is_empty() {
            conditions.push("w.vehicle_id = ANY($1)");
            params.push((1, start_time, end_time));
        }

        conditions.push("w.weighing_time >= $2");
        conditions.push("w.weighing_time <= $3");

        let where_clause = conditions.join(" AND ");

        let query = format!(
            r#"SELECT 
                w.id,
                COALESCE(v.operation_company, '') as operating_company,
                COALESCE(v.license_plate, '') as car_no,
                COALESCE(v.location, '') as street_town,
                w.weighing_time::TEXT as collection_time,
                COALESCE(w.remark, '') as collection_point_name,
                w.latitude,
                w.longitude,
                w.net_weight,
                w.gross_weight,
                w.tare_weight,
                NULL as bucket_count
            FROM weighing_data w
            LEFT JOIN vehicles v ON w.vehicle_id = v.vehicle_id
            WHERE {}
            ORDER BY w.weighing_time DESC"#,
            where_clause
        );

        let rows = sqlx::query_as::<
            _,
            (
                i64,
                String,
                String,
                String,
                String,
                String,
                Option<f64>,
                Option<f64>,
                Option<f64>,
                Option<f64>,
                Option<f64>,
                Option<i32>,
            ),
        >(&query)
        .bind(vehicle_ids)
        .bind(start_time)
        .bind(end_time)
        .fetch_all(self.pool.as_ref())
        .await
        .map_err(|e| {
            error!("Failed to fetch garbage collection data: {}", e);
            AppError::db_error(
                "Failed to fetch garbage collection data",
                Some(&e.to_string()),
            )
        })?;

        let data: Vec<GarbageCollectionData> = rows
            .into_iter()
            .map(
                |(
                    id,
                    operating_company,
                    car_no,
                    street_town,
                    collection_time,
                    collection_point_name,
                    latitude,
                    longitude,
                    net_weight,
                    gross_weight,
                    tare_weight,
                    bucket_count,
                )| {
                    GarbageCollectionData {
                        id,
                        operating_company,
                        car_no,
                        street_town,
                        collection_time,
                        collection_point_name,
                        latitude,
                        longitude,
                        net_weight,
                        gross_weight,
                        tare_weight,
                        bucket_count,
                    }
                },
            )
            .collect();

        info!("Fetched {} garbage collection records", data.len());
        Ok(data)
    }

    pub async fn perform_scheduled_push(&self, platform: &OpenapiPlatform) -> Vec<PushResult> {
        info!("Performing scheduled push for platform: {}", platform.name);

        if !platform.is_active() {
            info!("Platform {} is not active, skipping", platform.name);
            return vec![];
        }

        let vehicle_ids = platform.get_vehicle_ids();

        let today = Local::now().date_naive();
        let start_time = NaiveDateTime::new(
            today,
            NaiveTime::from_hms_opt(0, 0, 0).expect("0:0:0 is a valid time"),
        );
        let end_time = NaiveDateTime::new(
            today,
            NaiveTime::from_hms_opt(23, 59, 59).expect("23:59:59 is a valid time"),
        );

        let collection_data = match self
            .fetch_garbage_collection_data(&vehicle_ids, start_time, end_time)
            .await
        {
            Ok(data) => data,
            Err(e) => {
                error!("Failed to fetch garbage collection data: {}", e);
                return vec![PushResult {
                    platform_id: platform.id,
                    platform_name: platform.name.clone(),
                    success: false,
                    status_code: None,
                    error: Some(e.to_string()),
                }];
            },
        };

        if collection_data.is_empty() {
            info!(
                "No garbage collection data to push for platform {}",
                platform.name
            );
            return vec![];
        }

        let mut delivery_records = Vec::new();
        for record in collection_data {
            delivery_records.push(serde_json::json!({
                "id": record.id.to_string(),
                "operatingCompany": record.operating_company,
                "carNo": record.car_no,
                "streetTown": record.street_town,
                "deliveryPoint": record.collection_point_name,
                "deliveryDate": record.collection_time,
                "deliveryWeight": record.net_weight.unwrap_or(0.0),
                "bucketCount": record.bucket_count,
                "collectionPointDate": record.collection_time,
                "collectionPointName": record.collection_point_name,
                "netWeight": record.net_weight,
                "tareWeight": record.tare_weight,
                "grossWeight": record.gross_weight,
            }));
        }

        let payload = PushPayload {
            event_type: "delivery_info".to_string(),
            data: serde_json::json!({
                "params": delivery_records
            }),
            timestamp: Local::now().format("%Y%m%d%H%M%S").to_string(),
            source: "carptms".to_string(),
        };

        let results = self.push_to_platform(platform, &payload).await;

        if results.success {
            let _ = self
                .update_platform_last_push_time(platform.id, Utc::now().naive_utc())
                .await;
            let _ = self
                .update_platform_push_status(platform.id, "completed")
                .await;
        } else {
            let _ = self
                .update_platform_push_status(platform.id, "failed")
                .await;
        }

        vec![results]
    }

    pub async fn perform_test_push(&self, platform: &OpenapiPlatform) -> Vec<PushResult> {
        info!("Performing test push for platform: {}", platform.name);

        if !platform.is_active() {
            info!("Platform {} is not active, skipping", platform.name);
            return vec![];
        }

        if platform.is_test_expired() {
            info!(
                "Platform {} test period has expired, skipping",
                platform.name
            );
            return vec![];
        }

        let vehicle_ids = platform.get_vehicle_ids();

        let now = Local::now().naive_local();
        let end_time = now;
        let start_time = now - chrono::Duration::minutes(platform.push_interval_minutes as i64);

        let collection_data = match self
            .fetch_garbage_collection_data(&vehicle_ids, start_time, end_time)
            .await
        {
            Ok(data) => data,
            Err(e) => {
                error!("Failed to fetch garbage collection data: {}", e);
                return vec![PushResult {
                    platform_id: platform.id,
                    platform_name: platform.name.clone(),
                    success: false,
                    status_code: None,
                    error: Some(e.to_string()),
                }];
            },
        };

        if collection_data.is_empty() {
            info!(
                "No garbage collection data to push for platform {}",
                platform.name
            );
            return vec![];
        }

        let mut delivery_records = Vec::new();
        for record in collection_data {
            delivery_records.push(serde_json::json!({
                "id": record.id.to_string(),
                "operatingCompany": record.operating_company,
                "carNo": record.car_no,
                "streetTown": record.street_town,
                "deliveryPoint": record.collection_point_name,
                "deliveryDate": record.collection_time,
                "deliveryWeight": record.net_weight.unwrap_or(0.0),
                "bucketCount": record.bucket_count,
                "collectionPointDate": record.collection_time,
                "collectionPointName": record.collection_point_name,
                "netWeight": record.net_weight,
                "tareWeight": record.tare_weight,
                "grossWeight": record.gross_weight,
            }));
        }

        let payload = PushPayload {
            event_type: "delivery_info".to_string(),
            data: serde_json::json!({
                "params": delivery_records
            }),
            timestamp: Local::now().format("%Y%m%d%H%M%S").to_string(),
            source: "carptms".to_string(),
        };

        let results = self.push_to_platform(platform, &payload).await;

        if results.success {
            let _ = self
                .update_platform_last_push_time(platform.id, Utc::now().naive_utc())
                .await;
        }

        vec![results]
    }

    pub async fn push_to_all_platforms(&self, payload: &PushPayload) -> Vec<PushResult> {
        let platforms = match self.get_active_platforms().await {
            Ok(p) => p,
            Err(e) => {
                error!("Failed to get active platforms: {}", e);
                return vec![];
            },
        };

        let mut results = Vec::new();
        for platform in platforms {
            if !self.is_event_subscribed(&platform, &payload.event_type) {
                info!(
                    "Platform {} does not subscribe to event type: {}",
                    platform.name, payload.event_type
                );
                continue;
            }
            let result = self.push_to_platform(&platform, payload).await;
            results.push(result);
        }

        results
    }

    fn is_event_subscribed(&self, platform: &OpenapiPlatform, event_type: &str) -> bool {
        let event_types: Result<Vec<String>, _> = serde_json::from_str(&platform.event_types);
        match event_types {
            Ok(types) => {
                if types.is_empty() {
                    true
                } else {
                    types.contains(&event_type.to_string())
                }
            },
            Err(_) => true,
        }
    }

    pub async fn push_to_platform(
        &self,
        platform: &OpenapiPlatform,
        payload: &PushPayload,
    ) -> PushResult {
        info!(
            "Pushing {} to platform: {}",
            payload.event_type, platform.name
        );

        let url = if platform.push_endpoint.is_empty() {
            format!("{}/api/webhook", platform.url.trim_end_matches('/'))
        } else {
            platform.push_endpoint.clone()
        };

        let timestamp_str = payload.timestamp.clone();

        let response = match platform.auth_type.as_str() {
            "md5_signature" => {
                self.push_with_md5_signature(platform, url, payload, &timestamp_str)
                    .await
            },
            _ => self.push_with_bearer_auth(platform, url, payload).await,
        };

        match response {
            Ok(resp) => {
                let status = resp.status().as_u16();
                if resp.status().is_success() {
                    info!("Push to {} succeeded with status {}", platform.name, status);
                    PushResult {
                        platform_id: platform.id,
                        platform_name: platform.name.clone(),
                        success: true,
                        status_code: Some(status),
                        error: None,
                    }
                } else {
                    let body = resp.text().await.unwrap_or_default();
                    warn!(
                        "Push to {} failed with status {}: {}",
                        platform.name, status, body
                    );
                    PushResult {
                        platform_id: platform.id,
                        platform_name: platform.name.clone(),
                        success: false,
                        status_code: Some(status),
                        error: Some(format!(
                            "HTTP {}: {}",
                            status,
                            body.chars().take(200).collect::<String>()
                        )),
                    }
                }
            },
            Err(e) => {
                error!("Push to {} failed: {}", platform.name, e);
                PushResult {
                    platform_id: platform.id,
                    platform_name: platform.name.clone(),
                    success: false,
                    status_code: None,
                    error: Some(e.to_string()),
                }
            },
        }
    }

    async fn push_with_bearer_auth(
        &self,
        platform: &OpenapiPlatform,
        url: String,
        payload: &PushPayload,
    ) -> Result<reqwest::Response, reqwest::Error> {
        self.client
            .post(&url)
            .header("Authorization", format!("Bearer {}", platform.api_key))
            .header("Content-Type", "application/json")
            .header("X-CarpTMS-Event", &payload.event_type)
            .header("X-CarpTMS-Timestamp", &payload.timestamp)
            .json(payload)
            .send()
            .await
    }

    async fn push_with_md5_signature(
        &self,
        platform: &OpenapiPlatform,
        url: String,
        payload: &PushPayload,
        timestamp: &str,
    ) -> Result<reqwest::Response, reqwest::Error> {
        let app_key = &platform.api_key;
        let app_secret = &platform.app_secret;

        let mut business_params: BTreeMap<String, String> = BTreeMap::new();
        if let serde_json::Value::Object(data) = &payload.data {
            for (key, value) in data {
                if key == "params" {
                    continue;
                }
                let val_str = match value {
                    serde_json::Value::String(s) => s.clone(),
                    serde_json::Value::Number(n) => n.to_string(),
                    serde_json::Value::Bool(b) => b.to_string(),
                    serde_json::Value::Null => "".to_string(),
                    _ => value.to_string(),
                };
                business_params.insert(key.clone(), val_str);
            }
        }

        let mut sign_str = format!("{}#", app_secret);
        sign_str.push_str("app_key");
        sign_str.push_str(app_key);
        for (key, value) in &business_params {
            sign_str.push_str(key);
            sign_str.push_str(value);
        }
        sign_str.push_str("timestamp");
        sign_str.push_str(timestamp);
        sign_str.push('#');
        sign_str.push_str(app_secret);

        let digest = compute(sign_str.as_bytes());
        let sign = format!("{:X}", digest);

        info!("MD5 signature generated for {}: {}", platform.name, sign);

        let mut query_params: Vec<String> = Vec::new();
        query_params.push(format!("app_key={}", app_key));
        for (key, value) in &business_params {
            query_params.push(format!("{}={}", key, value));
        }
        query_params.push(format!("timestamp={}", timestamp));
        query_params.push(format!("sign={}", sign));

        let full_url = format!("{}?{}", url, query_params.join("&"));

        info!("Full push URL: {}", full_url);

        self.client
            .post(&full_url)
            .header("Content-Type", "application/json")
            .header("X-CarpTMS-Event", &payload.event_type)
            .header("X-CarpTMS-Timestamp", timestamp)
            .json(payload)
            .send()
            .await
    }

    pub async fn pull_from_endpoint(&self, request: &PullRequest) -> PullResult {
        info!("Pulling data from: {} {}", request.method, request.endpoint);

        let method = match request.method.to_uppercase().as_str() {
            "GET" => reqwest::Method::GET,
            "POST" => reqwest::Method::POST,
            "PUT" => reqwest::Method::PUT,
            _ => reqwest::Method::GET,
        };

        let mut req_builder = self.client.request(method, &request.endpoint);

        if let Some(headers) = &request.headers {
            for (key, value) in headers {
                req_builder = req_builder.header(key.as_str(), value.as_str());
            }
        }

        if let Some(body) = &request.body {
            req_builder = req_builder.json(body);
        }

        let response = req_builder.send().await;

        match response {
            Ok(resp) => {
                let status = resp.status().as_u16();
                let body = resp.text().await.unwrap_or_default();
                let data = serde_json::from_str::<serde_json::Value>(&body).ok();

                if (200..300).contains(&status) {
                    info!("Pull succeeded with status {}", status);
                    PullResult {
                        success: true,
                        status_code: Some(status),
                        data,
                        error: None,
                    }
                } else {
                    warn!("Pull failed with status {}: {}", status, body);
                    PullResult {
                        success: false,
                        status_code: Some(status),
                        data,
                        error: Some(format!("HTTP {}", status)),
                    }
                }
            },
            Err(e) => {
                error!("Pull failed: {}", e);
                PullResult {
                    success: false,
                    status_code: None,
                    data: None,
                    error: Some(e.to_string()),
                }
            },
        }
    }

    pub async fn push_vehicle_location(
        &self,
        vehicle_id: i32,
        latitude: f64,
        longitude: f64,
        speed: Option<f64>,
        heading: Option<f64>,
    ) -> Vec<PushResult> {
        let payload = PushPayload {
            event_type: "vehicle_location".to_string(),
            data: serde_json::json!({
                "vehicle_id": vehicle_id,
                "latitude": latitude,
                "longitude": longitude,
                "speed": speed,
                "heading": heading,
            }),
            timestamp: Local::now().format("%Y%m%d%H%M%S").to_string(),
            source: "carptms".to_string(),
        };

        self.push_to_all_platforms(&payload).await
    }

    pub async fn push_alarm(
        &self,
        alarm_type: &str,
        vehicle_id: i32,
        description: &str,
        severity: &str,
    ) -> Vec<PushResult> {
        let payload = PushPayload {
            event_type: "alarm".to_string(),
            data: serde_json::json!({
                "alarm_type": alarm_type,
                "vehicle_id": vehicle_id,
                "description": description,
                "severity": severity,
            }),
            timestamp: Local::now().format("%Y%m%d%H%M%S").to_string(),
            source: "carptms".to_string(),
        };

        self.push_to_all_platforms(&payload).await
    }

    pub async fn push_weighing_data(
        &self,
        vehicle_id: i32,
        weight: f64,
        unit: &str,
    ) -> Vec<PushResult> {
        let payload = PushPayload {
            event_type: "weighing_data".to_string(),
            data: serde_json::json!({
                "vehicle_id": vehicle_id,
                "weight": weight,
                "unit": unit,
            }),
            timestamp: Local::now().format("%Y%m%d%H%M%S").to_string(),
            source: "carptms".to_string(),
        };

        self.push_to_all_platforms(&payload).await
    }

    pub async fn push_delivery_info(&self, info: &DeliveryInfoPayload) -> Vec<PushResult> {
        let payload = PushPayload {
            event_type: "delivery_info".to_string(),
            data: serde_json::json!({
                "id": info.id,
                "operatingCompany": info.operating_company,
                "carNo": info.car_no,
                "streetTown": info.street_town,
                "deliveryPoint": info.delivery_point,
                "deliveryDate": info.delivery_date,
                "deliveryWeight": info.delivery_weight,
                "bucketCount": info.bucket_count,
                "collectionPointDate": info.collection_point_date,
                "collectionPointName": info.collection_point_name,
                "netWeight": info.net_weight,
                "tareWeight": info.tare_weight,
                "grossWeight": info.gross_weight,
            }),
            timestamp: Local::now().format("%Y%m%d%H%M%S").to_string(),
            source: "carptms".to_string(),
        };

        self.push_to_all_platforms(&payload).await
    }
}

use crate::errors::AppError;
use crate::errors::AppResult;
