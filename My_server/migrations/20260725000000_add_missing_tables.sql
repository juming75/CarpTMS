-- ============================================================
-- 生产部署阻断性问题修复：补充缺失的数据库表
-- 创建时间: 2026-07-25
-- ============================================================

-- ============================================================
-- 1. device_alarms — 设备报警表（service/alarm/service.rs 使用）
-- ============================================================
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM information_schema.tables WHERE table_name = 'device_alarms') THEN
        CREATE TABLE device_alarms (
            id BIGSERIAL PRIMARY KEY,
            device_id VARCHAR(50) NOT NULL,
            phone VARCHAR(20),
            alarm_type VARCHAR(50) NOT NULL DEFAULT '',
            alarm_level INTEGER NOT NULL DEFAULT 0,
            alarm_time TIMESTAMPTZ NOT NULL DEFAULT NOW(),
            location JSONB,
            description TEXT,
            status VARCHAR(20) NOT NULL DEFAULT 'pending',
            handled_by VARCHAR(100),
            handled_at TIMESTAMPTZ,
            created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
            updated_at TIMESTAMPTZ
        );
        CREATE INDEX idx_device_alarms_device_id ON device_alarms(device_id);
        CREATE INDEX idx_device_alarms_status ON device_alarms(status);
        CREATE INDEX idx_device_alarms_alarm_time ON device_alarms(alarm_time DESC);
        RAISE NOTICE 'Created table: device_alarms';
    END IF;
END $$;

-- ============================================================
-- 2. sensor_calibration — 传感器标定表（domain/entities/calibration.rs）
-- ============================================================
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM information_schema.tables WHERE table_name = 'sensor_calibration') THEN
        CREATE TABLE sensor_calibration (
            id SERIAL PRIMARY KEY,
            sensor_no INTEGER NOT NULL,
            vehicle_id INTEGER NOT NULL,
            plate_no VARCHAR(50) NOT NULL DEFAULT '',
            sensor_side VARCHAR(50) NOT NULL DEFAULT '',
            sensor_group INTEGER,
            self_weight INTEGER,
            polynomial_json TEXT,
            linear_segments_json TEXT,
            is_calibrated BOOLEAN NOT NULL DEFAULT FALSE,
            calibration_points TEXT,
            pa_raw BIGINT,
            axle_number INTEGER,
            is_left_wheel BOOLEAN,
            turn_point BIGINT,
            polynomial_order INTEGER,
            r2_score DOUBLE PRECISION,
            rmse DOUBLE PRECISION,
            max_error DOUBLE PRECISION,
            point_count INTEGER,
            rated_total_weight DOUBLE PRECISION,
            tare_weight DOUBLE PRECISION,
            create_time TIMESTAMPTZ NOT NULL DEFAULT NOW(),
            update_time TIMESTAMPTZ
        );
        CREATE INDEX idx_sensor_calibration_vehicle ON sensor_calibration(vehicle_id);
        CREATE INDEX idx_sensor_calibration_sensor ON sensor_calibration(sensor_no);
        RAISE NOTICE 'Created table: sensor_calibration';
    END IF;
END $$;

-- ============================================================
-- 3. calibration_history — 标定历史记录表（domain/entities/calibration.rs）
-- ============================================================
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM information_schema.tables WHERE table_name = 'calibration_history') THEN
        CREATE TABLE calibration_history (
            id SERIAL PRIMARY KEY,
            sensor_no INTEGER NOT NULL,
            vehicle_id INTEGER NOT NULL,
            plate_no VARCHAR(50) NOT NULL DEFAULT '',
            polynomial_json TEXT NOT NULL DEFAULT '',
            polynomial_order INTEGER NOT NULL DEFAULT 0,
            r2_score DOUBLE PRECISION NOT NULL DEFAULT 0,
            rmse DOUBLE PRECISION NOT NULL DEFAULT 0,
            max_error DOUBLE PRECISION NOT NULL DEFAULT 0,
            point_count INTEGER NOT NULL DEFAULT 0,
            operation_type VARCHAR(50) NOT NULL DEFAULT '',
            operation_type_name VARCHAR(100),
            operator VARCHAR(100),
            remark TEXT,
            is_valid BOOLEAN NOT NULL DEFAULT TRUE,
            create_time TIMESTAMPTZ NOT NULL DEFAULT NOW(),
            update_time TIMESTAMPTZ
        );
        CREATE INDEX idx_calibration_history_vehicle ON calibration_history(vehicle_id);
        CREATE INDEX idx_calibration_history_sensor ON calibration_history(sensor_no);
        CREATE INDEX idx_calibration_history_create ON calibration_history(create_time DESC);
        RAISE NOTICE 'Created table: calibration_history';
    END IF;
END $$;

-- ============================================================
-- 4. users 表 — 添加 mfa_enabled 列（middleware/mfa.rs 使用）
-- ============================================================
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM information_schema.tables WHERE table_name = 'users') THEN
        IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name = 'users' AND column_name = 'mfa_enabled') THEN
            ALTER TABLE users ADD COLUMN mfa_enabled BOOLEAN NOT NULL DEFAULT FALSE;
            RAISE NOTICE 'Added column: users.mfa_enabled';
        END IF;
    END IF;
EXCEPTION WHEN undefined_table THEN
    RAISE NOTICE 'Skipped: users table does not exist yet';
END $$;

-- ============================================================
-- 5. liquidation_records — 车辆清算记录表（财务清算/结算）
-- 当前代码中无直接引用，但作为业务域的预防性建表
-- ============================================================
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM information_schema.tables WHERE table_name = 'liquidation_records') THEN
        CREATE TABLE liquidation_records (
            id BIGSERIAL PRIMARY KEY,
            vehicle_id INTEGER NOT NULL,
            order_id BIGINT,
            liquidation_type VARCHAR(50) NOT NULL DEFAULT 'settlement',
            amount DECIMAL(12, 2) NOT NULL DEFAULT 0,
            currency VARCHAR(10) NOT NULL DEFAULT 'CNY',
            liquidation_status VARCHAR(20) NOT NULL DEFAULT 'pending',
            liquidation_date DATE,
            remarks TEXT,
            created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
            updated_at TIMESTAMPTZ
        );
        CREATE INDEX idx_liquidation_vehicle ON liquidation_records(vehicle_id);
        CREATE INDEX idx_liquidation_order ON liquidation_records(order_id);
        CREATE INDEX idx_liquidation_status ON liquidation_records(liquidation_status);
        CREATE INDEX idx_liquidation_date ON liquidation_records(liquidation_date DESC);
        RAISE NOTICE 'Created table: liquidation_records';
    END IF;
END $$;
