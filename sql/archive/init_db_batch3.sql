-- Batch 3: System & Location tables
CREATE TABLE IF NOT EXISTS statistics (
    stat_id SERIAL PRIMARY KEY,
    stat_date DATE NOT NULL,
    stat_type VARCHAR(50) NOT NULL,
    metric_key VARCHAR(100) NOT NULL,
    metric_value DOUBLE PRECISION NOT NULL DEFAULT 0,
    extra_data JSONB,
    created_at TIMESTAMP NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS system_settings (
    setting_id SERIAL PRIMARY KEY,
    setting_key VARCHAR(200) UNIQUE NOT NULL,
    setting_value TEXT,
    setting_type VARCHAR(30) NOT NULL DEFAULT 'string',
    description TEXT,
    is_public BOOLEAN NOT NULL DEFAULT false,
    updated_at TIMESTAMP NOT NULL DEFAULT NOW()
);
INSERT INTO system_settings (setting_key, setting_value, setting_type, description) VALUES ('brand', '{"company_name":"CarpTMS"}', 'json', 'brand info') ON CONFLICT DO NOTHING;

CREATE TABLE IF NOT EXISTS audit_logs (
    log_id SERIAL PRIMARY KEY,
    user_id INTEGER,
    action VARCHAR(100) NOT NULL,
    target_type VARCHAR(50),
    target_id INTEGER,
    details JSONB,
    ip_address VARCHAR(45),
    user_agent TEXT,
    created_at TIMESTAMP NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS communication_settings (
    id SERIAL PRIMARY KEY,
    setting_key VARCHAR(100) UNIQUE NOT NULL,
    setting_value TEXT NOT NULL,
    description TEXT,
    updated_at TIMESTAMP NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS openapi_platforms (
    platform_id SERIAL PRIMARY KEY,
    platform_name VARCHAR(200) NOT NULL,
    app_id VARCHAR(100) UNIQUE NOT NULL,
    app_secret VARCHAR(255) NOT NULL,
    callback_url VARCHAR(500),
    enabled BOOLEAN NOT NULL DEFAULT true,
    rate_limit INTEGER NOT NULL DEFAULT 1000,
    created_at TIMESTAMP NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMP
);

CREATE TABLE IF NOT EXISTS video_streams (
    stream_id SERIAL PRIMARY KEY,
    device_id VARCHAR(100) NOT NULL,
    channel_id INTEGER NOT NULL DEFAULT 1,
    stream_type VARCHAR(20) NOT NULL DEFAULT 'live',
    url VARCHAR(500),
    status VARCHAR(20) NOT NULL DEFAULT 'inactive',
    vehicle_id INTEGER,
    created_at TIMESTAMP NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMP
);

CREATE TABLE IF NOT EXISTS weighing_records (
    record_id SERIAL PRIMARY KEY,
    plate_no VARCHAR(50) NOT NULL,
    gross_weight DOUBLE PRECISION,
    tare_weight DOUBLE PRECISION,
    net_weight DOUBLE PRECISION,
    weigh_time TIMESTAMP NOT NULL DEFAULT NOW(),
    operator VARCHAR(100),
    station_id VARCHAR(50),
    created_at TIMESTAMP NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS weighing_data (
    data_id SERIAL PRIMARY KEY,
    record_id INTEGER REFERENCES weighing_records(record_id),
    plate_no VARCHAR(50),
    gross_weight DOUBLE PRECISION,
    tare_weight DOUBLE PRECISION,
    net_weight DOUBLE PRECISION,
    overload_percent DOUBLE PRECISION,
    is_overloaded BOOLEAN NOT NULL DEFAULT false,
    weigh_time TIMESTAMP NOT NULL DEFAULT NOW(),
    station_name VARCHAR(200),
    operator VARCHAR(100),
    created_at TIMESTAMP NOT NULL DEFAULT NOW()
);
