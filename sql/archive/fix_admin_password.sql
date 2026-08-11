-- Fix admin user password and status
-- Step 1: Show current status
SELECT '=== BEFORE FIX ===' as step;
SELECT user_id, user_name, password, status FROM users WHERE user_name='admin';

-- Step 2: Update password to Argon2id hash (for 'admin123')
UPDATE users 
SET password = '$argon2id$v=19$m=19456,t=2,p=1$mUChLNklEs2KuwRiTTYkEg$inYN9zJ+MjmPmkA4/is2RshD5V0mezudxseosyvpioc',
    update_time = NOW() 
WHERE user_name = 'admin';

-- Step 3: Enable account (status = 0)
UPDATE users SET status = 0 WHERE user_name = 'admin';

-- Step 4: Verify fix
SELECT '=== AFTER FIX ===' as step;
SELECT 
    user_id,
    user_name,
    LEFT(password, 50) as new_password_prefix,
    CASE 
        WHEN password LIKE '$argon2id$%' THEN 'Argon2id-OK' 
        ELSE 'OTHER' 
    END as hash_format,
    status as new_status,
    CASE 
        WHEN status=0 THEN 'ENABLED' 
        ELSE 'DISABLED' 
    END as status_text,
    update_time 
FROM users WHERE user_name='admin';

SELECT 'FIX COMPLETE - You can now login with admin/admin123' as result;
