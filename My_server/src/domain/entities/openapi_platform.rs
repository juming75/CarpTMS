use chrono::{NaiveDateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::FromRow;
use validator::Validate;

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct OpenapiPlatform {
    pub id: i32,
    pub name: String,
    pub url: String,
    pub api_key: String,
    pub app_secret: String,
    pub auth_type: String,
    pub push_endpoint: String,
    pub event_types: String,
    pub status: String,
    pub push_mode: String,
    pub vehicle_ids: String,
    pub push_time: String,
    pub push_interval_minutes: i32,
    pub test_days: i32,
    pub test_end_date: Option<chrono::NaiveDate>,
    pub last_push_time: Option<NaiveDateTime>,
    pub push_status: String,
    pub created_at: NaiveDateTime,
    pub updated_at: Option<NaiveDateTime>,
}

#[derive(Debug, Clone, Deserialize, Validate, utoipa::ToSchema)]
pub struct OpenapiPlatformCreateRequest {
    #[validate(length(min = 1, max = 100))]
    pub name: String,
    #[validate(length(min = 1, max = 255))]
    pub url: String,
    #[validate(length(min = 1, max = 255))]
    pub api_key: String,
    pub app_secret: Option<String>,
    pub auth_type: Option<String>,
    pub push_endpoint: Option<String>,
    pub event_types: Option<String>,
    pub status: Option<String>,
    pub push_mode: Option<String>,
    pub vehicle_ids: Option<String>,
    pub push_time: Option<String>,
    pub push_interval_minutes: Option<i32>,
    pub test_days: Option<i32>,
}

#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct OpenapiPlatformUpdateRequest {
    pub name: Option<String>,
    pub url: Option<String>,
    pub api_key: Option<String>,
    pub app_secret: Option<String>,
    pub auth_type: Option<String>,
    pub push_endpoint: Option<String>,
    pub event_types: Option<String>,
    pub status: Option<String>,
    pub push_mode: Option<String>,
    pub vehicle_ids: Option<String>,
    pub push_time: Option<String>,
    pub push_interval_minutes: Option<i32>,
    pub test_days: Option<i32>,
}

#[derive(Debug, Clone, Deserialize, utoipa::IntoParams)]
pub struct OpenapiPlatformQuery {
    pub page: Option<i32>,
    pub page_size: Option<i32>,
    pub name: Option<String>,
    pub status: Option<String>,
}

impl OpenapiPlatform {
    pub fn new(name: String, url: String, api_key: String, status: String) -> Self {
        Self {
            id: 0,
            name,
            url,
            api_key,
            app_secret: String::new(),
            auth_type: "bearer".to_string(),
            push_endpoint: String::new(),
            event_types: "[]".to_string(),
            status,
            push_mode: "scheduled".to_string(),
            vehicle_ids: "[]".to_string(),
            push_time: "23:00".to_string(),
            push_interval_minutes: 60,
            test_days: 1,
            test_end_date: None,
            last_push_time: None,
            push_status: "idle".to_string(),
            created_at: Utc::now().naive_utc(),
            updated_at: None,
        }
    }

    pub fn update(
        &mut self,
        name: Option<String>,
        url: Option<String>,
        api_key: Option<String>,
        app_secret: Option<String>,
        auth_type: Option<String>,
        push_endpoint: Option<String>,
        event_types: Option<String>,
        status: Option<String>,
        push_mode: Option<String>,
        vehicle_ids: Option<String>,
        push_time: Option<String>,
        push_interval_minutes: Option<i32>,
        test_days: Option<i32>,
    ) {
        if let Some(name) = name {
            self.name = name;
        }
        if let Some(url) = url {
            self.url = url;
        }
        if let Some(api_key) = api_key {
            self.api_key = api_key;
        }
        if let Some(app_secret) = app_secret {
            self.app_secret = app_secret;
        }
        if let Some(auth_type) = auth_type {
            self.auth_type = auth_type;
        }
        if let Some(push_endpoint) = push_endpoint {
            self.push_endpoint = push_endpoint;
        }
        if let Some(event_types) = event_types {
            self.event_types = event_types;
        }
        if let Some(status) = status {
            self.status = status;
        }
        if let Some(push_mode) = push_mode {
            self.push_mode = push_mode;
        }
        if let Some(vehicle_ids) = vehicle_ids {
            self.vehicle_ids = vehicle_ids;
        }
        if let Some(push_time) = push_time {
            self.push_time = push_time;
        }
        if let Some(push_interval_minutes) = push_interval_minutes {
            self.push_interval_minutes = push_interval_minutes;
        }
        if let Some(test_days) = test_days {
            self.test_days = test_days;
        }
        self.updated_at = Some(Utc::now().naive_utc());
    }

    pub fn is_active(&self) -> bool {
        self.status == "active"
    }

    pub fn get_vehicle_ids(&self) -> Vec<i32> {
        serde_json::from_str(&self.vehicle_ids).unwrap_or_default()
    }

    pub fn is_test_mode(&self) -> bool {
        self.push_mode == "test"
    }

    pub fn is_scheduled_mode(&self) -> bool {
        self.push_mode == "scheduled"
    }

    pub fn is_realtime_mode(&self) -> bool {
        self.push_mode == "realtime"
    }

    pub fn is_test_expired(&self) -> bool {
        match self.test_end_date {
            Some(end_date) => {
                let today = chrono::Local::now().date_naive();
                today > end_date
            },
            None => false,
        }
    }

    pub fn set_test_end_date(&mut self) {
        let end_date =
            chrono::Local::now().date_naive() + chrono::Duration::days(self.test_days as i64);
        self.test_end_date = Some(end_date);
    }
}
