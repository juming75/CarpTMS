-- CarpTMS 2.0 Production Schema Migration
-- Creates all core tables with proper constraints, indexes, and defaults
-- Idempotent: uses IF NOT EXISTS throughout
-- Compatible with v1.x legacy schema (preserves existing column names)

-- ============================================================
-- 0. ADD MISSING COLUMNS TO EXISTING TABLES
-- ============================================================

DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM information_schema.columns
        WHERE table_name = 'users' AND column_name = 'password_changed_at'
    ) THEN
        ALTER TABLE users ADD COLUMN password_changed_at TIMESTAMP;
    END IF;
EXCEPTION WHEN undefined_table THEN NULL;
END $$;

-- ============================================================
-- 1. USERS (legacy: user_id, user_name, password, status integer)
-- ============================================================
CREATE TABLE IF NOT EXISTS users (
    user_id SERIAL PRIMARY KEY,
    user_name VARCHAR(100),
    password VARCHAR(100),
    email VARCHAR(255),
    phone VARCHAR(20),
    user_group_id INTEGER NOT NULL DEFAULT 1,
    status INTEGER NOT NULL DEFAULT 1,
    real_name VARCHAR(100),
    last_login_time TIMESTAMP,
    create_time TIMESTAMP NOT NULL DEFAULT NOW(),
    update_time TIMESTAMP,
    password_changed_at TIMESTAMP
);

-- ============================================================
-- 2. VEHICLES (legacy: vehicle_id as PK)
-- ============================================================
CREATE TABLE IF NOT EXISTS vehicles (
    vehicle_id SERIAL PRIMARY KEY,
    vehicle_name VARCHAR(255) NOT NULL,
    license_plate VARCHAR(50) NOT NULL,
    vehicle_type VARCHAR(100) NOT NULL DEFAULT '',
    vehicle_color VARCHAR(50) NOT NULL DEFAULT '',
    vehicle_brand VARCHAR(100) NOT NULL DEFAULT '',
    vehicle_model VARCHAR(100) NOT NULL DEFAULT '',
    engine_no VARCHAR(100) NOT NULL DEFAULT '',
    frame_no VARCHAR(100) NOT NULL DEFAULT '',
    register_date TIMESTAMP NOT NULL DEFAULT NOW(),
    inspection_date TIMESTAMP NOT NULL DEFAULT NOW(),
    insurance_date TIMESTAMP NOT NULL DEFAULT NOW(),
    seating_capacity INTEGER NOT NULL DEFAULT 0,
    load_capacity NUMERIC(10, 2) NOT NULL DEFAULT 0,
    device_id VARCHAR(100),
    terminal_type VARCHAR(100),
    communication_type VARCHAR(100),
    sim_card_no VARCHAR(50),
    own_no VARCHAR(100),
    own_name VARCHAR(100),
    own_phone VARCHAR(20),
    operation_status INTEGER NOT NULL DEFAULT 1,
    operation_route TEXT,
    operation_area TEXT,
    operation_company VARCHAR(200),
    driver_name VARCHAR(100),
    driver_phone VARCHAR(20),
    driver_license_no VARCHAR(50),
    is_simulation BOOLEAN NOT NULL DEFAULT FALSE,
    simulation_source VARCHAR(50),
    remark TEXT,
    status INTEGER NOT NULL DEFAULT 1,
    create_time TIMESTAMP NOT NULL DEFAULT NOW(),
    update_time TIMESTAMP,
    create_user_id INTEGER NOT NULL DEFAULT 1,
    update_user_id INTEGER,
    UNIQUE(license_plate),
    UNIQUE(engine_no),
    UNIQUE(frame_no)
);

