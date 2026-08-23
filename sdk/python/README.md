# CarpTMS Python SDK

CarpTMS 交通运输管理系统 Python SDK，封装车辆管理、实时位置、视频流、JT808 指令下发与历史轨迹查询等接口。

## 安装

```bash
pip install -e .
# 或直接安装依赖
pip install -r requirements.txt
```

> 核心 HTTP 客户端依赖 `requests`；实时 WebSocket 追踪依赖 `websockets`（可选）。

## 快速开始

```python
from carptms import CarpTMSClient

client = CarpTMSClient("http://115.231.221.70:8082")

# 1. 登录（登录成功后自动保存 token，后续请求自动携带）
auth = client.login("admin", "your_password")
print("当前用户:", auth["user"])

# 2. 获取车辆列表
vehicles = client.get_vehicles(page=1, page_size=20)
print(f"共 {len(vehicles)} 辆车")

# 3. 获取车辆详情
vehicle = client.get_vehicle(1)
print(vehicle["license_plate"])

# 4. 更新车辆
client.update_vehicle(1, {"driver_name": "张三"})

# 5. 获取车辆实时位置
loc = client.get_vehicle_location(1)
print(f"经度: {loc['longitude']}, 纬度: {loc['latitude']}, 速度: {loc.get('speed')}")

# 6. 获取视频流播放地址
stream = client.get_video_stream("13800138000", 1)
print("播放地址:", stream.get("url"))

# 7. 下发 JT808 指令（位置查询）
resp = client.send_command("13800138000", {"command_type": "position_query"})
print("指令下发结果:", resp)

# 8. 查询历史轨迹
points = client.get_trajectory(
    "13800138000",
    "2024-01-01T00:00:00Z",
    "2024-01-02T00:00:00Z",
)
print(f"轨迹点数: {len(points)}")

client.close()
```

## 预置令牌使用

如果已持有 JWT 访问令牌，可跳过登录直接使用：

```python
from carptms import CarpTMSClient

client = CarpTMSClient("http://115.231.221.70:8082", token="<your_jwt_token>")
vehicles = client.get_vehicles()
```

## 上下文管理器

```python
with CarpTMSClient("http://115.231.221.70:8082") as client:
    client.login("admin", "password")
    vehicles = client.get_vehicles()
# 退出 with 块时自动关闭 HTTP 会话
```

## 实时位置追踪（WebSocket）

```python
from carptms import RealtimeTracker

tracker = RealtimeTracker("ws://115.231.221.70:8082/ws", token=auth["access_token"])

tracker.on_position(lambda pos: print(
    f"终端 {pos.get('terminal_no')} 位置更新:", pos.get("latitude"), pos.get("longitude")
))
tracker.on_alarm(lambda alarm: print(f"报警: {alarm.get('alarm_type')}", alarm))

tracker.connect()  # 在后台线程启动
tracker.subscribe_position("13800138000")
tracker.subscribe_alarm("13800138000")

import time
try:
    while True:
        time.sleep(1)
except KeyboardInterrupt:
    tracker.disconnect()
```

## 错误处理

```python
from carptms import CarpTMSClient, CarpTMSError, AuthenticationError, NotFoundError

try:
    client.get_vehicle(999999)
except NotFoundError:
    print("车辆不存在")
except AuthenticationError:
    print("登录已过期，请重新登录")
except CarpTMSError as e:
    print(f"请求失败: {e.message}（状态码: {e.status_code}）")
```

## API 一览

| 方法 | 说明 | HTTP |
| --- | --- | --- |
| `login(username, password)` | 用户登录 | POST /api/auth/login |
| `get_vehicles(page, page_size)` | 车辆列表（分页） | GET /api/vehicles |
| `get_vehicle(vehicle_id)` | 车辆详情 | GET /api/vehicles/{id} |
| `update_vehicle(vehicle_id, data)` | 更新车辆 | PUT /api/vehicles/{id} |
| `get_vehicle_location(vehicle_id)` | 实时位置 | GET /api/bff/vehicles/{id}/location |
| `get_video_stream(terminal_no, channel_id)` | 视频流地址 | GET /api/video/streams/{terminalNo}/play |
| `send_command(terminal_no, command)` | 下发 JT808 指令 | POST /api/jt808/command |
| `get_trajectory(terminal_no, start_time, end_time)` | 历史轨迹 | GET /api/trajectory/{terminalNo} |

## License

MIT
