-- 20260817000001_vehicles_add_gps_online_fields.sql
-- 修复历史遗留 schema 缺失字段，消除 WriteSide 批量 SQL 失败：
--   vehicles 缺：latitude / longitude / speed / direction / online_status
--   drivers 缺：online_status / last_gps_time
--   vehicle_locations 误建 UNIQUE(vehicle_id) 约束，导致一辆车只能存一条历史 GPS，
--                  与 WriteSide INSERT 冲突（duplicate key 错误）
--
-- 幂等：所有 ADD COLUMN 均 IF NOT EXISTS；DROP CONSTRAINT IF EXISTS

BEGIN;

-- ========== vehicles 补齐 ==========
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS latitude  DOUBLE PRECISION;
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS longitude DOUBLE PRECISION;
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS speed     DOUBLE PRECISION DEFAULT 0;
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS direction INTEGER DEFAULT 0;
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS online_status VARCHAR(20) DEFAULT 'offline';

-- 索引：online_status 用于实时过滤在线车辆
CREATE INDEX IF NOT EXISTS idx_vehicles_online_status ON vehicles(online_status);

-- ========== drivers 补齐 ==========
ALTER TABLE drivers ADD COLUMN IF NOT EXISTS online_status    VARCHAR(20) DEFAULT 'offline';
ALTER TABLE drivers ADD COLUMN IF NOT EXISTS last_gps_time    TIMESTAMP WITHOUT TIME ZONE;

-- ========== vehicle_locations 拆约束 ==========
-- 历史 GPS 表本应按时间追加，每车多条；原 UNIQUE(vehicle_id) 是误建。
-- 顺序说明：PG 中 unique constraint 会建同名索引，先删约束，索引随之消失；
--           直接 DROP INDEX 会因 "constraint requires it" 失败。
ALTER TABLE vehicle_locations DROP CONSTRAINT IF EXISTS uq_vehicle_location;
ALTER TABLE vehicle_locations DROP CONSTRAINT IF EXISTS vehicle_locations_vehicle_id_key;

COMMIT;

-- 验证（可选，仅打印信息，不影响迁移结果）
SELECT 'vehicles columns' AS check,
       string_agg(column_name, ', ' ORDER BY ordinal_position) AS cols
  FROM information_schema.columns
 WHERE table_name = 'vehicles' AND table_schema = 'public'
   AND column_name IN ('latitude','longitude','speed','direction','online_status');
