================================================================================
CarpTMS 模块依赖分析报告
2026-07-03 | v2.1 (v1.5 重构: WS入口统一 + MQTT池合并 + 注册表 + CancellationToken)
================================================================================

## 概览

| 指标 | 数值 |
|------|------|
| 总模块数 | **495** 个 .rs 文件 (排除 bin/) |
| 总跨模块依赖 | **~460** 条 (use crate:: 356+ / use super:: 104+) |
| 循环依赖 | **0** 个危险循环 |
| 高耦合模块 (>20 deps) | **1** 个 |
| 核心模块 (>10 被引用) | **12** 个 |

---

## 1. 模块分布

### 按顶级目录统计

| 模块目录 | 文件数 | 占比 |
|----------|--------|------|
| `domain/` | 92 | 18.6% |
| `infrastructure/` | 56 | 11.3% |
| `routes/` | 56 | 11.3% |
| `truck_scale/` | 51 | 10.3% |
| `video/` | 45 | 9.1% |
| `application/` | 38 | 7.7% |
| `protocols/` | 28 | 5.7% |
| `init/` | 17 | 3.4% |
| `gateway/` | 16 | 3.2% |
| `bff/` | 13 | 2.6% |
| 根级 .rs 文件 | ~25 | 5.1% |
| 其他子目录 | ~58 | 11.7% |

### `src/init/` 专项分析（v1.4 拆分后）

```
src/init/
├── mod.rs                  (4.85 KB)  — 模块入口，init_all() + start_all_services()
├── database.rs             (22.66 KB) — 数据库配置加载，AppConfig 结构体
├── finalize.rs             (~7 KB)    — 编排器 v1.4（拆分后仅~170行）
├── monitoring.rs           (362 B)    — 监控初始化桩
├── redis.rs                (1.46 KB)  — Redis 客户端/连接池初始化
├── servers.rs              (3.65 KB)  — 辅助服务器启动
├── services.rs             (12.39 KB) — 后台服务启动
├── service_container.rs    (21.17 KB) — 统一服务容器（按限界上下文分组）
├── registry.rs             (~1 KB)    — v1.5: 统一注册表 + CancellationToken
├── protocol_handlers/                — Phase 1 拆分
│   ├── mod.rs              (491 B)
│   ├── gb28181.rs          (~90 lines)
│   ├── jt1078.rs           (~300 lines)
│   ├── jt808.rs            (~650 lines)
│   ├── lorawan.rs          (~180 lines)
│   └── mqtt.rs             (~450 lines)  — v1.5: 移除独立DB池
└── server_starters/                  — Phase 2 拆分
    ├── mod.rs              (230 B)
    ├── auxiliary.rs        (~60 lines)
    └── monitoring.rs       (~40 lines)
```

**拆分效果**：
- `finalize.rs` 从 **2880 行/38 依赖** 降为 **~170 行/12 引用**
- 协议处理器按协议域独立为 5 个子模块
- 服务器启动器按职责独立为 2 个子模块
- 各模块耦合度降低，可独立测试和维护

---

## 2. 高耦合模块

### 最突出的高耦合模块

| 模块 | 依赖数 | 类型 |
|------|--------|------|
| `init/service_container.rs` | **~41** | 服务容器/上帝对象 |

**`service_container.rs`** 引用了几乎所有限界上下文的服务：
domain、application、infrastructure、bff、video、gateway、config、
platform、dispatch、ml、blockchain、ai 等 ~41 个唯一引用目标。

**建议**：这是 DDD 架构中服务编排的集中点，当前耦合是结构性的而非设计缺陷。
如需优化，可考虑将服务按限界上下文拆分为独立的容器子模块。

---

## 3. 核心模块（被引用 >10 次）

