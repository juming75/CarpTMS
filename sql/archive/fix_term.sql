UPDATE vehicles SET device_id = '013060400122' WHERE vehicle_id = 98;
UPDATE vehicle_terminals SET terminal_no = '013060400122' WHERE vehicle_id = 98;
SELECT v.vehicle_id, v.device_id, vt.terminal_no, v.last_gps_time, NOW() as server_now
FROM vehicles v LEFT JOIN vehicle_terminals vt ON v.vehicle_id = vt.vehicle_id
WHERE v.vehicle_id = 98;
