-- Add phone column to vehicle_realtime_locations and GPS/online columns to vehicles
-- Fix: keep schema consistent with code INSERT statements and frontend expectations

BEGIN;

-- vehicles 表 GPS/在线状态字段（前端车辆管理、GPS API依赖）
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS latitude DOUBLE PRECISION;
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS longitude DOUBLE PRECISION;
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS speed DOUBLE PRECISION DEFAULT 0;
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS direction INTEGER DEFAULT 0;
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS gps_time TIMESTAMPTZ;
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS online_status VARCHAR(20) DEFAULT 'offline';

-- vehicle_realtime_locations 表 phone 字段（与代码 INSERT 保持一致）
ALTER TABLE vehicle_realtime_locations ADD COLUMN IF NOT EXISTS phone VARCHAR(32);
CREATE INDEX IF NOT EXISTS idx_vehicle_realtime_locations_phone ON vehicle_realtime_locations(phone);

COMMIT;
