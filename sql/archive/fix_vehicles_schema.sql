-- ================================================================
-- CarpTMS Vehicles Table Schema Fix Migration
-- Fixes mismatch between init_db_batch1.sql (old) and code expectations
-- Idempotent: safe to run multiple times
-- ================================================================

BEGIN;

-- Step 1: Check if vehicles table exists and has old schema
DO $$
DECLARE
    has_plate_no BOOLEAN;
    has_license_plate BOOLEAN;
    has_vehicle_name BOOLEAN;
BEGIN
    SELECT EXISTS(
        SELECT 1 FROM information_schema.columns
        WHERE table_name = 'vehicles' AND column_name = 'plate_no'
    ) INTO has_plate_no;

    SELECT EXISTS(
        SELECT 1 FROM information_schema.columns
        WHERE table_name = 'vehicles' AND column_name = 'license_plate'
    ) INTO has_license_plate;

    SELECT EXISTS(
        SELECT 1 FROM information_schema.columns
        WHERE table_name = 'vehicles' AND column_name = 'vehicle_name'
    ) INTO has_vehicle_name;

    -- If old schema exists (has plate_no but not license_plate), drop and recreate
    IF has_plate_no AND NOT has_license_plate THEN
        RAISE NOTICE 'Old vehicles schema detected (plate_no column found). Dropping and recreating...';
        DROP TABLE IF EXISTS vehicles CASCADE;
    END IF;

    -- If table doesn't exist at all, create it fresh
    IF NOT has_vehicle_name AND NOT has_plate_no THEN
        RAISE NOTICE 'Vehicles table not found. Creating from scratch...';
        DROP TABLE IF EXISTS vehicles CASCADE;
    END IF;
END $$;

-- Step 2: Create vehicles table with full schema (IF NOT EXISTS)
CREATE TABLE IF NOT EXISTS vehicles (
    vehicle_id SERIAL PRIMARY KEY,
    vehicle_name VARCHAR(255) NOT NULL DEFAULT '',
    license_plate VARCHAR(50) NOT NULL DEFAULT '',
    vehicle_type VARCHAR(100) NOT NULL DEFAULT '',
    vehicle_color VARCHAR(50) NOT NULL DEFAULT '',
    vehicle_brand VARCHAR(100) NOT NULL DEFAULT '',
    vehicle_model VARCHAR(100) NOT NULL DEFAULT '',
    engine_no VARCHAR(100) NOT NULL DEFAULT '',
    frame_no VARCHAR(100) NOT NULL DEFAULT '',
    register_date TIMESTAMP NOT NULL DEFAULT NOW(),
    inspection_date TIMESTAMP NOT NULL DEFAULT NOW(),
    insurance_date TIMESTAMP NOT NULL DEFAULT NOW(),
    seating_capacity INTEGER NOT NULL DEFAULT 0,
    load_capacity NUMERIC(10, 2) NOT NULL DEFAULT 0,
    vehicle_length DOUBLE PRECISION NOT NULL DEFAULT 0,
    vehicle_width DOUBLE PRECISION NOT NULL DEFAULT 0,
    vehicle_height DOUBLE PRECISION NOT NULL DEFAULT 0,
    device_id VARCHAR(100),
    terminal_type VARCHAR(100),
    communication_type VARCHAR(100),
    sim_card_no VARCHAR(50),
    install_date TIMESTAMP,
    install_address VARCHAR(255),
    install_technician VARCHAR(100),
    own_no VARCHAR(100),
    own_name VARCHAR(100),
    own_phone VARCHAR(20),
    contact1_phone VARCHAR(20),
    contact2_name VARCHAR(100),
    own_id_card VARCHAR(30),
    own_address VARCHAR(255),
    own_email VARCHAR(100),
    group_id INTEGER NOT NULL DEFAULT 0,
    operation_status SMALLINT NOT NULL DEFAULT 1,
    operation_route TEXT,
    operation_area TEXT,
    operation_company VARCHAR(200),
    service_start_time TIMESTAMP,
    service_end_time TIMESTAMP,
    secondary_maintenance_time TIMESTAMP,
    approved_total_weight DOUBLE PRECISION,
    manufacturer_code VARCHAR(100),
    custom_no VARCHAR(100),
    service_password VARCHAR(100),
    correction_factor DOUBLE PRECISION,
    driver_name VARCHAR(100),
    driver_phone VARCHAR(20),
    driver_license_no VARCHAR(50),
    is_simulation BOOLEAN NOT NULL DEFAULT FALSE,
    simulation_source VARCHAR(50),
    purchase_price DOUBLE PRECISION,
    annual_fee DOUBLE PRECISION,
    insurance_fee DOUBLE PRECISION,
    remark TEXT,
    status SMALLINT NOT NULL DEFAULT 1,
    create_time TIMESTAMP NOT NULL DEFAULT NOW(),
    update_time TIMESTAMP,
    create_user_id INTEGER NOT NULL DEFAULT 1,
    update_user_id INTEGER
);

