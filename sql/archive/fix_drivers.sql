-- Fix drivers table to match deployed binary expectations
ALTER TABLE drivers RENAME COLUMN id TO driver_id;
ALTER TABLE drivers RENAME COLUMN name TO driver_name;
ALTER TABLE drivers RENAME COLUMN phone TO phone_number;

ALTER TABLE drivers
    ADD COLUMN IF NOT EXISTS email VARCHAR(255),
    ADD COLUMN IF NOT EXISTS license_no VARCHAR(50),
    ADD COLUMN IF NOT EXISTS license_type VARCHAR(50),
    ADD COLUMN IF NOT EXISTS license_expiry DATE,
    ADD COLUMN IF NOT EXISTS id_card VARCHAR(50),
    ADD COLUMN IF NOT EXISTS address VARCHAR(255),
    ADD COLUMN IF NOT EXISTS emergency_contact VARCHAR(100),
    ADD COLUMN IF NOT EXISTS emergency_phone VARCHAR(20),
    ADD COLUMN IF NOT EXISTS hire_date DATE;

ALTER TABLE drivers RENAME COLUMN created_at TO create_time;
ALTER TABLE drivers RENAME COLUMN updated_at TO update_time;
