# CarpTMS 代码审查 (Code Review) 强制检查清单

> **生效日期**：2026-08-12
> **适用范围**：My_server (Rust) 与 My_client (Vue3/TS) 所有 PR / MR
> **执行要求**：每一项 Reviewer 必须明确打勾 ✅，否则 PR 不可合并。反例已从最近 7 天真实代码审计中提取。

---

## 🔴 P0 - 安全类（任何违反直接驳回 PR）

### 模式 1：JWT 认证白名单路径校验（防止前缀绕过）

**检查点**：

- [ ] 所有白名单路径匹配**禁止单独使用** `path.starts_with(whitelisted)` 或 `contains()`
- [ ] 必须使用"精确匹配 + 合法分隔符"校验：`path == wl || path.strip_prefix(wl).map(|s| s.is_empty() \|\| s.starts_with('/') \|\| s.starts_with('?'))`
- [ ] 白名单路径数组必须是硬编码常量，不可从参数/配置动态注入
- [ ] 新增无需认证的端点时，必须在 PR 描述中写明"为何无需认证 + 潜在风险"

**❌ 反例（漏洞 CVE 级）**：

```rust
// locations.rs / mod.rs 中曾出现的错误写法：
if path.starts_with("/api/auth/login") {
    return Ok(req); // 攻击者访问 /api/auth/login-evil 可绕过 JWT
}
```

**✅ 正例（强制标准写法）**：

```rust
let auth_whitelist = ["/api/auth/login", "/api/auth/refresh", ...];
for whitelisted in &auth_whitelist {
    let is_whitelisted = path == *whitelisted
        || path.strip_prefix(whitelisted)
            .map(|suffix| suffix.is_empty()
                || suffix.starts_with('/')
                || suffix.starts_with('?'))
            .unwrap_or(false);
    if is_whitelisted { return Ok(req); }
}
```

---

## 🟠 P1 - 健壮性类（任何违反 PR 打回修改）

### 模式 2：分页计算除零风险（page_size 下限保护）

**检查点**：

