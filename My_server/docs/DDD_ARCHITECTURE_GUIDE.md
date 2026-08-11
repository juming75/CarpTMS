# CarpTMS DDD 架构指南

> 最后更新：2026-07-03 | 基于 `cargo check` 0 errors 实际代码状态
>
> **本次更新（v2）：** 新增第9章「故障场景与韧性设计」、第10章「数据库字段完整清单」

## 概述

CarpTMS 后端采用 **DDD（领域驱动设计）四层架构**，当前车辆模块（vehicles）已完整实现从 HTTP 到数据库的全链路 DDD 调用链。本文档基于实际代码反映真实架构状态，而非蓝图规划。

---

## 1. 真实架构分层

### 1.1 四层结构

```
┌──────────────────────────────────────────────────────────────┐
│                  Interface Layer（接口层）                     │
│  src/routes/vehicles.rs                                      │
│  - HTTP 请求处理、参数提取、序列化/反序列化                    │
│  - 调用 Application 层（VehicleUseCases）                     │
│  - 不直接访问数据库、不包含业务逻辑                            │
└───────────────────────┬──────────────────────────────────────┘
                        │ Arc<VehicleUseCases> (DI 注入)
┌───────────────────────┴──────────────────────────────────────┐
│               Application Layer（应用层/用例层）               │
│  src/domain/use_cases/vehicle/service.rs → VehicleUseCases    │
│  - 业务用例编排（CRUD 用例）                                  │
│  - 业务规则验证（车牌/日期/关联数据检查）                      │
│  - Redis 缓存策略（列表 300s TTL，写入后清除）                 │
│  - 不感知 HTTP、不直接拼 SQL                                  │
└───────────────────────┬──────────────────────────────────────┘
                        │ Arc<dyn VehicleRepository> (Trait Object)
┌───────────────────────┴──────────────────────────────────────┐
│                  Domain Layer（领域层）                        │
│  src/domain/entities/vehicle.rs      → Vehicle, VehicleQuery  │
│  src/domain/use_cases/vehicle/repository.rs → VehicleRepository│
│  - 领域实体定义（60+ 字段 Vehicle 聚合根）                    │
│  - 仓储接口（Trait，不依赖具体数据库）                         │
│  - 值对象、领域事件                                           │
└───────────────────────┬──────────────────────────────────────┘
                        │ 实现
┌───────────────────────┴──────────────────────────────────────┐
│              Infrastructure Layer（基础设施层）                │
│  src/infrastructure/repositories/vehicle_repository.rs        │
│     → PgVehicleRepository (唯一实现)                           │
│  - PostgreSQL 仓储实现                                        │
│  - 数据库连接池（sqlx::PgPool）                               │
│  - 手动字段映射 + vehicle_terminals 降级查询                   │
└───────────────────────┬──────────────────────────────────────┘
                        │
                 PostgreSQL / Redis
```

### 1.2 真实调用链路（以 GET /api/vehicles 为例）

```
HTTP GET /api/vehicles?page=1&page_size=20
  │
  ▼
routes/vehicles.rs::get_vehicles()                    [接口层]
  │ 1. 提取查询参数 VehicleQueryParam
  │ 2. 构建领域层 VehicleQuery
  │ 3. 调用 use_cases.get_vehicles(query)
  │
  ▼
domain/use_cases/vehicle/service.rs::get_vehicles()   [应用层]
  │ 1. 构建缓存键 "vehicles:list:name_X:plate_X:..."
  │ 2. 查 Redis 缓存（命中则直接返回）
  │ 3. 调用 repository.get_vehicles(query)          [仓储]
  │ 4. 写 Redis 缓存（TTL 300s）
  │
  ▼
infrastructure/repositories/vehicle_repository.rs     [基础设施层]
  │ 1. SELECT COUNT(*) FROM vehicles
  │ 2. SELECT * FROM vehicles ORDER BY vehicle_id DESC LIMIT $1 OFFSET $2
  │ 3. 手动逐行映射 60+ 字段 → Vehicle 实体
  │ 4. 批量查询 vehicle_terminals 填充终端信息（表不存则降级）
  │
  ▼
PostgreSQL (vehicles 表 + vehicle_terminals 表)
```

**关键对比：现状 vs 蓝图**

| 维度 | 蓝图规划的状态 | 实际状态（2026-07-03） |
|------|---------------|----------------------|
| routes/vehicles.rs | ⚠️ 混合模式（直接 SQL + use_cases） | ✅ 纯 DDD 调用（仅 HTTP 适配） |
| VehicleUseCases | 📋 规划中 | ✅ 完整实现（CRUD + 缓存 + 业务验证） |
| VehicleRepository Trait | 📋 规划中 | ✅ 6 方法接口，`Send + Sync` |
| PgVehicleRepository | 📋 规划中 | ✅ 唯一实现，手动映射 + 降级策略 |
| DI 注入 | 📋 规划中 | ✅ `Arc<dyn VehicleRepository>` |
| 代码重复 | ⚠️ 双重实现（CQRS + DDD） | ✅ 已消除，单一实现 |
| 缓存层 | 📋 规划中 | ✅ Redis 300s TTL + 写入后清除 |

---

## 2. 各层职责详解（基于实际代码）

### 2.1 Interface Layer — `src/routes/vehicles.rs`

**实际代码（第 328-386 行）：**

