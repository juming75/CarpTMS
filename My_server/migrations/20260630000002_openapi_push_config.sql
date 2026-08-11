ALTER TABLE openapi_platforms
ADD COLUMN IF NOT EXISTS push_mode VARCHAR(50) DEFAULT 'scheduled',
ADD COLUMN IF NOT EXISTS vehicle_ids TEXT DEFAULT '[]',
ADD COLUMN IF NOT EXISTS push_time VARCHAR(20) DEFAULT '23:00',
ADD COLUMN IF NOT EXISTS push_interval_minutes INTEGER DEFAULT 60,
ADD COLUMN IF NOT EXISTS test_days INTEGER DEFAULT 1,
ADD COLUMN IF NOT EXISTS test_end_date DATE,
ADD COLUMN IF NOT EXISTS last_push_time TIMESTAMP,
ADD COLUMN IF NOT EXISTS push_status VARCHAR(50) DEFAULT 'idle';

CREATE INDEX IF NOT EXISTS idx_openapi_platforms_push_mode ON openapi_platforms(push_mode);
CREATE INDEX IF NOT EXISTS idx_openapi_platforms_status_push_status ON openapi_platforms(status, push_status);

COMMENT ON COLUMN openapi_platforms.push_mode IS '推送模式：scheduled-定时推送，test-测试模式，realtime-实时推送';
COMMENT ON COLUMN openapi_platforms.vehicle_ids IS '推送车辆ID列表，JSON数组格式，空数组表示所有车辆';
COMMENT ON COLUMN openapi_platforms.push_time IS '定时推送时间（HH:MM格式）';
COMMENT ON COLUMN openapi_platforms.push_interval_minutes IS '测试模式推送间隔（分钟）';
COMMENT ON COLUMN openapi_platforms.test_days IS '测试模式持续天数';
COMMENT ON COLUMN openapi_platforms.test_end_date IS '测试模式结束日期';
COMMENT ON COLUMN openapi_platforms.last_push_time IS '上次推送时间';
COMMENT ON COLUMN openapi_platforms.push_status IS '推送状态：idle-空闲，running-运行中，failed-失败，completed-已完成';