-- 报警日志表（从 AlarmHandler::ensure_table() 运行时 DDL 迁移至此）
-- 幂等设计：IF NOT EXISTS 确保可重复执行

CREATE TABLE IF NOT EXISTS alarm_logs (
    id BIGSERIAL PRIMARY KEY,
    phone TEXT NOT NULL,
    event_type TEXT NOT NULL,
    alarm_flag BIGINT,
    vehicle_id INT,
    latitude DOUBLE PRECISION,
    longitude DOUBLE PRECISION,
    distance_meters DOUBLE PRECISION,
    threshold_meters DOUBLE PRECISION,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- 按手机号 + 事件类型查询索引
CREATE INDEX IF NOT EXISTS idx_alarm_logs_phone_event_type ON alarm_logs(phone, event_type);

-- 按时间倒序查询索引
CREATE INDEX IF NOT EXISTS idx_alarm_logs_created_at ON alarm_logs(created_at DESC);
