-- ============================================================
-- 紧急修复脚本: 电信云数据库终端添加失败问题
-- 执行时间: 立即
-- 问题: 1) vehicle_terminals 表结构与实体不匹配
--       2) 终端 78044090363 残留记录导致添加失败
-- ============================================================

-- Step 1: 添加缺失的列（如果不存在）
ALTER TABLE vehicle_terminals ADD COLUMN IF NOT EXISTS registered_at TIMESTAMPTZ;
ALTER TABLE vehicle_terminals ADD COLUMN IF NOT EXISTS last_seen_at TIMESTAMPTZ;

-- Step 2: 添加索引
CREATE INDEX IF NOT EXISTS idx_vehicle_terminals_registered_at ON vehicle_terminals(registered_at);
CREATE INDEX IF NOT EXISTS idx_vehicle_terminals_last_seen_at ON vehicle_terminals(last_seen_at);

-- Step 3: 查看当前终端关联情况（诊断用）
SELECT vt.id, vt.vehicle_id, v.license_plate, vt.terminal_no, vt.is_primary, vt.status
FROM vehicle_terminals vt
JOIN vehicles v ON vt.vehicle_id = v.vehicle_id
WHERE vt.terminal_no = '78044090363';

-- Step 4: 删除终端 78044090363 的残留记录（如果存在）
-- 注意: 这将删除该终端的所有关联记录，请确认后执行
-- DELETE FROM vehicle_terminals WHERE terminal_no = '78044090363';

-- Step 5: 验证修复结果
SELECT count(*) as remaining_terminals FROM vehicle_terminals WHERE terminal_no = '78044090363';