| 排名 | 模块 | 被引用数 | 角色 |
|------|------|----------|------|
| 1 | `crate::errors` | **127+** | 统一错误处理 |
| 2 | `crate::domain` | **123+** | DDD 领域层（实体/仓库/用例接口） |
| 3 | `crate::infrastructure` | 29 | 基础设施实现 |
| 4 | `crate::truck_scale` | 27 | 地磅称重 |
| 5 | `crate::application` | 25 | 应用服务层 |
| 6 | `crate::video` | 24 | 视频流管理 |
| 7 | `crate::config` | 23 | 统一配置管理 |
| 8 | `crate::protocols` | 23 | JT808/JT1078/GB28181 协议栈 |
| 9 | `crate::schemas` | 23 | 请求验证/响应模式 |
| 10 | `crate::utils` | 13 | 通用工具函数 |
| 11 | `crate::bff` | 12 | Backend For Frontend 层 |
| 12 | `crate::init` | 10 | 初始化编排 |

**稳定性契约**：
- `crate::errors` 和 `crate::domain` 作为两个最高被引用的模块（127+ / 123+），其公开 API 应谨慎修改，任何 breaking change 将影响大面积代码
- 反过来，`crate::utils`、`crate::bff`、`crate::init` 属于低风险模块，可频繁迭代

---

## 4. 循环依赖分析

**未发现严重循环依赖。** 项目遵循良好的 DDD 分层架构：

### 验证通过的依赖方向

| 检查项 | 结果 |
|--------|------|
| domain → infrastructure | ❌ 无（领域层独立） |
| domain → application | ❌ 无（领域层不依赖应用层） |
| infrastructure → domain | ✅ 正确（基础设施实现领域接口） |
| application → domain | ✅ 正确（应用层调用领域层） |

### 低风险交叉引用

| 链路 | 描述 |
|------|------|
| init ↔ gateway | init 编排 gateway 启动，gateway 引用 init::service_container |
| init → routes | protocol_handlers/jt808.rs 调用 crate::routes::port_status::* |

这些都是**编排层与运行时层的正常交互**，不构成编译期循环依赖。

---

## 5. 不稳定且重要的模块

以下模块频繁变更且被大量依赖，修改需谨慎：

| 模块 | 被引用数 | 风险级别 | 说明 |
|------|----------|----------|------|
| `errors` | 127+ | 🔴 高 | 修改错误类型影响全局 |
| `domain` | 123+ | 🔴 高 | 聚合根/仓库接口变更影响所有实现 |
| `config` | 23 | 🟡 中 | 配置结构变更影响启动流程 |
| `init/service_container` | ~41 自引用 | 🟡 中 | 服务容器变更影响所有启动链路 |

---

## 6. 优化建议

### 已完成的优化（v1.4）

- [x] ✅ **拆分 `finalize.rs`**：从 2880 行/38 依赖拆分为 8 个模块
  - 协议处理器 → `protocol_handlers/`（5 个文件）
  - 服务器启动器 → `server_starters/`（2 个文件）
  - `finalize.rs` 自身从 2880 行 → ~170 行
  - 编译验证：`cargo check` 0 errors, `cargo clippy` 0 warnings

### 待考虑的长期优化

1. **拆分 `service_container.rs`（~41 依赖/21KB）**
   - 建议：按限界上下文拆分为 `containers/` 子目录，每个上下文一个容器模块
   - 优先级：P3（非紧急，当前是结构性耦合）

2. **提取共享类型到独立 crate**
   - `crate::errors`（127+ 引用）和 `crate::domain`（123+ 引用）是天然的内部 crate 候选
   - 好处：编译缓存优化，减少全局重新编译
   - 优先级：P3

3. **核心模块 API 保护**
   - `errors` 和 `domain` 的公开 API 应添加测试覆盖
   - Breaking change 前需评估影响范围
   - 优先级：P2

================================================================================
```

## 变更记录

| 日期 | 版本 | 变更 |
|------|------|------|
| 2026-07-03 | v2.1 | v1.5 重构: broadcast_to_ws→gateway; MQTT独立池→主连接池; 统一注册表+CancellationToken |
| 2026-07-03 | v2.0 | 基于真实数据重写；补充 init 模块拆分后分析 |
| 2026-06-xx | v1.0 | 初始占位版本（? 和数据缺失） |
