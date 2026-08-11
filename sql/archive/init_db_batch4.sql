-- Batch 4: Location & Calibration tables
CREATE TABLE IF NOT EXISTS location_places (
    place_id SERIAL PRIMARY KEY,
    place_name VARCHAR(200) NOT NULL,
    address VARCHAR(500) NOT NULL DEFAULT '',
    contact_person VARCHAR(100),
    contact_phone VARCHAR(20),
    contact_email VARCHAR(100),
    latitude DOUBLE PRECISION,
    longitude DOUBLE PRECISION,
    description TEXT,
    created_at TIMESTAMP NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMP
);

CREATE TABLE IF NOT EXISTS location_fences (
    fence_id SERIAL PRIMARY KEY,
    fence_name VARCHAR(200) NOT NULL DEFAULT '',
    fence_type VARCHAR(20) NOT NULL DEFAULT 'circle',
    center_latitude DOUBLE PRECISION,
    center_longitude DOUBLE PRECISION,
    radius DOUBLE PRECISION,
    polygon_points JSONB,
    rectangle_bounds JSONB,
    status VARCHAR(20) NOT NULL DEFAULT 'active',
    description TEXT,
    created_at TIMESTAMP NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMP
);

CREATE TABLE IF NOT EXISTS location_positions (
    position_id SERIAL PRIMARY KEY,
    place_name VARCHAR(200) NOT NULL DEFAULT '',
    latitude DOUBLE PRECISION NOT NULL DEFAULT 0,
    longitude DOUBLE PRECISION NOT NULL DEFAULT 0,
    address VARCHAR(500),
    description TEXT,
    created_at TIMESTAMP NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMP
);

CREATE TABLE IF NOT EXISTS location_routes (
    route_id SERIAL PRIMARY KEY,
    route_name VARCHAR(200) NOT NULL DEFAULT '',
    start_point VARCHAR(200) NOT NULL DEFAULT '',
    start_latitude DOUBLE PRECISION,
    start_longitude DOUBLE PRECISION,
    end_point VARCHAR(200) NOT NULL DEFAULT '',
    end_latitude DOUBLE PRECISION,
    end_longitude DOUBLE PRECISION,
    waypoints JSONB,
    distance DOUBLE PRECISION,
    estimated_duration INTEGER,
    description TEXT,
    created_at TIMESTAMP NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMP
);

CREATE TABLE IF NOT EXISTS sensor_calibration (
    id SERIAL PRIMARY KEY,
    sensor_no INTEGER NOT NULL,
    vehicle_id INTEGER NOT NULL,
    plate_no VARCHAR(50) NOT NULL DEFAULT '',
    sensor_side VARCHAR(20) NOT NULL DEFAULT '',
    sensor_group INTEGER,
    self_weight INTEGER,
    polynomial_json TEXT,
    linear_segments_json TEXT,
    is_calibrated BOOLEAN NOT NULL DEFAULT false,
    create_time TIMESTAMP NOT NULL DEFAULT NOW(),
    update_time TIMESTAMP,
    calibration_points TEXT,
    pa_raw INTEGER,
    axle_number INTEGER,
    is_left_wheel BOOLEAN,
    turn_point INTEGER,
    polynomial_order INTEGER,
    r2_score DOUBLE PRECISION,
    rmse DOUBLE PRECISION,
    max_error DOUBLE PRECISION,
    point_count INTEGER,
    rated_total_weight DOUBLE PRECISION,
    tare_weight DOUBLE PRECISION
);

CREATE TABLE IF NOT EXISTS calibration_history (
    id SERIAL PRIMARY KEY,
    sensor_no INTEGER NOT NULL,
    vehicle_id INTEGER NOT NULL,
    plate_no VARCHAR(50) NOT NULL DEFAULT '',
    polynomial_json TEXT NOT NULL DEFAULT '',
    polynomial_order INTEGER NOT NULL DEFAULT 0,
    r2_score DOUBLE PRECISION NOT NULL DEFAULT 0,
    rmse DOUBLE PRECISION NOT NULL DEFAULT 0,
    max_error DOUBLE PRECISION NOT NULL DEFAULT 0,
    point_count INTEGER NOT NULL DEFAULT 0,
    operation_type VARCHAR(50) NOT NULL DEFAULT '',
    operation_type_name VARCHAR(100),
    operator VARCHAR(100),
    remark TEXT,
    is_valid BOOLEAN NOT NULL DEFAULT true,
    create_time TIMESTAMP NOT NULL DEFAULT NOW(),
    update_time TIMESTAMP
);