- [ ] 任何 `page_size` 参与除法 / 取模（`/`、`%`）**之前**，必须有下限保护 `.max(1)` 或 `.clamp(1, 100)`
- [ ] 禁止在业务 handler 内重复编写分页计算逻辑，**必须复用** [`PaginationParams`](file:///D:/studying/Codecargo/carptms/My_server/src/routes/pagination.rs) 工具模块
- [ ] `total_pages` 计算**禁止** `total % page_size == 0 ? total/page_size : total/page_size + 1` 三段写法，必须使用 `(total + page_size - 1) / page_size` 或调用 `PaginationParams::total_pages()`

**❌ 反例（panic 触发：HTTP 线程崩溃）**：

```rust
let page_size = query.page_size.unwrap_or(20); // 用户传 0 → page_size = 0
let pages = if total % page_size as i64 == 0 { // ← thread 'actix-worker' PANIC: attempt to divide by zero
    total / page_size as i64
} else { ... };
```

**✅ 正例（强制标准写法，复用 PaginationParams）**：

```rust
use crate::routes::pagination::PaginationParams;

let params = PaginationParams::new(
    query.page.map(|p| p as i64),
    query.page_size.map(|p| p as i64),
);
let pages = params.total_pages(total);  // 返回 0..=n，绝不为负，绝不除零
let offset = params.offset;             // SQL OFFSET 直接用
```

### 模式 3：SQLx 参数绑定 `Option<T>` 类型不匹配

**检查点**：

- [ ] `.bind()` 传入 `Option<String>` / `Option<&String>` → **必须**改为 `.as_deref()` 产生 `Option<&str>` 再绑定
- [ ] `.bind()` 传入 `Option<i32>` 等 Copy 类型 → `.copied()` 或 `.map(|v| *v)` 显式 Copy
- [ ] 所有 SQLx 查询变量绑定完成后，Reviewer 要求作者运行 `cargo check` 确认无 `Type does not implement Encode` 类编译告警

**❌ 反例（运行时 500，DB 层抛出 encode error）**：

```rust
// reports_extended.rs 中曾出现：
let rows = sqlx::query_as::<_, ReportRow>(SQL)
    .bind(&query.start_date)   // ← &Option<String> 传给 Encode<Option<&str>> 接口
    .bind(&query.end_date)     // ← 同上
    .fetch_all(pool).await?;
```

**✅ 正例（强制标准写法）**：

```rust
let rows = sqlx::query_as::<_, ReportRow>(SQL)
    .bind(query.start_date.as_deref())  // Option<String> → Option<&str>
    .bind(query.end_date.as_deref())    // ✓
    .bind(query.status.as_deref())      // ✓
    .fetch_all(pool).await?;
```

---

## 🟡 P2 - 一致性类（违反不阻塞合入，但 7 天内需补票）

### 模式 4：服务注入对称性（start vs start_graceful）

**检查点**：

- [ ] 若存在 `start()`、`start_graceful()`、`start_test()` 等多个启动分支，所有 `app_data(...)` / `service(...)` 注入必须**提取为单个共享闭包**后在两处调用
- [ ] 禁止通过复制粘贴在两条分支分别写一份 `App::new().app_data(X).app_data(Y)` → 后续新增一个服务极易漏加
- [ ] PR 涉及 `main.rs` / 启动函数时，Reviewer 对比所有分支 `app_data` 行数 + 类型名是否对齐

**❌ 反例**：

```rust
// start_graceful() 中漏注入 ReportService, MlService：
pub async fn start() -> io::Result<()> {
    HttpServer::new(|| App::new()
        .app_data(db_pool.clone())
        .app_data(report_svc.clone())   // ✓ 有
        .app_data(ml_svc.clone()))      // ✓ 有
}
pub async fn start_graceful() -> ... {
    HttpServer::new(|| App::new()
        .app_data(db_pool.clone())
        .configure(routes))             // ✗ report_svc / ml_svc 没注入 → 线上接口报 AppError::Internal
}
```

**✅ 正例（强制标准写法）**：

```rust
fn build_app_factory(/* 所有依赖 */) -> impl Fn() -> AppEntry {
    let db_pool = db_pool.clone();
    let report_svc = report_svc.clone();
    move || {
        App::new()
            .app_data(db_pool.clone())
            .app_data(report_svc.clone())
            .app_data(ml_svc.clone())
            .configure(configure_routes)
    }
}
pub async fn start() -> io::Result<()> {
    HttpServer::new(build_app_factory(db, report, ml)).bind(...)?.run().await
}
pub async fn start_graceful() -> ... {
    HttpServer::new(build_app_factory(db, report, ml)).bind(...)?.run().await
}
```

### 模式 5：敏感信息日志脱敏 + 级别下限

**检查点**：

- [ ] `Authorization`、`Cookie`、`Set-Cookie`、`access_token`、`refresh_token`、数据库连接串等字段，**禁止 `info!` 级别**打印，最多 `debug!` 级别
- [ ] 确需打印时必须脱敏：`.chars().take(N).collect::<String>() + "..."`，N ≤ 20
- [ ] 生产构建（`--release`）Reviewer 抽查是否残留 `println!` / `dbg!` 输出敏感信息
- [ ] 密码、密钥字段序列化输出，必须用 `#[serde(skip_serializing)]` 或自定义 Display

**❌ 反例（生产环境 info 日志泄露完整 Bearer Token）**：

```rust
tracing::info!("JWT验证 - 请求头: {:?}", req.headers());
// 日志中可直接截取 Authorization: Bearer eyJ**** 用于重放攻击
```

**✅ 正例（强制标准写法）**：

```rust
tracing::debug!("JWT验证 - 请求路径: {}", req.path());
if let Some(auth) = req.headers().get("Authorization") {
    let raw = auth.to_str().unwrap_or("");
    let masked: String = raw.chars().take(20).collect::<String>()
        + if raw.len() > 20 { "..." } else { "" };
    tracing::debug!("Authorization头(脱敏前20字): {}", masked);
}
```

---

## 📌 CR 流程附录

1. **PR 模板自查栏**：作者提交 PR 时，必须将以上 5 类 P0-P2 共 18 个检查项勾选状态复制到 PR 描述
2. **Reviewer 二次确认**：Reviewer 至少再核对 P0 / P1 类，若发现漏勾，用 **`P0-blocking`** / **`P1-needs-fix`** label 打回
3. **回归测试**：涉及模式 1~3 任何修复，必须在 `#[cfg(test)] mod tests` 中至少增加：
   - 1 个反例重现用例（确保修复前 fail、修复后 pass）
   - 1 个正向业务用例
4. **本清单版本更新**：后续发现新的"出现 ≥2 次的重复缺陷模式"，由 TL 更新到此文件并同步至 `project_memory.md`
