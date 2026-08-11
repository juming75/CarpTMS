//! 设备用例集成测试
//!
//! 使用 Mock Repository 测试 DeviceUseCases 的完整 CRUD 路径。

use async_trait::async_trait;
use carptms::domain::entities::device::{Device, DeviceCreate, DeviceQuery, DeviceUpdate};
use carptms::domain::use_cases::device::repository::DeviceRepository;
use carptms::domain::use_cases::device::DeviceUseCases;
use chrono::Utc;
use std::sync::Arc;

// ── 测试辅助 ──

fn test_device_create(id: &str) -> DeviceCreate {
    DeviceCreate {
        device_id: id.to_string(),
        device_name: "测试设备".to_string(),
        device_type: "GPS终端".to_string(),
        device_model: "GT-01".to_string(),
        manufacturer: "海康威视".to_string(),
        serial_number: format!("SN-{}", id),
        communication_type: "4G".to_string(),
        sim_card_no: Some("13800138000".to_string()),
        protocol_version: Some("JT/T 808-2019".to_string()),
        ip_address: Some("192.168.1.100".to_string()),
        port: Some(8988),
        mac_address: Some("AA:BB:CC:DD:EE:FF".to_string()),
        install_date: None,
        install_address: None,
        install_technician: None,
        status: 1,
        remark: None,
        video_protocol: None,
        channel_count: None,
        main_resolution: None,
        sub_resolution: None,
        frame_rate: None,
        bitrate: None,
        video_username: None,
        video_password: None,
        ptz_capable: None,
        audio_support: None,
        camera_direction: None,
        storage_days: None,
        network_type: None,
        device_lng: None,
        device_lat: None,
        location_name: None,
        create_user_id: 1,
    }
}

fn mock_device(id: i32, name: &str) -> Device {
    let now = Utc::now().naive_utc();
    Device {
        device_id: id,
        device_name: name.to_string(),
        device_type: "GPS终端".to_string(),
        device_model: "GT-01".to_string(),
        manufacturer: "海康威视".to_string(),
        serial_number: format!("SN-{:04}", id),
        communication_type: "4G".to_string(),
        sim_card_no: Some(format!("138{:08}", id)),
        protocol_version: None,
        ip_address: None,
        port: None,
        mac_address: None,
        install_date: None,
        install_address: None,
        install_technician: None,
        status: 1,
        remark: None,
        video_protocol: None,
        channel_count: None,
        main_resolution: None,
        sub_resolution: None,
        frame_rate: None,
        bitrate: None,
        video_username: None,
        video_password: None,
        ptz_capable: None,
        audio_support: None,
        camera_direction: None,
        storage_days: None,
        network_type: None,
        device_lng: None,
        device_lat: None,
        location_name: None,
        create_user_id: 1,
        create_time: now,
        update_time: None,
        update_user_id: None,
    }
}

// ── Mock Repository ──

struct MockDeviceRepo {
    devices: Vec<Device>,
}

#[async_trait]
impl DeviceRepository for MockDeviceRepo {
    async fn get_devices(&self, _query: DeviceQuery) -> Result<(Vec<Device>, i64), anyhow::Error> {
        Ok((self.devices.clone(), self.devices.len() as i64))
    }

    async fn get_device(&self, terminal_no: &str) -> Result<Option<Device>, anyhow::Error> {
        Ok(self
            .devices
            .iter()
            .find(|d| d.sim_card_no.as_deref() == Some(terminal_no))
            .cloned())
    }

    async fn create_device(&self, device: DeviceCreate) -> Result<Device, anyhow::Error> {
        let mut d = mock_device(self.devices.len() as i32 + 1, &device.device_name);
        d.sim_card_no = device.sim_card_no;
        d.device_type = device.device_type;
        Ok(d)
    }

