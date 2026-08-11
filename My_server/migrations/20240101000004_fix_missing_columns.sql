-- CarpTMS 崩溃风险修复 V2：补全 departments / organizations / vehicle_groups 缺失列
-- 兼容：已运行 V1 的数据库（handle duplicate columns with DROP IF EXISTS）
-- 在 rust 启动迁移时自动执行（sqlx::migrate!）

BEGIN;

-- ============================================================
-- 1. DEPARTMENTS 补列
-- ============================================================
ALTER TABLE departments ADD COLUMN IF NOT EXISTS parent_department_id INTEGER;
ALTER TABLE departments ADD COLUMN IF NOT EXISTS description TEXT;

-- 主键列重命名 id → department_id
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='departments' AND column_name='id')
       AND NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='departments' AND column_name='department_id') THEN
        ALTER TABLE departments RENAME COLUMN id TO department_id;
    END IF;
END $$;

-- 时间列重命名 created_at → create_time
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='departments' AND column_name='created_at')
       AND NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='departments' AND column_name='create_time') THEN
        ALTER TABLE departments RENAME COLUMN created_at TO create_time;
    END IF;
END $$;

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='departments' AND column_name='updated_at')
       AND NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='departments' AND column_name='update_time') THEN
        ALTER TABLE departments RENAME COLUMN updated_at TO update_time;
    END IF;
END $$;

-- 清理重复列
ALTER TABLE departments DROP COLUMN IF EXISTS parent_id;
ALTER TABLE departments DROP COLUMN IF EXISTS id;

-- ============================================================
-- 2. ORGANIZATIONS 补列
-- ============================================================
ALTER TABLE organizations ADD COLUMN IF NOT EXISTS parent_id VARCHAR(50);
ALTER TABLE organizations ADD COLUMN IF NOT EXISTS description TEXT;

-- 如果 status 列已存在但类型为 INTEGER，转为 VARCHAR
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM information_schema.columns
               WHERE table_name='organizations' AND column_name='status' AND data_type='integer') THEN
        EXECUTE 'ALTER TABLE organizations ALTER COLUMN status TYPE VARCHAR(20) USING CASE WHEN status::integer = 1 THEN ''active'' WHEN status::integer = 0 THEN ''inactive'' ELSE ''active'' END';
    ELSIF NOT EXISTS (SELECT 1 FROM information_schema.columns
                      WHERE table_name='organizations' AND column_name='status') THEN
        ALTER TABLE organizations ADD COLUMN status VARCHAR(20) NOT NULL DEFAULT 'active';
    END IF;
END $$;

-- 时间列重命名 created_at → create_time
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='organizations' AND column_name='created_at')
       AND NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='organizations' AND column_name='create_time') THEN
        ALTER TABLE organizations RENAME COLUMN created_at TO create_time;
    END IF;
END $$;

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='organizations' AND column_name='updated_at')
       AND NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='organizations' AND column_name='update_time') THEN
        ALTER TABLE organizations RENAME COLUMN updated_at TO update_time;
    END IF;
END $$;

-- 清理重复列
ALTER TABLE organizations DROP COLUMN IF EXISTS parent_unit_id;
ALTER TABLE organizations DROP COLUMN IF EXISTS created_at;
ALTER TABLE organizations DROP COLUMN IF EXISTS updated_at;

-- ============================================================
-- 3. VEHICLE_GROUPS 补列
-- ============================================================
ALTER TABLE vehicle_groups ADD COLUMN IF NOT EXISTS parent_id INTEGER;
ALTER TABLE vehicle_groups ADD COLUMN IF NOT EXISTS description TEXT;

-- 时间列重命名 created_at → create_time
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicle_groups' AND column_name='created_at')
       AND NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicle_groups' AND column_name='create_time') THEN
        ALTER TABLE vehicle_groups RENAME COLUMN created_at TO create_time;
    END IF;
END $$;

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicle_groups' AND column_name='updated_at')
       AND NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='vehicle_groups' AND column_name='update_time') THEN
        ALTER TABLE vehicle_groups RENAME COLUMN updated_at TO update_time;
    END IF;
END $$;

-- 清理重复列
ALTER TABLE vehicle_groups DROP COLUMN IF EXISTS parent_group_id;
ALTER TABLE vehicle_groups DROP COLUMN IF EXISTS created_at;
ALTER TABLE vehicle_groups DROP COLUMN IF EXISTS updated_at;

COMMIT;
