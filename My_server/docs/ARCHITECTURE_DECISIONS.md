# Architecture Decision Records (ADRs)

This document contains the Architecture Decision Records (ADRs) for the CarpTMS system. Each ADR captures an important architectural decision made during the development of the system.

## ADR-001: Technology Stack Selection

**Date**: 2024-01-15  
**Status**: Accepted  
**Context**: Need to select the core technology stack for the CarpTMS backend system.  

**Decision**: Use Rust as the primary programming language with the following ecosystem:
- **Web Framework**: Actix-web 4.x for high-performance HTTP server
- **Database**: PostgreSQL with SQLx for type-safe database operations
- **Cache**: Redis with connection pooling for high-performance caching
- **Async Runtime**: Tokio for asynchronous I/O operations
- **Serialization**: Serde for data serialization/deserialization

**Rationale**:
- Rust provides memory safety without garbage collection, resulting in predictable performance
- Actix-web is one of the fastest web frameworks available
- SQLx provides compile-time checked SQL queries
- PostgreSQL offers advanced features like JSON support, full-text search, and PostGIS
- Redis provides sub-millisecond latency for caching operations

**Consequences**:
- Steeper learning curve for developers new to Rust
- Longer compilation times but better runtime performance
- Strong type safety reduces runtime errors
- Excellent performance characteristics for high-load scenarios

**Compliance**: ? Implemented

---

## ADR-002: Architecture Pattern Selection

**Date**: 2024-01-20  
**Status**: Accepted  
**Context**: Need to select an architectural pattern that supports maintainability, testability, and scalability.  

**Decision**: Implement Clean Architecture with Domain-Driven Design (DDD) principles:
- **Clean Architecture**: Separation of concerns with dependency inversion
- **Domain-Driven Design**: Bounded contexts, entities, value objects, aggregate roots
- **Hexagonal Architecture**: Ports and adapters pattern for external dependencies
- **CQRS**: Command Query Responsibility Segregation for read/write separation

**Rationale**:
- Clean Architecture promotes independence of frameworks and testability
- DDD helps model complex business domains effectively
- Hexagonal Architecture makes it easy to swap external dependencies
- CQRS optimizes read and write operations separately

**Consequences**:
- More complex project structure initially
- Better separation of business logic from infrastructure
- Easier to test individual components in isolation
- More maintainable codebase as the system grows

**Compliance**: ? Implemented

---

## ADR-003: Database Design Strategy

**Date**: 2024-01-25  
**Status**: Accepted  
**Context**: Need to design a database schema that can handle large volumes of vehicle tracking data efficiently.  

**Decision**: Implement a hybrid approach with:
- **PostgreSQL** as the primary database for relational data
- **Table Partitioning** for time-series data (vehicle tracks)
- **PostGIS** extension for geospatial queries
- **JSONB columns** for flexible, semi-structured data
- **Database Sharding** for horizontal scaling when needed

**Rationale**:
- PostgreSQL provides ACID compliance and complex query capabilities
- Table partitioning improves query performance for time-series data
- PostGIS enables efficient geospatial queries and indexing
- JSONB provides flexibility for evolving data schemas
- Sharding allows horizontal scaling of large datasets

**Consequences**:
- More complex database administration
- Requires careful partition management
- Need for partition pruning in queries
- Potential for cross-shard query complexity

**Compliance**: ? Implemented

---

## ADR-004: Caching Strategy

**Date**: 2024-02-01  
**Status**: Accepted  
**Context**: Need to implement a caching strategy that balances performance, consistency, and scalability.  

**Decision**: Implement a multi-level caching strategy:
- **L1 Cache**: In-memory LRU cache for hot data (per-instance)
- **L2 Cache**: Redis distributed cache for shared data
- **L3 Cache**: Database query result caching
- **Cache Warming**: Pre-load frequently accessed data on startup
- **Cache Invalidation**: Event-driven invalidation using domain events

**Rationale**:
- Multi-level caching provides optimal performance at different scales
- In-memory cache eliminates network latency for hottest data
- Redis provides distributed caching across multiple instances
- Cache warming prevents cache stampede on startup
- Event-driven invalidation ensures cache consistency