    async fn update_device(
        &self,
        terminal_no: &str,
        update: DeviceUpdate,
    ) -> Result<Option<Device>, anyhow::Error> {
        let mut found = self
            .devices
            .iter()
            .find(|d| d.sim_card_no.as_deref() == Some(terminal_no))
            .cloned();
        if let Some(ref mut d) = found {
            if let Some(name) = update.device_name {
                d.device_name = name;
            }
            if let Some(dt) = update.device_type {
                d.device_type = dt;
            }
            if let Some(status) = update.status {
                d.status = status;
            }
        }
        Ok(found)
    }

    async fn delete_device(&self, terminal_no: &str) -> Result<bool, anyhow::Error> {
        Ok(self
            .devices
            .iter()
            .any(|d| d.sim_card_no.as_deref() == Some(terminal_no)))
    }
}

// ── 测试用例 ──

#[tokio::test]
async fn test_create_device_success() {
    let repo = Arc::new(MockDeviceRepo { devices: vec![] });
    let uc = DeviceUseCases::new(repo);

    let create = test_device_create("DEV001");
    let result = uc.create_device(create).await;
    assert!(result.is_ok());
    let device = result.unwrap();
    assert_eq!(device.device_name, "测试设备");
    assert_eq!(device.device_type, "GPS终端");
}

#[tokio::test]
async fn test_get_devices() {
    let repo = Arc::new(MockDeviceRepo {
        devices: vec![mock_device(1, "设备A"), mock_device(2, "设备B")],
    });
    let uc = DeviceUseCases::new(repo);

    let query = DeviceQuery {
        page: Some(1),
        page_size: Some(10),
        device_id: None,
        device_name: None,
        device_type: None,
        manufacturer: None,
        status: None,
    };
    let (devices, total) = uc.get_devices(query).await.unwrap();
    assert_eq!(devices.len(), 2);
    assert_eq!(total, 2);
}

#[tokio::test]
async fn test_get_device_by_terminal() {
    let repo = Arc::new(MockDeviceRepo {
        devices: vec![mock_device(1, "设备A")],
    });
    let uc = DeviceUseCases::new(repo);

    let result = uc.get_device("13800000001").await.unwrap();
    assert!(result.is_some());
    assert_eq!(result.unwrap().device_name, "设备A");

    let missing = uc.get_device("nonexistent").await.unwrap();
    assert!(missing.is_none());
}

#[tokio::test]
async fn test_update_device() {
    let repo = Arc::new(MockDeviceRepo {
        devices: vec![mock_device(1, "旧名称")],
    });
    let uc = DeviceUseCases::new(repo);

    let update = DeviceUpdate {
        device_name: Some("新名称".to_string()),
        device_type: None,
        device_model: None,
        manufacturer: None,
        serial_number: None,
        communication_type: None,
        sim_card_no: None,
        protocol_version: None,
        ip_address: None,
        port: None,
        mac_address: None,
        install_date: None,
        install_address: None,
        install_technician: None,
        status: None,
        remark: None,
        video_protocol: None,
        channel_count: None,
        main_resolution: None,
        sub_resolution: None,
        frame_rate: None,
        bitrate: None,
        video_username: None,
        video_password: None,
        ptz_capable: None,
        audio_support: None,
        camera_direction: None,
        storage_days: None,
        network_type: None,
        device_lng: None,
        device_lat: None,
        location_name: None,
        update_user_id: None,
    };
    let result = uc.update_device("13800000001", update).await.unwrap();
    assert!(result.is_some());
    assert_eq!(result.unwrap().device_name, "新名称");
}

#[tokio::test]
async fn test_delete_device() {
    let repo = Arc::new(MockDeviceRepo {
        devices: vec![mock_device(1, "设备A")],
    });
    let uc = DeviceUseCases::new(repo);

    let deleted = uc.delete_device("13800000001").await.unwrap();
    assert!(deleted);

    let deleted_again = uc.delete_device("nonexistent").await.unwrap();
    assert!(!deleted_again);
}
