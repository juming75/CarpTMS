# CarpTMS TypeScript SDK

CarpTMS 交通运输管理系统 TypeScript SDK，封装车辆管理、实时位置、视频流、JT808 指令下发与历史轨迹查询等接口。

## 安装

```bash
npm install @carptms/sdk
# 或
yarn add @carptms/sdk
```

> 本 SDK 依赖运行环境提供全局 `fetch` 与 `WebSocket`（Node.js 18+、现代浏览器原生支持）。

## 快速开始

```ts
import { CarpTMSClient } from '@carptms/sdk';

const client = new CarpTMSClient('http://115.231.221.70:8082');

// 1. 登录（登录成功后自动保存 token，后续请求自动携带）
const auth = await client.login('admin', 'your_password');
console.log('当前用户:', auth.user);

// 2. 获取车辆列表
const page = await client.getVehicles({ page: 1, page_size: 20 });
console.log(`共 ${page.total} 辆车`, page.list);

// 3. 获取车辆详情
const vehicle = await client.getVehicle(1);
console.log(vehicle.license_plate);

// 4. 更新车辆
const updated = await client.updateVehicle(1, { driver_name: '张三' });

// 5. 获取车辆实时位置
const loc = await client.getVehicleLocation(1);
console.log(`经度: ${loc.longitude}, 纬度: ${loc.latitude}, 速度: ${loc.speed}`);

// 6. 获取视频流播放地址
const stream = await client.getVideoStream('13800138000', 1);
console.log('播放地址:', stream.url);

// 7. 下发 JT808 指令（位置查询）
const resp = await client.sendCommand('13800138000', {
  command_type: 'position_query',
});
console.log('指令下发结果:', resp);

// 8. 查询历史轨迹
const points = await client.getTrajectory(
  '13800138000',
  '2024-01-01T00:00:00Z',
  '2024-01-02T00:00:00Z',
);
console.log(`轨迹点数: ${points.length}`);
```

## 预置令牌使用

如果已持有 JWT 访问令牌，可跳过登录直接使用：

```ts
const client = new CarpTMSClient('http://115.231.221.70:8082', '<your_jwt_token>');
const vehicles = await client.getVehicles();
```

## 实时位置追踪（WebSocket）

```ts
import { RealtimeTracker } from '@carptms/sdk';

const tracker = new RealtimeTracker(
  'ws://115.231.221.70:8082/ws',
  auth.access_token,
);

tracker.onPosition((pos) => {
  console.log(`终端 ${pos.terminal_no} 位置更新:`, pos.latitude, pos.longitude);
});

tracker.onAlarm((alarm) => {
  console.warn(`报警: ${alarm.alarm_type}`, alarm);
});

await tracker.connect();
tracker.subscribePosition('13800138000');
tracker.subscribeAlarm('13800138000');

// 不再使用时关闭
// tracker.disconnect();
```

## 错误处理

```ts
import { CarpTMSClient, CarpTMSError } from '@carptms/sdk';

try {
  await client.getVehicle(999999);
} catch (err) {
  if (err instanceof CarpTMSError) {
    console.error(`状态码: ${err.statusCode}, 详情: ${err.detail}`);
  }
}
```

## 构建

```bash
npm install
npm run build
```

构建产物输出到 `dist/`，包含 `index.js` 与 `index.d.ts`。

## API 一览

| 方法 | 说明 | HTTP |
| --- | --- | --- |
| `login(username, password)` | 用户登录 | POST /api/auth/login |
| `getVehicles(params?)` | 车辆列表（分页） | GET /api/vehicles |
| `getVehicle(id)` | 车辆详情 | GET /api/vehicles/{id} |
| `updateVehicle(id, data)` | 更新车辆 | PUT /api/vehicles/{id} |
| `getVehicleLocation(vehicleId)` | 实时位置 | GET /api/bff/vehicles/{id}/location |
| `getVideoStream(terminalNo, channelId)` | 视频流地址 | GET /api/video/streams/{terminalNo}/play |
| `sendCommand(terminalNo, command)` | 下发 JT808 指令 | POST /api/jt808/command |
| `getTrajectory(terminalNo, start, end)` | 历史轨迹 | GET /api/trajectory/{terminalNo} |

## License

MIT
