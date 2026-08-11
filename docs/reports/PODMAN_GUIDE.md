# Podman 使用指南

## 简介
Podman 是 Docker 的开源替代品，兼容 Docker CLI 命令，更适合离线/内网环境。本项目已完全切换到 Podman。

## 快速开始

### 1. 安装 Podman

#### Windows
下载并安装 [Podman Desktop](https://podman-desktop.io/)

#### macOS
```bash
brew install podman podman-compose
```

#### Linux
```bash
# Ubuntu/Debian
sudo apt-get install podman podman-compose

# CentOS/RHEL
sudo yum install podman podman-compose
```

### 2. 使用 Podman 启动本地环境

Podman 命令与 Docker 几乎完全一致！

```powershell
# 开发环境（仅核心服务）
podman-compose up -d

# 查看服务状态
podman-compose ps

# 查看日志
podman-compose logs -f

# 停止服务
podman-compose stop

# 清理环境
podman-compose down -v
```

### 3. 命令对照表
| Docker 命令 | Podman 命令 | 说明 |
|-------------|-------------|------|
| `docker-compose up` | `podman-compose up` | 启动服务 |
| `docker-compose down` | `podman-compose down` | 停止服务 |
| `docker-compose ps` | `podman-compose ps` | 查看状态 |
| `docker-compose logs` | `podman-compose logs` | 查看日志 |
| `docker ps` | `podman ps` | 查看容器 |
| `docker images` | `podman images` | 查看镜像 |

## 离线部署方案

### 1. 在联网机器上准备镜像

```powershell
# 拉取所有需要的镜像
podman pull docker.io/library/postgres:15-alpine
podman pull docker.io/library/redis:7-alpine
podman pull docker.io/library/nginx:alpine

# 构建项目镜像
podman-compose build

# 导出镜像为 tar 文件
podman save -o postgres-15-alpine.tar docker.io/library/postgres:15-alpine
podman save -o redis-7-alpine.tar docker.io/library/redis:7-alpine
podman save -o nginx-alpine.tar docker.io/library/nginx:alpine
podman save -o carptms-server.tar localhost/carptms-server:latest
```

### 2. 将镜像传输到离线机器

将以下文件复制到离线机器：
- 项目源代码
- 所有 `.tar` 镜像文件

### 3. 在离线机器上导入镜像

```powershell
# 导入镜像
podman load -i postgres-15-alpine.tar
podman load -i redis-7-alpine.tar
podman load -i nginx-alpine.tar
podman load -i carptms-server.tar

# 验证镜像
podman images

# 启动服务
podman-compose up -d
```

## Podman 优势

### 1. 无根模式（Rootless）
- 不需要管理员权限
- 更安全

### 2. 无守护进程
- 不需要后台运行服务
- 资源占用更少

### 3. 更好的离线支持
- 镜像管理更灵活
- 导入导出更方便

## 常见问题

### Q: 部署配置文件在哪？
A: 主配置文件是 `podman-compose.yml`，微服务架构使用 `podman-compose.microservices.yml`。

### Q: 性能怎么样？
A: Podman 与 Docker 性能相近，底层都是用 OCI 标准。

### Q: 镜像存储在哪里？
A: Windows: `%USERPROFILE%\.local\share\containers\storage`