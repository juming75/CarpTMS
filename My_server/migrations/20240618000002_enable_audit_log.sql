-- ============================================================
-- CarpTMS 等保三级整改 — 审计日志配置（已修改为迁移安全版本）
-- ============================================================
-- 注意：ALTER SYSTEM 命令不能在事务块中执行，因此以下配置需要
-- 在数据库服务器上手动执行（以 postgres 用户运行）:
--
--     psql -U postgres -c "ALTER SYSTEM SET log_statement = 'all';"
--     psql -U postgres -c "ALTER SYSTEM SET logging_collector = 'on';"
--     psql -U postgres -c "ALTER SYSTEM SET log_rotation_age = '30d';"
--     psql -U postgres -c "ALTER SYSTEM SET log_rotation_size = '10MB';"
--     psql -U postgres -c "ALTER SYSTEM SET log_min_duration_statement = '500';"
--     psql -U postgres -c "SELECT pg_reload_conf();"
-- ============================================================

-- 迁移占位：创建审计日志记录表（安全的事务性操作）
CREATE TABLE IF NOT EXISTS audit_log_settings (
    id SERIAL PRIMARY KEY,
    setting_name VARCHAR(100) NOT NULL UNIQUE,
    setting_value VARCHAR(500),
    applied BOOLEAN DEFAULT FALSE,
    created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP,
    updated_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
);

INSERT INTO audit_log_settings (setting_name, setting_value, applied)
VALUES 
    ('log_statement', 'all', FALSE),
    ('logging_collector', 'on', FALSE),
    ('log_rotation_age', '30d', FALSE),
    ('log_rotation_size', '10MB', FALSE),
    ('log_min_duration_statement', '500', FALSE)
ON CONFLICT (setting_name) DO NOTHING;
