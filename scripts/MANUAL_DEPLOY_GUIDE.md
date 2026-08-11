# CarpTMS 手动部署指南

## 部署概述

由于无法通过 WinRM 自动部署，请按照以下步骤手动完成部署。

**部署时间**: 2026-07-06  
**目标服务器**: 115.231.221.70  
**内网服务器**: 192.168.0.231

---

## 步骤 1: 上传文件到服务器

### 方式 A: 使用 RDP 远程桌面（推荐）

1. **连接到服务器**
   - 打开远程桌面连接
   - 输入服务器地址: `115.231.221.70`
   - 使用以下凭据登录:
     - 用户名: `Administrator` 或 `carptms`
     - 密码: `Carptms@2026!`

2. **复制文件**
   将以下文件复制到服务器的 `C:\opt\carptms\` 目录:

   **本地文件路径**:
   ```
   d:\studying\Codecargo\carptms\My_server\target\release\carptms_server.exe
   d:\studying\Codecargo\carptms\scripts\setup_nat_forwarding.sh
   d:\studying\Codecargo\carptms\scripts\configure_vehicle_terminals.sql
   d:\studying\Codecargo\carptms\scripts\deploy_complete.ps1
   ```

   **服务器目标路径**:
   ```
   C:\opt\carptms\carptms_server.exe
   C:\opt\carptms\scripts\setup_nat_forwarding.sh
   C:\opt\carptms\scripts\configure_vehicle_terminals.sql
   C:\opt\carptms\scripts\deploy_complete.ps1
   ```

### 方式 B: 使用文件共享（如果可用）

```
\\115.231.221.70\C$\opt\carptms\
```

---

## 步骤 2: 在服务器上执行部署

### 方式 A: 使用 PowerShell 脚本（推荐）

1. **以管理员身份运行 PowerShell**
   - 右键点击 PowerShell
   - 选择"以管理员身份运行"

2. **执行部署脚本**
   ```powershell
   cd C:\opt\carptms\scripts
   .\deploy_complete.ps1
   ```

3. **查看部署日志**
   ```powershell
   Get-Content C:\opt\carptms\deploy.log -Tail 50
   ```

### 方式 B: 手动执行命令

#### 2.1 停止旧服务

```powershell
Get-Process -Name "carptms_server" -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Seconds 3
```

#### 2.2 备份旧版本（可选）

```powershell
$backupName = "carptms_server.exe.backup.$(Get-Date -Format 'yyyyMMdd_HHmmss')"
Copy-Item "C:\opt\carptms\carptms_server.exe" "C:\opt\carptms\$backupName" -Force
Write-Host "旧版本已备份到: $backupName"
```

#### 2.3 配置 NAT 端口转发

```powershell
# 添加 NAT 规则
netsh interface portproxy add v4tov4 listenport=8988 listenaddress=0.0.0.0 connectport=8988 connectaddress=192.168.0.231 protocol=tcp
netsh interface portproxy add v4tov4 listenport=8988 listenaddress=0.0.0.0 connectport=8988 connectaddress=192.168.0.231 protocol=udp
netsh interface portproxy add v4tov4 listenport=9788 listenaddress=0.0.0.0 connectport=9788 connectaddress=192.168.0.231 protocol=tcp
netsh interface portproxy add v4tov4 listenport=9788 listenaddress=0.0.0.0 connectport=9788 connectaddress=192.168.0.231 protocol=udp

# 验证 NAT 规则
netsh interface portproxy show all
```

#### 2.4 配置数据库

```powershell
# 使用 psql 执行 SQL 脚本
$env:PGPASSWORD = "123"
& "C:\Program Files\PostgreSQL\14\bin\psql.exe" -h 192.168.0.146 -U postgres -d carptms_db -f C:\opt\carptms\scripts\configure_vehicle_terminals.sql
```

**SQL 脚本内容**（如果 psql 不可用，可以手动执行）:

```sql
-- 配置沪A88888的终端关联
INSERT INTO vehicle_terminals (
    vehicle_id,
    phone_no,
    vendor_code,
    terminal_type,
    communication_type,
    sim_card_no,
    protocol_version,
    install_position,
    is_primary,
    status,
    create_time,
    create_user_id
) VALUES (
    (SELECT vehicle_id FROM vehicles WHERE license_plate = '沪A88888' LIMIT 1),
    '78044090363',
    NULL,
    NULL,
    'TCP',
    '78044090363',
    'JT808-2019',
    '车头',
    true,
    1,
    NOW(),
    1
)
ON CONFLICT (phone_no) DO UPDATE SET
    vehicle_id = EXCLUDED.vehicle_id,
    sim_card_no = EXCLUDED.sim_card_no,
    protocol_version = EXCLUDED.protocol_version,
    is_primary = EXCLUDED.is_primary,
    status = EXCLUDED.status,
    update_time = NOW(),
    update_user_id = 1;

