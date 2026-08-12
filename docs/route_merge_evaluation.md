# carptms 路由合并评估方案(整合修订版)

> 评估范围:`My_server/src/` 全部 `.route()` 调用 ↔ `My_client/src/` 前端调用实证
> 评估时间:2026-08-12(第二次修订,含前端调用交叉比对)
> **结论:源码级 451 处 `.route()` 调用,运行时注册 ~474 条,可合并降至 ~230 条(约 -49%);真正的唯一业务路径 333 个,与 34 个服务的系统规模匹配,属于合理范围。**

---

## 一、现状全景(实证数据)

### 1.1 总量统计

| 指标 | 数量 | 说明 |
|---|---|---|
| 源码级 `.route()` 调用 | **451 处** | 分布在 79 个 .rs 文件 |
| 运行时注册条目(生产构建) | **~474 条** | 含 `/api`+`/api/v1` 双前缀展开 |
| 唯一路径模板(去 method) | **333 个** | 真正的接口数量 |
| 前端 API 调用字面量 | **491 处 / 241 个路径** | 含参数值,归一化后 ~200 个模板 |
| 前端 `/api/v1` 实际调用 | **0 处** | 18 个 v1 模板全部只在 `types/generated/api.d.ts`(OpenAPI 生成),无任何业务代码调用 |

**"400 多个路由"的真相:** 认证业务路由 199 个相对路径模板被 `configure_authenticated_business_routes` 同时挂载到 `/api` 与 `/api/v1` 两个 scope,直接翻倍 → 运行时 ~398 条。真正的前端契约只有 ~200 个。

### 1.2 注册架构

```
configure_routes (routes/mod.rs)
├── 顶层(无认证): health×5, service-bus×2, auth×6, org-config GET,
│     api/versions, sli×2, ws, ws/video, media×23, jt1078-command×12,
│     tianditu, gps, tracking×7, map×2, discovery×2, monitoring×4,
│     dynamic-config×3, bff×6, jt1078-device×7        (~76 条)
├── web::scope("/api")                       [向后兼容,无 JWT wrap]
│   ├── services/status, port_status×2, protocol×6, jt808×4,
│   │   openapi_vehicles×4, openapi test
│   └── configure_authenticated_business_routes  [JWT wrap]
│       ├── transportation(56) cargo(37) system(52) organization(31)
│       ├── reports(15) reports_extended(14) sync(5) jobs(1)
│       ├── device(15) api孤儿(18) openapi(10) map(1) admin_protocol(8)
│       ├── edge(7) dispatch(4) ml(4) security_siem(2)
│       ├── cache/benchmark/selfheal(7) + simulated(27)
│       └── ~199 个相对路径模板
└── web::scope("/api/v1")                    [版本化,★ 与 /api 完全相同]
    └── configure_authenticated_business_routes  → 再注册 ~199 条
```

### 1.3 前端调用分布(实证)

| 前缀 | 调用点 | 占比 | 说明 |
|---|---|---|---|
| `/api/*` | 473 处 | ~99.6% | 视图/stores/services/旧 api/index.ts(被 50+ 组件引用) |
| `/api/v1/*` | 18 处 | ~0.4% | 全部在 api.d.ts 类型定义,实际代码零调用 |

---

## 二、重复与冗余模式分析(修正版)

### P1: `/api` + `/api/v1` 双前缀注册(最大项,~199 条冗余)

- **位置**:`routes/mod.rs:251-275`
- **问题**:同一 `configure_authenticated_business_routes` 挂两个 scope,所有认证业务路由注册两份。
- **前端实证**:v1 前缀实际调用为 **0**(api.d.ts 的 18 个模板是 OpenAPI 生成、供未来使用)。旧 `api/index.ts` 及 50+ 视图组件全部走 `/api/*`。
- **合并方案**:
  - **方案 A(推荐)**:只保留 `/api` scope,删除 `/api/v1` 注册;保留 `/api/versions` 版本发现端点。前置条件:30 天访问日志审计确认无外部调用方使用 `/api/v1/*`。
  - **方案 B(备选)**:v1 收窄为只注册真正有版本语义的端点(alarms/cache/sensors/trajectory 18 条),其余 181 条不再重复。
  - 方案 C(反向迁移到 v1):成本高 10 倍,仅在未来强制版本化时有意义。
- **收益**:-199 条运行时注册(-42%)。

### P2: CRUD 资源路由重复模式(77 个路径组 / 191 处注册)

- **问题**:13 个标准 CRUD 资源(vehicles/orders/drivers/roles/departments/users/organizations/vehicle-groups/weighing/weight-calibrations/devices + finance/costs + finance/invoices)遵循同一 5 路由模式;全部扫描出 **77 个多方法路径组**、191 处 `.route()` 调用。
- **合并方案(二选一)**:
  1. `web::resource()` 化:`web::resource("/vehicles").route(get).route(post)` 组织,77 组收敛,代码层 -114 处冗余调用;
  2. `crud_routes!` 宏(见附录 A),13 资源 × 10 行 → 13 行宏调用。
