-- 修复 organizations 表: 补充缺失列 + 列名对齐
-- 根因: 迁移脚本缺少 parent_id/description/status 列，且 created_at/create_time 命名不一致
-- 发现时间: 2024-06-18 (crash-audit Phase 6b 三重对照)

BEGIN;

-- 1. 添加缺失的列（IF NOT EXISTS 防止重复执行报错）
ALTER TABLE organizations ADD COLUMN IF NOT EXISTS parent_id VARCHAR(50);
ALTER TABLE organizations ADD COLUMN IF NOT EXISTS description TEXT;
ALTER TABLE organizations ADD COLUMN IF NOT EXISTS status VARCHAR(20) NOT NULL DEFAULT 'active';

-- 2. 处理 create_time / created_at 命名不一致
-- PostgreSQL 的 IF NOT EXISTS 对 RENAME 不支持，用 DO BLOCK 容错
DO $$
BEGIN
    -- 如果 create_time 列不存在但 created_at 存在，重命名
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='organizations' AND column_name='created_at')
       AND NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='organizations' AND column_name='create_time') THEN
        ALTER TABLE organizations RENAME COLUMN created_at TO create_time;
    END IF;
END $$;

-- 3. 创建索引优化查询
CREATE INDEX IF NOT EXISTS idx_organizations_type ON organizations(type);
CREATE INDEX IF NOT EXISTS idx_organizations_status ON organizations(status);

COMMIT;