**Consequences**:
- Increased system complexity
- Need for cache coherence strategies
- Additional infrastructure requirements (Redis)
- More complex debugging and monitoring

**Compliance**: ? Implemented

---

## ADR-005: Security Architecture

**Date**: 2024-02-05  
**Status**: Accepted  
**Context**: Need to implement a comprehensive security architecture that protects sensitive data and prevents common attacks.  

**Decision**: Implement defense-in-depth security with:
- **JWT-based Authentication** with refresh tokens
- **Role-Based Access Control (RBAC)** with permissions
- **HTTPS/TLS** for all communications
- **Input Validation** and sanitization
- **SQL Injection Prevention** using parameterized queries
- **Rate Limiting** to prevent abuse
- **CSRF Protection** for state-changing operations
- **Encryption at Rest** for sensitive data
- **Key Rotation** for cryptographic keys

**Rationale**:
- JWT provides stateless authentication suitable for distributed systems
- RBAC offers flexible permission management
- HTTPS protects data in transit
- Input validation prevents injection attacks
- Rate limiting protects against DoS attacks
- CSRF protection prevents cross-site request forgery
- Encryption protects sensitive data
- Key rotation limits the impact of key compromise

**Consequences**:
- Additional complexity in authentication flow
- Performance overhead for encryption/decryption
- Need for secure key management
- More complex deployment and configuration

**Compliance**: ? Implemented

---

## ADR-006: Protocol Support Strategy

**Date**: 2024-02-10  
**Status**: Accepted  
**Context**: Need to support multiple vehicle communication protocols for different manufacturers and regions.  

**Decision**: Implement a pluggable protocol architecture:
- **Protocol Parser Interface** for extensible protocol support
- **JT808** support for Chinese vehicles (mandatory)
- **JT1078** support for video streaming
- **GB/T 32960** support for electric vehicles
- **BSJ** support for Beijing standard
- **Custom Protocol Support** for manufacturer-specific protocols
- **Protocol Detection** automatic protocol identification
- **Protocol Conversion** between different formats

**Rationale**:
- Pluggable architecture allows easy addition of new protocols
- JT808 is the most widely used standard in China
- Video support is essential for fleet management
- Electric vehicle monitoring requires specific protocols
- Protocol detection simplifies device integration
- Conversion enables interoperability between systems

**Consequences**:
- Complex protocol parsing logic
- Need for extensive protocol testing
- Potential for protocol-specific bugs
- Maintenance overhead for multiple protocols

**Compliance**: ? Implemented

---

## ADR-007: Real-time Communication Strategy

**Date**: 2024-02-15  
**Status**: Accepted  
**Context**: Need to provide real-time updates for vehicle tracking and monitoring.  

**Decision**: Implement a hybrid real-time communication strategy:
- **WebSocket** for bidirectional communication
- **Server-Sent Events (SSE)** for one-way updates
- **Message Queues** for reliable message delivery
- **Connection Pooling** for efficient resource usage
- **Automatic Reconnection** for resilience
- **Message Batching** for performance optimization
- **Rate Limiting** for connection management

**Rationale**:
- WebSocket provides low-latency bidirectional communication
- SSE is simpler for one-way updates and works with HTTP proxies
- Message queues ensure reliable delivery during disconnections
- Connection pooling reduces resource overhead
- Automatic reconnection improves user experience
- Message batching reduces network overhead
- Rate limiting prevents resource exhaustion

**Consequences**:
- More complex connection management
- Need for WebSocket-specific infrastructure
- Potential for connection leaks
- Complex state synchronization

**Compliance**: ? Implemented

---

## ADR-008: Monitoring and Observability Strategy

**Date**: 2024-02-20  
**Status**: Accepted  
**Context**: Need comprehensive monitoring and observability for production operations.  

**Decision**: Implement full-stack observability:
- **Prometheus** for metrics collection
- **Grafana** for visualization and dashboards
- **OpenTelemetry** for distributed tracing
- **Jaeger** for trace analysis
- **Structured Logging** with correlation IDs
- **Health Checks** for service monitoring
- **Alerting** for proactive issue detection
- **Performance Profiling** for optimization

