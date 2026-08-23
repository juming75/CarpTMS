-- ============================================================
-- 车辆表终端字段统一：device_id → terminal_no
-- 统一使用 JT808/JT1078 标准命名
-- ============================================================

BEGIN;

-- 1. 检查是否存在 terminal_no 列，如果不存在则添加
-- 注意：这是为了兼容可能已经存在 terminal_no 的情况

-- 2. 将 device_id 数据复制到 terminal_no（如果 terminal_no 不存在）
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name = 'vehicles' AND column_name = 'terminal_no') THEN
        ALTER TABLE vehicles ADD COLUMN terminal_no VARCHAR(50);
        UPDATE vehicles SET terminal_no = device_id WHERE device_id IS NOT NULL;
    END IF;
END
$$;

-- 3. 注释更新
COMMENT ON COLUMN vehicles.terminal_no IS '终端手机号（JT808帧头BCD编码，唯一身份标识）';

COMMIT;
