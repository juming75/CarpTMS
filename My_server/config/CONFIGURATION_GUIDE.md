# CarpTMS 统一配置中心

## 配置目录结构
```
config/
├── environments/           # 多环境配置
│   ├── development.yaml    # 开发环境
│   ├── staging.yaml        # 测试环境
│   └── production.yaml     # 生产环境
├── common/                 # 公共配置
│   ├── database.yaml       # 数据库配置
│   ├── redis.yaml          # Redis 配置
│   ├── security.yaml       # 安全配置
│   └── logging.yaml        # 日志配置
├── features/               # 功能模块配置
│   ├── ai.yaml             # AI 模块配置
│   ├── video.yaml          # 视频模块配置
│   ├── websocket.yaml      # WebSocket 配置
│   └── monitoring.yaml     # 监控配置
├── architecture/           # 架构配置
│   ├── monolith_ddd.yaml   # 单体 DDD 架构
│   └── micro_ddd.yaml      # 微服务 DDD 架构
└── config.yaml             # 主配置入口
```

## 配置加载顺序
1. `config.yaml` - 主配置入口
2. `environments/{ENV}.yaml` - 环境特定配置
3. `common/*.yaml` - 公共配置
4. `features/*.yaml` - 功能模块配置
5. `architecture/*.yaml` - 架构配置
6. 环境变量覆盖

## 环境变量映射

| 环境变量 | 配置路径 | 说明 |
|----------|----------|------|
| `APP_ENV` | `environment` | 运行环境 (development/staging/production) |
| `DATABASE_URL` | `database.url` | 数据库连接地址 |
| `REDIS_URL` | `redis.url` | Redis 连接地址 |
| `JWT_SECRET` | `security.jwt.secret` | JWT 密钥 |
| `SERVER_PORT` | `server.port` | 服务端口 |

## 热重载支持

配置中心支持运行时热重载：

```yaml
# config.yaml
hot_reload:
  enabled: true
  watch_interval: 5000  # 5秒检查一次
  reload_on_change:
    - common/
    - features/
```

## 示例配置

### database.yaml
```yaml
database:
  type: postgresql
  host: localhost
  port: 5432
  database: carptms_db
  username: carptms
  password: ${DB_PASSWORD}
  pool_size: 10
  connection_timeout: 30
  ssl_mode: require
```

### security.yaml
```yaml
security:
  jwt:
    secret: ${JWT_SECRET}
    expires_in: 86400  # 24小时
    refresh_expires_in: 604800  # 7天
  password:
    min_length: 8
    require_uppercase: true
    require_lowercase: true
    require_numbers: true
    require_symbols: true
  rate_limit:
    requests_per_minute: 100
    burst_limit: 500
```

### logging.yaml
```yaml
logging:
  level: info
  format: json
  output:
    - console
    - file
  file_path: logs/carptms.log
  max_file_size: 100MB
  max_backups: 10
```

## 配置 API

### 获取配置
```bash
GET /api/config
```

### 热重载配置
```bash
POST /api/config/reload
```

### 获取配置差异
```bash
GET /api/config/diff
```

## 安全性

1. **敏感数据加密**：配置文件中的敏感数据（如密码）应使用环境变量或加密存储
2. **配置权限**：配置目录应限制访问权限
3. **配置审计**：记录配置变更历史
4. **配置验证**：启动时验证配置的完整性和正确性

## 使用方法

### 开发环境
```bash
APP_ENV=development cargo run
```

### 生产环境
```bash
APP_ENV=production ./carptms_server
```

### 覆盖单个配置项
```bash
DATABASE_URL=postgres://user:pass@db.example.com:5432/mydb cargo run
```

---

> **注意**: 所有配置项都可以通过环境变量覆盖，格式为下划线分隔的全大写路径，例如：
> - `database.host` → `DATABASE_HOST`
> - `security.jwt.secret` → `SECURITY_JWT_SECRET`
> - `features.ai.enabled` → `FEATURES_AI_ENABLED`