-- Step 3: Add missing columns to existing table (safe ALTER TABLE)
-- This handles the case where the production schema was partially applied

-- Vehicle dimensions
DO $$ BEGIN
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='vehicle_length') THEN
        ALTER TABLE vehicles ADD COLUMN vehicle_length DOUBLE PRECISION NOT NULL DEFAULT 0;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='vehicle_width') THEN
        ALTER TABLE vehicles ADD COLUMN vehicle_width DOUBLE PRECISION NOT NULL DEFAULT 0;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='vehicle_height') THEN
        ALTER TABLE vehicles ADD COLUMN vehicle_height DOUBLE PRECISION NOT NULL DEFAULT 0;
    END IF;
END $$;

-- Contact info
DO $$ BEGIN
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='contact1_phone') THEN
        ALTER TABLE vehicles ADD COLUMN contact1_phone VARCHAR(20);
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='contact2_name') THEN
        ALTER TABLE vehicles ADD COLUMN contact2_name VARCHAR(100);
    END IF;
END $$;

-- Service/maintenance info
DO $$ BEGIN
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='service_start_time') THEN
        ALTER TABLE vehicles ADD COLUMN service_start_time TIMESTAMP;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='service_end_time') THEN
        ALTER TABLE vehicles ADD COLUMN service_end_time TIMESTAMP;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='secondary_maintenance_time') THEN
        ALTER TABLE vehicles ADD COLUMN secondary_maintenance_time TIMESTAMP;
    END IF;
END $$;

-- Technical specs
DO $$ BEGIN
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='approved_total_weight') THEN
        ALTER TABLE vehicles ADD COLUMN approved_total_weight DOUBLE PRECISION;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='manufacturer_code') THEN
        ALTER TABLE vehicles ADD COLUMN manufacturer_code VARCHAR(100);
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='custom_no') THEN
        ALTER TABLE vehicles ADD COLUMN custom_no VARCHAR(100);
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='service_password') THEN
        ALTER TABLE vehicles ADD COLUMN service_password VARCHAR(100);
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='correction_factor') THEN
        ALTER TABLE vehicles ADD COLUMN correction_factor DOUBLE PRECISION;
    END IF;
END $$;

