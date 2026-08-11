# CarpTMS 系统修复计划 v2.0

**制定日期**: 2026-06-18
**基于审计**: 三级等保安全审计报告 (Security_Audit_Report_Level3.md)
**当前状态**: 审计完成 (合规率 42%) → 进入修复阶段
**目标**: 合规率提升至 >85%

---

## 📋 一、已完成的工作 ✅

### 1.1 代码变更（已保存到本地仓库）

#### A. parent_id 类型修复（组织单位 API 500 错误根因）
**问题**: 数据库 `organizations.parent_id` 为 `integer` 类型，Rust 代码定义为 `Option<String>` 导致类型不匹配

| 文件 | 修改行数 | 状态 |
|------|---------|------|
| [organization.rs](My_server/src/domain/entities/organization.rs) | 7 处替换 | ✅ 已完成 |
| [organizations.rs](My_server/src/routes/organizations.rs) | 3 处替换 | ✅ **刚刚完成** |

**剩余待确认**:
- [truck_scale/db.rs](My_server/src/truck_scale/db.rs) - 第 613, 637 行
  - ⚠️ **注意**: 这是 `truck_scale_vehicle_groups` 表，非 organizations 表
  - 需确认该表的 parent_id 列类型（可能是 varchar，则无需修改）
- [message_protocol.rs](My_server/src/truck_scale/protocol/message_protocol.rs) - 第 295, 309 行
  - 同上，属于车组数据结构

#### B. 前端功能修复（之前会话已完成，待部署验证）
| 文件 | 功能 | 状态 |
|------|------|------|
| MainLayout.vue | 双模式布局（顶部导航/侧边栏） | ✅ 代码完成 |
| RoleManage.vue | 权限纵向分组列表式 UI | ✅ 代码完成 |
| OrganizationUnitManage.vue | 组织单位字段对齐 + handleSubmit 重构 | ✅ 代码完成 |
| TrackPlayback.vue | 车辆下拉显示 license_plate | ✅ 代码完成 |
| RealTimeMonitor.vue | "车辆列表" → "装备列表" | ✅ 代码完成 |

### 1.2 安全审计报告（已生成）
| 文件 | 说明 | 路径 |
|------|------|------|
| **主报告** | 三级等保差距分析（10类×73项） | `Security_Audit_Report_Level3.md` |
| 服务器审计 | Windows 主机安全详情 | `security-audit-final-report.md` |
| 数据库审计 | PostgreSQL S5 类数据安全 | `S5_Security_Audit_Final_Report.txt` |
| P0 修复脚本 | 防火墙+权限+锁定策略 | `security-fix-p0-phase1.ps1` |

---

## 🔧 二、功能修复计划（优先级: 高）

### Phase F1: 组织单位 API 修复 ⏰ 预计 2 小时

#### F1.1 完成 parent_id 类型修复并编译部署
**状态**: 代码已改完 2/4 文件，需确认 truck_scale 部分

```bash
# 步骤 1: 确认 truck_scale_vehicle_groups.parent_id 类型
# 通过 WinRM 执行:
psql -h 183.134.89.103 -U postgres -d carptms_db -c "\d truck_scale_vehicle_groups"

# 如果 parent_id 是 integer:
# → 修改 truck_scale/db.rs 第 613, 637 行 Option<String> → Option<i32>
# → 修改 message_protocol.rs 第 295, 309 行 Option<String> → Option<i32>

# 如果 parent_id 是 varchar/text:
# → 无需修改（保持 Option<String>）
```

**步骤 2**: 本地编译
```bash
cd My_server
cargo build --release 2>&1 | tee build.log
# 检查是否有编译错误
```

**步骤 3**: 上传到服务器
```bash
# 使用 WinRM 或其他方式上传 target/release/carptms.exe 到 D:\CarpTMS\My_server\
```

**步骤 4**: 重启服务并验证
```powershell
# 在服务器上执行
Stop-Process -Name carptms -Force -ErrorAction SilentlyContinue
Start-Process -FilePath "D:\CarpTMS\My_server\target\release\carptms.exe" `
    -WorkingDirectory "D:\CarpTMS\My_server\" `
    -RedirectStandardOutput "server.log" `
    -RedirectStandardError "error.log"

# 等待 10 秒后测试 API
Invoke-RestMethod -Uri "http://localhost:8082/api/health"
Invoke-RestMethod -Uri "http://localhost:8082/api/organizations"
```

