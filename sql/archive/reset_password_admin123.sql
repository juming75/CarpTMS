-- ============================================
-- 重置 admin 用户密码为 admin123
-- 使用 Argon2id 哈希算法
-- 生成时间: 2026-06-10
-- ============================================

-- 先查看当前状态
SELECT 
    user_id,
    user_name,
    LEFT(password, 50) as current_password_prefix,
    CASE 
        WHEN password LIKE '$argon2id$%' THEN 'Argon2id'
        WHEN password LIKE '$2a$%' OR password LIKE '$2b$%' OR password LIKE '$2y$%' THEN 'bcrypt'
        ELSE 'plaintext/unknown'
    END as hash_type,
    status,
    password_changed_at,
    update_time
FROM users 
WHERE user_name = 'admin';

-- 执行密码重置
UPDATE users 
SET 
    password = '$argon2id$v=19$m=19456,t=2,p=1$mUChLNklEs2KuwRiTTYkEg$inYN9zJ+MjmPmkA4/is2RshD5V0mezudxseosyvpioc',
    password_changed_at = NOW(),
    update_time = NOW()
WHERE user_name = 'admin';

-- 验证更新结果
SELECT 
    user_id,
    user_name,
    LEFT(password, 50) as new_password_prefix,
    'Argon2id' as new_hash_type,
    password_changed_at,
    update_time
FROM users 
WHERE user_name = 'admin';

-- 输出确认信息
SELECT '✅ 密码重置完成！admin 用户的密码已重置为 admin123' as status;
SELECT '现在可以使用 admin / admin123 登录系统' as next_step;
