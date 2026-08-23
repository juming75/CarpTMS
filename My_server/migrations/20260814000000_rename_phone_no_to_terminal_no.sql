-- ============================================================
-- 终端字段统一：phone_no → terminal_no
-- 统一使用 JT808/JT1078 标准命名
-- ============================================================

BEGIN;

-- 1. 删除旧的约束和索引
ALTER TABLE vehicle_terminals DROP CONSTRAINT IF EXISTS vehicle_terminals_terminal_no_key;
DROP INDEX IF EXISTS idx_vehicle_terminals_phone_no;
DROP INDEX IF EXISTS idx_vehicle_terminals_terminal_no;
DROP INDEX IF EXISTS vehicle_terminals_terminal_no_key;

-- 2. 重命名列（幂等：仅当 phone_no 存在时执行）
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name = 'vehicle_terminals' AND column_name = 'phone_no') THEN
        ALTER TABLE vehicle_terminals RENAME COLUMN phone_no TO terminal_no;
    END IF;
END $$;

-- 3. 创建新的索引
CREATE INDEX IF NOT EXISTS idx_vehicle_terminals_terminal_no ON vehicle_terminals(terminal_no);
CREATE UNIQUE INDEX IF NOT EXISTS vehicle_terminals_terminal_no_key ON vehicle_terminals(terminal_no);

-- 4. 注释更新
COMMENT ON COLUMN vehicle_terminals.terminal_no IS '终端手机号（JT808帧头BCD编码，唯一身份标识）';

COMMIT;
