-- 紧急修复：departments.parent_department_id 列类型从 TEXT → INTEGER
-- 原因：早期手动建列为 TEXT，后续 ADD IF NOT EXISTS 跳过了类型修正

DO $$
BEGIN
    -- 检查当前列类型
    IF EXISTS (
        SELECT 1 FROM information_schema.columns
        WHERE table_name = 'departments'
          AND column_name = 'parent_department_id'
          AND data_type = 'character varying'  -- TEXT/varchar 类型
    ) THEN
        -- 先清空可能存在的非数字数据
        UPDATE departments SET parent_department_id = NULL WHERE parent_department_id !~ '^[0-9]+$';
        -- 修改列类型
        ALTER TABLE departments ALTER COLUMN parent_department_id TYPE INTEGER
            USING CASE WHEN parent_department_id IS NULL OR trim(parent_department_id) = ''
                       THEN NULL
                       ELSE CAST(parent_department_id AS INTEGER)
                  END;
        RAISE NOTICE 'departments.parent_department_id: TEXT → INTEGER OK';
    ELSIF NOT EXISTS (
        SELECT 1 FROM information_schema.columns
        WHERE table_name = 'departments' AND column_name = 'parent_department_id'
    ) THEN
        -- 列不存在，创建为 INTEGER
        ALTER TABLE departments ADD COLUMN parent_department_id INTEGER;
        RAISE NOTICE 'departments.parent_department_id: created as INTEGER';
    ELSE
        RAISE NOTICE 'departments.parent_department_id: already INTEGER, no change needed';
    END IF;
EXCEPTION WHEN OTHERS THEN
    RAISE NOTICE 'Error fixing parent_department_id: %', SQLERRM;
END $$;

-- 验证结果
SELECT column_name, data_type, is_nullable
FROM information_schema.columns
WHERE table_name = 'departments' AND column_name = 'parent_department_id';
