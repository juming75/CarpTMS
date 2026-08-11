-- ============================================
-- 批量修正 device_id / terminal_no 归一化
-- 生成时间: 2026-06-29 19:52
-- ============================================

BEGIN;

-- 沪BK3367 (vehicle_id=8): JT808-2013 应12位, 实际11位
UPDATE vehicles SET device_id = '014121011049' WHERE vehicle_id = 8;
UPDATE vehicle_terminals SET terminal_no = '014121011049' WHERE vehicle_id = 8;

-- 沪CP5337 (vehicle_id=63): protocol_version=NULL, 按V2011默认12位
UPDATE vehicles SET device_id = '014125015175' WHERE vehicle_id = 63;
UPDATE vehicle_terminals SET terminal_no = '014125015175' WHERE vehicle_id = 63;

-- 沪CP3312 (vehicle_id=64): protocol_version=NULL, 按V2011默认12位
UPDATE vehicles SET device_id = '014125015178' WHERE vehicle_id = 64;
UPDATE vehicle_terminals SET terminal_no = '014125015178' WHERE vehicle_id = 64;

-- 沪A60088D (vehicle_id=65): JT808-2019 应20位, 实际11位
UPDATE vehicles SET device_id = '0000000078044102044' WHERE vehicle_id = 65;
UPDATE vehicle_terminals SET terminal_no = '0000000078044102044' WHERE vehicle_id = 65;

-- 沪A600087 (vehicle_id=66): JT808-2019 应20位, 实际12位
UPDATE vehicles SET device_id = '00000000879081826382' WHERE vehicle_id = 66;
UPDATE vehicle_terminals SET terminal_no = '00000000879081826382' WHERE vehicle_id = 66;

COMMIT;

-- ============================================
-- 验证
-- ============================================
SELECT vehicle_id, license_plate, device_id, LENGTH(device_id) as dev_len, protocol_version,
  CASE 
    WHEN protocol_version = 'JT808-2019' AND LENGTH(device_id) != 20 THEN 'MISMATCH'
    WHEN protocol_version IN ('JT808-2011', 'JT808-2013') AND LENGTH(device_id) != 12 THEN 'MISMATCH'
    WHEN protocol_version IS NULL AND LENGTH(device_id) != 12 THEN 'MISMATCH'
    ELSE 'OK'
  END as status
FROM vehicles ORDER BY vehicle_id;

SELECT vt.vehicle_id, v.license_plate, vt.terminal_no, LENGTH(vt.terminal_no) as tno_len, vt.protocol_version
FROM vehicle_terminals vt LEFT JOIN vehicles v ON vt.vehicle_id = v.vehicle_id
ORDER BY vt.vehicle_id;
