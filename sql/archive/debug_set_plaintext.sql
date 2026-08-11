-- Debug: Set plaintext password to isolate the issue
-- Step 1: Show current state
SELECT '=== BEFORE ===' as step;
SELECT user_id, user_name, 
       CASE WHEN password LIKE '$argon2id$%' THEN 'argon2id' ELSE 'other' END as hash_type,
       status
FROM users WHERE user_name='admin';

-- Step 2: Temporarily set to plaintext for testing
UPDATE users 
SET password = 'admin123',
    update_time = NOW()
WHERE user_name = 'admin';

-- Step 3: Verify
SELECT '=== AFTER (plaintext) ===' as step;
SELECT user_id, user_name, password, status, update_time
FROM users WHERE user_name='admin';

SELECT 'Password set to plaintext: admin123. Try login now!' as result;