-- 验证插入结果
SELECT
    vt.vehicle_id,
    v.license_plate,
    vt.phone_no,
    vt.sim_card_no,
    vt.protocol_version,
    vt.is_primary,
    vt.status
FROM vehicle_terminals vt
JOIN vehicles v ON vt.vehicle_id = v.vehicle_id
WHERE vt.phone_no = '78044090363';
```

#### 2.5 启动新服务

```powershell
Start-Process -FilePath "C:\opt\carptms\carptms_server.exe" -WorkingDirectory "C:\opt\carptms" -WindowStyle Hidden
Start-Sleep -Seconds 5
```

#### 2.6 验证部署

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

---

## 步骤 3: 测试 JT808/JT1078 数据接收

### 3.1 实时监控日志

```powershell
Get-Content "C:\opt\carptms\logs\stdout.log" -Wait | Select-String "\[JT808\]|\[JT1078\]"
```

### 3.2 检查数据接收

```powershell
# 查看最近的 JT808 日志
Get-Content "C:\opt\carptms\logs\stdout.log" | Select-String "\[JT808\]" | Select-Object -Last 20

# 查看最近的 JT1078 日志
Get-Content "C:\opt\carptms\logs\stdout.log" | Select-String "\[JT1078" | Select-Object -Last 20
```

### 3.3 检查数据库

```powershell
# 检查 jt808_unmatched_devices 表
$env:PGPASSWORD = "123"
& "C:\Program Files\PostgreSQL\14\bin\psql.exe" -h 192.168.0.146 -U postgres -d carptms_db -c "SELECT * FROM jt808_unmatched_devices ORDER BY received_at DESC LIMIT 10;"

# 检查 vehicle_locations 表
& "C:\Program Files\PostgreSQL\14\bin\psql.exe" -h 192.168.0.146 -U postgres -d carptms_db -c "SELECT * FROM vehicle_locations WHERE vehicle_id = (SELECT vehicle_id FROM vehicles WHERE license_plate = '沪A88888') ORDER BY updated_at DESC LIMIT 5;"
```

---

## 步骤 4: 验证清单

部署完成后，请确认以下项目:

- [ ] 服务进程正常运行（PID 稳定）
- [ ] 端口 8988 同时监听 TCP 和 UDP
- [ ] 端口 9788 同时监听 TCP 和 UDP
- [ ] NAT 规则已配置（8988/9788 TCP+UDP）
- [ ] vehicle_terminals 表已配置沪A88888关联
- [ ] 健康检查 API 返回正常（/health）
- [ ] 日志中有 JT808/JT1078 数据接收记录
- [ ] 数据库中有 GPS 数据写入

---

## 故障排查

### 问题 1: 服务启动失败

**解决方案**:
```powershell
# 查看错误日志
Get-Content "C:\opt\carptms\logs\stderr.log" -Tail 100

# 检查端口是否被占用
netstat -an | Select-String "8082|8988|9788"

# 如果有端口被占用，找到占用进程
Get-NetTCPConnection -LocalPort 8082 -ErrorAction SilentlyContinue | Select-Object OwningProcess
Get-Process -Id <PID> -ErrorAction SilentlyContinue
```

### 问题 2: NAT 转发不生效

**解决方案**:
```powershell
# 检查 Windows 防火墙是否允许端口
netsh advfirewall firewall show rule name=all | Select-String "8988|9788"

# 添加防火墙规则（如果需要）
netsh advfirewall firewall add rule name="JT808 TCP 8988" dir=in action=allow protocol=TCP localport=8988
netsh advfirewall firewall add rule name="JT808 UDP 8988" dir=in action=allow protocol=UDP localport=8988
netsh advfirewall firewall add rule name="JT1078 TCP 9788" dir=in action=allow protocol=TCP localport=9788
netsh advfirewall firewall add rule name="JT1078 UDP 9788" dir=in action=allow protocol=UDP localport=9788
```

### 问题 3: 设备数据未接收

**解决方案**:
```powershell
# 检查是否有 TCP 连接
netstat -an | Select-String "8988" | Select-String "ESTABLISHED"

