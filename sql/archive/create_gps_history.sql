CREATE TABLE IF NOT EXISTS vehicle_gps_history (
    id BIGSERIAL PRIMARY KEY,
    vehicle_id INTEGER NOT NULL,
    latitude DOUBLE PRECISION NOT NULL,
    longitude DOUBLE PRECISION NOT NULL,
    speed DOUBLE PRECISION NOT NULL DEFAULT 0,
    direction INTEGER NOT NULL DEFAULT 0,
    altitude DOUBLE PRECISION NOT NULL DEFAULT 0,
    alarm_flag BIGINT NOT NULL DEFAULT 0,
    status INTEGER NOT NULL DEFAULT 0,
    source VARCHAR(50) NOT NULL DEFAULT 'jt808',
    timestamp TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_gps_history_vehicle_id ON vehicle_gps_history(vehicle_id);
CREATE INDEX IF NOT EXISTS idx_gps_history_timestamp ON vehicle_gps_history(timestamp);
CREATE INDEX IF NOT EXISTS idx_gps_history_vehicle_time ON vehicle_gps_history(vehicle_id, timestamp);