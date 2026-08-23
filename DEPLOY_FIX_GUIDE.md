# 电信云终端添加功能修复部署指南

## 问题描述
电信云数据库无法添加终端信息，错误提示："终端手机号 78044090363 已关联到当前车辆"

## 根因分析
1. **数据库表结构与实体不匹配**：`VehicleTerminal` 实体中有 `registered_at` 和 `last_seen_at` 字段，但 `vehicle_terminals` 表中缺少这两列，导致 `SELECT *` 查询失败，前端显示 "Database error"
2. **终端残留记录**：终端手机号 `78044090363` 已存在于数据库中（关联到车辆ID=1，浙A12345），添加时触发唯一性约束冲突

## 修复内容
1. ✅ 修改 `get_vehicle_terminals` 函数：将 `SELECT *` 改为显式列名，为缺失列使用 `NULL as registered_at` 和 `NULL as last_seen_at`
2. ✅ 创建迁移脚本：添加缺失的数据库列
3. ✅ 编译后端代码：release 模式编译成功

## 部署步骤

### 步骤 1：连接远程服务器
使用 RDP 或其他远程桌面工具连接到电信云服务器 (115.231.221.70)

### 步骤 2：停止现有服务
```powershell
# 在远程服务器上执行
taskkill /F /IM carptms_server.exe
# 或
Stop-Process -Name carptms_server -Force
```

### 步骤 3：备份数据库（可选）
```powershell
# 在远程服务器上执行
$env:PGPASSWORD = "carptms2026"
& "C:\Program Files\PostgreSQL\15\bin\pg_dump.exe" -U carptms -h 127.0.0.1 -p 5432 -d carptms_db > backup_terminal_fix.sql
```

### 步骤 4：执行数据库修复 SQL
```powershell
# 在远程服务器上执行（找到 psql 的安装路径）
$env:PGPASSWORD = "carptms2026"
& "C:\Program Files\PostgreSQL\15\bin\psql.exe" -U carptms -h 127.0.0.1 -p 5432 -d carptms_db -f "D:\CarpTMS\fix_terminal_addition.sql"
```

或者手动执行以下 SQL：
```sql
-- 1. 添加缺失的列
ALTER TABLE vehicle_terminals ADD COLUMN IF NOT EXISTS registered_at TIMESTAMPTZ;
ALTER TABLE vehicle_terminals ADD COLUMN IF NOT EXISTS last_seen_at TIMESTAMPTZ;

-- 2. 删除终端 78044090363 的残留记录
DELETE FROM vehicle_terminals WHERE terminal_no = '78044090363';

-- 3. 验证修复
SELECT count(*) as remaining FROM vehicle_terminals WHERE terminal_no = '78044090363';
-- 应该返回 0
```

### 步骤 5：部署新编译的二进制文件
将本地编译好的 `carptms_server.exe` 复制到远程服务器的 `D:\CarpTMS\My_server\` 目录：

本地路径：`D:\studying\Codecargo\carptms\My_server\target\release\carptms_server.exe`
远程路径：`D:\CarpTMS\My_server\carptms_server.exe`

同时复制迁移文件：
本地路径：`D:\studying\Codecargo\carptms\My_server\migrations\20260821000000_fix_vehicle_terminals_schema.sql`
远程路径：`D:\CarpTMS\My_server\migrations\20260821000000_fix_vehicle_terminals_schema.sql`

### 步骤 6：启动新服务
```powershell
# 在远程服务器上执行
cd D:\CarpTMS\My_server\
Start-Process -FilePath ".\carptms_server.exe" -WindowStyle Hidden
```

### 步骤 7：验证修复
1. 访问 http://115.231.221.70:8082 登录系统
2. 进入「系统设置」→「设备管理」→「车辆管理」
3. 点击「浙A12345」的编辑按钮
4. 尝试添加终端 `78044090363`
5. 确认不再提示"已关联"错误
6. 确认终端列表能正常显示

## 注意事项
- 部署前请确保已备份数据库
- 如果 PostgreSQL 安装路径不同，请调整命令中的路径
- 如果迁移文件已随二进制编译嵌入，则无需单独复制迁移文件（sqlx::migrate!() 在编译时嵌入迁移）
