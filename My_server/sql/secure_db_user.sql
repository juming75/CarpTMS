-- ============================================================
-- CarpTMS P0-4: 生产数据库应用账户加固脚本
-- ============================================================
-- 目标：将现有 postgres 超级用户替换为 carptms_app 专用账户
--       撤销 DROP/TRUNCATE 等危险权限
-- 执行方式：psql -U postgres -d carptms_db -f secure_db_user.sql
-- ============================================================

-- Step 0: 安全检查 — 先列出当前权限
\echo '=== 当前 postgres 角色的权限 ==='
SELECT rolname, rolsuper, rolcreatedb, rolcreaterole, rolcanlogin
FROM pg_roles WHERE rolname = 'postgres';

\echo ''
\echo '=== 开始加固 ==='
\echo ''

-- Step 1: 创建 carptms_app 专用应用账户
--        如果已存在则跳过（仅输出提示）
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'carptms_app') THEN
        CREATE ROLE carptms_app WITH LOGIN PASSWORD 'CHANGE_THIS_PASSWORD' CONNECTION LIMIT 50;
        RAISE NOTICE 'carptms_app 角色已创建';
    ELSE
        RAISE NOTICE 'carptms_app 角色已存在，跳过创建';
    END IF;
END
$$;

-- Step 2: 只授予必要的 CRUD 权限（不包含 DROP/TRUNCATE/CREATE）
\echo '授予 carptms_app 必要权限...'

GRANT CONNECT ON DATABASE carptms_db TO carptms_app;

-- 为所有现有表授予 CRUD（不包括 DDL 权限）
DO $$
DECLARE
    r RECORD;
BEGIN
    FOR r IN (SELECT tablename FROM pg_tables WHERE schemaname = 'public') LOOP
        EXECUTE format('GRANT SELECT, INSERT, UPDATE, DELETE ON TABLE %I TO carptms_app', r.tablename);
    END LOOP;
END
$$;

-- 授予序列使用权限（SERIAL 列需要）
DO $$
DECLARE
    r RECORD;
BEGIN
    FOR r IN (SELECT sequencename FROM pg_sequences WHERE schemaname = 'public') LOOP
        EXECUTE format('GRANT USAGE, SELECT ON SEQUENCE %I TO carptms_app', r.sequencename);
    END LOOP;
END
$$;

-- Step 3: 为未来新建的表设置默认权限
ALTER DEFAULT PRIVILEGES IN SCHEMA public
    GRANT SELECT, INSERT, UPDATE, DELETE ON TABLES TO carptms_app;
ALTER DEFAULT PRIVILEGES IN SCHEMA public
    GRANT USAGE, SELECT ON SEQUENCES TO carptms_app;

-- Step 4: 验证 — carptms_app 没有 DROP 权限
\echo ''
\echo '=== 验证 carptms_app 权限 ==='
SELECT 
    table_schema,
    table_name,
    privilege_type
FROM information_schema.table_privileges
WHERE grantee = 'carptms_app'
  AND privilege_type IN ('DROP', 'TRUNCATE', 'REFERENCES', 'TRIGGER')
LIMIT 5;

-- 如果没有结果表示 ✅ 安全

\echo ''
\echo '=== 建议的下一步操作 ==='
\echo '1. 将 CHANGE_THIS_PASSWORD 替换为强密码:'
\echo '   ALTER ROLE carptms_app WITH PASSWORD ''YourStrongPassword123!!'';'
\echo ''
\echo '2. 更新应用的 DATABASE_URL (在 .env.production 中):'
\echo '   从: postgres://postgres:OLD_PASS@host:5432/carptms_db'
\echo '   到: postgres://carptms_app:YourStrongPassword123!!@host:5432/carptms_db'
\echo ''
\echo '3. 如果确认 carptms_app 工作正常，可撤销 postgres 超级用户远程登录:'
\echo '   编辑 pg_hba.conf，将 postgres 的 host 行改为 local only 或删除'
\echo ''
\echo '4. 执行后重启 CarpTMS 服务: nssm restart CarpTMS'
\echo ''

-- 完成
\echo '=== 加固脚本执行完成 ==='