-- Core columns that might be missing from old schema
DO $$ BEGIN
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='vehicle_name') THEN
        ALTER TABLE vehicles ADD COLUMN vehicle_name VARCHAR(255) NOT NULL DEFAULT '';
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='license_plate') THEN
        ALTER TABLE vehicles ADD COLUMN license_plate VARCHAR(50) NOT NULL DEFAULT '';
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='vehicle_color') THEN
        ALTER TABLE vehicles ADD COLUMN vehicle_color VARCHAR(50) NOT NULL DEFAULT '';
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='vehicle_brand') THEN
        ALTER TABLE vehicles ADD COLUMN vehicle_brand VARCHAR(100) NOT NULL DEFAULT '';
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='vehicle_model') THEN
        ALTER TABLE vehicles ADD COLUMN vehicle_model VARCHAR(100) NOT NULL DEFAULT '';
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='engine_no') THEN
        ALTER TABLE vehicles ADD COLUMN engine_no VARCHAR(100) NOT NULL DEFAULT '';
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='frame_no') THEN
        ALTER TABLE vehicles ADD COLUMN frame_no VARCHAR(100) NOT NULL DEFAULT '';
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='register_date') THEN
        ALTER TABLE vehicles ADD COLUMN register_date TIMESTAMP NOT NULL DEFAULT NOW();
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='inspection_date') THEN
        ALTER TABLE vehicles ADD COLUMN inspection_date TIMESTAMP NOT NULL DEFAULT NOW();
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='insurance_date') THEN
        ALTER TABLE vehicles ADD COLUMN insurance_date TIMESTAMP NOT NULL DEFAULT NOW();
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='seating_capacity') THEN
        ALTER TABLE vehicles ADD COLUMN seating_capacity INTEGER NOT NULL DEFAULT 0;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='load_capacity') THEN
        ALTER TABLE vehicles ADD COLUMN load_capacity NUMERIC(10,2) NOT NULL DEFAULT 0;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='terminal_type') THEN
        ALTER TABLE vehicles ADD COLUMN terminal_type VARCHAR(100);
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='communication_type') THEN
        ALTER TABLE vehicles ADD COLUMN communication_type VARCHAR(100);
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='sim_card_no') THEN
        ALTER TABLE vehicles ADD COLUMN sim_card_no VARCHAR(50);
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='own_no') THEN
        ALTER TABLE vehicles ADD COLUMN own_no VARCHAR(100);
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='own_name') THEN
        ALTER TABLE vehicles ADD COLUMN own_name VARCHAR(100);
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='own_phone') THEN
        ALTER TABLE vehicles ADD COLUMN own_phone VARCHAR(20);
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='operation_status') THEN
        ALTER TABLE vehicles ADD COLUMN operation_status SMALLINT NOT NULL DEFAULT 1;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='operation_route') THEN
        ALTER TABLE vehicles ADD COLUMN operation_route TEXT;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='operation_area') THEN
        ALTER TABLE vehicles ADD COLUMN operation_area TEXT;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='operation_company') THEN
        ALTER TABLE vehicles ADD COLUMN operation_company VARCHAR(200);
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='driver_name') THEN
        ALTER TABLE vehicles ADD COLUMN driver_name VARCHAR(100);
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='driver_phone') THEN
        ALTER TABLE vehicles ADD COLUMN driver_phone VARCHAR(20);
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='driver_license_no') THEN
        ALTER TABLE vehicles ADD COLUMN driver_license_no VARCHAR(50);
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='purchase_price') THEN
        ALTER TABLE vehicles ADD COLUMN purchase_price DOUBLE PRECISION;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='annual_fee') THEN
        ALTER TABLE vehicles ADD COLUMN annual_fee DOUBLE PRECISION;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='insurance_fee') THEN
        ALTER TABLE vehicles ADD COLUMN insurance_fee DOUBLE PRECISION;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='create_user_id') THEN
        ALTER TABLE vehicles ADD COLUMN create_user_id INTEGER NOT NULL DEFAULT 1;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='update_user_id') THEN
        ALTER TABLE vehicles ADD COLUMN update_user_id INTEGER;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='create_time') THEN
        ALTER TABLE vehicles ADD COLUMN create_time TIMESTAMP NOT NULL DEFAULT NOW();
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='update_time') THEN
        ALTER TABLE vehicles ADD COLUMN update_time TIMESTAMP;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='group_id') THEN
        ALTER TABLE vehicles ADD COLUMN group_id INTEGER NOT NULL DEFAULT 0;
    END IF;
END $$;

-- Step 4: Fix data types for existing columns
-- status column: ensure it's integer-compatible (some old schemas use VARCHAR)
DO $$ BEGIN
    -- Fix status column type if it's VARCHAR (old schema)
    IF EXISTS (
        SELECT 1 FROM information_schema.columns
        WHERE table_name='vehicles' AND column_name='status' AND data_type='character varying'
    ) THEN
        ALTER TABLE vehicles ALTER COLUMN status TYPE SMALLINT USING CASE
            WHEN status = 'active' THEN 1
            WHEN status = 'inactive' THEN 0
            ELSE 1
        END;
        ALTER TABLE vehicles ALTER COLUMN status SET DEFAULT 1;
        ALTER TABLE vehicles ALTER COLUMN status SET NOT NULL;
        RAISE NOTICE 'Fixed vehicles.status column type from VARCHAR to SMALLINT';
    END IF;
END $$;

-- Step 5: Add indexes
CREATE INDEX IF NOT EXISTS idx_vehicles_license_plate ON vehicles(license_plate);
CREATE INDEX IF NOT EXISTS idx_vehicles_status ON vehicles(status);
CREATE INDEX IF NOT EXISTS idx_vehicles_group_id ON vehicles(group_id);
CREATE INDEX IF NOT EXISTS idx_vehicles_create_time ON vehicles(create_time);

-- Step 6: Verify the fix
DO $$
DECLARE
    col_count INTEGER;
