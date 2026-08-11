-- CarpTMS Full Database Schema
-- Batch 1: Core tables
CREATE TABLE IF NOT EXISTS user_groups (
    group_id SERIAL PRIMARY KEY,
    group_name VARCHAR(100) NOT NULL,
    description TEXT,
    permissions TEXT[] DEFAULT '{}',
    created_at TIMESTAMP NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMP
);
INSERT INTO user_groups (group_id, group_name, description, permissions) VALUES (1, 'admin', 'system admin', ARRAY['*']) ON CONFLICT DO NOTHING;

CREATE TABLE IF NOT EXISTS users (
    user_id SERIAL PRIMARY KEY,
    username VARCHAR(100) UNIQUE NOT NULL,
    real_name VARCHAR(100),
    password VARCHAR(255) NOT NULL DEFAULT 'admin123',
    email VARCHAR(255),
    phone VARCHAR(20),
    role VARCHAR(50) NOT NULL DEFAULT 'user',
    status INTEGER NOT NULL DEFAULT 1,
    group_id INTEGER REFERENCES user_groups(group_id),
    last_login TIMESTAMP,
    password_changed_at TIMESTAMP,
    created_at TIMESTAMP NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMP
);

CREATE TABLE IF NOT EXISTS vehicle_groups (
    group_id SERIAL PRIMARY KEY,
    group_name VARCHAR(200) NOT NULL,
    description TEXT,
    parent_group_id INTEGER REFERENCES vehicle_groups(group_id),
    created_by INTEGER,
    created_at TIMESTAMP NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMP
);

CREATE TABLE IF NOT EXISTS vehicles (
    vehicle_id SERIAL PRIMARY KEY,
    plate_no VARCHAR(50) NOT NULL,
    vin VARCHAR(50),
    vehicle_type VARCHAR(50) NOT NULL DEFAULT 'truck',
    status VARCHAR(20) NOT NULL DEFAULT 'active',
    driver_id INTEGER,
    group_id INTEGER REFERENCES vehicle_groups(group_id),
    device_id VARCHAR(100),
    length DOUBLE PRECISION,
    width DOUBLE PRECISION,
    height DOUBLE PRECISION,
    install_date DATE,
    install_address VARCHAR(255),
    install_technician VARCHAR(100),
    own_id_card VARCHAR(30),
    own_address VARCHAR(255),
    own_email VARCHAR(100),
    purchase_price DECIMAL(12,2),
    annual_fee DECIMAL(10,2),
    insurance_fee DECIMAL(10,2),
    created_at TIMESTAMP NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMP
);

CREATE TABLE IF NOT EXISTS drivers (
    driver_id SERIAL PRIMARY KEY,
    driver_name VARCHAR(100) NOT NULL,
    license_number VARCHAR(50) NOT NULL DEFAULT '',
    phone_number VARCHAR(20),
    email VARCHAR(100),
    status INTEGER NOT NULL DEFAULT 1,
    create_time TIMESTAMP NOT NULL DEFAULT NOW(),
    update_time TIMESTAMP,
    license_no VARCHAR(50),
    license_type VARCHAR(20),
    license_expiry DATE,
    id_card VARCHAR(30),
    address VARCHAR(255),
    emergency_contact VARCHAR(100),
    emergency_phone VARCHAR(20),
    hire_date DATE
);

CREATE TABLE IF NOT EXISTS devices (
    device_id SERIAL PRIMARY KEY,
    device_sn VARCHAR(100) UNIQUE NOT NULL,
    device_type VARCHAR(50) NOT NULL DEFAULT 'gps',
    status VARCHAR(20) NOT NULL DEFAULT 'active',
    vehicle_id INTEGER,
    firmware_version VARCHAR(50),
    last_online TIMESTAMP,
    created_at TIMESTAMP NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMP
);

CREATE TABLE IF NOT EXISTS alerts (
    alert_id SERIAL PRIMARY KEY,
    alert_type VARCHAR(50) NOT NULL,
    severity VARCHAR(20) NOT NULL DEFAULT 'medium',
    priority INTEGER NOT NULL DEFAULT 0,
    title VARCHAR(500) NOT NULL,
    description TEXT,
    source_type VARCHAR(50),
    source_id INTEGER,
    status VARCHAR(20) NOT NULL DEFAULT 'active',
    resolved_at TIMESTAMP,
    resolved_by INTEGER,
    created_at TIMESTAMP NOT NULL DEFAULT NOW()
);
