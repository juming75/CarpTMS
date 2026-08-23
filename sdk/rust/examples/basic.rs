//! CarpTMS Rust SDK 基础示例
//!
//! 运行：`cargo run --example basic`

use carptms_sdk::{CarpTmsClient, Jt808Command};
use serde_json::json;

#[tokio::main]
async fn main() -> carptms_sdk::Result<()> {
    // 后端地址
    let client = CarpTmsClient::new("http://115.231.221.70:8082");

    // 1. 登录（成功后自动保存 token）
    let auth = client.login("admin", "your_password").await?;
    println!("✅ 登录成功，当前用户: {}（角色: {}）", auth.user.username, auth.user.role);

    // 2. 获取车辆列表
    let vehicles = client.get_vehicles(1, 20).await?;
    println!("🚗 车辆列表（共 {} 辆）:", vehicles.len());
    for v in vehicles.iter().take(5) {
        println!(
            "  - [{}] {} {}（终端: {}）",
            v.vehicle_id,
            v.vehicle_name,
            v.license_plate,
            v.terminal_no.as_deref().unwrap_or("未绑定"),
        );
    }

    if let Some(first) = vehicles.first() {
        // 3. 获取车辆详情
        let vehicle = client.get_vehicle(first.vehicle_id as i64).await?;
        println!("📋 车辆详情: {} {}", vehicle.vehicle_name, vehicle.license_plate);

        // 4. 更新车辆
        let mut update = carptms_sdk::UpdateVehicleRequest::default();
        update.remark = Some("SDK 更新测试".to_string());
        let _updated = client.update_vehicle(first.vehicle_id as i64, &update).await?;
        println!("✏️ 车辆已更新");

        // 5. 获取实时位置
        if let Some(loc) = client.get_vehicle_location(first.vehicle_id as i64).await? {
            println!(
                "📍 实时位置: 经度 {}, 纬度 {}, 速度 {}",
                loc.longitude, loc.latitude, loc.speed.unwrap_or(0.0),
            );
        }
    }

    // 6. 下发 JT808 指令（位置查询）
    let terminal_no = "13800138000";
    let command = Jt808Command {
        terminal_no: terminal_no.to_string(),
        command_type: json!("position_query"),
        parameters: None,
    };
    let resp = client.send_command(terminal_no, &command).await?;
    println!("📡 指令下发结果: success={}", resp.success);

    // 7. 查询历史轨迹
    let points = client
        .get_trajectory(terminal_no, "2024-01-01T00:00:00Z", "2024-01-02T00:00:00Z")
        .await?;
    println!("📈 历史轨迹点数: {}", points.len());

    Ok(())
}
