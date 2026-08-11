-- 排班表（前端 Scheduling.vue 的 /api/schedules CRUD 后端落库）
-- 幂等设计：IF NOT EXISTS 确保可重复执行

CREATE TABLE IF NOT EXISTS schedules (
    schedule_id SERIAL PRIMARY KEY,
    driver_id INTEGER NOT NULL,
    vehicle_id INTEGER NOT NULL,
    schedule_date DATE NOT NULL,
    shift VARCHAR(20) NOT NULL DEFAULT 'morning',
    start_time VARCHAR(20) NOT NULL DEFAULT '',
    end_time VARCHAR(20) NOT NULL DEFAULT '',
    route TEXT NOT NULL DEFAULT '',
    remark TEXT NOT NULL DEFAULT '',
    status INTEGER NOT NULL DEFAULT 1,
    create_time TIMESTAMP NOT NULL DEFAULT NOW(),
    update_time TIMESTAMP
);

-- 按日期 + 班次查询索引
CREATE INDEX IF NOT EXISTS idx_schedules_date_shift ON schedules(schedule_date, shift);

-- 按司机/车辆查询索引
CREATE INDEX IF NOT EXISTS idx_schedules_driver ON schedules(driver_id);
CREATE INDEX IF NOT EXISTS idx_schedules_vehicle ON schedules(vehicle_id);

-- 同一司机同一天同一班次不允许重复排班（幂等重建时若存在重复历史数据则跳过）
DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint WHERE conname = 'uq_schedule_driver_date_shift'
    ) THEN
        BEGIN
            ALTER TABLE schedules
                ADD CONSTRAINT uq_schedule_driver_date_shift
                UNIQUE (driver_id, schedule_date, shift);
        EXCEPTION WHEN unique_violation THEN
            NULL;
        END;
    END IF;
END $$;
