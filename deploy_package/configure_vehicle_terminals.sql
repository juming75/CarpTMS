-- 配置vehicle_terminals表
-- 用途：将沪A12345车辆关联到终端号78044090363
-- 执行时间：2026-07-06

-- 首先查询沪A12345的vehicle_id
SELECT vehicle_id, license_plate, device_id, sim_card_no
FROM vehicles
WHERE license_plate = '沪A12345'
LIMIT 1;

-- 检查是否已存在终端配置
SELECT * FROM vehicle_terminals
WHERE phone_no = '78044090363' OR sim_card_no = '78044090363';

-- 插入或更新终端配置，并同步主终端信息到 vehicles 表
-- 若车辆不存在则跳过，避免 vehicle_id 为 NULL 导致非空约束冲突
DO $$
DECLARE
    v_vehicle_id BIGINT;
BEGIN
    SELECT vehicle_id INTO v_vehicle_id
    FROM vehicles
    WHERE license_plate = '沪A12345'
    LIMIT 1;

    IF v_vehicle_id IS NULL THEN
        RAISE NOTICE '车辆 沪A12345 不存在，跳过终端 78044090363 配置';
        RETURN;
    END IF;

    -- 插入或更新终端
    INSERT INTO vehicle_terminals (
        vehicle_id,
        phone_no,
        vendor_code,
        terminal_type,
        communication_type,
        sim_card_no,
        protocol_version,
        install_position,
        is_primary,
        status,
        create_time,
        create_user_id
    ) VALUES (
        v_vehicle_id,
        '78044090363',           -- phone_no: 终端手机号（归一化后）
        NULL,                     -- vendor_code: 制造商ID（待设备注册后更新）
        NULL,                     -- terminal_type: 终端型号（待设备注册后更新）
        'TCP',                    -- communication_type: 通信方式
        '78044090363',            -- sim_card_no: SIM卡号（原始值）
        'JT808-2019',             -- protocol_version: 协议版本
        '车头',                   -- install_position: 安装位置
        true,                     -- is_primary: 是否主终端
        1,                        -- status: 状态（1=正常）
        NOW(),                    -- create_time
        1                         -- create_user_id
    )
    ON CONFLICT (phone_no) DO UPDATE SET
        vehicle_id = EXCLUDED.vehicle_id,
        sim_card_no = EXCLUDED.sim_card_no,
        protocol_version = EXCLUDED.protocol_version,
        is_primary = EXCLUDED.is_primary,
        status = EXCLUDED.status,
        update_time = NOW(),
        update_user_id = 1;

    -- 同步主终端信息到 vehicles 表，保证车辆维度和终端维度一致
    UPDATE vehicles SET
        device_id = '78044090363',
        terminal_type = NULL,
        communication_type = 'TCP',
        sim_card_no = '78044090363',
        protocol_version = 'JT808-2019',
        update_time = NOW()
    WHERE vehicle_id = v_vehicle_id;
END $$;

-- 验证插入结果
SELECT
    vt.id,
    vt.vehicle_id,
    v.license_plate,
    vt.phone_no,
    vt.sim_card_no,
    vt.protocol_version,
    vt.is_primary,
    vt.status,
    vt.create_time
FROM vehicle_terminals vt
JOIN vehicles v ON vt.vehicle_id = v.vehicle_id
WHERE vt.phone_no = '78044090363'
LIMIT 1;

-- 创建索引（如果不存在）
CREATE INDEX IF NOT EXISTS idx_vehicle_terminals_phone_no ON vehicle_terminals(phone_no);
CREATE INDEX IF NOT EXISTS idx_vehicle_terminals_sim_card ON vehicle_terminals(sim_card_no) WHERE sim_card_no IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_vehicle_terminals_vehicle_id ON vehicle_terminals(vehicle_id);

-- 查询所有终端配置（用于验证）
SELECT
    vt.vehicle_id,
    v.license_plate,
    v.device_id,
    v.sim_card_no AS vehicle_sim_card_no,
    vt.phone_no,
    vt.sim_card_no AS terminal_sim_card_no,
    vt.protocol_version,
    vt.is_primary,
    vt.status,
    vt.create_time
FROM vehicle_terminals vt
JOIN vehicles v ON vt.vehicle_id = v.vehicle_id
ORDER BY vt.create_time DESC
LIMIT 20;
