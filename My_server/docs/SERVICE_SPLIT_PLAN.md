# CarpTMS 核心服务拆分方案

> ADR-014: 单体 → 微服务拆分路线图  
> 状态: **Accepted** | 日期: 2026-08-09

## 1. 拆分目标

将现有单体 `carptms_server` 拆分为 **3 个独立可部署服务**，通过 NATS 消息中间件通信：

```
                    ┌──────────────────────┐
                    │    API Gateway        │
                    │  (Nginx / Envoy)      │
                    └──────┬───────────────┘
                           │
            ┌──────────────┼──────────────┐
            ▼              ▼              ▼
   ┌────────────┐  ┌────────────┐  ┌────────────┐
   │  device-   │  │   data-    │  │  video-    │
   │  gateway   │  │  service   │  │  service   │
   │  (设备接入) │  │ (数据处理)  │  │ (视频流)   │
   └─────┬──────┘  └─────┬──────┘  └─────┬──────┘
         │               │               │
         └───────────────┼───────────────┘
                         ▼
                   ┌───────────┐
                   │   NATS    │
                   │  (消息)   │
                   └───────────┘
```

## 2. 服务边界定义

### 2.1 Device Gateway (设备接入服务)

**职责**: 所有 IoT 设备协议接入、会话管理、指令下发

| 模块 | 迁移来源 | 说明 |
|------|---------|------|
| `protocols::jt808` | `src/protocols/jt808/` | JT808 协议栈 |
| `protocols::jt1078` | `src/protocols/jt1078/` | JT1078 视频协议 |
| `protocols::gb28181` | `src/protocols/gb28181.rs` | GB/T 28181 国标 |
| `device_connection` | `src/device_connection.rs` | 连接管理 (DashMap) |
| `devices` | `src/devices/` | 设备注册/认证 |
| `sensors` | `src/sensors/` | 传感器数据接入 |

**端口**:
- JT808 TCP: 8988
- JT808 UDP: 8988
- JT1078 TCP: 9788
- HTTP API: 8082 (设备管理接口)

**对外事件** (发布到 NATS):
- `device.connected` — 设备上线
- `device.disconnected` — 设备离线
- `device.location` — GPS 位置上报
- `device.alarm` — 设备报警
- `device.raw_data` — 原始传感器数据

**接收事件** (从 NATS 订阅):
- `command.send` — 下发指令到设备

**依赖**: PostgreSQL (设备注册表)、Redis (会话缓存)

---

### 2.2 Data Service (数据处理服务)

**职责**: 业务逻辑、数据聚合、调度、告警处理

| 模块 | 迁移来源 | 说明 |
|------|---------|------|
| `domain` | `src/domain/` | DDD 领域模型 |
| `application` | `src/application/` | CQRS 命令/查询 |
| `dispatch` | `src/dispatch/` | 运输调度 |
| `truck_scale` | `src/truck_scale/` | 地磅称重 |
| `gps_history` | `src/gps_history/` | GPS 历史轨迹 |
| `infrastructure::repositories` | `src/infrastructure/repositories/` | 数据持久化 |
| `services::alarm` | `src/services/alarm.rs` | 告警处理 |

**端口**:
- HTTP API: 8083
- gRPC: 50051 (内部通信)

**接收事件** (从 NATS 订阅):
- `device.location` — 处理 GPS 数据
- `device.alarm` — 告警业务逻辑
- `device.connected/disconnected` — 设备状态更新

**对外事件** (发布到 NATS):
- `dispatch.created` — 调度单创建
- `alarm.acknowledged` — 告警确认
- `data.aggregated` — 数据聚合完成

**依赖**: PostgreSQL (业务数据)、TDengine (GPS 轨迹)、Redis (缓存)

---

### 2.3 Video Service (视频服务)

**职责**: 视频流处理、转码、分发、录制

| 模块 | 迁移来源 | 说明 |
|------|---------|------|
| `video` | `src/video/` | 视频流管理 |
| `websocket` | `src/websocket/` | WebSocket 推送 |
| `protocols::jt1078` (媒体部分) | `src/protocols/jt1078/` | RTP 解包 |

