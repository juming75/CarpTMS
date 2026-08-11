-- ============================================
-- Fix 1: Rename database to match project standard
-- Execute on remote server (183.134.89.103)
-- WARNING: Ensure no applications are connected before running!
-- ============================================

-- Step 1: Disconnect all connections
SELECT pg_terminate_backend(pid)
FROM pg_stat_activity
WHERE datname = 'carptms'
  AND pid != pg_backend_pid();

-- Step 2: Rename database (use lowercase as standard)
ALTER DATABASE carptms RENAME TO carptms_db;

-- Step 3: Verify
SELECT datname FROM pg_database WHERE datname = 'carptms_db';

SELECT 'Database renamed successfully: carptms -> carptms_db' as result;
