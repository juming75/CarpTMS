DROP INDEX IF EXISTS idx_vehicle_terminals_manufacturer_id;

ALTER TABLE vehicle_terminals DROP COLUMN IF EXISTS terminal_model;
ALTER TABLE vehicle_terminals DROP COLUMN IF EXISTS manufacturer_id;