**Rationale**:
- Prometheus provides powerful time-series metrics
- Grafana offers rich visualization capabilities
- OpenTelemetry provides vendor-neutral observability
- Jaeger enables distributed tracing analysis
- Structured logging enables better log analysis
- Health checks enable automated monitoring
- Alerting prevents issues from becoming incidents
- Profiling helps identify performance bottlenecks

**Consequences**:
- Additional infrastructure components
- Increased resource usage
- Complex configuration management
- Need for specialized operational knowledge

**Compliance**: ? Implemented

---

## ADR-009: Scalability Strategy

**Date**: 2024-02-25  
**Status**: Accepted  
**Context**: Need to design the system to handle growth in users, vehicles, and data volume.  

**Decision**: Implement horizontal scalability patterns:
- **Microservices Architecture** for independent scaling
- **Load Balancing** for distributing traffic
- **Database Sharding** for data partitioning
- **Read Replicas** for scaling read operations
- **CDN** for static content delivery
- **Auto-scaling** based on metrics
- **Circuit Breakers** for resilience
- **Bulk Operations** for efficiency

**Rationale**:
- Microservices allow independent scaling of components
- Load balancing distributes load across multiple instances
- Sharding enables horizontal database scaling
- Read replicas offload read traffic from primary database
- CDN reduces latency for static content
- Auto-scaling responds to demand changes automatically
- Circuit breakers prevent cascade failures
- Bulk operations reduce per-operation overhead

**Consequences**:
- Increased system complexity
- Need for service orchestration
- Complex deployment procedures
- Potential for distributed system issues

**Compliance**: ? Partially Implemented

---

## ADR-010: Data Retention and Archival Strategy

**Date**: 2024-03-01  
**Status**: Accepted  
**Context**: Need to manage the lifecycle of vehicle tracking data efficiently.  

**Decision**: Implement tiered data management:
- **Hot Data** (0-7 days): Keep in primary database with indexes
- **Warm Data** (7-90 days): Keep in primary database without indexes
- **Cold Data** (90+ days): Archive to object storage (S3/MinIO)
- **Data Compression** for archived data
- **Automated Archival** based on age and access patterns
- **Query Optimization** for historical data
- **Data Deletion** for compliance with privacy regulations

**Rationale**:
- Hot data requires fast access for operational needs
- Warm data is occasionally accessed for reporting
- Cold data is rarely accessed but must be retained for compliance
- Compression reduces storage costs for archived data
- Automated archival reduces operational overhead
- Optimized queries maintain performance for historical data
- Data deletion ensures compliance with regulations like GDPR

**Consequences**:
- Complex data lifecycle management
- Need for archival infrastructure
- Potential for data access delays
- Complex query optimization requirements

**Compliance**: ? Partially Implemented

---

## ADR-011: Error Handling and Resilience Strategy

**Date**: 2024-03-05  
**Status**: Accepted  
**Context**: Need to build resilience into the system to handle failures gracefully.  

**Decision**: Implement comprehensive error handling and resilience patterns:
- **Structured Error Handling** with custom error types
- **Retry Logic** with exponential backoff
- **Circuit Breakers** for failing services
- **Graceful Degradation** for non-critical features
- **Timeout Management** for external calls
- **Bulkhead Pattern** for resource isolation
- **Fail-Fast** for critical errors
- **Compensating Transactions** for distributed operations

**Rationale**:
- Structured errors provide better error information
- Retry logic handles transient failures
- Circuit breakers prevent cascade failures
- Graceful degradation maintains partial functionality
- Timeouts prevent indefinite blocking
- Bulkhead pattern isolates failures
- Fail-fast prevents corruption of data
- Compensating transactions maintain consistency

**Consequences**:
- Increased code complexity
- Need for comprehensive error testing
- Complex failure scenario management
- Additional monitoring requirements

**Compliance**: ? Implemented

---

## ADR-012: API Design Strategy

**Date**: 2024-03-10  
**Status**: Accepted  
**Context**: Need to design APIs that are consistent, maintainable, and user-friendly.  

