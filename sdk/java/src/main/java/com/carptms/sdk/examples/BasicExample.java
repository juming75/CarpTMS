package com.carptms.sdk.examples;

import com.carptms.sdk.CarpTMSClient;
import com.carptms.sdk.model.AuthResponse;
import com.carptms.sdk.model.CommandResponse;
import com.carptms.sdk.model.Location;
import com.carptms.sdk.model.TrajectoryPoint;
import com.carptms.sdk.model.UpdateVehicleRequest;
import com.carptms.sdk.model.Vehicle;
import com.carptms.sdk.model.Jt808Command;

import java.util.List;

/**
 * CarpTMS Java SDK 基础示例。
 *
 * <p>运行前请确保已通过 Maven 安装依赖：{@code mvn compile}
 */
public class BasicExample {

    public static void main(String[] args) {
        // 后端地址
        CarpTMSClient client = new CarpTMSClient("http://115.231.221.70:8082");

        try {
            // 1. 登录（成功后自动保存 token）
            AuthResponse auth = client.login("admin", "your_password");
            System.out.println("✅ 登录成功，当前用户: "
                    + auth.getUser().getUsername() + "（角色: " + auth.getUser().getRole() + "）");

            // 2. 获取车辆列表
            List<Vehicle> vehicles = client.getVehicles(1, 20);
            System.out.println("🚗 车辆列表（共 " + vehicles.size() + " 辆）:");
            for (int i = 0; i < Math.min(5, vehicles.size()); i++) {
                Vehicle v = vehicles.get(i);
                System.out.println("  - [" + v.getVehicleId() + "] " + v.getVehicleName()
                        + " " + v.getLicensePlate()
                        + "（终端: " + (v.getTerminalNo() != null ? v.getTerminalNo() : "未绑定") + "）");
            }

            if (!vehicles.isEmpty()) {
                long firstId = vehicles.get(0).getVehicleId();

                // 3. 获取车辆详情
                Vehicle vehicle = client.getVehicle(firstId);
                System.out.println("📋 车辆详情: " + vehicle.getVehicleName() + " " + vehicle.getLicensePlate());

                // 4. 更新车辆
                UpdateVehicleRequest update = new UpdateVehicleRequest();
                update.setRemark("SDK 更新测试");
                client.updateVehicle(firstId, update);
                System.out.println("✏️ 车辆已更新");

                // 5. 获取实时位置
                try {
                    Location loc = client.getVehicleLocation(firstId);
                    System.out.println("📍 实时位置: 经度 " + loc.getLongitude()
                            + ", 纬度 " + loc.getLatitude()
                            + ", 速度 " + loc.getSpeed());
                } catch (Exception e) {
                    System.out.println("⚠️ 获取位置失败: " + e.getMessage());
                }
            }

            // 6. 下发 JT808 指令（位置查询）
            String terminalNo = "13800138000";
            Jt808Command command = new Jt808Command(terminalNo, "position_query");
            CommandResponse resp = client.sendCommand(terminalNo, command);
            System.out.println("📡 指令下发结果: success=" + resp.isSuccess());

            // 7. 查询历史轨迹
            List<TrajectoryPoint> points = client.getTrajectory(
                    terminalNo, "2024-01-01T00:00:00Z", "2024-01-02T00:00:00Z");
            System.out.println("📈 历史轨迹点数: " + points.size());

        } catch (Exception e) {
            System.err.println("❌ 执行失败: " + e.getMessage());
            e.printStackTrace();
        }
    }
}