```rust
pub async fn get_vehicles(
    use_cases: web::Data<Arc<VehicleUseCases>>,  // DI 注入
    query: web::Query<VehicleQueryParam>,
    pool: web::Data<PgPool>,                      // 仅用于 GPS 数据补充
) -> AppResult<HttpResponse> {
    // 1. 提取 HTTP 参数
    let vehicle_query = VehicleQuery { ... };

    // 2. 调用用例层执行业务逻辑
    let (vehicles, total_count) = use_cases.get_vehicles(vehicle_query).await?;

    // 3. 补充 GPS 实时数据（非业务逻辑，属于接口层聚合）
    let gps_map = fetch_vehicle_gps_data(pool.get_ref(), &vehicle_ids).await;

    // 4. 转换为 HTTP 响应
    let paged_response = PagedResponse { ... };

    Ok(success_response_with_message("车辆列表获取成功", paged_response))
}
```

**✅ 已做到：**
- 不直接拼 SQL
- 不包含业务验证逻辑
- 通过 `web::Data<Arc<VehicleUseCases>>` DI 获取用例
- 仅做 HTTP 适配 + 响应聚合（GPS 数据从独立表补充）

**⚠️ 可优化点：**
- GPS 数据查询可移至 use_cases 层统一封装（当前直接查 `vehicle_locations` 表）

### 2.2 Application Layer — `src/domain/use_cases/vehicle/service.rs`

**实际代码（第 24-68 行）：**

```rust
pub struct VehicleUseCases {
    vehicle_repository: Arc<dyn VehicleRepository + Send + Sync>,
}

impl VehicleUseCases {
    pub async fn get_vehicles(&self, query: VehicleQuery)
        -> Result<(Vec<Vehicle>, i64), anyhow::Error>
    {
        // 1. 构建缓存键
        let cache_key = format!("vehicles:list:name_{}:plate_{}:...");

        // 2. 查 Redis 缓存
        if let Ok(Some(cached)) = get_cache::<(Vec<Vehicle>, i64)>(&cache_key).await {
            return Ok(cached);
        }

        // 3. 查数据库（通过 Repository Trait）
        let result = self.vehicle_repository.get_vehicles(query).await?;

        // 4. 写缓存（TTL 300s）
        let _ = set_cache(&cache_key, &result, 300).await;

        Ok(result)
    }
}
```

**✅ 已做到：**
- 业务规则验证（create_vehicle/update_vehicle 中检查车牌、日期逻辑）
- 缓存策略（get 时查缓存 → 数据库 → 写缓存；写操作后清除缓存）
- 通过 `Arc<dyn VehicleRepository>` 依赖抽象而非具体类型
- 与 HTTP 层完全解耦（不依赖 `actix_web`）

### 2.3 Domain Layer

**文件结构：**

```
src/domain/
├── entities/
│   └── vehicle.rs          # Vehicle 实体 (60+ 字段), VehicleQuery, VehicleCreate, VehicleUpdate
├── use_cases/
│   └── vehicle/
│       ├── mod.rs           # 模块声明 + re-export: VehicleRepository, VehicleUseCases, VehicleStatsUseCases
│       ├── repository.rs    # VehicleRepository Trait 定义 (6 方法)
│       ├── service.rs       # VehicleUseCases (CRUD + 缓存 + 验证)
│       └── stats.rs         # VehicleStatsUseCases (统计业务)
├── value_objects/           # 值对象
├── events/                  # 领域事件
└── repositories/
    ├── mod.rs               # 仓储接口导出（不含具体实现依赖！）
    ├── vehicle_repository.rs # 另一个 VehicleRepository trait（CQRS 层遗留）
    └── ...
```

**关键设计决策：**
- `VehicleRepository` trait 定义在 `domain/use_cases/vehicle/repository.rs`（领域用例层）
- 而非 `domain/repositories/`（那是 CQRS 层的旧接口，已废弃但保留兼容）
- **已消除反向依赖**：`domain/repositories/mod.rs` 不再 `pub use infrastructure::PgVehicleRepository`

### 2.4 Infrastructure Layer — `src/infrastructure/repositories/vehicle_repository.rs`

**关键实现细节：**

```rust
pub struct PgVehicleRepository {
    pool: Arc<PgPool>,
}

#[async_trait::async_trait]
impl VehicleRepository for PgVehicleRepository {
    async fn get_vehicles(&self, query: VehicleQuery)
        -> Result<(Vec<Vehicle>, i64), anyhow::Error>
    {
        // 1. SELECT COUNT(*) FROM vehicles
        // 2. SELECT * FROM vehicles v ORDER BY v.vehicle_id DESC LIMIT $1 OFFSET $2
        // 3. 手动逐行映射（60+ 字段，用 try_get + unwrap_or 容错）
        // 4. 批量查询 vehicle_terminals（降级：表不存在则跳过）
        //    SELECT vehicle_id, COUNT(*), MAX(CASE WHEN is_primary...)
        //    FROM vehicle_terminals WHERE vehicle_id = ANY($1) GROUP BY vehicle_id
    }
}
```

**✅ 已做到：**
- **手动字段映射**（非 `query_as!` 宏）：避免编译时检查失败，支持运行时降级
- **`vehicle_terminals` 降级策略**：表不存在时返回空 `Vec`，不影响主流程
- **批量终端信息查询**：避免 N+1 问题，一次查询填充所有车辆的终端计数
- **唯一实现**：消除了 CQRS 层 `SqlxVehicleRepository` 的代码重复