- **收益**:代码质量(可读性/防误注册/OpenAPI 生成),运行时条目不减少(actix 按 path+method 建索引)。
- **风险**:极低,纯重构。

### P3: locations 嵌套双注册(死路由,32 条运行时)

- **位置**:`routes/transportation/mod.rs:22-23`
- **机制**:`configure_location_routes` 内部自带 `web::scope("/location")`,mod.rs 又用 `scope("/location")` 包一层 + 裸路径注册一层:
  - `scope("/location").configure(...)` → `/location/location/fences` 等 16 条 **死路由**
  - `.configure(...)` → `/location/fences` 等 16 条(前端实际使用)
  - 再被 /api、/api/v1 双前缀展开 → 运行时 64 条,其中一半是死的
- **修复**:删掉外层 `scope("/location")` 那行,只保留裸注册。前端 Location.vue/Logistics.vue 用的是 `/location/fences`(扫描确认),无影响。
- **收益**:-16 条源码注册(-32 条运行时)。

### P4: edge / ml 嵌套前缀死路由(11 条源码 / 22 条运行时)

- **位置**:`mod.rs:330,336` + `edge/routes.rs:42` + `ml/routes.rs:29`
- **机制**:edge scope 写死 `/api/edge`、ml scope 写死 `/api/ml`,但挂载点已在认证 scope(`/api`/`/api/v1`)内 → 实际路径 `/api/api/edge/*`、`/api/v1/api/edge/*`(utopa 注解也印证:`/api/v1/api/edge/devices`)。
- **修复**:edge/ml scope 改为相对路径(`/edge`、`/ml`),或移到顶层注册。
- **收益**:-11 条源码注册(-22 条运行时)。
- **注意**:早前评估将其归为"ML 双注册",实为嵌套前缀死路由,`/api/ml` 与 `/api/ai/ml` 是不同的两个 scope,不影响。

### P5: `/api/services/status` 同路径双注册(安全隐患,★优先修复)

- **位置**:`mod.rs:254-257`(无 JWT)vs `system/services.rs:336`(认证 scope 内,带 JWT)
- **问题**:同一路径 GET 注册两次,actix 按注册顺序匹配,mod.rs 先注册的**无认证版本可能优先命中** → 该端点实际未受保护,且行为不确定。
- **修复**:删 mod.rs 那份,统一走认证;或保留公开语义并显式加入 JWT 白名单。
- **风险**:这是当前唯一涉及安全的重复注册。

### P6: 报表/统计端点族(29 条 + 16 条,不建议参数化合并)

- **现状**:`reports.rs` 15 条 + `reports_extended.rs` 14 条全 GET;`statistics.rs` 16 条独立端点;其中 5 条 job 路由指向同一 stub handler。
- **早前评估建议**:合并为 `/reports?type=xxx`、`/statistics?metric=xxx`。
- **本次修订:明确反对参数化合并**。理由:16 个 statistics 端点各有独立查询逻辑与返回结构,收敛为 1 个带参端点会让 handler 膨胀成巨型 match、每个前端调用都要改传参、错误处理复杂化,收益仅是"路径数字变小",违背 DDD 单一职责。
- **建议动作**:①5 条指向同一 stub 的 job 路由可收敛为 `/reports/jobs?type=`(stub 阶段无真实逻辑);②仅统一命名风格(kebab-case 优先,脚本批量替换+回归);③reports 与 reports_extended 合并为同一 configure 入口。

### P7: BFF 层重复写操作(6 条,可收敛)

- **位置**:`bff/routes.rs` vehicle/device 的 POST/PUT/DELETE 与主路由指向同一 handler,仅 URL 前缀不同。
- **建议**:BFF 保留读聚合(GET),写操作统一走主路由;需先确认前端是否直连 `/api/bff/vehicles` 写接口。

### P8: 其他冗余

| 项 | 位置 | 说明 |
|---|---|---|
| gateway 静态文件双份 | `gateway/api_gateway.rs` | osm-tiles/assets/favicon 两个 scope 各注册一遍(4 条) |
| gateway 测试路由 | `gateway/router.rs` | `/api/vehicles/123` 调试残留(2 条) |
| bootstrap catch-all | `bootstrap/routes.rs` | `/{_:.*}` 会吞 404 诊断,确认是否启用 |
| dynamic-rate-config 双重注册 | `mod.rs:243` + `system/mod.rs:28` | 顶层注册一份(死)+ 认证 scope 内一份(3 条) |

---

## 三、合并后预期形态

