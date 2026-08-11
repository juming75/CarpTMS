# CarpTMS Client

动态车辆管理系统 - Electron + Vue 3 桌面客户端

## 技术栈

- **前端框架**: Vue 3 + TypeScript
- **桌面端**: Electron
- **UI组件库**: Element Plus
- **状态管理**: Pinia
- **路由**: Vue Router
- **图表**: ECharts
- **本地数据库**: SQLite (better-sqlite3)
- **HTTP客户端**: Axios

## 项目结构

```
My_client/
├── electron/              # Electron 主进程
│   ├── main.js          # 主进程入口
│   └── preload.js       # 预加载脚本
├── src/                 # Vue 3 源代码
│   ├── api/            # API 调用封装
│   ├── components/      # 通用组件
│   ├── layout/         # 布局组件
│   ├── services/       # 本地服务SQLite等
│   ├── types/          # TypeScript 类型
│   ├── views/          # 页面视图
│   ├── router/         # 路由配置
│   ├── App.vue         # 根组件
│   └── main.ts         # 应用入口
├── package.json
├── vite.config.ts
├── tsconfig.json
└── start.bat          # Windows 启动脚本
```

## 快速开始

### 1. 安装依赖

```bash
npm install
```

### 2. 启动开发

**Windows:**

```bash
start.bat
```

**或手动启动:**

```bash
npm run electron:dev
```

### 3. 构建打包

```bash
npm run electron:build
```

构建输出文件位于 `dist_electron/` 目录下

## 功能模块

- [x] 用户登录
- [x] 仪表盘：里程统计、图表等
- [x] 车辆管理：CRUD、分页筛选
- [ ] 实时位置：开发中
- [ ] 历史轨迹查询：开发中
- [ ] 电子围栏模块：开发中
- [ ] 系统设置：开发中
- [ ] 数据同步：开发中

## API 通信

前端通过 Axios 与 `My_server` (Rust + Actix) 通信：

```typescript
// API 服务地址: http://localhost:8080
import { vehicleApi } from '@/api';

// 获取车辆列表
const vehicles = await vehicleApi.getAll();

// 创建车辆
const vehicle = await vehicleApi.create({
  vehicle_name: '测试车辆',
  device_id: 'DEV001',
  own_no: '粤A12345',
  group_id: 1,
});
```

## 本地数据缓存

使用 SQLite 本地数据库实现离线功能：

```typescript
import { localVehicleService } from '@/services/localDB';

// 获取所有车辆
const vehicles = await localVehicleService.getAll();

// 保存到本地
await localVehicleService.save(vehicle);
```

## 数据同步

客户端与服务器数据同步机制：

1. 客户端将数据保存到本地 SQLite
2. 在线/手动触发同步到服务器
3. 同步成功后更新本地同步状态

## 打包说明

### Electron Builder 配置

- **应用ID**: `com.CarpTMS.client`
- **应用名称**: `CarpTMS Client`
- **输出目录**: `dist_electron/`
- **Windows 目标**: NSIS 安装包 + 便携版

### Vite 配置

- **开发服务器端口**: 5173
- **API 代理**: `/api` -> `http://localhost:8080`
- **输出目录**: `dist/`

## 开发注意事项

### 1. Electron 安全

- 使用 `contextIsolation: true` 启用上下文隔离
- 通过 `preload.js` 安全暴露 API
- 禁用 `nodeIntegration`

### 2. SQLite 使用

- 只在 Electron 主进程使用
- 渲染进程通过 IPC 与主进程通信
- 使用 `better-sqlite3` 同步 API

### 3. 路由模式

使用 `createWebHashHistory` 避免路由问题：

```typescript
const router = createRouter({
  history: createWebHashHistory(),
  routes,
});
```

## 常见问题

### 1. 依赖安装失败

```bash
# 清除缓存重新安装
npm cache clean --force
rm -rf node_modules
npm install
```

### 2. Electron 启动失败

确保已安装 Node.js 和 npm：

```bash
node --version
npm --version
```

### 3. SQLite 数据库问题

确保 `better-sqlite3` 正确编译：

```bash
npm rebuild better-sqlite3
```

## 未来开发计划

- [ ] 实现实时 WebSocket 连接
- [ ] 增强离线同步功能
- [ ] 添加地图与定位功能
- [ ] 优化打包构建和更新
- [ ] 实现多语言模式
- [ ] 添加系统托盘功能

## 版本信息

- **当前版本**: 1.0.0
- **Electron 版本**: 33.2.0
- **Node.js 要求**: >= 18.0.0

---

**技术支持**: CarpTMS 开发团队
