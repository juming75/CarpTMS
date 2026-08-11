# CarpTMS 本地开发环境（Podman版）

## 快速启动

### 前置条件
1. **Podman** 和 **podman-compose** 已安装
2. 无需安装 Node.js、Rust、PostgreSQL、Redis等
3. 推荐使用 Podman Desktop（图形界面）

### 安装 Podman

#### Windows
1. 下载 [Podman Desktop](https://podman-desktop.io/)
2. 安装并启动 Podman Desktop
3. 在设置中启用 "无根模式" (Rootless)

#### macOS
```bash
brew install podman podman-compose
podman machine init
podman machine start
```

#### Linux
```bash
# Ubuntu/Debian
sudo apt-get install podman podman-compose

# CentOS/RHEL
sudo yum install podman podman-compose
```

### 启动本地开发环境
```powershell
# 在项目根目录执行
podman-compose up -d --build
```

### 访问应用

| 服务 | 地址 | 说明 |
|------|------|------|
| 前端 | http://localhost:3000 | 主应用界面 |
| 后端 API | http://localhost:8082 | API 服务 |
| 后端健康检查 | http://localhost:8082/health | 健康检查接口 |

### 常用命令

```powershell
# 查看服务状态
podman-compose ps

# 查看日志
podman-compose logs -f

# 查看特定服务日志
podman-compose logs -f backend
podman-compose logs -f frontend

# 停止服务
podman-compose stop

# 启动服务
podman-compose start

# 重启服务
podman-compose restart

# 完全清理（包括数据）
podman-compose down -v
```

### 本地开发与生产环境的区别
| 方面 | 本地开发 | 生产环境 |
|------|----------|----------|
| 数据库 | PostgreSQL 单实例 | PostgreSQL 主从复制 |
| 缓存 | Redis 单实例 | Redis 3主3从集群 |
| 后端 | 单实例 | 蓝绿部署2实例等 |
| 监控 | 无 | Prometheus + Grafana |
| 日志级别 | debug | info |
| JWT 过期 | 72小时 | 24小时 |

### 开发工作流

1. **修改前端代码** → 重新构建并重启前端容器：
   ```powershell
   podman-compose up -d --build frontend
   ```

2. **修改后端代码** → 重新构建并重启后端容器：
   ```powershell
   podman-compose up -d --build backend
   ```

3. **修改配置** → 更新 `.env.local` 并重启相关服务：
   ```powershell
   podman-compose restart backend
   ```

### 数据持久化
本地开发环境的数据存储在 Podman 卷中：
- `carptms2_postgres_data`: PostgreSQL 数据
- `carptms2_redis_data`: Redis 数据

如需清理数据：
```powershell
podman-compose down -v
```

### 故障排查

#### 服务无法启动
```powershell
# 查看详细日志
podman-compose logs backend
podman-compose logs frontend
```

#### 端口被占用
修改 `podman-compose.yml` 中的端口映射。

#### 数据库连接失败
确认 PostgreSQL 容器已健康启动：
```powershell
podman ps | grep carptms_postgres
```

#### Podman Machine（Windows/macOS）
如果遇到问题，尝试重启 Podman Machine：
```powershell
podman machine stop
podman machine start
```

## 架构说明

### 服务关系
```
浏览器
   ↓ (http://localhost:3000)
前端 (Nginx)
   ↓ (/api → http://localhost:8082)
后端 (Actix Web)
   ├→ PostgreSQL (数据库)
   └→ Redis (缓存)
```

### 网络
所有服务运行在 `carptms2_carptms_network` Podman 网络中，服务之间通过容器名互访。

### 环境变量
- 本地开发使用 `My_server/.env.local`
- 生产环境使用 `My_server/.env`

## 无根模式（Rootless）优势

### 安全性
- 不需要管理员/root 权限
- 容器运行在普通用户权限下
- 更好的安全隔离

### 便利性
- 不需要后台守护进程
- 资源占用更少
- 适合个人开发环境

## 离线部署

详细的离线部署指南请参考 [PODMAN_GUIDE.md](PODMAN_GUIDE.md)

### 快速离线部署
1. **在联网机器上导出镜像**
   ```powershell
   .\export_offline_images.ps1
   ```

2. **复制文件到离线机器**
   - 项目源代码
   - `offline_images` 目录

3. **在离线机器上导入并启动**
   ```powershell
   .\import_offline_images.ps1
   podman-compose up -d
   ```

## 生产环境部署

开发完成后，进入 `My_server` 目录使用完整的生产配置：

```powershell
cd My_server
podman-compose up -d
```

生产配置包含：
- PostgreSQL 主从复制
- Redis 集群（3主3从）
- 蓝绿部署（2个后端实例）
- Prometheus + Grafana 监控
- Nginx 负载均衡
