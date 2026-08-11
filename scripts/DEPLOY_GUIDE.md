# CarpTMS 部署指南

## 当前状态

✅ **已完成：**
- 协议解析模块已优化（JT808/JT1078）
- 编译成功，生成了新版本可执行文件
- NAT 配置脚本已生成
- SQL 配置脚本已生成

❌ **未完成：**
- 无法通过 WinRM 自动部署到服务器（本地 WinRM 配置问题）

## 需要手动执行的部署步骤

### 步骤 1：上传文件到服务器

**方式 A：使用 RDP 远程桌面（推荐）**
```
1. 使用远程桌面连接到 115.231.221.70
2. 用户名：Administrator 或 carptms
3. 密码：Carptms@2026!
4. 将以下文件复制到服务器的 C:\opt\carptms\ 目录：
   - d:\studying\Codecargo\carptms\My_server\target\release\carptms_server.exe
   - d:\studying\Codecargo\carptms\scripts\setup_nat_forwarding.sh
   - d:\studying\Codecargo\carptms\scripts\configure_vehicle_terminals.sql
```

**方式 B：使用文件共享**
```
\\115.231.221.70\C$\opt\carptms\
```

### 步骤 2：在服务器上执行部署

**方式 A：使用 PowerShell 脚本（推荐）**
```powershell
# 以管理员身份运行 PowerShell
cd C:\opt\carptms\scripts
.\deploy_complete.ps1
```

**方式 B：手动执行命令**

#### 2.1 停止旧服务
```powershell
Get-Process -Name "carptms_server" -ErrorAction SilentlyContinue | Stop-Process -Force
```

#### 2.2 配置 NAT 端口转发
```powershell
# 添加 NAT 规则
netsh interface portproxy add v4tov4 listenport=8988 listenaddress=0.0.0.0 connectport=8988 connectaddress=192.168.0.231 protocol=tcp
netsh interface portproxy add v4tov4 listenport=8988 listenaddress=0.0.0.0 connectport=8988 connectaddress=192.168.0.231 protocol=udp
netsh interface portproxy add v4tov4 listenport=9788 listenaddress=0.0.0.0 connectport=9788 connectaddress=192.168.0.231 protocol=tcp
netsh interface portproxy add v4tov4 listenport=9788 listenaddress=0.0.0.0 connectport=9788 connectaddress=192.168.0.231 protocol=udp

# 验证 NAT 规则
netsh interface portproxy show all
```

#### 2.3 配置数据库
```powershell
# 使用 psql 执行 SQL 脚本
$env:PGPASSWORD = "123"
& "C:\Program Files\PostgreSQL\14\bin\psql.exe" -h 192.168.0.146 -U postgres -d carptms_db -f C:\opt\carptms\scripts\configure_vehicle_terminals.sql
```

#### 2.4 启动新服务
```powershell
Start-Process -FilePath "C:\opt\carptms\carptms_server.exe" -WorkingDirectory "C:\opt\carptms" -WindowStyle Hidden
```

#### 2.5 验证部署
```powershell
# 检查进程
Get-Process -Name "carptms_server"

# 检查端口
netstat -an | Select-String "8988|9788|8082"

# 检查健康状态
Invoke-RestMethod -Uri "http://localhost:8082/health"

# 查看日志
Get-Content "C:\opt\carptms\logs\stdout.log" -Tail 50
```

### 步骤 3：测试 JT808/JT1078 数据接收

```powershell
# 实时监控日志
Get-Content "C:\opt\carptms\logs\stdout.log" -Wait | Select-String "\[JT808\]|\[JT1078\]"
```

## 故障排查

### 问题 1：WinRM 连接失败
**解决方案：**
- 在本地以管理员身份运行 PowerShell
- 执行：`Set-Item WSMan:\localhost\Client\TrustedHosts -Value "115.231.221.70" -Force`
- 然后重新尝试连接

### 问题 2：NAT 转发不生效
**解决方案：**
- 检查 Windows 防火墙是否允许端口 8988 和 9788
- 执行：
  ```powershell
  netsh advfirewall firewall add rule name="JT808 TCP" dir=in action=allow protocol=TCP localport=8988
  netsh advfirewall firewall add rule name="JT808 UDP" dir=in action=allow protocol=UDP localport=8988
  netsh advfirewall firewall add rule name="JT1078 TCP" dir=in action=allow protocol=TCP localport=9788
  netsh advfirewall firewall add rule name="JT1078 UDP" dir=in action=allow protocol=UDP localport=9788
  ```

### 问题 3：设备数据未接收
**解决方案：**
- 检查设备是否配置了正确的服务器 IP 和端口
- 检查 NAT 转发规则是否正确
- 查看日志中的 `[JT808]` 和 `[JT1078]` 记录
- 检查 `jt808_unmatched_devices` 表是否有数据

## 验证清单

部署完成后，请确认以下项目：

- [ ] 服务进程正常运行
- [ ] 端口 8988 同时监听 TCP 和 UDP
- [ ] 端口 9788 同时监听 TCP 和 UDP
- [ ] NAT 规则已配置（8988/9788 TCP+UDP）
- [ ] vehicle_terminals 表已配置沪A88888关联
- [ ] 健康检查 API 返回正常
- [ ] 日志中有 JT808/JT1078 数据接收记录

## 文件清单

### 本地文件
- `d:\studying\Codecargo\carptms\My_server\target\release\carptms_server.exe` - 新版本可执行文件
- `d:\studying\Codecargo\carptms\scripts\setup_nat_forwarding.sh` - NAT 配置脚本
- `d:\studying\Codecargo\carptms\scripts\configure_vehicle_terminals.sql` - SQL 配置脚本
- `d:\studying\Codecargo\carptms\scripts\deploy_complete.ps1` - 完整部署脚本

### 服务器文件
- `C:\opt\carptms\carptms_server.exe` - 服务可执行文件
- `C:\opt\carptms\scripts\` - 脚本目录
- `C:\opt\carptms\logs\stdout.log` - 服务日志

## 联系信息

如有问题，请检查：
1. 服务日志：`C:\opt\carptms\logs\`
2. 数据库连接：192.168.0.146:5432
3. API 地址：http://115.231.221.70:8082/
4. 健康检查：http://115.231.221.70:8082/health