-- 补充 Vehicle 实体中扩展字段（如果数据库不存在则添加）
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='vehicle_length') THEN
        ALTER TABLE vehicles ADD COLUMN vehicle_length DOUBLE PRECISION NOT NULL DEFAULT 0;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='vehicle_width') THEN
        ALTER TABLE vehicles ADD COLUMN vehicle_width DOUBLE PRECISION NOT NULL DEFAULT 0;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='vehicle_height') THEN
        ALTER TABLE vehicles ADD COLUMN vehicle_height DOUBLE PRECISION NOT NULL DEFAULT 0;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='install_date') THEN
        ALTER TABLE vehicles ADD COLUMN install_date TIMESTAMP;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='install_address') THEN
        ALTER TABLE vehicles ADD COLUMN install_address VARCHAR(255);
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='install_technician') THEN
        ALTER TABLE vehicles ADD COLUMN install_technician VARCHAR(100);
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='contact1_phone') THEN
        ALTER TABLE vehicles ADD COLUMN contact1_phone VARCHAR(20);
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='contact2_name') THEN
        ALTER TABLE vehicles ADD COLUMN contact2_name VARCHAR(100);
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='own_id_card') THEN
        ALTER TABLE vehicles ADD COLUMN own_id_card VARCHAR(50);
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='own_address') THEN
        ALTER TABLE vehicles ADD COLUMN own_address TEXT;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='own_email') THEN
        ALTER TABLE vehicles ADD COLUMN own_email VARCHAR(255);
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='group_id') THEN
        ALTER TABLE vehicles ADD COLUMN group_id INTEGER NOT NULL DEFAULT 0;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='service_start_time') THEN
        ALTER TABLE vehicles ADD COLUMN service_start_time TIMESTAMP;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='service_end_time') THEN
        ALTER TABLE vehicles ADD COLUMN service_end_time TIMESTAMP;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='secondary_maintenance_time') THEN
        ALTER TABLE vehicles ADD COLUMN secondary_maintenance_time TIMESTAMP;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='approved_total_weight') THEN
        ALTER TABLE vehicles ADD COLUMN approved_total_weight DOUBLE PRECISION;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='manufacturer_code') THEN
        ALTER TABLE vehicles ADD COLUMN manufacturer_code VARCHAR(50);
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='custom_no') THEN
        ALTER TABLE vehicles ADD COLUMN custom_no VARCHAR(100);
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='service_password') THEN
        ALTER TABLE vehicles ADD COLUMN service_password VARCHAR(100);
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='correction_factor') THEN
        ALTER TABLE vehicles ADD COLUMN correction_factor DOUBLE PRECISION;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='purchase_price') THEN
        ALTER TABLE vehicles ADD COLUMN purchase_price DOUBLE PRECISION;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='annual_fee') THEN
        ALTER TABLE vehicles ADD COLUMN annual_fee DOUBLE PRECISION;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='insurance_fee') THEN
        ALTER TABLE vehicles ADD COLUMN insurance_fee DOUBLE PRECISION;
    END IF;
    -- P0 修复：补充 Vehicle 实体引用的 11 个缺失列（原迁移遗漏）
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='plate_color') THEN
        ALTER TABLE vehicles ADD COLUMN plate_color VARCHAR(50);
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='fuel_type') THEN
        ALTER TABLE vehicles ADD COLUMN fuel_type VARCHAR(50);
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='protocol_version') THEN
        ALTER TABLE vehicles ADD COLUMN protocol_version VARCHAR(50);
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='own_gender') THEN
        ALTER TABLE vehicles ADD COLUMN own_gender VARCHAR(10);
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='contact2_phone') THEN
        ALTER TABLE vehicles ADD COLUMN contact2_phone VARCHAR(20);
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='work_unit') THEN
        ALTER TABLE vehicles ADD COLUMN work_unit VARCHAR(200);
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='service_fee') THEN
        ALTER TABLE vehicles ADD COLUMN service_fee DOUBLE PRECISION;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='online_status') THEN
        ALTER TABLE vehicles ADD COLUMN online_status VARCHAR(50);
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='mileage') THEN
        ALTER TABLE vehicles ADD COLUMN mileage DOUBLE PRECISION DEFAULT 0;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='is_active') THEN
        ALTER TABLE vehicles ADD COLUMN is_active BOOLEAN NOT NULL DEFAULT TRUE;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='last_gps_time') THEN
        ALTER TABLE vehicles ADD COLUMN last_gps_time TIMESTAMP;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='video_channel_count') THEN
        ALTER TABLE vehicles ADD COLUMN video_channel_count INTEGER NOT NULL DEFAULT 8;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='enabled_channels') THEN
        ALTER TABLE vehicles ADD COLUMN enabled_channels VARCHAR(255);
    END IF;