---

## 3. 依赖注入（DI）机制

### 3.1 服务容器初始化

`src/init/service_container.rs` 第 287-291 行：

```rust
let arc_pool = Arc::new(pool.clone());

let vehicle_repo: Arc<dyn VehicleRepository + Send + Sync> =
    Arc::new(PgVehicleRepository::new(arc_pool.clone()));
let vehicle = Arc::new(VehicleUseCases::new(vehicle_repo));
```

### 3.2 注册到 Actix-Web

`src/gateway/api_gateway.rs` 第 72 行：

```rust
.app_data(web::Data::new(c.transportation.vehicle.clone()))
```

### 3.3 在路由中使用

```rust
pub async fn get_vehicles(
    use_cases: web::Data<Arc<VehicleUseCases>>,  // Actix 自动从 app_data 提取
    ...
)
```

---

## 4. 数据库迁移策略

### 4.1 迁移文件

所有 SQL 迁移文件位于 `migrations/` 目录，使用 `YYYYMMDDHHMMSS_description.sql` 命名：

```
migrations/
├── 20240101000003_production_schema.sql
├── 20240618000001_add_last_gps_time.sql
├── 20260620000001_add_missing_vehicle_columns.sql
├── 20260622000001_add_protocol_version.sql
├── 20260701000000_create_openapi_platforms.sql
├── 20260703000001_create_vehicle_terminals.sql   ← 新增：vehicle_terminals 表
└── 20260703000002_fix_vehicles_smallint.sql      ← 新增：SMALLINT→INTEGER 类型修正
```

### 4.2 自动迁移

启动时通过 `src/init/finalize.rs` 第 273 行自动执行：

```rust
// 数据库迁移（幂等安全）
if let Err(e) = crate::database::migration::run_migrations(&pool).await {
    warn!("数据库迁移执行不完整 ({}), 服务继续以现有 Schema 运行", e);
}
```

`run_migrations()` 内部使用 `sqlx::migrate!()` 宏，通过 `_sqlx_migrations` 表追踪已应用迁移，保证幂等性。

### 4.3 经验教训：SMALLINT 陷阱

| 问题 | 原因 | 修复 |
|------|------|------|
| `ColumnDecode` 错误 | `vehicles.operation_status` 在 DB 中是 `SMALLINT` (i16)，但 Rust `Vehicle` 结构体字段是 `i32` | Migration `20260703000002` 将列改为 `INTEGER` |
| `vehicle_terminals` 表缺失 | 表仅在 `init/database.rs` 运行时创建，未纳入迁移文件 | Migration `20260703000001` 创建表及索引 |

---

## 5. 代码重复消除记录

### 已消除：SqlxVehicleRepository

| 维度 | SqlxVehicleRepository（已删除） | PgVehicleRepository（唯一实现） |
|------|-------------------------------|-------------------------------|
| 位置 | `domain/repositories/sqlx_vehicle_repository.rs` | `infrastructure/repositories/vehicle_repository.rs` |
| 实现的 Trait | CQRS 层 `VehicleRepository` | 用例层 `VehicleRepository` |
| 功能 | 重复实现 vehicle CRUD | 完整实现 + 终端信息聚合 |
| 问题 | 代码重复、维护两份 | — |

### 已消除：domain → infrastructure 反向依赖

`domain/repositories/mod.rs` 原来 `pub use infrastructure::PgVehicleRepository`（领域层依赖基础设施层 → 违反 DDD 分层方向），已移除。

---

## 6. 关键文件清单

```
src/
├── routes/
│   ├── vehicles.rs                    ✅ 纯 DDD 调用（HTTP 适配，GPS 已下沉到 use_cases）
│   └── clean_vehicles.rs              📋 清洁架构示例（演示用）
│
├── domain/
│   ├── entities/
│   │   └── vehicle.rs                 ✅ Vehicle 实体 (60+ 字段 + FromRow + VehicleGpsData)
│   ├── use_cases/vehicle/
│   │   ├── mod.rs                     ✅ re-export
│   │   ├── repository.rs             ✅ VehicleRepository Trait (7 方法，含 get_vehicle_gps_data)
│   │   ├── service.rs                ✅ VehicleUseCases (CRUD + 缓存 + 验证 + GPS + 错误区分)
│   │   └── stats.rs                  ✅ VehicleStatsUseCases
│   └── repositories/
│       └── mod.rs                     ✅ 已清理反向依赖
│
├── infrastructure/repositories/
│   └── vehicle_repository.rs         ✅ PgVehicleRepository (唯一实现)
│       - get_vehicles()              手动映射 + terminal 降级查询 + 重试
│       - get_vehicle()               query_as FromRow + map_err 包装
│       - get_vehicles_batch()        map_err 包装
│       - get_vehicle_gps_data()      GPS 批量查询（降级安全）
│       - create/update/delete        完整参数绑定
│
├── init/
│   ├── service_container.rs          ✅ DI 容器 (Arc<dyn VehicleRepository>)
│   └── finalize.rs                   ✅ 启动时自动 migration
│
├── gateway/
│   └── api_gateway.rs                ✅ Actix app_data 注册
│
└── database/
    └── migration.rs                   ✅ sqlx::migrate!() 运行器
```

---

## 7. 后续改进建议

### 优先级 P1（高）— ✅ 全部完成（2026-07-03）

