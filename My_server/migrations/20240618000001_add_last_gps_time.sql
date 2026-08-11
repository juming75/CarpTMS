-- ============================================================
-- CarpTMS 2.0 — 车辆 GPS 数据同步状态追踪
-- 新增 last_gps_time 字段到 vehicles 表
--
-- 用途：记录车辆最近一次 GPS/北斗定位数据上报时间，
--       用于前端判断 GPS 数据是否已同步上来。
-- ============================================================

DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM information_schema.columns
        WHERE table_name = 'vehicles' AND column_name = 'last_gps_time'
    ) THEN
        ALTER TABLE vehicles ADD COLUMN last_gps_time TIMESTAMP;
        COMMENT ON COLUMN vehicles.last_gps_time IS '最近一次 GPS/北斗定位数据上报时间(NULL=从未上报)';
    END IF;
END $$;