EXCEPTION WHEN undefined_table THEN NULL;
END $$;

-- ============================================================
-- 3. DRIVERS (对齐 Rust Driver 实体字段)
-- ============================================================
CREATE TABLE IF NOT EXISTS drivers (
    driver_id SERIAL PRIMARY KEY,
    driver_name VARCHAR(100) NOT NULL DEFAULT '',
    phone_number VARCHAR(20),
    email VARCHAR(255),
    license_number VARCHAR(50) NOT NULL DEFAULT '',
    license_no VARCHAR(50),
    license_type VARCHAR(50),
    license_expiry DATE,
    id_card VARCHAR(50),
    address TEXT,
    emergency_contact VARCHAR(100),
    emergency_phone VARCHAR(20),
    hire_date DATE,
    status INTEGER NOT NULL DEFAULT 1,
    organization_id INTEGER,
    create_time TIMESTAMP NOT NULL DEFAULT NOW(),
    update_time TIMESTAMP,
    CONSTRAINT uq_drivers_license UNIQUE (license_number)
);
-- 兼容旧表结构：如果存在旧列名则重命名（幂等安全版）
DO $$
BEGIN
    -- 确保 drivers 表存在
    IF NOT EXISTS (SELECT 1 FROM information_schema.tables WHERE table_name = 'drivers') THEN
        CREATE TABLE drivers (
            driver_id SERIAL PRIMARY KEY,
            driver_name VARCHAR(100) NOT NULL DEFAULT '',
            phone_number VARCHAR(20),
            email VARCHAR(255),
            license_number VARCHAR(50) NOT NULL DEFAULT '',
            license_no VARCHAR(50),
            license_type VARCHAR(50),
            license_expiry DATE,
            id_card VARCHAR(50),
            address TEXT,
            emergency_contact VARCHAR(100),
            emergency_phone VARCHAR(20),
            hire_date DATE,
            status INTEGER NOT NULL DEFAULT 1,
            organization_id INTEGER,
            create_time TIMESTAMP NOT NULL DEFAULT NOW(),
            update_time TIMESTAMP,
            CONSTRAINT uq_drivers_license UNIQUE (license_number)
        );
    END IF;
    
    -- 补充缺失的列（如果表已存在但缺少某些列）
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='drivers' AND column_name='driver_name') THEN
        ALTER TABLE drivers ADD COLUMN driver_name VARCHAR(100) NOT NULL DEFAULT '';
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='drivers' AND column_name='phone_number') THEN
        ALTER TABLE drivers ADD COLUMN phone_number VARCHAR(20);
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='drivers' AND column_name='email') THEN
        ALTER TABLE drivers ADD COLUMN email VARCHAR(255);
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='drivers' AND column_name='license_number') THEN
        ALTER TABLE drivers ADD COLUMN license_number VARCHAR(50) NOT NULL DEFAULT '';
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='drivers' AND column_name='create_time') THEN
        ALTER TABLE drivers ADD COLUMN create_time TIMESTAMP NOT NULL DEFAULT NOW();
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='drivers' AND column_name='update_time') THEN
        ALTER TABLE drivers ADD COLUMN update_time TIMESTAMP;
    END IF;
    
    -- 兼容旧列名：如果存在旧列名则迁移数据（幂等安全）
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='drivers' AND column_name='name')
       AND EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='drivers' AND column_name='driver_name') THEN
        UPDATE drivers SET driver_name = name WHERE driver_name = '' OR driver_name IS NULL;
    END IF;
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='drivers' AND column_name='phone')
       AND EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='drivers' AND column_name='phone_number') THEN
        UPDATE drivers SET phone_number = phone WHERE phone_number IS NULL;
    END IF;
