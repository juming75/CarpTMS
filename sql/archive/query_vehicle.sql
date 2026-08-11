SELECT vehicle_id, license_plate, device_id, sim_card_no, protocol_version 
FROM vehicles 
WHERE license_plate LIKE '%600087%';

SELECT vehicle_id, terminal_no, sim_card_no 
FROM vehicle_terminals 
WHERE vehicle_id IN (SELECT vehicle_id FROM vehicles WHERE license_plate LIKE '%600087%');