- [x] **`get_vehicle()` 错误区分**：service 层返回 `AppError` 替代 `anyhow::Error`，DB 故障返回 `ServiceUnavailable`(503)，车辆不存在由路由层返回 `NotFound`(404)
- [x] **数据库查询重试**：`PgVehicleRepository` 实现 `with_db_retry()` 指数退避重试（100ms→200ms→400ms，上限5s），仅对瞬时错误（connection/timeout/pool）重试
- [x] **`get_vehicle()`/`get_vehicles_batch()` 添加 `map_err` 包装**：与 `get_vehicles()` 保持一致，已添加 `log::error` + `anyhow!` 包装
- [x] **GPS 数据查询下沉**：`fetch_vehicle_gps_data()` 从 routes 层移除，通过 `VehicleRepository::get_vehicle_gps_data()` trait 方法下沉到基础设施层；routes 通过 `VehicleUseCases::get_vehicle_gps_data()` 调用

### 优先级 P2（中）

- [ ] **CQRS 层清理**：`domain/repositories/vehicle_repository.rs` 的旧 Trait 可删除（确认无遗留引用后）
- [ ] **其他模块改造**：将 vehicles 模式推广到 driver、order、finance 等模块
- [ ] **集成测试补充**：为 VehicleUseCases 添加 mock repository 的单元测试
- [ ] **数据库连接池健康检查增强**：启动时验证 vehicles 等核心表是否存在（当前仅 `SELECT 1`）
- [ ] **统一级联删除错误处理**：`delete_vehicle()` 中 weighing_data 失败会阻断删除，与 orders/logistics_tracks 的 warn-and-continue 不一致

### 优先级 P3（低）

- [ ] **领域事件发布**：create_vehicle/delete_vehicle 时发布领域事件
- [ ] **审计日志集成**：关键操作写入 audit_log
- [ ] **COUNT 和查询使用事务快照**：或接受最终一致性（当前 tradeoff 可接受）

---

## 8. 数据库迁移策略（完整版）

### 8.1 双层迁移机制

CarpTMS 采用**双重保障**的数据库 schema 管理：

**第一层：`sqlx::migrate!()` 宏（`src/database/migration.rs`）**
- 读取 `migrations/` 目录下的 SQL 文件，按文件名时间戳顺序执行
- 通过 `_sqlx_migrations` 表追踪已应用迁移，保证幂等性
- 调用位置：`src/init/finalize.rs:273`

**第二层：`init/database.rs::run_migrations()`（启动时运行时迁移）**
- 直接执行 `CREATE TABLE IF NOT EXISTS` / `ALTER TABLE ... ADD COLUMN IF NOT EXISTS`
- 处理 `sqlx::migrate!()` 未覆盖的表（vehicle_locations, vehicle_gps_history, video_streams 等）
- 处理动态列补充（如 `vehicle_terminals` 的 `vendor_code`, `terminal_id`, `registered_at` 等）
- 调用位置：`src/init/database.rs:180`（连接池建立后立即执行）

### 8.2 迁移文件清单

```
migrations/
├── 20240101000003_production_schema.sql       # 初始生产 schema
├── 20240618000001_add_last_gps_time.sql        # vehicles.last_gps_time
├── 20260620000001_add_missing_vehicle_columns.sql # 补全车辆字段
├── 20260622000001_add_protocol_version.sql     # vehicles.protocol_version
├── 20260701000000_create_openapi_platforms.sql # OpenAPI 平台表
├── 20260703000001_create_vehicle_terminals.sql # 一车多终端表
└── 20260703000002_fix_vehicles_smallint.sql    # SMALLINT→INTEGER 类型修正
```

### 8.3 `init/database.rs` 运行时创建的表/列（第二层保障）

| 对象 | 类型 | SQL 模式 |
|------|------|---------|
| `vehicle_locations` | 表 | `CREATE TABLE IF NOT EXISTS` |
| `vehicle_gps_history` | 表 | `CREATE TABLE IF NOT EXISTS` |
| `video_streams` | 表 | `CREATE TABLE IF NOT EXISTS` |
| `location_fences` | 表 | `CREATE TABLE IF NOT EXISTS` |
| `location_positions` | 表 | `CREATE TABLE IF NOT EXISTS` |
| `location_places` | 表 | `CREATE TABLE IF NOT EXISTS` |
| `location_routes` | 表 | `CREATE TABLE IF NOT EXISTS` |
| `vehicle_terminals` | 表 | `CREATE TABLE IF NOT EXISTS` |
| `vehicles.engine_no` | 约束 | `ALTER COLUMN ... DROP NOT NULL` |
| `vehicles.frame_no` | 约束 | `ALTER COLUMN ... DROP NOT NULL` |
| `vehicles.protocol_version` | 列 | `ADD COLUMN IF NOT EXISTS` |
| `users.password_changed_at` | 列+索引 | `ADD COLUMN IF NOT EXISTS` + `CREATE INDEX IF NOT EXISTS` |
| `vehicle_terminals.vendor_code` | 列 | `ADD COLUMN IF NOT EXISTS` |
| `vehicle_terminals.terminal_id` | 列 | `ADD COLUMN IF NOT EXISTS` |
| `vehicle_terminals.registered_at` | 列 | `ADD COLUMN IF NOT EXISTS` |
| `vehicle_terminals.last_seen_at` | 列 | `ADD COLUMN IF NOT EXISTS` |
| `vehicle_locations.*` | 列（5个） | `ADD COLUMN IF NOT EXISTS` |
| 索引（6个） | 索引 | `CREATE INDEX IF NOT EXISTS` |