EXCEPTION WHEN undefined_table OR undefined_column THEN NULL;
END $$;

-- ============================================================
-- 4. ORDERS (legacy: order_id as PK, vehicle_id references vehicles)
-- ============================================================
CREATE TABLE IF NOT EXISTS orders (
    order_id SERIAL PRIMARY KEY,
    order_no VARCHAR(50) NOT NULL,
    vehicle_id INTEGER NOT NULL,
    driver_id INTEGER,
    customer_name VARCHAR(100) NOT NULL,
    customer_phone VARCHAR(20),
    origin VARCHAR(255) NOT NULL,
    destination VARCHAR(255) NOT NULL,
    cargo_type VARCHAR(100),
    cargo_weight DOUBLE PRECISION NOT NULL DEFAULT 0,
    cargo_volume DOUBLE PRECISION NOT NULL DEFAULT 0,
    cargo_count INTEGER NOT NULL DEFAULT 0,
    order_amount DOUBLE PRECISION NOT NULL DEFAULT 0,
    order_status INTEGER NOT NULL DEFAULT 1,
    departure_time TIMESTAMP,
    arrival_time TIMESTAMP,
    remark TEXT,
    create_user_id INTEGER NOT NULL DEFAULT 1,
    create_time TIMESTAMP NOT NULL DEFAULT NOW(),
    update_time TIMESTAMP,
    CONSTRAINT uq_orders_order_no UNIQUE (order_no),
    CONSTRAINT chk_orders_amount CHECK (order_amount >= 0),
    CONSTRAINT chk_orders_weight CHECK (cargo_weight >= 0),
    CONSTRAINT chk_orders_volume CHECK (cargo_volume >= 0)
);

-- ============================================================
-- 5. ORDER_ITEMS
-- ============================================================
CREATE TABLE IF NOT EXISTS order_items (
    item_id SERIAL PRIMARY KEY,
    order_id INTEGER NOT NULL,
    item_name VARCHAR(200) NOT NULL,
    item_description TEXT,
    quantity INTEGER NOT NULL DEFAULT 0,
    unit_price DOUBLE PRECISION NOT NULL DEFAULT 0,
    total_price DOUBLE PRECISION NOT NULL DEFAULT 0,
    create_time TIMESTAMP NOT NULL DEFAULT NOW(),
    update_time TIMESTAMP,
    CONSTRAINT chk_item_quantity CHECK (quantity >= 0),
    CONSTRAINT chk_item_unit_price CHECK (unit_price >= 0),
    CONSTRAINT chk_item_total_price CHECK (total_price >= 0),
    CONSTRAINT fk_order_items_order FOREIGN KEY (order_id) REFERENCES orders(order_id) ON DELETE CASCADE
);

-- ============================================================
-- 6. FINANCE_COSTS
-- ============================================================
CREATE TABLE IF NOT EXISTS finance_costs (
    cost_id SERIAL PRIMARY KEY,
    cost_type VARCHAR(50) NOT NULL,
    amount DOUBLE PRECISION NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    cost_date TIMESTAMP NOT NULL,
    vehicle_id INTEGER,
    order_id INTEGER,
    create_time TIMESTAMP NOT NULL DEFAULT NOW(),
    update_time TIMESTAMP,
    CONSTRAINT chk_costs_amount CHECK (amount >= 0)
);

-- ============================================================
-- 7. FINANCE_INVOICES
-- ============================================================
CREATE TABLE IF NOT EXISTS finance_invoices (
    invoice_id SERIAL PRIMARY KEY,
    invoice_number VARCHAR(50) NOT NULL,
    amount DOUBLE PRECISION NOT NULL,
    invoice_date TIMESTAMP NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    status VARCHAR(20) NOT NULL DEFAULT 'pending',
    create_time TIMESTAMP NOT NULL DEFAULT NOW(),
    update_time TIMESTAMP,
    CONSTRAINT uq_invoices_number UNIQUE (invoice_number),
    CONSTRAINT chk_invoices_amount CHECK (amount >= 0),
    CONSTRAINT chk_invoices_status CHECK (status IN ('pending', 'approved', 'rejected', 'paid'))
);

