-- 20260817000002_create_missing_iot_tables.sql
-- 补齐 WriteSide Phase 9/10 依赖的缺失表，以及参考轨迹表。
-- 幂等：所有 CREATE 均 IF NOT EXISTS。
BEGIN;

-- ============== alarm_logs (WriteSide Phase 10 + 报警业务共用) ==============
CREATE TABLE IF NOT EXISTS alarm_logs (
    id BIGSERIAL PRIMARY KEY,
    phone VARCHAR(50) NOT NULL,
    event_type VARCHAR(50) NOT NULL DEFAULT 'alarm_triggered',
    alarm_flag BIGINT NOT NULL DEFAULT 0,
    latitude DOUBLE PRECISION,
    longitude DOUBLE PRECISION,
    extra JSONB DEFAULT '{}'::jsonb,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX IF NOT EXISTS idx_alarm_logs_phone     ON alarm_logs(phone);
CREATE INDEX IF NOT EXISTS idx_alarm_logs_created   ON alarm_logs(created_at DESC);
CREATE INDEX IF NOT EXISTS idx_alarm_logs_event     ON alarm_logs(event_type);

-- ============== logistics_tracks (check_route_deviation 参考轨迹来源) ==============
CREATE TABLE IF NOT EXISTS logistics_tracks (
    id BIGSERIAL PRIMARY KEY,
    vehicle_id INTEGER NOT NULL,
    phone VARCHAR(50),
    task_id VARCHAR(100),
    latitude DOUBLE PRECISION,
    longitude DOUBLE PRECISION,
    speed DOUBLE PRECISION DEFAULT 0,
    direction INTEGER DEFAULT 0,
    track_time TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX IF NOT EXISTS idx_logistics_tracks_vehicle_time
    ON logistics_tracks(vehicle_id, track_time DESC);

-- ============== route_deviation_alarms (persist_deviation_alarm 写入目标) ==============
-- 注：ensure_alarm_table 也会 CREATE TABLE IF NOT EXISTS，此处版本字段更齐全
CREATE TABLE IF NOT EXISTS route_deviation_alarms (
    id BIGSERIAL PRIMARY KEY,
    vehicle_id INTEGER NOT NULL,
    distance_meters DOUBLE PRECISION NOT NULL,
    threshold_meters DOUBLE PRECISION NOT NULL,
    latitude DOUBLE PRECISION NOT NULL,
    longitude DOUBLE PRECISION NOT NULL,
    phone VARCHAR(50),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX IF NOT EXISTS idx_route_dev_alarms_vehicle
    ON route_deviation_alarms(vehicle_id, created_at DESC);

COMMIT;
