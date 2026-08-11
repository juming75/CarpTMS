-- ============================================================
-- CarpTMS — 无匹配车辆的上报数据暂存表
-- 当 JT808/MQTT 终端上报数据但 phone/device_id 在 vehicles
-- 和 vehicle_terminals 表中均无匹配时，数据写入此表供管理员排查。
-- ============================================================

CREATE TABLE IF NOT EXISTS jt808_unmatched_devices (
    phone VARCHAR(50) PRIMARY KEY,
    latitude DOUBLE PRECISION NOT NULL DEFAULT 0,
    longitude DOUBLE PRECISION NOT NULL DEFAULT 0,
    speed DOUBLE PRECISION NOT NULL DEFAULT 0,
    direction INTEGER NOT NULL DEFAULT 0,
    altitude DOUBLE PRECISION NOT NULL DEFAULT 0,
    alarm_flag BIGINT NOT NULL DEFAULT 0,
    status BIGINT NOT NULL DEFAULT 0,
    timestamp TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    received_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    resolve_status VARCHAR(20) NOT NULL DEFAULT 'pending'
        CHECK (resolve_status IN ('pending', 'resolved', 'ignored')),
    resolve_note TEXT
);

COMMENT ON TABLE jt808_unmatched_devices IS '无车辆匹配的终端上报数据，用于排查设备绑定问题';
COMMENT ON COLUMN jt808_unmatched_devices.resolve_status IS 'pending=待处理, resolved=已绑定, ignored=已忽略';