-- ============================================================
-- 8. ALERTS
-- ============================================================
CREATE TABLE IF NOT EXISTS alerts (
    id SERIAL PRIMARY KEY,
    alert_type VARCHAR(50) NOT NULL,
    severity VARCHAR(20) NOT NULL DEFAULT 'info',
    priority INTEGER NOT NULL DEFAULT 0,
    status INTEGER NOT NULL DEFAULT 0,
    vehicle_id INTEGER,
    driver_id INTEGER,
    message TEXT NOT NULL,
    description TEXT,
    is_processed BOOLEAN NOT NULL DEFAULT FALSE,
    processing_result VARCHAR(100),
    processing_notes TEXT,
    processing_operator INTEGER,
    processing_time TIMESTAMP,
    processed_at TIMESTAMP,
    location JSONB,
    metadata JSONB,
    created_at TIMESTAMP NOT NULL DEFAULT NOW(),
    CONSTRAINT chk_alerts_severity CHECK (severity IN ('info', 'warning', 'error', 'critical'))
);

-- ============================================================
-- 9. WEIGHING_DATA (代码中使用的表名，与原 weighing_records 统一)
-- ============================================================
CREATE TABLE IF NOT EXISTS weighing_data (
    id BIGSERIAL PRIMARY KEY,
    device_id VARCHAR(50) NOT NULL,
    vehicle_id INTEGER,
    gross_weight DOUBLE PRECISION NOT NULL DEFAULT 0,
    tare_weight DOUBLE PRECISION DEFAULT 0,
    net_weight DOUBLE PRECISION NOT NULL DEFAULT 0,
    axle_count INTEGER,
    speed DOUBLE PRECISION,
    lane_no INTEGER,
    site_id INTEGER,
    status INTEGER NOT NULL DEFAULT 1,
    weighing_time TIMESTAMP NOT NULL,
    operator VARCHAR(100),
    create_time TIMESTAMP NOT NULL DEFAULT NOW(),
    update_time TIMESTAMP,
    CONSTRAINT chk_weighing_gross CHECK (gross_weight >= 0),
    CONSTRAINT chk_weighing_tare CHECK (tare_weight >= 0),
    CONSTRAINT chk_weighing_net CHECK (net_weight >= 0)
);
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name = 'weighing_data' AND column_name = 'weighing_time') THEN
        CREATE INDEX IF NOT EXISTS idx_weighing_time ON weighing_data(weighing_time);
    END IF;
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name = 'weighing_data' AND column_name = 'vehicle_id') THEN
        CREATE INDEX IF NOT EXISTS idx_weighing_vehicle ON weighing_data(vehicle_id);
    END IF;
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name = 'weighing_data' AND column_name = 'device_id') THEN
        CREATE INDEX IF NOT EXISTS idx_weighing_device ON weighing_data(device_id);
    END IF;
EXCEPTION WHEN undefined_table THEN NULL;
END $$;

-- ============================================================
-- 10. SYSTEM_SETTINGS
-- ============================================================
CREATE TABLE IF NOT EXISTS system_settings (
    id SERIAL PRIMARY KEY,
    setting_key VARCHAR(100) NOT NULL,
    setting_value JSONB NOT NULL DEFAULT '{}',
    description TEXT,
    updated_at TIMESTAMP NOT NULL DEFAULT NOW(),
    updated_by INTEGER,
    CONSTRAINT uq_settings_key UNIQUE (setting_key)
);

