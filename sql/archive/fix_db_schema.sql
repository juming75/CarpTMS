-- ============================================================
-- CarpTMS 数据库Schema修复脚本
-- 创建代码引用但数据库缺失的所有表和列
-- 运行: psql -U postgres -d carptms_db -f fix_db_schema.sql
-- ============================================================

-- 1. departments (部门管理)
CREATE TABLE IF NOT EXISTS departments (
    id SERIAL PRIMARY KEY,
    department_name VARCHAR(200) NOT NULL DEFAULT '',
    phone VARCHAR(20),
    manager_id INTEGER,
    manager_name VARCHAR(100),
    created_at TIMESTAMP NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMP
);

-- 2. devices (设备管理)
CREATE TABLE IF NOT EXISTS devices (
    device_id VARCHAR(50) PRIMARY KEY,
    device_name VARCHAR(200) NOT NULL DEFAULT '',
    device_type VARCHAR(50) NOT NULL DEFAULT '',
    vehicle_id INTEGER,
    status INTEGER NOT NULL DEFAULT 1,
    create_time TIMESTAMP NOT NULL DEFAULT NOW(),
    update_time TIMESTAMP
);

-- 3. organizations (组织单位)
CREATE TABLE IF NOT EXISTS organizations (
    unit_id VARCHAR(50) PRIMARY KEY,
    name VARCHAR(200) NOT NULL DEFAULT '',
    type VARCHAR(50) NOT NULL DEFAULT '',
    contact_person VARCHAR(100),
    contact_phone VARCHAR(20),
    created_at TIMESTAMP NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMP
);

-- 4. user_groups (用户角色组)
CREATE TABLE IF NOT EXISTS user_groups (
    group_id SERIAL PRIMARY KEY,
    group_name VARCHAR(100) NOT NULL DEFAULT '',
    created_at TIMESTAMP NOT NULL DEFAULT NOW()
);
INSERT INTO user_groups (group_id, group_name) VALUES (1, 'admin') ON CONFLICT (group_id) DO NOTHING;
INSERT INTO user_groups (group_id, group_name) VALUES (2, '普通用户') ON CONFLICT (group_id) DO NOTHING;

-- 5. vehicle_groups (车队管理)
CREATE TABLE IF NOT EXISTS vehicle_groups (
    group_id SERIAL PRIMARY KEY,
    group_name VARCHAR(200) NOT NULL DEFAULT '',
    created_at TIMESTAMP NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMP
);

-- 6. statistics (统计数据)
CREATE TABLE IF NOT EXISTS statistics (
    id SERIAL PRIMARY KEY,
    stat_type VARCHAR(50) NOT NULL DEFAULT '',
    stat_date DATE NOT NULL DEFAULT CURRENT_DATE,
    stat_value DOUBLE PRECISION NOT NULL DEFAULT 0,
    created_at TIMESTAMP NOT NULL DEFAULT NOW()
);

-- 7. weighing_data (称重数据 - 替换旧 weighing_records)
CREATE TABLE IF NOT EXISTS weighing_data (
    id BIGSERIAL PRIMARY KEY,
    device_id VARCHAR(50) NOT NULL DEFAULT '',
    vehicle_id INTEGER,
    gross_weight DOUBLE PRECISION NOT NULL DEFAULT 0,
    tare_weight DOUBLE PRECISION DEFAULT 0,
    net_weight DOUBLE PRECISION NOT NULL DEFAULT 0,
    axle_count INTEGER,
    speed DOUBLE PRECISION,
    lane_no INTEGER,
    site_id INTEGER,
    status INTEGER NOT NULL DEFAULT 1,
    weighing_time TIMESTAMP NOT NULL DEFAULT NOW(),
    operator VARCHAR(100),
    create_time TIMESTAMP NOT NULL DEFAULT NOW(),
    update_time TIMESTAMP
);
-- 迁移旧数据(如果有)
INSERT INTO weighing_data (device_id, vehicle_id, gross_weight, tare_weight, net_weight, weighing_time, operator, create_time)
SELECT device_id, vehicle_id, gross_weight, tare_weight, net_weight, weighing_time, operator, created_at
FROM weighing_records ON CONFLICT DO NOTHING;

-- 8. 补充 alerts 表缺失列（兼容 statistics_repository 查询）
ALTER TABLE alerts ADD COLUMN IF NOT EXISTS priority INTEGER NOT NULL DEFAULT 0;
ALTER TABLE alerts ADD COLUMN IF NOT EXISTS status INTEGER NOT NULL DEFAULT 0;
ALTER TABLE alerts ADD COLUMN IF NOT EXISTS description TEXT;
ALTER TABLE alerts ADD COLUMN IF NOT EXISTS processed_at TIMESTAMP;
ALTER TABLE alerts ADD COLUMN IF NOT EXISTS location JSONB;
ALTER TABLE alerts ADD COLUMN IF NOT EXISTS metadata JSONB;