BEGIN
    SELECT COUNT(*) INTO col_count
    FROM information_schema.columns
    WHERE table_name = 'vehicles';

    RAISE NOTICE 'Vehicles table now has % columns', col_count;

    -- Verify critical columns exist
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='vehicle_name') THEN
        RAISE EXCEPTION 'CRITICAL: vehicle_name column still missing!';
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='license_plate') THEN
        RAISE EXCEPTION 'CRITICAL: license_plate column still missing!';
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicles' AND column_name='create_time') THEN
        RAISE EXCEPTION 'CRITICAL: create_time column still missing!';
    END IF;

    RAISE NOTICE 'Vehicles table schema migration completed successfully!';
END $$;

-- ================================================================
-- Also ensure users table has the correct schema for authentication
-- ================================================================

DO $$ BEGIN
    -- Add user_group_id if missing (old batch1 schema uses group_id)
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='users' AND column_name='user_group_id') THEN
        IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='users' AND column_name='group_id') THEN
            ALTER TABLE users RENAME COLUMN group_id TO user_group_id;
        ELSE
            ALTER TABLE users ADD COLUMN user_group_id INTEGER NOT NULL DEFAULT 1;
        END IF;
    END IF;

    -- Add password_changed_at if missing
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='users' AND column_name='password_changed_at') THEN
        ALTER TABLE users ADD COLUMN password_changed_at TIMESTAMP;
    END IF;

    -- Rename username to user_name if needed (old batch1 schema uses 'username')
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='users' AND column_name='username')
       AND NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='users' AND column_name='user_name') THEN
        ALTER TABLE users RENAME COLUMN username TO user_name;
    END IF;

    -- Rename created_at to create_time if needed
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='users' AND column_name='created_at')
       AND NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='users' AND column_name='create_time') THEN
        ALTER TABLE users RENAME COLUMN created_at TO create_time;
    END IF;

    -- Rename updated_at to update_time if needed
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='users' AND column_name='updated_at')
       AND NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='users' AND column_name='update_time') THEN
        ALTER TABLE users RENAME COLUMN updated_at TO update_time;
    END IF;
END $$;

-- Ensure user_groups table exists
CREATE TABLE IF NOT EXISTS user_groups (
    group_id SERIAL PRIMARY KEY,
    group_name VARCHAR(100) NOT NULL,
    description TEXT,
    permissions TEXT[] DEFAULT '{}',
    create_time TIMESTAMP NOT NULL DEFAULT NOW(),
    update_time TIMESTAMP
);

-- Insert default admin group if not exists
INSERT INTO user_groups (group_id, group_name, description, permissions)
VALUES (1, 'admin', 'system admin', ARRAY['*'])
ON CONFLICT (group_id) DO NOTHING;

-- Ensure admin user exists with correct password hash (for 'admin123')
INSERT INTO users (user_name, password, user_group_id, status, create_time)
VALUES ('admin', '$argon2id$v=19$m=19456,t=2,p=1$mUChLNklEs2KuwRiTTYkEg$inYN9zJ+MjmPmkA4/is2RshD5V0mezudxseosyvpioc', 1, 1, NOW())
ON CONFLICT (user_name) DO UPDATE SET
    user_group_id = EXCLUDED.user_group_id,
    update_time = NOW();

-- ================================================================
-- Ensure vehicle_groups table exists
-- ================================================================
CREATE TABLE IF NOT EXISTS vehicle_groups (
    group_id SERIAL PRIMARY KEY,
    group_name VARCHAR(200) NOT NULL,
    description TEXT,
    parent_group_id INTEGER REFERENCES vehicle_groups(group_id),
    created_by INTEGER,
    created_at TIMESTAMP NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMP
);

-- ================================================================
-- Also create weighing_data table if missing (referenced by delete_vehicle)
-- ================================================================
CREATE TABLE IF NOT EXISTS weighing_data (
    id SERIAL PRIMARY KEY,
    vehicle_id INTEGER,
    gross_weight DOUBLE PRECISION NOT NULL DEFAULT 0,
    tare_weight DOUBLE PRECISION NOT NULL DEFAULT 0,
    net_weight DOUBLE PRECISION NOT NULL DEFAULT 0,
    weighing_time TIMESTAMP NOT NULL DEFAULT NOW(),
    operator VARCHAR(100),
    create_time TIMESTAMP NOT NULL DEFAULT NOW()
);

COMMIT;

SELECT '=== MIGRATION COMPLETE ===' AS status;
SELECT COUNT(*) AS vehicles_column_count FROM information_schema.columns WHERE table_name = 'vehicles';
SELECT column_name, data_type FROM information_schema.columns WHERE table_name = 'vehicles' ORDER BY ordinal_position;