**端口**:
- HTTP API: 8084
- RTMP: 1935
- HLS: 8085
- WebSocket: 8089

**接收事件** (从 NATS 订阅):
- `video.start` — 开始拉流
- `video.stop` — 停止推流
- `device.connected` — 设备上线自动建链

**对外事件** (发布到 NATS):
- `video.stream.started` — 流已建立
- `video.stream.stopped` — 流已停止
- `video.recording.complete` — 录制完成

**依赖**: 本地存储 (HLS/录制文件)、Redis (流状态)

---

## 3. 通信契约

### 3.1 NATS Subject 命名规范

```
carptms.{domain}.{event_type}

示例:
  carptms.device.connected
  carptms.device.location.{phone}   # 按设备路由
  carptms.video.start
  carptms.command.send.{phone}      # 指令下发
```

### 3.2 消息格式 (CloudEvents 兼容)

```json
{
  "specversion": "1.0",
  "type": "carptms.device.location",
  "source": "device-gateway",
  "id": "uuid-v4",
  "time": "2026-08-09T10:00:00Z",
  "data": {
    "phone": "浙GA1234",
    "latitude": 30.1234,
    "longitude": 120.5678,
    "speed": 60.0,
    "direction": 180.0
  }
}
```

### 3.3 请求-响应模式 (gRPC)

对于需要同步响应的场景 (如查询设备状态)，使用 gRPC：

```protobuf
service DeviceService {
  rpc GetDeviceStatus (DeviceRequest) returns (DeviceStatus);
  rpc SendCommand (CommandRequest) returns (CommandResponse);
}
```

## 4. 拆分路线图

### Phase A: 共享类型提取 (当前)

- [x] 创建 `carptms-shared` crate
- [x] 定义服务间通信 trait
- [x] 定义 NATS subject 常量
- [x] 定义事件消息类型

### Phase B: 模块边界清晰化 (Week 10-12)

- [ ] 消除跨域直接函数调用 → 改用事件总线
- [ ] `video` 模块完全独立 (不依赖 `device_connection`)
- [ ] `protocols` 模块独立 (不依赖 `domain`)
- [ ] 每个域有自己的 `main.rs` 入口

### Phase C: 独立部署 (Week 12-14)

- [ ] 每个服务独立 Docker 镜像
- [ ] K8s 独立 Deployment + Service
- [ ] NATS 集群部署
- [ ] 服务发现注册

### Phase D: 独立扩缩 (Week 14-16)

- [ ] Video Service 独立 HPA (按带宽/连接数)
- [ ] Device Gateway 独立 HPA (按连接数)
- [ ] Data Service 独立 HPA (按 CPU/QPS)

## 5. 数据库策略

| 服务 | 数据库 | 隔离策略 |
|------|--------|---------|
| Device Gateway | PostgreSQL `device_db` | 设备注册表、会话缓存 |
| Data Service | PostgreSQL `data_db` + TDengine | 业务数据、GPS 轨迹 |
| Video Service | 无 (Redis + 文件系统) | 流状态、录制文件 |

**迁移策略**: 使用 schema 前缀隔离，逐步迁移到独立数据库实例。

## 6. 当前代码准备

本阶段在代码层面完成的拆分准备工作：

1. **`carptms-shared` crate** — 共享类型定义
2. **`ServiceRole` enum** — 启动时选择服务角色
3. **NATS 事件桥接** — 已在 8.2 完成
4. **K8s 独立 manifest** — 已在 8.7 完成基础，本任务补充拆分版

## 7. 风险与缓解

| 风险 | 影响 | 缓解措施 |
|------|------|---------|
| 网络延迟增加 | 跨服务调用变慢 | 本地缓存 + 事件驱动减少同步调用 |
| 数据一致性 | 分布式事务 | 最终一致性 + Saga 模式 |
| 运维复杂度 | 部署/监控成本 | K8s + Prometheus + Grafana 统一监控 |
| 调试困难 | 跨服务追踪 | OpenTelemetry 全链路 trace_id |
