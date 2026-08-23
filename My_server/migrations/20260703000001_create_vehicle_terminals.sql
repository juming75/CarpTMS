-- 修复: vehicle_terminals 表缺失导致车辆列表和终端参数下发失败
-- 该表原仅在 init/database.rs 运行时创建，若初始化失败则缺失
-- ============================================================

CREATE TABLE IF NOT EXISTS vehicle_terminals (
    id SERIAL PRIMARY KEY,
    vehicle_id INTEGER NOT NULL REFERENCES vehicles(vehicle_id) ON DELETE CASCADE,
    terminal_no VARCHAR(50) NOT NULL UNIQUE,
    vendor_code VARCHAR(50),
    terminal_type VARCHAR(50),
    communication_type VARCHAR(50),
    sim_card_no VARCHAR(30),
    protocol_version VARCHAR(20),
    install_position VARCHAR(20) DEFAULT '车头',
    is_primary BOOLEAN DEFAULT FALSE,
    status INTEGER DEFAULT 1,
    install_date TIMESTAMPTZ,
    install_address VARCHAR(200),
    install_technician VARCHAR(50),
    remark TEXT,
    create_time TIMESTAMPTZ DEFAULT NOW(),
    update_time TIMESTAMPTZ,
    create_user_id INTEGER DEFAULT 1,
    update_user_id INTEGER
);

-- 兼容旧表：如果存在 phone_no 则重命名为 terminal_no
DO $$ BEGIN
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicle_terminals' AND column_name='phone_no')
       AND NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicle_terminals' AND column_name='terminal_no') THEN
        ALTER TABLE vehicle_terminals RENAME COLUMN phone_no TO terminal_no;
    END IF;
    -- 如果两个都存在，删除 phone_no
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicle_terminals' AND column_name='phone_no')
       AND EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicle_terminals' AND column_name='terminal_no') THEN
        ALTER TABLE vehicle_terminals DROP COLUMN phone_no;
    END IF;
    -- 如果 terminal_no 不存在，补建
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicle_terminals' AND column_name='terminal_no') THEN
        ALTER TABLE vehicle_terminals ADD COLUMN terminal_no VARCHAR(50) NOT NULL DEFAULT '';
        ALTER TABLE vehicle_terminals DROP CONSTRAINT IF EXISTS vehicle_terminals_terminal_no_key;
        ALTER TABLE vehicle_terminals ADD CONSTRAINT vehicle_terminals_terminal_no_key UNIQUE (terminal_no);
    END IF;
EXCEPTION WHEN undefined_table THEN NULL;
END $$;

-- 添加 vendor_code 列（兼容已有表）
ALTER TABLE vehicle_terminals ADD COLUMN IF NOT EXISTS vendor_code VARCHAR(50);

-- 添加 terminal_id 列（制造商序列号）
ALTER TABLE vehicle_terminals ADD COLUMN IF NOT EXISTS terminal_id VARCHAR(50);

-- 创建索引优化查询性能
CREATE INDEX IF NOT EXISTS idx_vehicle_terminals_vehicle_id ON vehicle_terminals(vehicle_id);
CREATE INDEX IF NOT EXISTS idx_vehicle_terminals_terminal_no ON vehicle_terminals(terminal_no);
CREATE INDEX IF NOT EXISTS idx_vehicle_terminals_is_primary ON vehicle_terminals(is_primary) WHERE is_primary = true;