### 8.4 迁移容错设计

- 所有 `IF NOT EXISTS` / `IF EXISTS` 模式保证幂等（重复执行不报错）
- `ALTER COLUMN ... DROP NOT NULL` 失败仅 `warn!`（列已 nullable 或不存在时忽略）
- `ADD COLUMN IF NOT EXISTS` 失败仅 `warn!`（列已存在时忽略）
- `sqlx::migrate!()` 失败时服务继续启动（`warn!` 而非 `return Err`）
- `SELECT 1` 连接检查失败时**不阻断启动**（`warn!`，服务继续运行，依赖运行时重连）

---

## 9. 故障场景与韧性设计

### 9.1 故障矩阵总览

| 故障场景 | 影响范围 | 当前处理方式 | 韧性评级 | 改进优先级 |
|----------|----------|-------------|---------|-----------|
| **PostgreSQL 未启动** | 全站不可用 | 启动时连接失败 → 进程退出（带 fallback URL 重试） | 🟡 中 | — |
| **PostgreSQL 运行中断连** | 全站不可用 | `sqlx::PgPool` 自动重连，但查询立即返回错误 | 🔴 低 | P1 |
| **vehicles 表不存在** | 车辆列表 500 | Migration 在启动时自动创建 | 🟢 好 | — |
| **vehicle_terminals 表不存在** | 车辆列表正常，终端信息为空 | `get_vehicles()` 中 `match Ok/Err` 降级，log::warn | 🟢 好 | — |
| **vehicles 表字段缺失（某列不存在）** | 单条记录该字段为空/默认值 | 手动映射 `try_get("col").unwrap_or(default)` | 🟢 好 | — |
| **vehicles 表 SMALLINT vs INTEGER 类型不匹配** | `get_vehicle()`/`get_vehicles_batch()` 使用 `query_as!` 会崩溃 | Migration 已修复为 INTEGER；`get_vehicles()` 手动映射不受影响 | 🟡 中 | — |
| **vehicles 表为空（0 行）** | 正常返回空列表 | COUNT=0 → 跳过数据查询 → 返回空 Vec | 🟢 好 | — |
| **Redis 未启动** | 缓存不可用，每次请求都查数据库 | `is_redis_available()` 返回 false → `get_cache` 返回 None → `set_cache` 静默跳过 | 🟢 好 | — |
| **Redis 初始化失败** | 同上 | `init_redis()` 失败仅 `warn!`，不阻塞启动 | 🟢 好 | — |
| **Redis 中途断连** | 同上 | 30s 周期 health check，自动重连 | 🟢 好 | — |
| **GPS 数据表查询失败** | 车辆列表正常，在线状态显示为"离线" | `fetch_vehicle_gps_data()` 使用 `unwrap_or_default()` | 🟢 好 | — |

### 9.2 PostgreSQL 启动失败（最严重场景）

**启动时数据库不可达**（`src/init/database.rs:76-142`）：

```
1. 尝试 config/unified.toml 中 database.url 连接
   ↓ 失败
2. 尝试环境变量 DATABASE_URL fallback 连接（min_connections=0, timeout=5s）
   ↓ 失败
3. 进程退出，返回错误信息
```

**运行时数据库断连**：
- `sqlx::PgPool` 内置连接池会尝试重新建立 TCP 连接
- 但**当前在途的查询请求会立即返回 `sqlx::Error`**，没有重试逻辑
- 错误传播路径：`sqlx::Error` → `anyhow::Error` → `AppError::internal_error("Internal error")` → HTTP 500

### 9.3 字段缺失降级（最常用的韧性模式）

`PgVehicleRepository::get_vehicles()` 使用 `try_get("col").unwrap_or(default)` 对每个字段独立容错：

```rust
// 必填字段：unwrap_or 提供默认值（车辆列表至少显示这些信息）
vehicle_id: row.try_get("vehicle_id").unwrap_or(0),
vehicle_name: row.try_get("vehicle_name").unwrap_or_default(),
license_plate: row.try_get("license_plate").unwrap_or_default(),

// 可选字段：ok() 返回 Option，缺失时静默为 None
engine_no: row.try_get("engine_no").ok(),
plate_color: row.try_get("plate_color").ok(),
```

**关键设计：** `try_get` 是 sqlx 的类型安全方法——如果列存在但类型不匹配，会返回 `Err`。`unwrap_or`/`ok()` 确保列缺失或类型不匹配时都不会 panic。

### 9.4 vehicle_terminals 表不存在降级

`get_vehicles()` 第 170-178 行的关键降级代码：

```rust
let terminal_rows = match sqlx::query_as::<_, (i32, i64, Option<String>)>(
    "SELECT vehicle_id, COUNT(*), MAX(CASE WHEN is_primary...)
     FROM vehicle_terminals WHERE vehicle_id = ANY($1) GROUP BY vehicle_id"
)
    .bind(&vehicle_ids)
    .fetch_all(&*self.pool)
    .await
{
    Ok(rows) => rows,
    Err(e) => {
        log::warn!("Failed to query vehicle_terminals (table may not exist): {:?}", e);
        Vec::new()  // 降级为空结果
    }
};
```