**验证标准**:
- [ ] GET /api/organizations 返回 200（非 500）
- [ ] POST /api/organizations 创建成功（非 400/500）
- [ ] PUT /api/organizations/{id} 更新成功
- [ ] 日志无 ColumnDecode 错误

#### F1.2 前端构建和部署
```bash
cd My_client
npm run build  # 构建生产版本

# 将 dist/ 目录内容复制到服务器的 D:\CarpTMS\frontend_static\
# 或配置 nginx 反向代理指向 dist/
```

**验证标准**:
- [ ] 登录页面正常显示
- [ ] 组织单位管理页面 CRUD 正常
- [ ] 角色权限纵向列表显示正确
- [ ] 主布局双模式切换正常
- [ ] 轨迹回放车辆下拉显示车牌号
- [ ] 数据大屏显示"装备列表"

---

## 🔒 三、代码层面安全修复计划（按优先级排序）

### Phase S1: P0 紧急修复（24小时内）⚡

#### S1.1 后端: 登录暴力破解防护
**风险等级**: 🔴 高危 (CVSS 7.0)
**位置**: [auth handlers](My_server/src/routes/auth/handlers.rs)
**当前状态**: ❌ 无登录失败次数限制

**修复方案**:
```rust
// 文件: src/routes/auth/handlers.rs
// 在 login 函数开头添加:

use redis::AsyncCommands;

async fn check_login_attempts(
    redis_client: &redis::aio::Connection,
    username: &str,
) -> Result<(), AppError> {
    let key = format!("login_attempts:{}", username);
    let attempts: i32 = redis_client.get(&key).await.unwrap_or(0);

    if attempts >= 5 {
        let ttl: i64 = redis_client.ttl(&key).await.unwrap_or(0);
        return Err(AppError::too_many_requests(
            format!("账户已临时锁定，请 {} 秒后重试", ttl)
        ));
    }
    Ok(())
}

async fn record_login_failure(
    redis_client: &mut redis::aio::Connection,
    username: &str,
) {
    let key = format!("login_attempts:{}", username);
    let _: () = redis_client.incr(&key).await.unwrap_or(0);
    let _: () = redis_client.expire(&key, 1800).await.unwrap_or(()); // 30分钟
}

async fn clear_login_attempts(
    redis_client: &mut redis::aio::Connection,
    username: &str,
) {
    let key = format!("login_attempts:{}", username);
    let _: () = redis_client.del(&key).await.unwrap_or(());
}
```

**实施步骤**:
1. 在 `login` handler 中调用 `check_login_attempts`
2. 密码错误时调用 `record_login_failure`
3. 登录成功时调用 `clear_login_attempts`
4. 单元测试覆盖: 正常登录、超过阈值、锁定倒计时

**预估工作量**: 2-3 小时

---