# 检查日志中的 JT808 记录
Get-Content "C:\opt\carptms\logs\stdout.log" | Select-String "\[JT808\]" | Select-Object -Last 20

# 检查日志中的 JT1078 记录
Get-Content "C:\opt\carptms\logs\stdout.log" | Select-String "\[JT1078" | Select-Object -Last 20

# 检查数据库中的 jt808_unmatched_devices 表
$env:PGPASSWORD = "123"
& "C:\Program Files\PostgreSQL\14\bin\psql.exe" -h 192.168.0.146 -U postgres -d carptms_db -c "SELECT * FROM jt808_unmatched_devices ORDER BY received_at DESC LIMIT 10;"
```

### 问题 4: 沪A88888 仍然离线

**解决方案**:
```powershell
# 检查 vehicle_terminals 表配置
$env:PGPASSWORD = "123"
& "C:\Program Files\PostgreSQL\14\bin\psql.exe" -h 192.168.0.146 -U postgres -d carptms_db -c "SELECT * FROM vehicle_terminals WHERE phone_no = '78044090363';"

# 检查车辆配置
& "C:\Program Files\PostgreSQL\14\bin\psql.exe" -h 192.168.0.146 -U postgres -d carptms_db -c "SELECT * FROM vehicles WHERE license_plate = '沪A88888';"

# 检查 vehicle_locations 表
& "C:\Program Files\PostgreSQL\14\bin\psql.exe" -h 192.168.0.146 -U postgres -d carptms_db -c "SELECT * FROM vehicle_locations WHERE vehicle_id = (SELECT vehicle_id FROM vehicles WHERE license_plate = '沪A88888');"
```

---

## 回滚方案

如果新版本出现问题，可以快速回滚:

```powershell
# 停止新服务
Get-Process -Name "carptms_server" -ErrorAction SilentlyContinue | Stop-Process -Force

# 恢复旧版本
$backupFile = Get-ChildItem "C:\opt\carptms\carptms_server.exe.bak.*" | Sort-Object LastWriteTime -Descending | Select-Object -First 1
if ($backupFile) {
    Copy-Item $backupFile.FullName "C:\opt\carptms\carptms_server.exe" -Force
    Write-Host "已恢复到: $($backupFile.Name)"
}

# 启动旧服务
Start-Process -FilePath "C:\opt\carptms\carptms_server.exe" -WorkingDirectory "C:\opt\carptms" -WindowStyle Hidden
```

---

## 文件清单

### 本地文件
- `d:\studying\Codecargo\carptms\My_server\target\release\carptms_server.exe` - 新版本可执行文件（39 MB）
- `d:\studying\Codecargo\carptms\scripts\setup_nat_forwarding.sh` - NAT 配置脚本
- `d:\studying\Codecargo\carptms\scripts\configure_vehicle_terminals.sql` - SQL 配置脚本
- `d:\studying\Codecargo\carptms\scripts\deploy_complete.ps1` - 完整部署脚本
- `d:\studying\Codecargo\carptms\scripts\MANUAL_DEPLOY_GUIDE.md` - 本部署指南

### 服务器文件
- `C:\opt\carptms\carptms_server.exe` - 服务可执行文件
- `C:\opt\carptms\scripts\` - 脚本目录
- `C:\opt\carptms\logs\stdout.log` - 服务日志
- `C:\opt\carptms\logs\stderr.log` - 错误日志

---

## 关键改进

### 1. 协议解析优化
- **JT808**: 支持 2011/2013/2019 自动版本检测
- **JT1078**: 增强帧头解析，优先从帧头 SIM 卡号提取设备 ID
- **日志增强**: 添加详细的 hex dump 和处理日志

### 2. NAT 转发配置
- 公网 8988/9788 端口转发到内网 192.168.0.231
- 支持 TCP 和 UDP 协议

### 3. 终端关联配置
- 沪A88888 关联到终端号 78044090363
- 使用 INSERT ... ON CONFLICT 语法，避免重复插入

---

## 联系信息

如有问题，请检查:
1. 服务日志: `C:\opt\carptms\logs\`
2. 数据库连接: 192.168.0.146:5432
3. API 地址: http://115.231.221.70:8082/
4. 健康检查: http://115.231.221.70:8082/health

---

**部署完成时间**: 2026-07-06  
**部署人员**: _______________  
**验证结果**: _______________