**Decision**: Implement RESTful API design with:
- **OpenAPI 3.0** specification for API documentation
- **RESTful Principles** for resource-oriented design
- **JSON:API** specification for consistent response formats
- **Versioning** through URL paths (/api/v1/)
- **Pagination** for large datasets
- **Filtering and Sorting** for flexible queries
- **Rate Limiting** for API protection
- **HATEOAS** for discoverability

**Rationale**:
- OpenAPI provides comprehensive API documentation
- RESTful principles ensure consistency
- JSON:API standardizes response formats
- Versioning enables API evolution
- Pagination handles large datasets efficiently
- Filtering and sorting provide query flexibility
- Rate limiting protects against abuse
- HATEOAS improves API discoverability

**Consequences**:
- More complex API implementation
- Need for API documentation maintenance
- Version management overhead
- Complex query parameter handling

**Compliance**: ? Implemented

---

## ADR-013: message_queue 模块归档与迁移

**Date**: 2026-07-14  
**Status**: Accepted  
**Context**: `src/message_queue/` 模块定义了 `MessageQueue`/`EventPublisher`/`EventConsumer` 三个抽象 trait，但无任何实现和外部调用者。同时 `infrastructure/messaging/` 已有独立的 `MessageQueue` trait（泛型签名 `send<M: Message>`）和 `InMemoryMessageQueue` 完整实现，两个同名 trait API 不兼容。

**Decision**: 移除 `src/message_queue/` 模块，全部 trait 定义已有替代：

| 原模块 | 迁移目标 | 说明 |
|--------|----------|------|
| `message_queue::MessageQueue` | `infrastructure::messaging::MessageQueue` | 泛型 `send<M: Message>`，带 ack/nack/死信队列 |
| `message_queue::EventPublisher` | `events::EventBus` | 内置 pub/sub 机制 |
| `message_queue::EventConsumer` | `events::EventBus` | 同上 |
| `message_queue::MessageQueueConfig` | `infrastructure::messaging::MessageQueueConfig` | 更完整的队列配置 |
| `message_queue::QueueMessage` | 运行时类型 `serde_json::Value` | 无固定结构需求 |
| `message_queue::MessageQueueError` | `errors::AppError` | 统一错误处理 |

**Rationale**:
- 消除两个同名但签名冲突的 `MessageQueue` trait
- `infrastructure` 版本更成熟（已实现、有回退、有死信队列）
- 原模块零调用者、零实现者

**Consequences**:
- 新消息队列开发统一使用 `infrastructure::messaging` 接口

**Compliance**: ? Implemented

---

## ADR-014: CQRS Event-Driven Migration (Phase 3)

**Date**: 2025-07-20  
**Status**: Accepted  
**Context**: JT808/JT1078 协议处理器存在双写问题（直接 SQL + 事件驱动并存），事件发布覆盖率仅 33%（6/15），`LocationStore::get_latest()` 为空实现，`domain/iot/services/` 下 6 个文件为零调用死代码。  

**Decision**: 全面收归事件驱动架构：
1. **消除双写** — 协议处理器中 4 处直接 SQL 替换为 `EventBus.publish()`，位置持久化统一走 `EventBus → WriteSide`
2. **移除空实现** — `LocationStore::get_latest()` 从 trait 和 impl 中删除（读操作归 ReadSide）
3. **补全 15 项事件** — TerminalHeartbeat / LocationReceived / BatchLocationReceived / CommandAcknowledged / AlarmTriggered / RouteDeviated / UnmatchedDevice / ProtocolVersionMismatch / CommandSent / VideoStreamStarted / VideoStreamStopped 等
4. **退役遗留路径** — 删除 `emit_jt808_location` / `persist_jt808_location` / `Jt808LocationEvent` / `JT808_LOCATION_TX` (~360 行)
5. **清理死代码** — 删除 `domain/iot/services/` 下 6 个零调用文件 + `shutdown.rs` 死代码

**Rationale**:
- 事件驱动解耦协议解析与持久化，支持多消费者（WriteSide / WebSocket / 告警）
- 消除双写保证数据一致性
- 退役遗留路径减少维护负担

**Consequences**:
- 所有位置写入统一经过 EventBus → WriteSide，单一路径便于审计
- 事件发布覆盖率从 33% 提升至 100%
- 新增事件消费者无需修改协议处理器

