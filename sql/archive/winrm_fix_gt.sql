-- Fix script for CarpTMS settings issues
-- Run with: psql -h 183.134.89.103 -p 5432 -U postgres -d carptms_db -f this_file.sql

-- Step 1: Create group_templates table
CREATE TABLE IF NOT EXISTS group_templates (
    template_id SERIAL PRIMARY KEY,
    template_name VARCHAR(100) NOT NULL,
    description TEXT,
    industry VARCHAR(50) NOT NULL DEFAULT 'logistics',
    config JSONB DEFAULT '{}',
    create_time TIMESTAMP WITHOUT TIME ZONE DEFAULT CURRENT_TIMESTAMP,
    update_time TIMESTAMP WITHOUT TIME ZONE,
    created_by INTEGER REFERENCES users(user_id)
);

CREATE INDEX IF NOT EXISTS idx_group_templates_industry ON group_templates(industry);

-- Step 2: Seed default templates
INSERT INTO group_templates (template_name, description, industry, config) VALUES
    ('Standard Logistics', 'Standard logistics company template with basic departments', 'logistics', '{"departments": ["Operations", "Finance", "HR", "IT"], "roles": ["admin", "manager", "operator", "viewer"]}'),
    ('Large Enterprise', 'Large enterprise template with full organizational hierarchy', 'logistics', '{"departments": ["CEO Office", "Operations", "Finance", "HR", "IT", "Legal", "Safety", "Maintenance"], "roles": ["super_admin", "admin", "manager", "supervisor", "operator", "viewer"]}'),
    ('Small Business', 'Small business template with simplified structure', 'logistics', '{"departments": ["Management", "Operations", "Administration"], "roles": ["admin", "operator"]}')
ON CONFLICT DO NOTHING;

-- Step 3: Verify
SELECT 'group_templates' as tbl, count(*) as rows FROM group_templates;
SELECT * FROM group_templates;
