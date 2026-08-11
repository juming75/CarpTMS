-- Fix PostgreSQL password for remote authentication
-- This will reset the 'postgres' user password to '123'

-- Step 1: Verify current password (local connection uses trust, no password needed)
SELECT '=== Current postgres user ===' as step;
SELECT usename, 
       CASE 
         WHEN passwd LIKE 'SCRAM-SHA-256$%' THEN 'SCRAM-SHA-256'
         WHEN passwd LIKE 'md5%' THEN 'MD5'
         ELSE 'other'
       END as password_type
FROM pg_shadow 
WHERE usename = 'postgres';

-- Step 2: Reset password to '123' (will be stored as SCRAM-SHA-256 hash)
ALTER USER postgres WITH PASSWORD '123';

-- Step 3: Verify update
SELECT '=== After password reset ===' as step;
SELECT usename, 
       CASE 
         WHEN passwd LIKE 'SCRAM-SHA-256$%' THEN 'SCRAM-SHA-256 (reset OK)'
         ELSE 'other'
       END as new_password_type
FROM pg_shadow 
WHERE usename = 'postgres';

SELECT 'PostgreSQL password reset to 123. Remote auth should work now!' as result;
