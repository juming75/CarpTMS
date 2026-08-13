ALTER TABLE vehicle_terminals ADD COLUMN IF NOT EXISTS manufacturer_id VARCHAR(50);
ALTER TABLE vehicle_terminals ADD COLUMN IF NOT EXISTS terminal_model VARCHAR(100);

COMMENT ON COLUMN vehicle_terminals.manufacturer_id IS '制造商ID（JT808终端注册必上报）';
COMMENT ON COLUMN vehicle_terminals.terminal_model IS '终端型号（用于协议兼容性处理）';

CREATE INDEX IF NOT EXISTS idx_vehicle_terminals_manufacturer_id 
    ON vehicle_terminals(manufacturer_id);