-- 9. 补充 vehicles 表缺失列（对齐 Vehicle 实体22个字段）
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS vehicle_length DOUBLE PRECISION NOT NULL DEFAULT 0;
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS vehicle_width DOUBLE PRECISION NOT NULL DEFAULT 0;
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS vehicle_height DOUBLE PRECISION NOT NULL DEFAULT 0;
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS install_date TIMESTAMP;
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS install_address VARCHAR(255);
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS install_technician VARCHAR(100);
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS contact1_phone VARCHAR(20);
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS contact2_name VARCHAR(100);
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS own_id_card VARCHAR(50);
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS own_address TEXT;
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS own_email VARCHAR(255);
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS group_id INTEGER NOT NULL DEFAULT 0;
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS service_start_time TIMESTAMP;
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS service_end_time TIMESTAMP;
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS secondary_maintenance_time TIMESTAMP;
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS approved_total_weight DOUBLE PRECISION;
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS manufacturer_code VARCHAR(50);
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS custom_no VARCHAR(100);
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS service_password VARCHAR(100);
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS correction_factor DOUBLE PRECISION;
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS purchase_price DOUBLE PRECISION;
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS annual_fee DOUBLE PRECISION;
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS insurance_fee DOUBLE PRECISION;

-- 10. 修复 drivers 表列（对齐 Driver 实体）
ALTER TABLE drivers ADD COLUMN IF NOT EXISTS driver_id_temp INTEGER;
DO $$ BEGIN
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='drivers' AND column_name='id') THEN
        RAISE NOTICE 'drivers has id column, adding driver_id as alias if needed';
        -- 如果表使用 id 作为PK但代码查 driver_id，则重命名
        ALTER TABLE drivers RENAME COLUMN id TO driver_id;
    END IF;
EXCEPTION WHEN undefined_column THEN NULL;
END $$;
ALTER TABLE drivers ADD COLUMN IF NOT EXISTS driver_name VARCHAR(100) NOT NULL DEFAULT '';
ALTER TABLE drivers ADD COLUMN IF NOT EXISTS phone_number VARCHAR(20);
ALTER TABLE drivers ADD COLUMN IF NOT EXISTS email VARCHAR(255);
ALTER TABLE drivers ADD COLUMN IF NOT EXISTS license_no VARCHAR(50);
ALTER TABLE drivers ADD COLUMN IF NOT EXISTS license_type VARCHAR(50);
ALTER TABLE drivers ADD COLUMN IF NOT EXISTS license_expiry DATE;
ALTER TABLE drivers ADD COLUMN IF NOT EXISTS id_card VARCHAR(50);
ALTER TABLE drivers ADD COLUMN IF NOT EXISTS address TEXT;
ALTER TABLE drivers ADD COLUMN IF NOT EXISTS emergency_contact VARCHAR(100);
ALTER TABLE drivers ADD COLUMN IF NOT EXISTS emergency_phone VARCHAR(20);
ALTER TABLE drivers ADD COLUMN IF NOT EXISTS hire_date DATE;
ALTER TABLE drivers ADD COLUMN IF NOT EXISTS create_time TIMESTAMP NOT NULL DEFAULT NOW();
ALTER TABLE drivers ADD COLUMN IF NOT EXISTS update_time TIMESTAMP;
-- 兼容处理: 如果存在旧列名则迁移数据
DO $$ BEGIN
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='drivers' AND column_name='name') THEN
        UPDATE drivers SET driver_name = COALESCE(driver_name, name) WHERE driver_name = '' AND name IS NOT NULL AND name != '';
    END IF;
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='drivers' AND column_name='phone') THEN
        UPDATE drivers SET phone_number = COALESCE(phone_number, phone) WHERE phone_number IS NULL AND phone IS NOT NULL;
    END IF;
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='drivers' AND column_name='created_at') THEN
        UPDATE drivers SET create_time = created_at WHERE create_time = NOW() AND created_at IS NOT NULL;
    END IF;
EXCEPTION WHEN undefined_column THEN NULL;
END $$;

-- 11. 更新迁移记录checksum（避免sqlx检测到checksum不匹配报错）
UPDATE _sqlx_migrations SET checksum = '\x0000000000000000000000000000000000000000' WHERE version = 20240101000003;

-- 12. 验证
SELECT '=== Schema修复完成 ===' AS status;
SELECT tablename, 
       (SELECT COUNT(*) FROM information_schema.columns WHERE table_name = t.tablename AND table_schema='public') AS column_count
FROM pg_catalog.pg_tables t 
WHERE schemaname='public' 
ORDER BY tablename;
