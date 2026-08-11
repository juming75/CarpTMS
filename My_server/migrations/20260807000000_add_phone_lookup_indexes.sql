-- ============================================================
-- CarpTMS — 优化手机号/终端号查询性能
-- 消除 ltrim() 全表扫描，改用生成列 + B-tree 索引
--
-- 背景：代码中大量使用 ltrim(terminal_no, '0') / ltrim(sim_card_no, '0')
-- 进行手机号匹配，导致每次查询全表扫描。
-- 本迁移添加生成列自动维护去零后的值，并建立索引实现 O(log n) 查找。
--
-- 安全策略：所有 ALTER 均使用 IF NOT EXISTS 幂等设计
-- ============================================================

-- ============================================================
-- 1. 确保 terminal_no 列存在（历史手动添加，现纳入 migration 管理）
-- ============================================================
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS terminal_no VARCHAR(100);
ALTER TABLE vehicle_terminals ADD COLUMN IF NOT EXISTS terminal_no VARCHAR(100);

-- ============================================================
-- 2. vehicles 表：添加生成列
-- terminal_no_stripped: 去除前导零
-- sim_card_no_stripped: 去除连字符、空格和前导零（兼容多种 SIM 卡号格式）
-- ============================================================
DO $$
BEGIN
    -- terminal_no_stripped
    IF NOT EXISTS (
        SELECT 1 FROM information_schema.columns
        WHERE table_name = 'vehicles' AND column_name = 'terminal_no_stripped'
    ) THEN
        ALTER TABLE vehicles ADD COLUMN terminal_no_stripped VARCHAR(100)
            GENERATED ALWAYS AS (ltrim(terminal_no, '0')) STORED;
    END IF;

    -- sim_card_no_stripped
    IF NOT EXISTS (
        SELECT 1 FROM information_schema.columns
        WHERE table_name = 'vehicles' AND column_name = 'sim_card_no_stripped'
    ) THEN
        ALTER TABLE vehicles ADD COLUMN sim_card_no_stripped VARCHAR(50)
            GENERATED ALWAYS AS (ltrim(REPLACE(REPLACE(sim_card_no, '-', ''), ' ', ''), '0')) STORED;
    END IF;
END $$;

-- ============================================================
-- 3. vehicle_terminals 表：添加生成列
-- ============================================================
DO $$
BEGIN
    -- terminal_no_stripped
    IF NOT EXISTS (
        SELECT 1 FROM information_schema.columns
        WHERE table_name = 'vehicle_terminals' AND column_name = 'terminal_no_stripped'
    ) THEN
        ALTER TABLE vehicle_terminals ADD COLUMN terminal_no_stripped VARCHAR(100)
            GENERATED ALWAYS AS (ltrim(terminal_no, '0')) STORED;
    END IF;

    -- sim_card_no_stripped
    IF NOT EXISTS (
        SELECT 1 FROM information_schema.columns
        WHERE table_name = 'vehicle_terminals' AND column_name = 'sim_card_no_stripped'
    ) THEN
        ALTER TABLE vehicle_terminals ADD COLUMN sim_card_no_stripped VARCHAR(30)
            GENERATED ALWAYS AS (ltrim(REPLACE(REPLACE(sim_card_no, '-', ''), ' ', ''), '0')) STORED;
    END IF;
END $$;

-- ============================================================
-- 4. 创建索引（使用 IF NOT EXISTS 幂等）
-- ============================================================
-- vehicles 表索引
CREATE INDEX IF NOT EXISTS idx_vehicles_terminal_no_stripped ON vehicles(terminal_no_stripped);
CREATE INDEX IF NOT EXISTS idx_vehicles_sim_card_no_stripped ON vehicles(sim_card_no_stripped);

-- vehicle_terminals 表索引
CREATE INDEX IF NOT EXISTS idx_vehicle_terminals_terminal_no_stripped ON vehicle_terminals(terminal_no_stripped);
CREATE INDEX IF NOT EXISTS idx_vehicle_terminals_sim_card_no_stripped ON vehicle_terminals(sim_card_no_stripped);