#### S1.2 后端: CORS 配置加固
**风险等级**: 🔴 高危 (CVSS 7.5)
**位置**: 
- [routes/mod.rs:198](My_server/src/routes/mod.rs#L198) - Access-Control-Allow-Origin: *
- [flv_server.rs:302](My_server/src/video/flv_server.rs#L302)
- [hls_server.rs:376,413](My_server/src/video/hls_server.rs#L376)

**当前状态**: 
```rust
.insert_header(("Access-Control-Allow-Origin", "*")) // 危险！允许任意来源
```

**修复方案**:
```rust
// 方案 A: 从环境变量读取允许的 origins（推荐）
let allowed_origins: Vec<String> = std::env::var("CORS_ALLOWED_ORIGINS")
    .unwrap_or_else(|_| "http://localhost:5173,http://115.231.221.70:8082".to_string())
    .split(',')
    .map(|s| s.trim().to_string())
    .collect();

let origin = req.headers()
    .get("origin")
    .and_then(|h| h.to_str().ok())
    .unwrap_or("");

if allowed_origins.contains(&origin.to_string()) {
    HttpResponse::Ok()
        .insert_header(("Access-Control-Allow-Origin", origin))
        // ...
} else {
    HttpResponse::Forbidden().finish()
}
```

**或者使用现有的 actix-cors 中间件**（如果已在 bootstrap/server.rs 配置）:
```rust
// 确保使用 configure_cors() 而不是手动设置 *
```

**预估工作量**: 1-2 小时

---

#### S1.3 前端: Token 存储改造
**风险等级**: 🔴 高危 (CVSS 7.0+)
**位置**:
- [authService.ts](My_client/src/services/authService.ts)
- [useAuthStore.ts](My_client/src/stores/useAuthStore.ts)
- [apiClient.ts](My_client/src/services/apiClient.ts)

**当前状态**: Token 存储在 localStorage（XSS 可窃取）

**修复方案**:

**Step 1**: 后端设置 HttpOnly Cookie
```rust
// 文件: src/routes/auth/handlers.rs - login handler 成功后
HttpResponse::Ok()
    .cookie(
        Cookie::build("access_token", token)
            .http_only(true)       // JavaScript 无法访问
            .secure(cfg.tls_enabled) // 仅 HTTPS 传输
            .same_site(SameSite::Lax) // 防止 CSRF
            .path("/")
            .max_age(time::Duration::hours(1))
            .finish()
    )
    .json(login_response)
```

**Step 2**: 前端移除 localStorage 存储
```typescript
// authService.ts - 修改 setToken
setToken(token: string): void {
    // 不再存储到 localStorage！
    // Token 由 HttpOnly Cookie 自动管理
    this.parseAndSetUserFromToken(token); // 仅提取 role 等非敏感信息
}

getToken(): string | null {
    // 不再从 localStorage 读取
    // 浏览器会自动随请求发送 Cookie
    return null;
}
```

**Step 3**: 实现 CSRF Token（可选，增强安全性）
```typescript
// 登录成功后从响应头获取 csrf_token
const csrfToken = response.headers['X-CSRF-Token'];
if (csrfToken) {
    // 存储到 sessionStorage（仅当前标签页可访问）
    sessionStorage.setItem('csrf_token', csrfToken);
}

// axios 拦截器添加到所有 POST/PUT/DELETE 请求
axios.interceptors.request.use(config => {
    if (['post', 'put', 'delete'].includes(config.method)) {
        config.headers['X-CSRF-Token'] = sessionStorage.getItem('csrf_token');
    }
    return config;
});
```

**预估工作量**: 4-6 小时（需要前后端配合）

---

### Phase S2: P1 高优修复（本周内）📅

#### S2.1 日志脱敏（移除 token 明文）
**风险等级**: 🟡 中危
**位置**: [jwt.rs:336](My_server/src/utils/jwt.rs#L336)

**当前代码**:
```rust
log::warn!("Token 已被撤销: {}", &token[..token.len().min(20)]);
```

**修复方案**:
```rust
// 使用 SHA256 hash 替代明文
use sha2::{Sha256, Digest};
let token_hash: String = Sha256::digest(token.as_bytes())
    .iter()
    .map(|byte| format!("{:02x}", byte))
    .collect();
log::warn!("Token 已被撤销: hash={}...{}", &token_hash[..8], &token_hash[token_hash.len()-8..]);
```

**预估工作量**: 30 分钟

---

#### S2.2 Cookie 安全属性完善
**风险等级**: 🟡 中危
**位置**: 所有 Set-Cookie 操作

**检查清单**:
- [ ] access_token cookie 添加 `HttpOnly=true`
- [ ] access_token cookie 添加 `Secure=true`（启用 TLS 后）
- [ ] access_token cookie 设置 `SameSite=Strict`
- [ ] refresh_token cookie 同上
- [ ] 所有 cookie 设置 `Path=/`

**预估工作量**: 1 小时

---

#### S2.3 生产环境配置强制检查增强
**风险等级**: 🟡 中危
**位置**: [.env](My_server/.env), [main.rs:74-95](My_server/src/main.rs#L74-L95)

**当前问题**: `APP_ENV=staging` 导致生产安全检查被跳过

**修复方案**:
```ini
# .env 修改
APP_ENV=production
PRODUCTION_MODE=true
TLS_ENABLED=true                    # 启用 TLS（需证书）
HOST=127.0.0.1                     # 仅本地监听，通过 nginx 反向代理
CORS_ALLOWED_ORIGINS=https://yourdomain.com
```

**代码层加固** ([main.rs](My_server/src/main.rs)):
```rust
// 即使 APP_ENV=staging，也强制检查关键安全项
let is_staging = std::env::var("APP_ENV").unwrap_or_default() == "staging";
if is_staging {
    tracing::warn!(
        "STAGING MODE: 安全检查已放宽。生产环境请设置 APP_ENV=production"
    );
    // 但仍然检查 TLS 和密码强度
    if !std::env::var("TLS_ENABLED").map(|v| v == "true").unwrap_or(false) {
        tracing::error!("STAGING WARNING: TLS 未启用，通信可能被窃听");
        // staging 允许启动，但记录警告
    }
}
```

**预估工作量**: 1 小时

---

#### S2.4 错误响应脱敏
**风险等级**: 🟡 中危
**位置**: [error_handler.rs](My_server/src/errors/error_handler.rs), 全局错误中间件

**修复方案**:
```rust
// 生产环境隐藏内部错误详情
pub fn to_user_error(error: &AppError) -> serde_json::Value {
    let is_production = is_production_mode();

    serde_json::json!({
        "code": error.error_code.as_str(),
        "message": if is_production {
            // 仅返回通用消息
            match error.error_type {
                ErrorType::Database => "数据处理失败，请稍后重试",
                ErrorType::System => "系统繁忙，请稍后重试",
                _ => &error.message, // 业务错误保留原始消息
            }
        } else {
            &error.message // 开发环境返回详细信息
        },
        "details": if is_production { serde_json::Value::Null } else { &error.details }
    })
}
```

**预估工作量**: 2 小时

---

### Phase S3: P2 中优修复（本月内）🗓️

#### S3.1 速率限制改进（Redis-based）
**当前问题**: 内存-based 速率限制在多实例环境不同步

**修复方案**:
```rust
// 使用 Redis Sliding Window 算法替代内存计数器
pub async fn check_rate_limit_redis(
    redis: &mut redis::aio::Connection,
    key: &str,
    limit: u32,
    window_secs: u64,
) -> Result<(), String> {
    let current = chrono::Utc::now().timestamp();
    let window_start = current - window_secs as i64;

    // 清理过期记录
    let _: () = redis.zrembyscore(key, "-inf", window_start).await?;

    // 统计窗口内请求数
    let count: i64 = redis.zcard(key).await?;

    if count >= limit as i64 {
        return Err(format!("速率限制 exceeded"));
    }

    // 记录本次请求
    let _: () = redis.zadd(key, current, format!("{}:{}", current, rand::random::<u64>())).await?;
    let _: () = redis.expire(key, window_secs).await?;

    Ok(())
}
```

**预估工作量**: 3-4 小时

---

#### S3.2 敏感数据 API 层脱敏
**目标字段**: 手机号、身份证号、银行卡号

**实现方式**:
```rust
// utils/data_mask.rs（如不存在则新建）
pub fn mask_phone(phone: &str) -> String {
    if phone.len() <= 7 { return "***".to_string(); }
    format!("{}****{}", &phone[..3], &phone[phone.len()-4..])
}

pub fn mask_id_card(id_card: &str) -> String {
    if id_card.len() <= 8 { return "***".to_string(); }
    format!("{}***********", &id_card[..4])
}

// 在 API 序列化时自动应用
impl OrganizationUnitResponse {
    pub fn masked(mut self) -> Self {
        self.contact_phone = self.contact_phone.map(|p| mask_phone(&p));
        self
    }
}
```

**预估工作量**: 2-3 小时

---

#### S3.3 数据库连接加密（SSL/TLS）
**前置条件**: PostgreSQL 服务端配置 SSL 证书

**代码修改** (.env):
```ini
DATABASE_URL=postgres://postgres:password@183.134.89.103:5432/carptms_db?sslmode=require
```

**或使用 sslrootcert**:
```ini
DATABASE_URL=postgres://postgres:password@183.134.89.103:5432/carptms_db?sslmode=verify-full&sslrootcert=D:\CarpTMS\certs\ca.crt
```

**预估工作量**: 1-2 小时（不含证书申请时间）

---

## 🖥️ 四、服务器端修复计划（需手动执行）

### Phase Server-P0: 立即执行（10分钟）⚡

**脚本文件**: [security-fix-p0-phase1.ps1](security-fix-p0-phase1.ps1)

**手动命令清单**:
```powershell
# 以管理员身份在 115.231.221.70 上执行：

# 1. 启用防火墙
Set-NetFirewallProfile -All -Enabled True
Set-NetFirewallProfile -All -DefaultInboundAction Block

# 2. 放行必要端口
New-NetFirewallRule -DisplayName "Allow CarpTMS" -Direction Inbound -LocalPort 8082 -Protocol TCP -Action Allow
New-NetFirewallRule -DisplayName "Allow WinRM" -Direction Inbound -LocalPort 5985 -Protocol TCP -Action Allow -RemoteAddress LocalSubnet

# 3. 封堵危险端口
New-NetFirewallRule -DisplayName "Block SMB" -Direction Inbound -LocalPort 445 -Protocol TCP -Action Block -RemoteAddress Internet
New-NetFirewallRule -DisplayName "Block RPC" -Direction Inbound -LocalPort 135 -Protocol TCP -Action Block -RemoteAddress Internet
New-NetFirewallRule -DisplayName "Block RDP" -Direction Inbound -LocalPort 3389 -Protocol TCP -Action Block -RemoteAddress Internet

# 4. 加固 .env 权限
icacls "D:\CarpTMS\My_server\.env" /inheritance:r
icacls "D:\CarpTMS\My_server\.env" /grant:r Administrator:F
icacls "D:\CarpTMS\My_server\.env" /grant:r "NT AUTHORITY\SYSTEM:R"

# 5. 配置账户锁定
net accounts /lockoutthreshold:5 /lockoutduration:30 /lockoutwindow:30

# 6. 验证
Get-NetFirewallProfile | Select Name, Enabled
net accounts | SelectString "锁定"
```

**预期效果**: 合规率 42% → **62%**

---

### Phase Server-P1: 本周内（需 DBA 配合）📅

#### SP1.1 PostgreSQL SSL 配置
**需要**: DBA 在 183.134.89.103 上操作
```sql
-- 1. 生成/购买 SSL 证书
-- 2. 修改 postgresql.conf:
ssl = on
ssl_cert_file = 'server.crt'
ssl_key_file = 'server.key'
-- 3. 重启 PostgreSQL
-- 4. 修改 pg_hba.conf: hostssl 替代 host
```

#### SP1.2 启用数据库审计日志
```sql
ALTER SYSTEM SET log_statement = 'all';
ALTER SYSTEM SET logging_collector = 'on';
ALTER SYSTEM SET log_filename = 'postgresql-%Y-%m-%d_%H%M%S.log';
ALTER SYSTEM SET log_rotation_age = '1d';
ALTER SYSTEM SET log_rotation_size = '100MB';
SELECT pg_reload_conf();
```

#### SP1.3 收缩超级用户权限
```sql
-- 确认后执行（需先创建专用应用用户）
-- REVOKE SUPERUSER FROM priv_esc;
-- REVOKE SUPERUSER FROM wog;
-- CREATE ROLE carptms_app WITH LOGIN PASSWORD '<强密码>';
-- GRANT CONNECT ON DATABASE carptms_db TO carptms_app;
-- GRANT USAGE ON SCHEMA public TO carptms_app;
-- GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA public TO carptms_app;
```

#### SP1.4 建立备份机制
```batch
@echo off
:: backup-daily.bat - 每日全量备份
set PGHOST=183.134.89.103
set PGUSER=postgres
set PGPASSWORD=carptms2026
set PGDATABASE=carptms_db
set BACKUP_DIR=D:\CarpTMS\backups
set DATE=%date:~0,4%%date:~5,2%%date:~8,2%

if not exist %BACKUP_DIR% mkdir %BACKUP_DIR%

D:\CarpTMS\tools\psql.exe -h %PGHOST% -U %PGUSER% -d %PGDATABASE% -c "
SELECT pg_dump_start_time();"

D:\CarpTMS\tools\pg_dump.exe -h %PGHOST% -U %PGUSER% -d %PGDATABASE% ^
    -F c -f "%BACKUP_DIR%\carptms_%DATE%.backup"

echo Backup completed: %DATE% %TIME%
```

**Windows 计划任务配置**:
```powershell
# 每天凌晨 2:00 执行备份
$action = New-ScheduledTaskAction -Execute "D:\CarpTMS\backup-daily.bat"
$trigger = New-ScheduledTaskTrigger -Daily -At "02:00"
$settings = New-ScheduledTaskSettingsSet -StartWhenAvailable
Register-ScheduledTask -TaskName "CarpTMS Database Backup" `
    -Action $action -Trigger $trigger -Settings $settings `
    -User "SYSTEM" -RunLevel Highest
```

**预期效果**: 合规率 62% → **78%**

---

## 📊 五、修复进度跟踪表

### 总览仪表盘

```
阶段              任务数量  完成数  进度率   预期提升
─────────────    ───────  ─────  ───────  ────────
F1: 功能修复       2       1      50%     组织API可用
S1: P0安全修复     3       0      0%      +15%
S2: P1安全修复     4       0      0%      +10%
S3: P2安全修复     3       0      0%      +8%
Server-P0         1       0      0%*     +20%
Server-P1         4       0      0%      +16%
─────────────    ───────  ─────  ───────  ────────
合计              17      1      6%      → 85%+
```

*Server-P0 需用户手动执行

### 详细任务清单（可勾选）

#### F1: 功能修复
- [x] **F1.1A** organization.rs parent_id 类型修复
- [x] **F1.1B** organizations.rs DTO 类型修复
- [ ] **F1.1C** 确认 truck_scale_vehicle_groups.parent_id 类型
- [ ] **F1.1D** cargo build --release 编译
- [ ] **F1.1E** 上传 exe 到服务器
- [ ] **F1.1F** 重启服务并验证 API
- [ ] **F1.2** 前端 npm run build 构建
- [ ] **F1.3** 部署前端到服务器

#### S1: P0 安全修复（代码层面）
- [ ] **S1.1** 实施登录暴力破解防护（Redis 计数器）
- [ ] **S1.2** CORS 配置加固（移除通配符）
- [ ] **S1.3** 前端 Token 存储改造（HttpOnly Cookie）

#### S2: P1 安全修复
- [ ] **S2.1** 日志脱敏（token hash 替代明文）
- [ ] **S2.2** Cookie 安全属性完善
- [ ] **S2.3** 生产环境配置强制检查
- [ ] **S2.4** 错误响应脱敏

#### S3: P2 安全优化
- [ ] **S3.1** 速率限制改为 Redis-based
- [ ] **S3.2** 敏感数据 API 层脱敏
- [ ] **S3.3** 数据库 SSL 连接配置

#### Server: 服务器端（需手动）
- [ ] **SP0** 执行 security-fix-p0-phase1.ps1
- [ ] **SP1.1** PostgreSQL SSL 配置（需 DBA）
- [ ] **SP1.2** 启用审计日志
- [ ] **SP1.3** 收缩超级用户权限
- [ ] **SP1.4** 建立自动化备份

---

## 🎯 六、下一步立即行动建议

### 今天可以完成的（2-3小时）:

1. **确认 truck_scale 表结构**（5分钟）
   ```bash
   # 通过 WinRM 执行 psql 查询
   ```

2. **完成编译和部署**（1小时）
   ```bash
   cargo build --release
   # 上传 + 重启 + 测试
   ```

3. **执行服务器 P0 修复**（10分钟）
   - 手动运行 PowerShell 命令或脚本

4. **开始 S1.1 暴力破解防护开发**（1-2小时）
   - 这是最高优先级的代码修复

### 本周内完成:

5. **CORS 加固** + **日志脱敏** + **Cookie 完善**
6. **前端构建部署**
7. **服务器 SP1.x**（需协调 DBA）

---

## 📝 七、风险评估与回滚计划

### 修复风险矩阵

| 修复项 | 风险等级 | 影响范围 | 回滚难度 | 建议 |
|--------|---------|---------|---------|------|
| parent_id 修复 | 低 | 仅组织模块 | 简单（恢复旧 exe） | 先在 staging 测试 |
| 防火墙启用 | **高** | 全局网络 | 中等（禁用防火墙） | **先确认 WinRM 端口放行** |
| CORS 修改 | 中 | 前端跨域 | 简单（恢复 * 通配符） | 列出所有需要的前端域名 |
| Cookie HttpOnly | 中 | 认证流程 | 简单（移除标志） | 前后端同步修改 |
| 暴力破解防护 | 低 | 登录接口 | 简单（移除检查逻辑） | Redis 故障时降级 |

### 回滚步骤（通用）

```bash
# 1. 保留旧版本的 exe 备份
copy carptms.exe carptms.exe.backup-YYYYMMDD

# 2. 如果新版本有问题
Stop-Process -Name carptms
copy carptms.exe.backup-YYYYMMDD carptms.exe
Start-Process carptms.exe

# 3. 验证基本功能
Invoke-RestMethod http://localhost:8082/api/health
```

---

## 📞 八、联系人和支持

**审计人员**: AI Security Auditor  
**报告日期**: 2026-06-18  
**下次审查**: 2026-07-18（一个月后复测）

**相关文档**:
- [三级等保差距分析报告](Security_Audit_Report_Level3.md)
- [P0 修复脚本](security-fix-p0-phase1.ps1)
- [WinRM API 测试脚本](winrm-test-api.ps1)

---

**计划版本**: v2.0  
**最后更新**: 2026-06-18  
**状态**: 待执行