-- ============================================================
-- 11. COMMUNICATION_SETTINGS
-- ============================================================
CREATE TABLE IF NOT EXISTS communication_settings (
    id SERIAL PRIMARY KEY,
    server_ip VARCHAR(50) NOT NULL DEFAULT '127.0.0.1',
    server_port INTEGER NOT NULL DEFAULT 8988,
    protocol VARCHAR(20) NOT NULL DEFAULT 'tcp',
    heartbeat_interval INTEGER NOT NULL DEFAULT 30,
    timeout INTEGER NOT NULL DEFAULT 10,
    updated_at TIMESTAMP NOT NULL DEFAULT NOW(),
    CONSTRAINT chk_comm_protocol CHECK (protocol IN ('tcp', 'udp', 'ws')),
    CONSTRAINT chk_comm_port CHECK (server_port > 0 AND server_port <= 65535),
    CONSTRAINT chk_comm_heartbeat CHECK (heartbeat_interval > 0),
    CONSTRAINT chk_comm_timeout CHECK (timeout > 0)
);

-- ============================================================
-- 12. VIDEO_STREAMS
-- ============================================================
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

-- ============================================================
-- 13. AUDIT_LOGS
-- ============================================================
CREATE TABLE IF NOT EXISTS audit_logs (
    id SERIAL PRIMARY KEY,
    user_id INTEGER,
    action_type VARCHAR(50) NOT NULL,
    resource_type VARCHAR(50) NOT NULL,
    resource_id INTEGER,
    old_value JSONB,
    new_value JSONB,
    ip_address VARCHAR(50),
    user_agent TEXT,
    created_at TIMESTAMP NOT NULL DEFAULT NOW()
);

-- ============================================================
-- INDEXES (safe: skip if column does not exist)
-- ============================================================

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name = 'users' AND column_name = 'user_name') THEN
        CREATE INDEX IF NOT EXISTS idx_users_user_name ON users(user_name);
    END IF;
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name = 'users' AND column_name = 'password_changed_at') THEN
        CREATE INDEX IF NOT EXISTS idx_users_password_changed_at ON users(password_changed_at);
    END IF;

    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name = 'vehicles' AND column_name = 'license_plate') THEN
        CREATE UNIQUE INDEX IF NOT EXISTS idx_vehicles_license_plate ON vehicles(license_plate);
    END IF;

    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name = 'orders' AND column_name = 'order_no') THEN
        CREATE UNIQUE INDEX IF NOT EXISTS idx_orders_order_no ON orders(order_no);
    END IF;
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name = 'orders' AND column_name = 'order_status') THEN
        CREATE INDEX IF NOT EXISTS idx_orders_status ON orders(order_status);
    END IF;
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name = 'orders' AND column_name = 'vehicle_id') THEN
        CREATE INDEX IF NOT EXISTS idx_orders_vehicle_id ON orders(vehicle_id);
    END IF;

    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name = 'order_items' AND column_name = 'order_id') THEN
        CREATE INDEX IF NOT EXISTS idx_order_items_order_id ON order_items(order_id);
    END IF;

    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name = 'finance_costs' AND column_name = 'cost_type') THEN
        CREATE INDEX IF NOT EXISTS idx_costs_type ON finance_costs(cost_type);
    END IF;

    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name = 'finance_invoices' AND column_name = 'invoice_number') THEN
        CREATE UNIQUE INDEX IF NOT EXISTS idx_finance_invoices_number ON finance_invoices(invoice_number);
    END IF;

    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name = 'alerts' AND column_name = 'alert_type') THEN
        CREATE INDEX IF NOT EXISTS idx_alerts_type ON alerts(alert_type);
    END IF;
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name = 'alerts' AND column_name = 'is_processed') THEN
        CREATE INDEX IF NOT EXISTS idx_alerts_is_processed ON alerts(is_processed);
    END IF;

    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name = 'system_settings' AND column_name = 'setting_key') THEN
        CREATE UNIQUE INDEX IF NOT EXISTS idx_system_settings_key ON system_settings(setting_key);
    END IF;

    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name = 'audit_logs' AND column_name = 'user_id') THEN
        CREATE INDEX IF NOT EXISTS idx_audit_user_id ON audit_logs(user_id);
    END IF;
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name = 'audit_logs' AND column_name = 'action_type') THEN
        CREATE INDEX IF NOT EXISTS idx_audit_action ON audit_logs(action_type);
    END IF;
EXCEPTION WHEN undefined_table THEN NULL;
END $$;

