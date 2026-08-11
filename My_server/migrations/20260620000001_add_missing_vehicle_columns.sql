-- 20260620: Add missing vehicle columns for北斗系统对比 + 车辆管理增强
-- These columns were added to the Vehicle entity but missing from the database schema

BEGIN;

-- === 基本信息扩展 ===
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS plate_color VARCHAR(10) DEFAULT '蓝';
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS fuel_type VARCHAR(20) DEFAULT '汽油';

-- === 车主信息扩展（北斗系统对比补充） ===
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS own_gender VARCHAR(4);
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS contact1_phone VARCHAR(20);
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS contact2_name VARCHAR(50);
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS contact2_phone VARCHAR(20);
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS work_unit VARCHAR(100);
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS own_email VARCHAR(100);

-- === 运营信息扩展 ===
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS operation_status INTEGER DEFAULT 1;
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS operation_route VARCHAR(200);
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS operation_area VARCHAR(200);
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS operation_company VARCHAR(100);
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS service_start_time TIMESTAMP;
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS service_end_time TIMESTAMP;
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS secondary_maintenance_time TIMESTAMP;
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS approved_total_weight DOUBLE PRECISION;
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS manufacturer_code VARCHAR(30);
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS custom_no VARCHAR(30);
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS service_password VARCHAR(50);
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS correction_factor DOUBLE PRECISION;

-- === 司机信息 ===
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS driver_name VARCHAR(50);
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS driver_phone VARCHAR(20);
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS driver_license_no VARCHAR(30);

-- === 财务信息 ===
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS purchase_price DOUBLE PRECISION;
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS annual_fee DOUBLE PRECISION;
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS insurance_fee DOUBLE PRECISION;
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS service_fee DOUBLE PRECISION;

-- === 确保 vehicle_locations 表存在（用于统计关联查询） ===
CREATE TABLE IF NOT EXISTS vehicle_locations (
    id SERIAL PRIMARY KEY,
    vehicle_id INTEGER NOT NULL REFERENCES vehicles(vehicle_id),
    speed DOUBLE PRECISION DEFAULT 0,
    latitude DOUBLE PRECISION DEFAULT 0,
    longitude DOUBLE PRECISION DEFAULT 0,
    direction SMALLINT DEFAULT 0,
    altitude DOUBLE PRECISION DEFAULT 0,
    timestamp TIMESTAMP WITH TIME ZONE DEFAULT NOW(),
    created_at TIMESTAMP WITH TIME ZONE DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_vehicle_locations_vid ON vehicle_locations(vehicle_id);
CREATE INDEX IF NOT EXISTS idx_vehicle_locations_ts ON vehicle_locations(timestamp DESC);

COMMIT;
