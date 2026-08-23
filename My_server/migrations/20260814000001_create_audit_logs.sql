-- ============================================================
-- 审计日志表（安全与多租户增强）
-- 迁移日期: 2026-08-14
-- ============================================================
-- 注意：旧版 audit_logs 表（production_schema）使用了不同的列结构
-- （action_type / resource_type / old_value / new_value 等）。
-- 本迁移使用 CREATE TABLE IF NOT EXISTS + ALTER TABLE ADD COLUMN IF NOT EXISTS
-- 确保无论旧表是否存在，新列均可用，且不破坏已有数据。
-- ============================================================

-- 1. 新表创建（不存在时才创建）
CREATE TABLE IF NOT EXISTS audit_logs (
    id BIGSERIAL PRIMARY KEY,
    user_id BIGINT,
    username VARCHAR(255),
    tenant_id BIGINT DEFAULT 1,
    action VARCHAR(50) NOT NULL,
    resource VARCHAR(500) NOT NULL,
    method VARCHAR(10) NOT NULL,
    status_code INT,
    ip_address VARCHAR(45),
    request_body JSONB,
    response_time_ms INT,
    created_at TIMESTAMPTZ DEFAULT NOW()
);

-- 2. 安全加固：旧表已存在时补齐新列（幂等，IF NOT EXISTS）
ALTER TABLE audit_logs ADD COLUMN IF NOT EXISTS username VARCHAR(255);
ALTER TABLE audit_logs ADD COLUMN IF NOT EXISTS tenant_id BIGINT DEFAULT 1;
ALTER TABLE audit_logs ADD COLUMN IF NOT EXISTS action VARCHAR(50) NOT NULL DEFAULT '';
ALTER TABLE audit_logs ADD COLUMN IF NOT EXISTS resource VARCHAR(500) NOT NULL DEFAULT '';
ALTER TABLE audit_logs ADD COLUMN IF NOT EXISTS method VARCHAR(10) NOT NULL DEFAULT '';
ALTER TABLE audit_logs ADD COLUMN IF NOT EXISTS status_code INT;
ALTER TABLE audit_logs ADD COLUMN IF NOT EXISTS request_body JSONB;
ALTER TABLE audit_logs ADD COLUMN IF NOT EXISTS response_time_ms INT;

-- 3. 放宽旧版 NOT NULL 约束（旧表 action_type / resource_type 为 NOT NULL，
--    新版审计中间件不填充这两列，需移除约束以免 INSERT 失败）
DO $$
BEGIN
    IF EXISTS (
        SELECT 1 FROM information_schema.columns
        WHERE table_name = 'audit_logs' AND column_name = 'action_type'
    ) THEN
        ALTER TABLE audit_logs ALTER COLUMN action_type DROP NOT NULL;
    END IF;
    IF EXISTS (
        SELECT 1 FROM information_schema.columns
        WHERE table_name = 'audit_logs' AND column_name = 'resource_type'
    ) THEN
        ALTER TABLE audit_logs ALTER COLUMN resource_type DROP NOT NULL;
    END IF;
EXCEPTION WHEN undefined_table THEN NULL;
END $$;

-- 4. 索引（多租户查询与用户审计追溯）
CREATE INDEX IF NOT EXISTS idx_audit_logs_tenant_time ON audit_logs(tenant_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_audit_logs_user_time ON audit_logs(user_id, created_at DESC);