**注意：** `get_vehicle()` 和 `get_vehicles_batch()` 使用 `sqlx::query_as::<_, Vehicle>` + `FromRow` 派生宏，**不填充 `terminal_count`/`primary_terminal_no`**（这两个字段有 `#[sqlx(skip)]`）。它们不依赖 `vehicle_terminals` 表，所以不会受该表缺失影响。

### 9.5 Redis 不可用时的缓存降级

`redis.rs` 中所有缓存操作都先检查 `is_redis_available()`：

```rust
pub async fn get_cache<T>(key: &str) -> Result<Option<T>, RedisError> {
    if !is_redis_available().await {
        return Ok(None);  // Redis 不可用 → 假装缓存未命中
    }
    // ... 正常查询
}

pub async fn set_cache<T>(key: &str, value: &T, expire_seconds: u64) -> Result<(), RedisError> {
    if !is_redis_available().await {
        return Ok(());    // Redis 不可用 → 静默跳过写缓存
    }
    // ... 正常写入
}
```

`is_redis_available()` 通过 `REDIS_CONNECTION` OnceCell + `PING` 命令检查连接有效性。后台每 30 秒自动检测重连。

**Service 层处理：**
```rust
// get_cache 返回 Ok(None) 时走数据库查询（正常降级）
if let Ok(Some(cached)) = get_cache::<(Vec<Vehicle>, i64)>(&cache_key).await {
    return Ok(cached);
}
// set_cache 失败静默忽略
let _ = set_cache(&cache_key, &result, 300).await;
```

### 9.6 数据库字段 SMALLINT/INTEGER 类型不匹配

**问题背景：** `vehicles.operation_status` 和 `status` 在旧 schema 中是 `SMALLINT` (i16)，但 Rust `Vehicle` 结构体字段是 `i32`。

**已修复：** Migration `20260703000002_fix_vehicles_smallint.sql` 将两列改为 `INTEGER`。

**当前残留风险：** `get_vehicle()` 和 `get_vehicles_batch()` 使用 `sqlx::query_as::<_, Vehicle>` 依赖 `FromRow` 派生宏。如果数据库列仍是 `SMALLINT`，`sqlx` 会在运行时返回 `ColumnDecode` 错误。但 `get_vehicles()` 使用手动映射不受影响。

**如果再次出现：** 症状是 `GET /api/vehicles/{id}` 返回 Internal error，但 `GET /api/vehicles` 正常。修复方法是在 `init/database.rs` 的 `run_migrations()` 中添加 `ALTER COLUMN ... TYPE INTEGER`。

### 9.7 `get_vehicle()` 和 `get_vehicles_batch()` 的错误处理差异

| 方法 | 错误包装 | `vehicle_terminals` 降级 | 字段缺失容错 |
|------|---------|------------------------|-------------|
| `get_vehicles()` | `map_err` + `log::error` | ✅ match 降级 | ✅ try_get+unwrap_or |
| `get_vehicle()` | 裸 `?` 传播 sqlx::Error | ❌ 不查询 terminals | ❌ FromRow 派生宏 |
| `get_vehicles_batch()` | 裸 `?` 传播 sqlx::Error | ❌ 不查询 terminals | ❌ FromRow 派生宏 |

**风险：** `get_vehicle()` 返回的 sqlx::Error 经过 `From<anyhow::Error> for AppError` 后统一显示为 "Internal error"，调用方无法区分是"车辆不存在"(404)还是"数据库故障"(503)。

---

## 10. 数据库字段完整清单

### 10.1 vehicles 表（核心字段 60+）

