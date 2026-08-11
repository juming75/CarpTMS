-- ============================================
-- 综合修复 admin 登录问题 v2
-- 针对生产环境 schema 缺陷的根治方案
-- ============================================

-- 1. 确保 user_groups 表存在（admin 用户依赖）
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

-- 2. 确保 users 表存在（使用足够宽的 password 列）
CREATE TABLE IF NOT EXISTS users (
    user_id SERIAL PRIMARY KEY,
    user_name VARCHAR(100),
    password VARCHAR(255),
    email VARCHAR(255),
    phone VARCHAR(20),
    user_group_id INTEGER NOT NULL DEFAULT 1,
    status INTEGER NOT NULL DEFAULT 0,
    real_name VARCHAR(100),
    last_login_time TIMESTAMP,
    create_time TIMESTAMP NOT NULL DEFAULT NOW(),
    update_time TIMESTAMP,
    password_changed_at TIMESTAMP
);

-- 3. 如果 password 列太窄（生产迁移默认 VARCHAR(100)），加宽到 255
DO $$
BEGIN
    IF EXISTS (
        SELECT 1 FROM information_schema.columns 
        WHERE table_name='users' AND column_name='password' 
        AND data_type='character varying' AND character_maximum_length < 255
    ) THEN
        ALTER TABLE users ALTER COLUMN password TYPE VARCHAR(255);
        RAISE NOTICE 'password column widened to VARCHAR(255)';
    END IF;
END $$;

-- 4. Schema 兼容性修复（新旧列名转换）
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='users' AND column_name='username')
       AND NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='users' AND column_name='user_name') THEN
        ALTER TABLE users RENAME COLUMN username TO user_name;
    END IF;
    
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='users' AND column_name='group_id')
       AND NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='users' AND column_name='user_group_id') THEN
        ALTER TABLE users RENAME COLUMN group_id TO user_group_id;
    END IF;
    
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='users' AND column_name='password_changed_at') THEN
        ALTER TABLE users ADD COLUMN password_changed_at TIMESTAMP;
    END IF;
    
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='users' AND column_name='created_at')
       AND NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='users' AND column_name='create_time') THEN
        ALTER TABLE users RENAME COLUMN created_at TO create_time;
    END IF;
    
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='users' AND column_name='updated_at')
       AND NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='users' AND column_name='update_time') THEN
        ALTER TABLE users RENAME COLUMN updated_at TO update_time;
    END IF;
END $$;

-- 5. 确保 user_name 有唯一约束（生产迁移遗漏了！）
-- 先清理重复用户，保留 user_id 最小的一条
DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM information_schema.table_constraints 
        WHERE table_name='users' AND constraint_type='UNIQUE' 
        AND constraint_name LIKE '%user_name%'
    ) THEN
        DELETE FROM users a USING users b
        WHERE a.user_id > b.user_id AND a.user_name = b.user_name;
        
        ALTER TABLE users ADD CONSTRAINT users_user_name_unique UNIQUE (user_name);
        RAISE NOTICE 'Added unique constraint on user_name';
    END IF;
END $$;

-- 6. 删除现有 admin（避免任何残留问题），然后重新插入
DELETE FROM users WHERE user_name = 'admin';

INSERT INTO users (
    user_name, password, real_name, email, phone, 
    status, user_group_id, create_time, update_time, password_changed_at
) VALUES (
    'admin',
    '$argon2id$v=19$m=19456,t=2,p=1$mUChLNklEs2KuwRiTTYkEg$inYN9zJ+MjmPmkA4/is2RshD5V0mezudxseosyvpioc',
    '系统管理员',
    'admin@carptms.com',
    '13800138000',
    0,   -- 0 = 启用（代码约定）
    1,   -- admin 用户组
    NOW(),
    NOW(),
    NOW()
);

-- 7. 验证修复结果
SELECT 
    '=== 修复后 admin 状态 ===' as step;

SELECT 
    user_id,
    user_name,
    LEFT(password, 50) as password_prefix,
    CASE 
        WHEN password LIKE '$argon2id$%' THEN 'Argon2id-OK'
        ELSE 'OTHER'
    END as hash_type,
    status,
    CASE WHEN status = 0 THEN 'ENABLED' ELSE 'DISABLED' END as status_text,
    user_group_id,
    password_changed_at
FROM users 
WHERE user_name = 'admin';

SELECT '✅ 修复完成。请使用 admin / admin123 重新登录' as result;
