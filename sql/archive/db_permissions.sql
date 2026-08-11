-- ============================================================
-- CarpTMS 数据库权限设置脚本
-- 确保 carptms 用户拥有所有必要的表权限
-- ============================================================

-- 切换到 carptms_db 数据库
\c carptms_db;

-- ============================================================
-- 1. 确保 carptms 用户存在
-- ============================================================
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_user WHERE usename = 'carptms') THEN
        CREATE USER carptms WITH PASSWORD 'carptms2026';
    END IF;
END $$;

-- ============================================================
-- 2. 授予 carptms 用户数据库级别权限
-- ============================================================
GRANT CONNECT ON DATABASE carptms_db TO carptms;
GRANT USAGE ON SCHEMA public TO carptms;

-- ============================================================
-- 3. 授予 carptms 用户所有表的权限
-- ============================================================
GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA public TO carptms;
GRANT EXECUTE ON ALL FUNCTIONS IN SCHEMA public TO carptms;
GRANT USAGE ON ALL SEQUENCES IN SCHEMA public TO carptms;

-- ============================================================
-- 4. 设置默认权限（新创建的表自动授予权限）
-- ============================================================
ALTER DEFAULT PRIVILEGES IN SCHEMA public GRANT SELECT, INSERT, UPDATE, DELETE ON TABLES TO carptms;
ALTER DEFAULT PRIVILEGES IN SCHEMA public GRANT EXECUTE ON FUNCTIONS TO carptms;
ALTER DEFAULT PRIVILEGES IN SCHEMA public GRANT USAGE ON SEQUENCES TO carptms;

-- ============================================================
-- 5. 验证 vehicle_terminals 表权限
-- ============================================================
SELECT 
    table_name,
    has_table_privilege('carptms', table_name, 'SELECT') as has_select,
    has_table_privilege('carptms', table_name, 'INSERT') as has_insert,
    has_table_privilege('carptms', table_name, 'UPDATE') as has_update,
    has_table_privilege('carptms', table_name, 'DELETE') as has_delete
FROM information_schema.tables 
WHERE table_schema = 'public' 
  AND table_name IN ('vehicle_terminals', 'vehicles', 'users', 'gps_data', 'alarm_records');

-- ============================================================
-- 6. 如果 vehicle_terminals 表不存在，创建它
-- ============================================================
CREATE TABLE IF NOT EXISTS vehicle_terminals (
    id SERIAL PRIMARY KEY,
    vehicle_id INTEGER NOT NULL REFERENCES vehicles(vehicle_id) ON DELETE CASCADE,
    phone_no VARCHAR(50) NOT NULL UNIQUE,
    vendor_code VARCHAR(50),
    terminal_type VARCHAR(50),
    communication_type VARCHAR(50),
    sim_card_no VARCHAR(30),
    protocol_version VARCHAR(20),
    install_position VARCHAR(20) DEFAULT '车头',
    is_primary BOOLEAN DEFAULT FALSE,
    status SMALLINT DEFAULT 1,
    install_date TIMESTAMPTZ,
    install_address VARCHAR(200),
    install_technician VARCHAR(50),
    remark TEXT,
    create_time TIMESTAMPTZ DEFAULT NOW(),
    update_time TIMESTAMPTZ,
    create_user_id INTEGER DEFAULT 1,
    update_user_id INTEGER
);

-- 创建索引
CREATE INDEX IF NOT EXISTS idx_vehicle_terminals_vehicle_id ON vehicle_terminals(vehicle_id);
CREATE INDEX IF NOT EXISTS idx_vehicle_terminals_phone_no ON vehicle_terminals(phone_no);
CREATE INDEX IF NOT EXISTS idx_vehicle_terminals_is_primary ON vehicle_terminals(is_primary) WHERE is_primary = true;

-- ============================================================
-- 7. 验证查询
-- ============================================================
SELECT 'vehicle_terminals 表权限设置完成' as result;
SELECT count(*) as terminal_count FROM vehicle_terminals;