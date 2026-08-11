-- ============================================================
-- CarpTMS Emergency Schema Fix
-- Applied: 2026-06-16
-- ============================================================

-- 1. Fix vehicles: add all missing columns the deployed binary expects
ALTER TABLE vehicles
    ADD COLUMN IF NOT EXISTS vehicle_length NUMERIC(10, 2) NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS vehicle_width NUMERIC(10, 2) NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS vehicle_height NUMERIC(10, 2) NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS install_date TIMESTAMP,
    ADD COLUMN IF NOT EXISTS install_address VARCHAR(255),
    ADD COLUMN IF NOT EXISTS install_technician VARCHAR(100),
    ADD COLUMN IF NOT EXISTS own_id_card VARCHAR(50),
    ADD COLUMN IF NOT EXISTS own_address VARCHAR(255),
    ADD COLUMN IF NOT EXISTS own_email VARCHAR(255),
    ADD COLUMN IF NOT EXISTS group_id INTEGER NOT NULL DEFAULT 1,
    ADD COLUMN IF NOT EXISTS purchase_price NUMERIC(12, 2),
    ADD COLUMN IF NOT EXISTS annual_fee NUMERIC(12, 2),
    ADD COLUMN IF NOT EXISTS insurance_fee NUMERIC(12, 2);

-- 2. Fix user_groups column names (app queries create_time/update_time, not created_at/updated_at)
ALTER TABLE user_groups
    RENAME COLUMN created_at TO create_time;
ALTER TABLE user_groups
    RENAME COLUMN updated_at TO update_time;

-- 3. Create organizations table (completely missing)
CREATE TABLE IF NOT EXISTS organizations (
    id SERIAL PRIMARY KEY,
    unit_id VARCHAR(50) NOT NULL UNIQUE,
    name VARCHAR(100) NOT NULL,
    type VARCHAR(50) NOT NULL DEFAULT 'company',
    parent_id INTEGER,
    description TEXT,
    contact_person VARCHAR(100),
    contact_phone VARCHAR(20),
    status VARCHAR(20) NOT NULL DEFAULT 'active',
    create_time TIMESTAMP NOT NULL DEFAULT NOW(),
    update_time TIMESTAMP
);

-- Insert a root organization so queries don't fail on empty table
INSERT INTO organizations (unit_id, name, type, description, status)
VALUES ('root', 'Root Organization', 'company', 'System root organization', 'active')
ON CONFLICT (unit_id) DO NOTHING;

-- 4. Fix audit_logs: add action_time if missing (app queries it)
ALTER TABLE audit_logs
    ADD COLUMN IF NOT EXISTS action_time TIMESTAMP;

UPDATE audit_logs SET action_time = COALESCE(
    (SELECT MAX(create_time) FROM audit_logs a2 WHERE a2.id = audit_logs.id),
    NOW()
) WHERE action_time IS NULL;

-- 5. Create report_templates table (used by reports route)
CREATE TABLE IF NOT EXISTS report_templates (
    id SERIAL PRIMARY KEY,
    name VARCHAR(100) NOT NULL,
    description TEXT,
    template_type VARCHAR(50) NOT NULL DEFAULT 'default',
    config JSONB,
    status INTEGER NOT NULL DEFAULT 1,
    create_time TIMESTAMP NOT NULL DEFAULT NOW(),
    update_time TIMESTAMP
);

-- 6. Create vehicle_locations table (used by dashboard/reports)
CREATE TABLE IF NOT EXISTS vehicle_locations (
    id SERIAL PRIMARY KEY,
    vehicle_id INTEGER NOT NULL,
    latitude NUMERIC(10, 6),
    longitude NUMERIC(10, 6),
    speed NUMERIC(10, 2),
    direction NUMERIC(10, 2),
    mileage NUMERIC(12, 2),
    location_time TIMESTAMP,
    create_time TIMESTAMP NOT NULL DEFAULT NOW()
);

-- 7. Add mileage column to vehicles if dashboard queries need it
ALTER TABLE vehicles
    ADD COLUMN IF NOT EXISTS mileage NUMERIC(12, 2);
