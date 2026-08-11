-- ============================================
-- 综合修复 admin 登录问题
-- 修复内容：
--   1. 确保 user_groups 表存在且包含 admin 组
--   2. 确保 users 表存在且列名正确（兼容新旧 schema）
--   3. 重置 admin 密码为 Argon2id 哈希（对应明文 admin123）
--   4. 确保 admin 用户状态正常
-- ============================================

-- 先查看当前 admin 状态
SELECT '=== 修复前状态 ===' as step;
SELECT 
    user_id,
    user_name,
    LEFT(password, 50) as password_prefix,
    CASE 
        WHEN password LIKE '$argon2id$%' THEN 'Argon2id'
        WHEN password LIKE '$2a$%' OR password LIKE '$2b$%' OR password LIKE '$2y$%' THEN 'bcrypt'
        ELSE 'plaintext/unknown'
    END as hash_type,
    status,
    user_group_id,
    password_changed_at
FROM users 
WHERE user_name = 'admin';

-- 1. 确保 user_groups 表存在
CREATE TABLE IF NOT EXISTS user_groups (
    group_id SERIAL PRIMARY KEY,
    group_name VARCHAR(100) NOT NULL,
    description TEXT,
    permissions TEXT[] DEFAULT '{}',
    created_at TIMESTAMP NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMP
);

INSERT INTO user_groups (group_id, group_name, description, permissions)
VALUES (1, 'admin', 'system admin', ARRAY['*'])
ON CONFLICT (group_id) DO NOTHING;

-- 2. Schema 兼容性修复（安全地处理新旧列名）
DO $$
BEGIN
    -- 如果存在旧列名 username 且不存在新列名 user_name，则重命名
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='users' AND column_name='username')
       AND NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='users' AND column_name='user_name') THEN
        ALTER TABLE users RENAME COLUMN username TO user_name;
    END IF;
    
    -- 如果存在旧列名 group_id 且不存在新列名 user_group_id，则重命名
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='users' AND column_name='group_id')
       AND NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='users' AND column_name='user_group_id') THEN
        ALTER TABLE users RENAME COLUMN group_id TO user_group_id;
    END IF;
    
    -- 如果不存在 password_changed_at 列，则添加
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='users' AND column_name='password_changed_at') THEN
        ALTER TABLE users ADD COLUMN password_changed_at TIMESTAMP;
    END IF;
    
    -- 如果存在旧列名 created_at 且不存在 create_time，则重命名
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='users' AND column_name='created_at')
       AND NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='users' AND column_name='create_time') THEN
        ALTER TABLE users RENAME COLUMN created_at TO create_time;
    END IF;
    
    -- 如果存在旧列名 updated_at 且不存在 update_time，则重命名
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='users' AND column_name='updated_at')
       AND NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='users' AND column_name='update_time') THEN
        ALTER TABLE users RENAME COLUMN updated_at TO update_time;
    END IF;
END $$;

-- 3. 重置 admin 密码（Argon2id 哈希，对应明文 admin123）
-- 注意：ON CONFLICT 时强制更新 password，确保密码一定被重置
INSERT INTO users (user_name, password, real_name, email, phone, status, user_group_id, create_time, update_time, password_changed_at)
VALUES (
    'admin',
    '$argon2id$v=19$m=19456,t=2,p=1$mUChLNklEs2KuwRiTTYkEg$inYN9zJ+MjmPmkA4/is2RshD5V0mezudxseosyvpioc',
    '系统管理员',
    'admin@carptms.com',
    '13800138000',
    1,
    1,
    NOW(),
    NOW(),
    NOW()
)
ON CONFLICT (user_name) DO UPDATE SET
    password = EXCLUDED.password,
    real_name = EXCLUDED.real_name,
    email = EXCLUDED.email,
    phone = EXCLUDED.phone,
    status = EXCLUDED.status,
    user_group_id = EXCLUDED.user_group_id,
    update_time = NOW(),
    password_changed_at = NOW();

-- 4. 验证修复结果
SELECT '=== 修复后状态 ===' as step;
SELECT 
    user_id,
    user_name,
    LEFT(password, 50) as password_prefix,
    CASE 
        WHEN password LIKE '$argon2id$%' THEN 'Argon2id-OK'
        WHEN password LIKE '$2a$%' OR password LIKE '$2b$%' OR password LIKE '$2y$%' THEN 'bcrypt'
        ELSE 'plaintext/unknown'
    END as hash_type,
    status,
    user_group_id,
    password_changed_at,
    update_time
FROM users 
WHERE user_name = 'admin';

SELECT '✅ 修复完成。请使用 admin / admin123 重新登录' as result;