| 字段 | 类型 | 必填 | 默认值 | Rust 字段类型 | 备注 |
|------|------|------|--------|-------------|------|
| `vehicle_id` | SERIAL | PK | — | `i32` | 自增主键 |
| `vehicle_name` | VARCHAR(255) | NOT NULL | — | `String` | 车辆名称 |
| `license_plate` | VARCHAR(50) | NOT NULL, UNIQUE | — | `String` | 车牌号 |
| `vehicle_type` | VARCHAR(100) | NOT NULL | `''` | `String` | 车辆类型 |
| `vehicle_color` | VARCHAR(50) | NOT NULL | `''` | `String` | 车辆颜色 |
| `plate_color` | VARCHAR(50) | NULL | — | `Option<String>` | 车牌颜色 |
| `fuel_type` | VARCHAR(50) | NULL | — | `Option<String>` | 动力类型 |
| `vehicle_brand` | VARCHAR(100) | NOT NULL | `''` | `String` | 品牌 |
| `vehicle_model` | VARCHAR(100) | NOT NULL | `''` | `String` | 型号 |
| `engine_no` | VARCHAR(100) | NULL | — | `Option<String>` | 发动机号（已改nullable） |
| `frame_no` | VARCHAR(100) | NULL | — | `Option<String>` | 车架号（已改nullable） |
| `register_date` | TIMESTAMP | NOT NULL | `NOW()` | `NaiveDateTime` | 注册日期 |
| `inspection_date` | TIMESTAMP | NOT NULL | `NOW()` | `NaiveDateTime` | 年检日期 |
| `insurance_date` | TIMESTAMP | NOT NULL | `NOW()` | `NaiveDateTime` | 保险日期 |
| `seating_capacity` | INTEGER | NOT NULL | `0` | `i32` | 座位数 |
| `load_capacity` | NUMERIC(10,2) | NOT NULL | `0` | `f64` | 载重 |
| `vehicle_length` | NUMERIC | NULL | `0.0` | `f64` | 车长 |
| `vehicle_width` | NUMERIC | NULL | `0.0` | `f64` | 车宽 |
| `vehicle_height` | NUMERIC | NULL | `0.0` | `f64` | 车高 |
| `device_id` | VARCHAR(100) | NULL | — | `Option<String>` | 终端设备ID |
| `terminal_type` | VARCHAR(100) | NULL | — | `Option<String>` | 终端类型 |
| `communication_type` | VARCHAR(100) | NULL | — | `Option<String>` | 通信类型 |
| `sim_card_no` | VARCHAR(50) | NULL | — | `Option<String>` | SIM卡号 |
| `protocol_version` | VARCHAR(20) | NULL | — | `Option<String>` | 协议版本 |
| `install_date` | TIMESTAMP | NULL | — | `Option<NaiveDateTime>` | 安装日期 |
| `install_address` | VARCHAR(200) | NULL | — | `Option<String>` | 安装地址 |
| `install_technician` | VARCHAR(50) | NULL | — | `Option<String>` | 安装技师 |
| `own_no` | VARCHAR(100) | NULL | — | `Option<String>` | 车主编号 |
| `own_name` | VARCHAR(100) | NULL | — | `Option<String>` | 车主姓名 |
| `own_gender` | VARCHAR(50) | NULL | — | `Option<String>` | 车主性别 |
| `own_phone` | VARCHAR(20) | NULL | — | `Option<String>` | 车主电话 |
| `own_id_card` | VARCHAR(50) | NULL | — | `Option<String>` | 身份证号 |
| `own_address` | VARCHAR(200) | NULL | — | `Option<String>` | 车主地址 |
| `own_email` | VARCHAR(100) | NULL | — | `Option<String>` | 车主邮箱 |
| `contact1_phone` | VARCHAR(20) | NULL | — | `Option<String>` | 联系电话1 |
| `contact2_name` | VARCHAR(100) | NULL | — | `Option<String>` | 联系人2姓名 |
| `contact2_phone` | VARCHAR(20) | NULL | — | `Option<String>` | 联系人2电话 |
| `work_unit` | VARCHAR(200) | NULL | — | `Option<String>` | 工作单位 |
| `group_id` | INTEGER | NULL | `0` | `i32` | 车组ID |
| `operation_status` | INTEGER | NOT NULL | `1` | `i32` | 运营状态 |
| `operation_route` | TEXT | NULL | — | `Option<String>` | 运营路线 |
| `operation_area` | TEXT | NULL | — | `Option<String>` | 运营区域 |
| `operation_company` | VARCHAR(200) | NULL | — | `Option<String>` | 运营公司 |
| `service_start_time` | TIMESTAMP | NULL | — | `Option<NaiveDateTime>` | 服务开始时间 |
| `service_end_time` | TIMESTAMP | NULL | — | `Option<NaiveDateTime>` | 服务结束时间 |
| `secondary_maintenance_time` | TIMESTAMP | NULL | — | `Option<NaiveDateTime>` | 二级维护时间 |
| `approved_total_weight` | NUMERIC | NULL | — | `Option<f64>` | 核准总质量 |
| `manufacturer_code` | VARCHAR(50) | NULL | — | `Option<String>` | 厂商代码 |
| `custom_no` | VARCHAR(100) | NULL | — | `Option<String>` | 自编号 |
| `service_password` | VARCHAR(50) | NULL | — | `Option<String>` | 服务密码 |
| `correction_factor` | NUMERIC | NULL | — | `Option<f64>` | 修正系数 |
| `driver_name` | VARCHAR(100) | NULL | — | `Option<String>` | 司机姓名 |
| `driver_phone` | VARCHAR(20) | NULL | — | `Option<String>` | 司机电话 |
| `driver_license_no` | VARCHAR(50) | NULL | — | `Option<String>` | 司机驾照号 |
| `purchase_price` | NUMERIC | NULL | — | `Option<f64>` | 购买价格 |
| `annual_fee` | NUMERIC | NULL | — | `Option<f64>` | 年费 |
| `insurance_fee` | NUMERIC | NULL | — | `Option<f64>` | 保险费 |
| `service_fee` | NUMERIC | NULL | — | `Option<f64>` | 服务费 |
| `remark` | TEXT | NULL | — | `Option<String>` | 备注 |
| `last_gps_time` | TIMESTAMP | NULL | — | `Option<NaiveDateTime>` | 最后GPS时间 |
| `status` | INTEGER | NOT NULL | `1` | `i32` | 状态 |
| `create_time` | TIMESTAMP | NOT NULL | `NOW()` | `NaiveDateTime` | 创建时间 |
| `update_time` | TIMESTAMP | NULL | — | `Option<NaiveDateTime>` | 更新时间 |
| `create_user_id` | INTEGER | NOT NULL | `1` | `i32` | 创建用户ID |
| `update_user_id` | INTEGER | NULL | — | `Option<i32>` | 更新用户ID |

### 10.2 vehicle_terminals 表（一车多终端）

