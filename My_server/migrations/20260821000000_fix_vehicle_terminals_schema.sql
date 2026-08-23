-- ============================================================
-- 20260821: 修复 vehicle_terminals 表结构与 VehicleTerminal 实体不匹配问题
-- 添加缺失的 registered_at 和 last_seen_at 列
-- 同时清理残留的终端关联记录
-- ============================================================

-- 添加 registered_at 列（终端注册时间）
ALTER TABLE vehicle_terminals ADD COLUMN IF NOT EXISTS registered_at TIMESTAMPTZ;

-- 添加 last_seen_at 列（终端最后在线时间）
ALTER TABLE vehicle_terminals ADD COLUMN IF NOT EXISTS last_seen_at TIMESTAMPTZ;

-- 添加索引优化查询
CREATE INDEX IF NOT EXISTS idx_vehicle_terminals_registered_at ON vehicle_terminals(registered_at);
CREATE INDEX IF NOT EXISTS idx_vehicle_terminals_last_seen_at ON vehicle_terminals(last_seen_at);

-- 清理残留的终端记录（如果存在重复或孤立的记录）
DELETE FROM vehicle_terminals 
WHERE id IN (
    SELECT id FROM (
        SELECT id, ROW_NUMBER() OVER (PARTITION BY terminal_no ORDER BY id DESC) as rn
        FROM vehicle_terminals
    ) sub WHERE rn > 1
);
