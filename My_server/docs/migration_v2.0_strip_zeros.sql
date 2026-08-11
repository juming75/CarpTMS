-- ============================================================
-- CarpTMS 全链路归一化 v2.0 — DB 迁移脚本
-- 用途：将存量的 phone_no/device_id 从补零格式迁移为去零格式
-- 日期：2026-07-03
-- 执行前请备份数据库！
-- ============================================================

-- Step 1: 检查当前数据（验证迁移前数据状态）
SELECT 'BEFORE MIGRATION' as phase;
SELECT phone_no, LENGTH(phone_no) as len FROM vehicle_terminals LIMIT 20;
SELECT device_id, LENGTH(device_id) as len FROM vehicles WHERE device_id IS NOT NULL LIMIT 20;

-- Step 2: 迁移 vehicle_terminals.phone_no（去掉前导零）
UPDATE vehicle_terminals 
SET phone_no = TRIM(LEADING '0' FROM phone_no)
WHERE phone_no LIKE '0%' AND phone_no != '0';

SELECT 'vehicle_terminals migration done' as status;

-- Step 3: 迁移 vehicles.device_id（去掉前导零）
UPDATE vehicles 
SET device_id = TRIM(LEADING '0' FROM device_id) 
WHERE device_id IS NOT NULL AND device_id LIKE '0%' AND device_id != '0';

SELECT 'vehicles migration done' as status;

-- Step 4: 验证迁移后数据
SELECT 'AFTER MIGRATION' as phase;
SELECT phone_no, LENGTH(phone_no) as len FROM vehicle_terminals LIMIT 20;
SELECT device_id, LENGTH(device_id) as len FROM vehicles WHERE device_id IS NOT NULL LIMIT 20;

-- Step 5: 验证无重复（去零后不应有重复phone_no）
SELECT phone_no, COUNT(*) as cnt 
FROM vehicle_terminals 
GROUP BY phone_no 
HAVING COUNT(*) > 1;

-- 如果有重复行输出，说明迁移后发现两条终端有相同的去零phone_no，
-- 需人工检查并决定保留哪一条记录后再执行 Step 6。

-- Step 6: 重建索引（可选，当前已是普通 B-tree 索引）
-- DROP INDEX IF EXISTS idx_vehicle_terminals_phone_no;
-- CREATE INDEX idx_vehicle_terminals_phone_no ON vehicle_terminals(phone_no);

-- Step 7: 更新所有 SQL 查询中的应用层代码已完成：
--   - src/routes/video.rs: TRIM → 等值比较 + strip_leading_zeros
--   - src/routes/vehicles.rs: TRIM → 等值比较 + strip_leading_zeros
--   - src/routes/jt1078_command.rs: TRIM → 等值比较 + strip_leading_zeros
--   - src/init/finalize.rs (8处): TRIM → 等值比较 + strip_leading_zeros
--   - src/infrastructure/message_router/router.rs: TRIM → 等值比较 + strip_leading_zeros
--   - src/video/sip_server.rs: TRIM → 等值比较 + strip_leading_zeros
--   - src/sync/service.rs: 保留 TRIM（INSERT+VALUE 场景参数复用）

SELECT 'Migration complete. Please verify data integrity before proceeding.' as final_status;