| 字段 | 类型 | 必填 | 默认值 | 备注 |
|------|------|------|--------|------|
| `id` | SERIAL | PK | — | 自增主键 |
| `vehicle_id` | INTEGER | NOT NULL, FK | — | 外键 → vehicles(vehicle_id) ON DELETE CASCADE |
| `phone_no` | VARCHAR(50) | NOT NULL, UNIQUE | — | 终端手机号（协议层身份标识） |
| `vendor_code` | VARCHAR(50) | NULL | — | 厂商代码 |
| `terminal_id` | VARCHAR(50) | NULL | — | 终端序列号（0x0100注册消息） |
| `terminal_type` | VARCHAR(50) | NULL | — | 终端类型 |
| `communication_type` | VARCHAR(50) | NULL | — | 通信类型 |
| `sim_card_no` | VARCHAR(30) | NULL | — | SIM卡号（物理号码，不归一化） |
| `protocol_version` | VARCHAR(20) | NULL | — | 协议版本 |
| `install_position` | VARCHAR(20) | NULL | `'车头'` | 安装位置（车头/挂车） |
| `is_primary` | BOOLEAN | NULL | `FALSE` | 是否主终端 |
| `status` | SMALLINT | NULL | `1` | 状态 |
| `install_date` | TIMESTAMPTZ | NULL | — | 安装日期 |
| `install_address` | VARCHAR(200) | NULL | — | 安装地址 |
| `install_technician` | VARCHAR(50) | NULL | — | 安装技师 |
| `registered_at` | TIMESTAMPTZ | NULL | — | 终端注册时间 |
| `last_seen_at` | TIMESTAMPTZ | NULL | — | 最后活跃时间 |
| `remark` | TEXT | NULL | — | 备注 |
| `create_time` | TIMESTAMPTZ | NULL | `NOW()` | 创建时间 |
| `update_time` | TIMESTAMPTZ | NULL | — | 更新时间 |
| `create_user_id` | INTEGER | NULL | `1` | 创建用户ID |
| `update_user_id` | INTEGER | NULL | — | 更新用户ID |

**索引：**
- `idx_vehicle_terminals_vehicle_id` — 按车辆ID查询
- `idx_vehicle_terminals_phone_no` — 按终端手机号查询
- `idx_vehicle_terminals_terminal_id` — 按终端序列号查询
- `idx_vehicle_terminals_sim_card_no` — 按SIM卡号查询
- `idx_vehicle_terminals_is_primary` — 部分索引 `WHERE is_primary = true`

### 10.3 Vehicle 实体中不在数据库表中的字段

| 字段 | 类型 | 填充方式 | 备注 |
|------|------|---------|------|
| `terminal_count` | `Option<i32>` | `#[sqlx(skip)]` + `get_vehicles()` 手动填充 | 终端绑定数量 |
| `primary_terminal_no` | `Option<String>` | `#[sqlx(skip)]` + `get_vehicles()` 手动填充 | 主终端手机号 |

---

## 11. 常见问题速查

| 问题 | 症状 | 根因 | 修复 |
|------|------|------|------|
| 车辆列表 Internal error | `GET /api/vehicles` 返回 500 | PostgreSQL 不可达 / vehicles 表不存在 / vehicle_terminals 字段不匹配 | 检查 PostgreSQL 状态，确认 migration 已执行 |
| 车辆详情 Internal error 但列表正常 | `GET /api/vehicles/{id}` 500，`GET /api/vehicles` 200 | SMALLINT 类型不匹配影响 `query_as::<Vehicle>` 但手动映射不受影响 | 执行 `20260703000002_fix_vehicles_smallint.sql` |
| 全站 500 | 所有 API 返回 Internal error | PostgreSQL 进程未运行 | 启动 PostgreSQL 服务 |
| 全站启动失败 | 进程退出 | 配置中数据库 URL 错误 + DATABASE_URL 环境变量未设置 | 检查 `config/unified.toml` 或设置环境变量 |
| 车辆列表慢（首次） | 首次请求 > 2s，后续 < 200ms | 正常行为（cold start → warm cache） | — |
| 车辆列表始终慢 | 每次请求 > 1s | Redis 未启动（缓存不生效） | 启动 Redis 或检查 REDIS_URL |
| `query_as` FromRow 失败 | 运行时 ColumnDecode 错误 | 数据库列类型与 Rust 类型不一致 | 检查 migration 是否已执行，或使用手动映射 |
| 编译错误 `E0432` | `use domain::repositories::PgVehicleRepository` | 反向依赖已移除 | 改为 `use infrastructure::repositories::vehicle_repository::PgVehicleRepository` |

---

## 总结

CarpTMS 车辆模块已完成 DDD 四层架构落地，并具备以下韧性能力：

- ✅ **数据库字段降级：** `get_vehicles()` 手动映射 + `try_get` 对每个字段独立容错
- ✅ **vehicle_terminals 表降级：** 表不存在时不影响主查询
- ✅ **Redis 缓存降级：** 不可用时自动跳过，不阻塞请求
- ✅ **GPS 数据降级：** 查询失败时在线状态显示为"离线"，已下沉到 repository 层
- ✅ **空表处理：** vehicles 表为空时正常返回空列表
- ✅ **Migration 自动执行：** 启动时通过 `init/database.rs` 创建表/列/索引
- ✅ **数据库查询重试：** `with_db_retry()` 指数退避（100ms→200ms→400ms），仅对瞬时错误重试
- ✅ **错误区分（404 vs 503）：** service 层返回 `AppError`，DB 故障→503，未找到→404
- ✅ **map_err 统一包装：** `get_vehicle()` 和 `get_vehicles_batch()` 已与 `get_vehicles()` 保持一致
- ✅ **GPS 查询下沉：** 通过 `get_vehicle_gps_data()` trait 方法从 routes 层迁至 repository 层

其余模块可按相同模式逐步改造。
