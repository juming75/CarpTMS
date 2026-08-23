-- ============================================================
-- 多租户支持基础（Phase 8.9）
-- 迁移日期: 2026-08-14
-- ============================================================
-- 创建 tenants 表，并为现有业务表添加 tenant_id 列实现共享 schema 隔离。
-- 所有 ALTER 使用 IF NOT EXISTS 确保幂等。
-- ============================================================

-- 1. 租户表
CREATE TABLE IF NOT EXISTS tenants (
    id BIGSERIAL PRIMARY KEY,
    name VARCHAR(255) NOT NULL,
    plan VARCHAR(20) DEFAULT 'free',
    max_devices INT DEFAULT 100,
    max_streams INT DEFAULT 50,
    settings JSONB DEFAULT '{}',
    created_at TIMESTAMPTZ DEFAULT NOW(),
    updated_at TIMESTAMPTZ DEFAULT NOW()
);

-- 2. 为现有业务表添加 tenant_id 列（默认租户 ID=1）
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS tenant_id BIGINT DEFAULT 1;
ALTER TABLE vehicle_terminals ADD COLUMN IF NOT EXISTS tenant_id BIGINT DEFAULT 1;
ALTER TABLE device_trajectory ADD COLUMN IF NOT EXISTS tenant_id BIGINT DEFAULT 1;
ALTER TABLE vehicle_locations ADD COLUMN IF NOT EXISTS tenant_id BIGINT DEFAULT 1;
ALTER TABLE users ADD COLUMN IF NOT EXISTS tenant_id BIGINT DEFAULT 1;

-- 3. 多租户查询索引
CREATE INDEX IF NOT EXISTS idx_vehicles_tenant ON vehicles(tenant_id);
CREATE INDEX IF NOT EXISTS idx_vehicle_terminals_tenant ON vehicle_terminals(tenant_id);
CREATE INDEX IF NOT EXISTS idx_device_trajectory_tenant ON device_trajectory(tenant_id);

-- 4. 插入默认租户（幂等）
INSERT INTO tenants (id, name, plan) VALUES (1, 'Default Tenant', 'enterprise')
ON CONFLICT (id) DO NOTHING;
