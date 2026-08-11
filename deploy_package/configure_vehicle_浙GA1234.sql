-- 新增车辆配置：浙GA1234
-- 用途：将浙GA1234车辆关联到终端号20232654673
-- 执行时间：2026-07-16

-- 1. 插入车辆（如果不存在）
INSERT INTO vehicles (
    vehicle_name,
    license_plate,
    vehicle_type,
    vehicle_color,
    vehicle_brand,
    vehicle_model,
    engine_no,
    frame_no,
    register_date,
    inspection_date,
    insurance_date,
    seating_capacity,
    load_capacity,
    device_id,
    terminal_type,
    communication_type,
    sim_card_no,
    protocol_version,
    operation_status,
    status,
    create_time,
    create_user_id
) VALUES (
    '浙GA1234',
    '浙GA1234',
    '货车',
    '',
    '',
    '',
    '',
    '',
    NOW(),
    NOW(),
    NOW(),
    0,
    0,
    '20232654673',
    NULL,
    'TCP',
    '20232654673',
    'JT808-2011',
    1,
    1,
    NOW(),
    1
)
ON CONFLICT (license_plate) DO UPDATE SET
    vehicle_name = EXCLUDED.vehicle_name,
    device_id = EXCLUDED.device_id,
    terminal_type = EXCLUDED.terminal_type,
    communication_type = EXCLUDED.communication_type,
    sim_card_no = EXCLUDED.sim_card_no,
    protocol_version = EXCLUDED.protocol_version,
    update_time = NOW(),
    update_user_id = 1;

-- 2. 插入或更新终端配置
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
    (SELECT vehicle_id FROM vehicles WHERE license_plate = '浙GA1234' LIMIT 1),
    '20232654673',           -- phone_no: 终端手机号（归一化后）
    NULL,                     -- vendor_code: 制造商ID（待设备注册后更新）
    NULL,                     -- terminal_type: 终端型号（待设备注册后更新）
    'TCP',                    -- communication_type: 通信方式
    '20232654673',            -- sim_card_no: SIM卡号（原始值）
    'JT808-2011',             -- protocol_version: 协议版本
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

-- 3. 同步 vehicles 表中的 device_id/sim_card_no（与 vehicle_terminals 保持一致）
UPDATE vehicles SET
    device_id = '20232654673',
    sim_card_no = '20232654673',
    protocol_version = 'JT808-2011'
WHERE license_plate = '浙GA1234';
