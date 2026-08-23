# CarpTMS Java SDK

CarpTMS 交通运输管理系统 Java SDK，封装车辆管理、实时位置、视频流、JT808 指令下发与历史轨迹查询等接口。

## 环境要求

- JDK 17+
- Maven 3.6+

## 安装

```bash
mvn clean install
```

在项目中引入依赖：

```xml
<dependency>
    <groupId>com.carptms</groupId>
    <artifactId>carptms-sdk</artifactId>
    <version>1.0.0</version>
</dependency>
```

## 快速开始

```java
import com.carptms.sdk.CarpTMSClient;
import com.carptms.sdk.model.*;

CarpTMSClient client = new CarpTMSClient("http://115.231.221.70:8082");

// 1. 登录（登录成功后自动保存 token，后续请求自动携带）
AuthResponse auth = client.login("admin", "your_password");
System.out.println("当前用户: " + auth.getUser().getUsername());

// 2. 获取车辆列表
List<Vehicle> vehicles = client.getVehicles(1, 20);
System.out.println("共 " + vehicles.size() + " 辆车");

// 3. 获取车辆详情
Vehicle vehicle = client.getVehicle(1);
System.out.println(vehicle.getLicensePlate());

// 4. 更新车辆
UpdateVehicleRequest update = new UpdateVehicleRequest();
update.setDriverName("张三");
client.updateVehicle(1, update);

// 5. 获取车辆实时位置
Location loc = client.getVehicleLocation(1);
System.out.printf("经度: %s, 纬度: %s, 速度: %s%n",
        loc.getLongitude(), loc.getLatitude(), loc.getSpeed());

// 6. 获取视频流播放地址
StreamUrl stream = client.getVideoStream("13800138000", 1);
System.out.println("播放地址: " + stream.getUrl());

// 7. 下发 JT808 指令（位置查询）
Jt808Command command = new Jt808Command("13800138000", "position_query");
CommandResponse resp = client.sendCommand("13800138000", command);
System.out.println("指令下发结果: " + resp.isSuccess());

// 8. 查询历史轨迹
List<TrajectoryPoint> points = client.getTrajectory(
        "13800138000", "2024-01-01T00:00:00Z", "2024-01-02T00:00:00Z");
System.out.println("轨迹点数: " + points.size());
```

## 预置令牌使用

如果已持有 JWT 访问令牌，可跳过登录直接使用：

```java
CarpTMSClient client = new CarpTMSClient("http://115.231.221.70:8082", "<your_jwt_token>");
List<Vehicle> vehicles = client.getVehicles(1, 20);
```

## 实时位置追踪（WebSocket）

```java
import com.carptms.sdk.realtime.RealtimeClient;

RealtimeClient tracker = new RealtimeClient("ws://115.231.221.70:8082/ws", auth.getAccessToken());

tracker.onPosition(pos -> System.out.printf(
        "终端 %s 位置更新: %s, %s%n",
        pos.getTerminalNo(), pos.getLatitude(), pos.getLongitude()));
tracker.onAlarm(alarm -> System.out.println("报警: " + alarm));

tracker.connect();
tracker.subscribePosition("13800138000");
tracker.subscribeAlarm("13800138000");

// 不再使用时关闭
// tracker.disconnect();
```

## 错误处理

```java
import com.carptms.sdk.exception.*;

try {
    client.getVehicle(999999);
} catch (AuthenticationException e) {
    System.out.println("登录已过期，请重新登录");
} catch (CarpTMSException e) {
    System.out.println("请求失败: " + e.getMessage() + "（状态码: " + e.getStatusCode() + "）");
}
```

## API 一览

| 方法 | 说明 | HTTP |
| --- | --- | --- |
| `login(username, password)` | 用户登录 | POST /api/auth/login |
| `getVehicles(page, pageSize)` | 车辆列表（分页） | GET /api/vehicles |
| `getVehicle(vehicleId)` | 车辆详情 | GET /api/vehicles/{id} |
| `updateVehicle(vehicleId, data)` | 更新车辆 | PUT /api/vehicles/{id} |
| `getVehicleLocation(vehicleId)` | 实时位置 | GET /api/bff/vehicles/{id}/location |
| `getVideoStream(terminalNo, channelId)` | 视频流地址 | GET /api/video/streams/{terminalNo}/play |
| `sendCommand(terminalNo, command)` | 下发 JT808 指令 | POST /api/jt808/command |
| `getTrajectory(terminalNo, startTime, endTime)` | 历史轨迹 | GET /api/trajectory/{terminalNo} |

## License

MIT
