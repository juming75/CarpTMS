-- 20260817000003_create_vehicle_realtime_locations.sql
-- WriteSide Phase 7 UPSERT 的实时位置缓存表（一车一行，按 vehicle_id 唯一）
BEGIN;

CREATE TABLE IF NOT EXISTS vehicle_realtime_locations (
    vehicle_id INTEGER PRIMARY KEY,
    phone VARCHAR(50),
    latitude DOUBLE PRECISION NOT NULL DEFAULT 0,
    longitude DOUBLE PRECISION NOT NULL DEFAULT 0,
    speed DOUBLE PRECISION NOT NULL DEFAULT 0,
    direction INTEGER NOT NULL DEFAULT 0,
    altitude DOUBLE PRECISION NOT NULL DEFAULT 0,
    status INTEGER NOT NULL DEFAULT 0,
    gps_time TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    update_time TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_vrl_phone ON vehicle_realtime_locations(phone);
CREATE INDEX IF NOT EXISTS idx_vrl_gps_time ON vehicle_realtime_locations(gps_time DESC);

COMMIT;
