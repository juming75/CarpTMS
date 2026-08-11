-- 创建 OpenAPI 平台管理表（完整 Schema）
-- 包含后续 ALTER 迁移的扩展字段，确保建表时字段完整

CREATE TABLE IF NOT EXISTS openapi_platforms (
    id SERIAL PRIMARY KEY,
    name VARCHAR(100) NOT NULL,
    url VARCHAR(255) NOT NULL,
    api_key VARCHAR(255) NOT NULL,
    app_secret VARCHAR(255) NOT NULL DEFAULT '',
    auth_type VARCHAR(50) NOT NULL DEFAULT 'bearer',
    push_endpoint VARCHAR(500) NOT NULL DEFAULT '',
    event_types TEXT NOT NULL DEFAULT '[]',
    status VARCHAR(50) NOT NULL DEFAULT 'active',
    push_mode VARCHAR(50) NOT NULL DEFAULT 'scheduled',
    vehicle_ids TEXT NOT NULL DEFAULT '[]',
    push_time VARCHAR(20) NOT NULL DEFAULT '23:00',
    push_interval_minutes INTEGER NOT NULL DEFAULT 60,
    test_days INTEGER NOT NULL DEFAULT 1,
    test_end_date DATE,
    last_push_time TIMESTAMP,
    push_status VARCHAR(50) NOT NULL DEFAULT 'idle',
    created_at TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TIMESTAMP
);

-- 索引（与 ALTER 迁移中的索引对齐）
CREATE INDEX IF NOT EXISTS idx_openapi_platforms_auth_type ON openapi_platforms(auth_type);
CREATE INDEX IF NOT EXISTS idx_openapi_platforms_push_mode ON openapi_platforms(push_mode);
CREATE INDEX IF NOT EXISTS idx_openapi_platforms_status_push_status ON openapi_platforms(status, push_status);

-- 注释
COMMENT ON TABLE openapi_platforms IS 'OpenAPI 开放平台管理表';
COMMENT ON COLUMN openapi_platforms.name IS '平台名称';
COMMENT ON COLUMN openapi_platforms.url IS '外部平台 URL 地址';
COMMENT ON COLUMN openapi_platforms.api_key IS 'API Key / App Key';
COMMENT ON COLUMN openapi_platforms.app_secret IS '应用密钥，用于 MD5 签名认证';
COMMENT ON COLUMN openapi_platforms.auth_type IS '认证类型：bearer-Bearer认证，md5_signature-MD5签名认证';
COMMENT ON COLUMN openapi_platforms.push_endpoint IS '自定义推送端点 URL';
COMMENT ON COLUMN openapi_platforms.event_types IS '订阅的事件类型列表，JSON 数组格式';
COMMENT ON COLUMN openapi_platforms.status IS '状态：active-激活，inactive-禁用';
COMMENT ON COLUMN openapi_platforms.push_mode IS '推送模式：scheduled-定时推送，test-测试模式，realtime-实时推送';
COMMENT ON COLUMN openapi_platforms.vehicle_ids IS '推送车辆 ID 列表，JSON 数组格式';
COMMENT ON COLUMN openapi_platforms.push_time IS '定时推送时间（HH:MM 格式）';
COMMENT ON COLUMN openapi_platforms.push_interval_minutes IS '测试模式推送间隔（分钟）';
COMMENT ON COLUMN openapi_platforms.test_days IS '测试模式持续天数';
COMMENT ON COLUMN openapi_platforms.test_end_date IS '测试模式结束日期';
COMMENT ON COLUMN openapi_platforms.last_push_time IS '上次推送时间';
COMMENT ON COLUMN openapi_platforms.push_status IS '推送状态：idle-空闲，running-运行中，failed-失败，completed-已完成';