-- ============================================================
-- 14. DEVICES (代码引用的缺失表，补充迁移)
-- ============================================================
CREATE TABLE IF NOT EXISTS devices (
    device_id VARCHAR(50) PRIMARY KEY,
    device_name VARCHAR(200) NOT NULL,
    device_type VARCHAR(50) NOT NULL DEFAULT '',
    vehicle_id INTEGER,
    status INTEGER NOT NULL DEFAULT 1,
    create_time TIMESTAMP NOT NULL DEFAULT NOW(),
    update_time TIMESTAMP
);

-- ============================================================
-- 15. DEPARTMENTS
-- ============================================================
CREATE TABLE IF NOT EXISTS departments (
    id SERIAL PRIMARY KEY,
    department_name VARCHAR(200) NOT NULL,
    phone VARCHAR(20),
    manager_id INTEGER,
    manager_name VARCHAR(100),
    created_at TIMESTAMP NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMP
);

-- ============================================================
-- 16. ORGANIZATIONS
-- ============================================================
CREATE TABLE IF NOT EXISTS organizations (
    unit_id VARCHAR(50) PRIMARY KEY,
    name VARCHAR(200) NOT NULL,
    type VARCHAR(50) NOT NULL DEFAULT '',
    contact_person VARCHAR(100),
    contact_phone VARCHAR(20),
    created_at TIMESTAMP NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMP
);

-- ============================================================
-- 17. USER_GROUPS (简化版，兼容 auth 查询)
-- ============================================================
CREATE TABLE IF NOT EXISTS user_groups (
    group_id SERIAL PRIMARY KEY,
    group_name VARCHAR(100) NOT NULL,
    created_at TIMESTAMP NOT NULL DEFAULT NOW()
);
-- 插入默认角色（如果不存在）
INSERT INTO user_groups (group_id, group_name) VALUES (1, 'admin') ON CONFLICT (group_id) DO NOTHING;
INSERT INTO user_groups (group_id, group_name) VALUES (2, '普通用户') ON CONFLICT (group_id) DO NOTHING;

-- ============================================================
-- 18. VEHICLE_GROUPS
-- ============================================================
CREATE TABLE IF NOT EXISTS vehicle_groups (
    group_id SERIAL PRIMARY KEY,
    group_name VARCHAR(200) NOT NULL,
    created_at TIMESTAMP NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMP
);

-- ============================================================
-- 19. STATISTICS
-- ============================================================
CREATE TABLE IF NOT EXISTS statistics (
    id SERIAL PRIMARY KEY,
    stat_type VARCHAR(50) NOT NULL,
    stat_date DATE NOT NULL,
    stat_value DOUBLE PRECISION NOT NULL DEFAULT 0,
    created_at TIMESTAMP NOT NULL DEFAULT NOW()
);

-- ============================================================
-- 20. VEHICLE_LOCATIONS (JT808 GPS/北斗实时位置数据)
-- ============================================================
CREATE TABLE IF NOT EXISTS vehicle_locations (
    id BIGSERIAL PRIMARY KEY,
    vehicle_id INTEGER NOT NULL,
    latitude DOUBLE PRECISION NOT NULL,
    longitude DOUBLE PRECISION NOT NULL,
    speed DOUBLE PRECISION NOT NULL DEFAULT 0,
    direction INTEGER NOT NULL DEFAULT 0,
    altitude DOUBLE PRECISION NOT NULL DEFAULT 0,
    accuracy DOUBLE PRECISION,
    alarm_flag BIGINT NOT NULL DEFAULT 0,
    status INTEGER NOT NULL DEFAULT 0,
    source VARCHAR(50) NOT NULL DEFAULT 'jt808',
    timestamp TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    update_time TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT uq_vehicle_location UNIQUE (vehicle_id)
);

CREATE INDEX IF NOT EXISTS idx_vehicle_locations_timestamp ON vehicle_locations(timestamp);
CREATE INDEX IF NOT EXISTS idx_vehicle_locations_vehicle ON vehicle_locations(vehicle_id);