```
configure_routes
├── 顶层(无认证): health, service-bus, auth, org-config GET,
│     api/versions, sli, ws, 音视频, 地图, 运维端点    (~76 条)
└── web::scope("/api")                               [单前缀]
    └── configure_authenticated_business_routes       → ~154 条
```

| 指标 | 当前 | 合并后 | 变化 |
|---|---|---|---|
| 源码 `.route()` 调用 | 451 | ~260 | **-42%** |
| 运行时注册(生产) | ~474 | ~230 | **-49%** |
| 唯一业务路径 | 333 | 333 | 不变(前端零改动) |

---

## 四、分阶段实施路线图

| 阶段 | 内容 | 工作量 | 回归范围 | 风险 |
|---|---|---|---|---|
| **一期(L0 死路由)** | locations 嵌套修复、edge/ml 前缀修复、services/status 冲突修复、gateway/dynamic 去重、测试路由清理 | 0.5 天 | 全量接口冒烟(jt808/jt1078/视频/GPS/地图) | 极低 |
| **二期(L2 资源化)** | 77 个资源组 `web::resource()` 化或 CRUD 宏化 + BFF 写操作收敛 | 1-2 天 | 前端 9 大业务页 CRUD 回归 | 低 |
| **三期(L1 删 v1)** | **30 天日志审计** `/api/v1` 流量 → 无流量则删 v1 scope;若收窄则保留 18 个 v1 端点 | 审计期 30 天 + 0.5 天 | 全量回归 | 中 |
| **四期(可选 L3)** | 命名风格统一(kebab-case)+ reports/statistics 的 stub 收敛 + reports 文件合并 | 1 天 | 报表页回归 | 低 |

每期独立可发布、互不阻塞。**一期+二期可立即开工,三期等审计。**

---

## 五、不建议合并的路由(语义独立)

1. **video 诊断/QoS 路由**(~10 条):`/api/video/quality-stats`、`/qos/*` 等各自返回不同维度数据
2. **JT1078 命令路由**(12 条):每个命令对应协议操作码,语义不同
3. **AI Qwen 任务路由**(9 条):`/report/generate`、`/calibration/analyze` 等各处理不同 Prompt 模板
4. **admin/protocol 运维路由**(8 条):`/graceful-shutdown`、`/restart`、`/snapshot/*` 各自独立运维操作
5. **system/settings 路由**(7 条):不同配置分区
6. **statistics 16 条**(见 P6):各自独立查询逻辑,合并降低可维护性

---

## 六、风险与注意事项

1. **`/api/services/status` 认证不一致是安全隐患**,一期优先处理。
2. **删 `/api/v1` 前必须审计**:开放平台对接方、监控脚本、旧客户端、OpenAPI 文档使用者。
3. **JWT 白名单硬编码**(mod.rs:83-88)含 `/api/auth/*` 四个路径,auth 路由调整需同步。
4. **simulated feature 路由**(blockchain 7 / disaster_recovery 11 / deployment 9)生产不编译,评估已排除,勿误删。
5. **utopa 注解与实际路径不一致**(如 edge 注解 `/api/v1/api/edge/...`),二期顺手修正。
6. 合并不改变任何 handler 业务逻辑,风险集中在"删错活着的前端依赖" → 每期上线后监控 404 增量做哨兵。

---

## 七、验证方案

1. **启动对比**:改造前后对比 actix 启动日志路由表数量。
2. **路由表导出**:中间件遍历 `ResourceMap`,统计 (method, path) 去重数,存基线快照。
3. **前端回归**:`npm run build` + 九大业务模块 E2E 冒烟(车辆/订单/称重/组织/报表/监控/视频/地图/调度)。
4. **404 哨兵**:上线后 7 天监控后端 404 日志中 api 前缀占比,与基线对比。

---

## 附录 A:CRUD 注册宏(可选实现)

```rust
macro_rules! crud_routes {
    ($cfg:expr, $path:expr, $list:expr, $create:expr, $get:expr, $update:expr, $delete:expr) => {
        $cfg.route($path, web::get().to($list))
            .route($path, web::post().to($create))
            .route(concat!($path, "/{id}"), web::get().to($get))
            .route(concat!($path, "/{id}"), web::put().to($update))
            .route(concat!($path, "/{id}"), web::delete().to($delete));
    };
}
```

## 附录 B:修订记录

| 版本 | 时间 | 变更 |
|---|---|---|
| v1 | 2026-08-12 上午 | 首次评估:455 条统计、6 类重复(P1-P6)、4 阶段 |
| v2 | 2026-08-12 下午 | 新增前端调用实证(/api/v1 零调用、/api 主力);运行时注册 474 条模型;修正 P3 为嵌套死路由;新增 P4 嵌套前缀、P5 services/status 安全冲突;修订 P6 反对参数化合并;保留 CRUD 宏化与 BFF 收敛建议 |