**Compliance**: ✅ Implemented

---

## ADR-015: Production Readiness — DI / API Versioning / SLI-SLO (Phase 4)

**Date**: 2025-07-22  
**Status**: Accepted  
**Context**: 系统缺少统一依赖注入容器（全局 OnceLock 双轨制）、无 API 版本管理、无可观测性 SLI/SLO 框架。  

**Decision**: 实施三项生产就绪改进：
1. **ServiceContainer DI 容器** — 统一组件注册与获取，替代分散的 `OnceLock`/`OnceCell` 全局状态
2. **API 版本管理** — URL 路径版本化 (`/api/v1/`, `/api/v2/`)，Actix-web scope 隔离
3. **SLI/SLO/ErrorBudget 框架** — Prometheus 指标驱动的可用性度量：
   - SLI: 请求延迟 P99、错误率、可用性
   - SLO: 目标 99.9% 可用性
   - ErrorBudget: 动态预算消耗告警

**Rationale**:
- DI 容器提升可测试性（mock 注入）并消除全局状态竞争
- API 版本化支持向后兼容演进
- SLI/SLO 提供量化可用性目标

**Consequences**:
- 新组件通过 `ServiceContainer` 注册，不再使用全局 OnceLock
- API 客户端通过版本号隔离，支持平滑迁移
- ErrorBudget 与告警通道集成，预算耗尽时触发通知

**Compliance**: ✅ Implemented

---

## ADR-016: Code Quality Hardening — Error Hierarchy / Protocol Compliance / SIP Auth (Phase 5)

**Date**: 2025-07-23  
**Status**: Accepted  
**Context**: 架构评审发现以下质量差距：`ParseError` 未实现 `source()` 链、`Jt808Repository` 直接暴露 `sqlx::Error`、JT808 电话簿使用 UTF-8 违反国标 GBK 要求、`ProtocolFactory::clone()` 遗漏 JT808 注册、GB28181 SIP 无 DIGEST 认证。  

**Decision**: 实施六项代码工艺改进：
1. **统一 IoT 错误层次** — 定义 `IotProtocolError` 顶层错误，封装 `ParseError` / `SessionError` / `CommandError` / `Jt808StorageError`；`ParseError` 迁移至 `thiserror`
2. **Storage 错误封装** — `Jt808StorageError` 封装 `sqlx::Error`，按 `ConnectionFailed` / `QueryFailed` / `DecodeFailed` / `ValidationFailed` 分类
3. **GBK 编码合规** — JT808 电话簿姓名使用 `encoding_rs::GBK` 编码，符合国标要求
4. **ProtocolFactory 修复** — `clone()` 补充 JT808 注册，与 `new()` 保持一致
5. **SIP DIGEST 认证** — GB28181 标准挑战-响应流程：`HA1=MD5(user:realm:pass)`, `HA2=MD5(method:uri)`, `expected=MD5(HA1:nonce:HA2)`
6. **消除生产 unwrap()** — 3 处 `RwLock` unwrap 替换为 `expect()`

**Rationale**:
- 统一错误层次防止基础设施细节泄漏到领域层
- GBK 编码是 JT808 国标强制要求
- SIP DIGEST 认证是 GB28181 标准安全机制
- 消除 unwrap 防止生产 panic

**Consequences**:
- IoT 协议错误不再泄漏 `sqlx::Error`
- JT808 电话簿/短信符合国标编码要求
- SIP 注册流程符合 GB28181 安全规范
- 生产代码零 `unwrap()`

**Compliance**: ✅ Implemented

---

## Summary

These Architecture Decision Records provide a comprehensive overview of the key architectural decisions made for the CarpTMS system. Each decision balances trade-offs between different concerns such as performance, maintainability, scalability, and security.

The architecture emphasizes:
- **Performance**: Through Rust, caching, and optimization strategies
- **Maintainability**: Through Clean Architecture and DDD principles
- **Scalability**: Through microservices and horizontal scaling patterns
- **Security**: Through defense-in-depth security measures
- **Reliability**: Through comprehensive error handling and resilience patterns

These decisions provide a solid foundation for building a robust, scalable, and maintainable transportation management system.

