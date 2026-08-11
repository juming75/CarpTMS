# 离线部署准备清单

## 📥 需要用 U 盘下载的软件（联网机器上）

### 1. 必需软件（离线机器上安装）
| 软件 | 下载地址 | 说明 |
|------|---------|------|
| **Podman Desktop** | [https://podman-desktop.io/](https://podman-desktop.io/) | Windows/macOS 推荐，包含 Podman 和 compose |
| **Podman（Linux）** | [https://podman.io/](https://podman.io/) | Linux 系统单独安装 |

**推荐：使用 Podman Desktop（最简单）**

---

## 📋 完整的准备步骤（在联网机器上操作）

### 第一步：下载并准备安装文件
```
U盘/
├── Podman Desktop 安装程序.exe  (Windows)
├── 🍎 Podman Desktop.dmg         (macOS)
└── carptms2.0/                  (项目文件夹)
    ├── podman-compose.yml
    ├── export_offline_images.ps1
    ├── import_offline_images.ps1
    ├── My_server/
    ├── My_client/
    └── ...
```

### 第二步：在联网机器上准备镜像
```powershell
# 1. 进入项目目录
cd carptms2.0

# 2. 运行导出脚本（自动拉取、构建、导出所有镜像）
.\export_offline_images.ps1
```

这会生成：
```
carptms2.0/offline_images/
├── postgres-15-alpine.tar
├── redis-7-alpine.tar
├── nginx-alpine.tar
├── carptms-backend.tar
├── carptms-frontend.tar
└── DEPLOY_MANIFEST.txt
```

### 第三步：把所有文件复制到 U 盘
```
U盘/
├── Podman Desktop 安装程序.exe
├── carptms2.0/                      (整个项目)
└── carptms2.0/offline_images/       (镜像文件，约 1-2GB)
```

---

## 🖥️ 在离线机器上部署

### 第一步：安装 Podman Desktop
1. 从 U 盘运行安装程序
2. 启动 Podman Desktop
3. 确认 Podman 可以运行

### 第二步：复制文件到离线机器
将 U 盘里的 `carptms2.0` 文件夹复制到离线机器上。

### 第三步：导入镜像
```powershell
cd carptms2.0
.\import_offline_images.ps1
```

### 第四步：启动服务
```powershell
podman-compose up -d
```

### 第五步：访问应用
打开浏览器访问：http://localhost:3000

---

## 💾 预期文件大小

| 文件 | 大小 |
|------|------|
| Podman Desktop 安装程序 | ~100-200 MB |
| postgres-15-alpine.tar | ~100 MB |
| redis-7-alpine.tar | ~30 MB |
| nginx-alpine.tar | ~10 MB |
| carptms-backend.tar | ~100-200 MB |
| carptms-frontend.tar | ~50-100 MB |
| **总计** | **~500 MB - 1 GB** |

---

## 🎯 总结

### 您只需要下载：
1. **Podman Desktop**（唯一需要安装的软件）
2. 导出脚本生成的镜像 tar 文件
3. 项目源代码

### 不需要下载安装：
- ❌ Node.js
- ❌ Rust
- ❌ PostgreSQL
- ❌ Redis

---

## 📖 详细文档
- 本地开发指南：[LOCAL_DEVELOPMENT.md](LOCAL_DEVELOPMENT.md)
- Podman 完整指南：[PODMAN_GUIDE.md](PODMAN_GUIDE.md)
