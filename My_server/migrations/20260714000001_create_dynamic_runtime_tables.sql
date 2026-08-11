-- ============================================================
-- CarpTMS — 为运行时动态创建的表添加正式 migration
-- 这些表原先只在 init/database.rs 启动时创建，导致全新部署时迁移链不完整。
-- P2 统一收口：vehicle_gps_history / vehicle_realtime_locations / video_streams /
--              location_fences / location_positions / location_places /
--              location_routes / weighing_data
-- ============================================================

-- GPS 历史轨迹时序表（append-only，用于轨迹回放）
CREATE TABLE IF NOT EXISTS vehicle_gps_history (
    id BIGSERIAL PRIMARY KEY,
    vehicle_id INTEGER NOT NULL REFERENCES vehicles(vehicle_id),
    phone VARCHAR(32),
    latitude DOUBLE PRECISION NOT NULL,
    longitude DOUBLE PRECISION NOT NULL,
    speed DOUBLE PRECISION DEFAULT 0,
    direction INTEGER DEFAULT 0,
    altitude DOUBLE PRECISION,
    alarm_flag BIGINT DEFAULT 0,
    status INTEGER DEFAULT 1,
    timestamp TIMESTAMPTZ NOT NULL,
    created_at TIMESTAMPTZ DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_gps_history_vehicle_time
    ON vehicle_gps_history (vehicle_id, timestamp DESC);
CREATE INDEX IF NOT EXISTS idx_gps_history_phone
    ON vehicle_gps_history (phone);

-- 车辆实时位置表（UPSERT，只保留最新位置）
CREATE TABLE IF NOT EXISTS vehicle_realtime_locations (
    id BIGSERIAL PRIMARY KEY,
    vehicle_id INTEGER NOT NULL UNIQUE REFERENCES vehicles(vehicle_id) ON DELETE CASCADE,
    phone VARCHAR(32),
    latitude DOUBLE PRECISION NOT NULL DEFAULT 0,
    longitude DOUBLE PRECISION NOT NULL DEFAULT 0,
    speed DOUBLE PRECISION DEFAULT 0,
    direction INTEGER DEFAULT 0,
    altitude DOUBLE PRECISION DEFAULT 0,
    accuracy DOUBLE PRECISION,
    status INTEGER DEFAULT 1,
    gps_time TIMESTAMPTZ,
    update_time TIMESTAMPTZ DEFAULT NOW(),
    created_at TIMESTAMPTZ DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_vehicle_realtime_locations_vehicle_id
    ON vehicle_realtime_locations(vehicle_id);
CREATE INDEX IF NOT EXISTS idx_vehicle_realtime_locations_phone
    ON vehicle_realtime_locations(phone);

-- 视频流管理表（JT1078/GB28181）
CREATE TABLE IF NOT EXISTS video_streams (
    id            SERIAL PRIMARY KEY,
    stream_id     VARCHAR(128) NOT NULL,
    device_id     VARCHAR(64) NOT NULL,
    channel       INTEGER DEFAULT 1,
    stream_type   VARCHAR(32) DEFAULT 'jt1078',
    status        VARCHAR(16) DEFAULT 'offline',
    stream_url    TEXT,
    created_at    TIMESTAMPTZ DEFAULT NOW(),
    updated_at    TIMESTAMPTZ DEFAULT NOW(),
    UNIQUE(device_id, channel)
);

-- 电子围栏表
CREATE TABLE IF NOT EXISTS location_fences (
    fence_id SERIAL PRIMARY KEY,
    fence_name VARCHAR(100) NOT NULL,
    fence_type VARCHAR(20) NOT NULL,
    center_latitude NUMERIC(10,7),
    center_longitude NUMERIC(10,7),
    radius NUMERIC(10,2),
    polygon_points JSONB,
    rectangle_bounds JSONB,
    status VARCHAR(20) DEFAULT 'active',
    description TEXT,
    created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP,
    updated_at TIMESTAMP
);

-- 位置点表
CREATE TABLE IF NOT EXISTS location_positions (
    position_id SERIAL PRIMARY KEY,
    place_name VARCHAR(100) NOT NULL,
    latitude NUMERIC(10,7) NOT NULL,
    longitude NUMERIC(10,7) NOT NULL,
    address VARCHAR(200),
    description TEXT,
    created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP,
    updated_at TIMESTAMP
);

-- 地点表
CREATE TABLE IF NOT EXISTS location_places (
    place_id SERIAL PRIMARY KEY,
    place_name VARCHAR(100) NOT NULL,
    address VARCHAR(200) NOT NULL,
    contact_person VARCHAR(50),
    contact_phone VARCHAR(20),
    contact_email VARCHAR(100),
    latitude NUMERIC(10,7),
    longitude NUMERIC(10,7),
    description TEXT,
    created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP,
    updated_at TIMESTAMP
);

-- 路线表
CREATE TABLE IF NOT EXISTS location_routes (
    route_id SERIAL PRIMARY KEY,
    route_name VARCHAR(100) NOT NULL,
    start_point VARCHAR(100) NOT NULL,
    start_latitude NUMERIC(10,7),
    start_longitude NUMERIC(10,7),
    end_point VARCHAR(100) NOT NULL,
    end_latitude NUMERIC(10,7),
    end_longitude NUMERIC(10,7),
    waypoints JSONB,
    distance NUMERIC(10,2),
    estimated_duration INTEGER,
    description TEXT,
    created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP,
    updated_at TIMESTAMP
);

-- 称重数据表 (地磅数据)
CREATE TABLE IF NOT EXISTS weighing_data (
    id              BIGSERIAL PRIMARY KEY,
    vehicle_id      INTEGER NOT NULL,
    device_id       VARCHAR(50) NOT NULL DEFAULT '',
    weighing_time   TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    gross_weight    DOUBLE PRECISION NOT NULL DEFAULT 0,
    tare_weight     DOUBLE PRECISION DEFAULT 0,
    net_weight      DOUBLE PRECISION NOT NULL DEFAULT 0,
    axle_count      INTEGER DEFAULT 1,
    speed           DOUBLE PRECISION DEFAULT 0,
    lane_no         INTEGER DEFAULT 1,
    site_id         INTEGER DEFAULT 1,
    status          INTEGER NOT NULL DEFAULT 0,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    update_time     TIMESTAMPTZ DEFAULT NULL
);

CREATE INDEX IF NOT EXISTS idx_weighing_vehicle_id ON weighing_data(vehicle_id);
CREATE INDEX IF NOT EXISTS idx_weighing_time ON weighing_data(weighing_time DESC);
