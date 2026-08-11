-- ============================================================
-- CarpTMS v13 — 将 video_streams 从旧版 schema 迁移到 JT1078 新版
-- 旧版: VARCHAR(50/500)、CHECK constraints、无 channel、stream_url NOT NULL
-- 新版: VARCHAR(128/64)、TEXT、UNIQUE(device_id, channel)、TIMESTAMPTZ
--
-- 安全策略：每条 ALTER 执行前检查 column/constraint 是否存在
-- 幂等设计：可重复执行不会报错
-- ============================================================

-- Step 1: 删除旧的 CHECK 约束（如果存在）
DO $$
BEGIN
    -- 删除 chk_video_status (旧版: 'active','inactive','error')
    IF EXISTS (SELECT 1 FROM information_schema.constraint_column_usage
               WHERE table_name = 'video_streams' AND constraint_name = 'chk_video_status') THEN
        ALTER TABLE video_streams DROP CONSTRAINT chk_video_status;
    END IF;

    -- 删除 chk_video_type (旧版: 'live','playback')
    IF EXISTS (SELECT 1 FROM information_schema.constraint_column_usage
               WHERE table_name = 'video_streams' AND constraint_name = 'chk_video_type') THEN
        ALTER TABLE video_streams DROP CONSTRAINT chk_video_type;
    END IF;
END $$;

-- Step 2: 修改列类型（VARCHAR 宽度和类型变更）
DO $$
BEGIN
    -- stream_id: VARCHAR(50) → VARCHAR(128)
    IF EXISTS (SELECT 1 FROM information_schema.columns
               WHERE table_name = 'video_streams' AND column_name = 'stream_id'
               AND character_maximum_length < 128) THEN
        ALTER TABLE video_streams ALTER COLUMN stream_id TYPE VARCHAR(128);
    END IF;

    -- device_id: VARCHAR(50) → VARCHAR(64)
    IF EXISTS (SELECT 1 FROM information_schema.columns
               WHERE table_name = 'video_streams' AND column_name = 'device_id'
               AND character_maximum_length < 64) THEN
        ALTER TABLE video_streams ALTER COLUMN device_id TYPE VARCHAR(64);
    END IF;

    -- stream_type: VARCHAR(20) → VARCHAR(32)
    IF EXISTS (SELECT 1 FROM information_schema.columns
               WHERE table_name = 'video_streams' AND column_name = 'stream_type'
               AND character_maximum_length < 32) THEN
        ALTER TABLE video_streams ALTER COLUMN stream_type TYPE VARCHAR(32);
    END IF;

    -- status: VARCHAR(20) → VARCHAR(16)
    IF EXISTS (SELECT 1 FROM information_schema.columns
               WHERE table_name = 'video_streams' AND column_name = 'status'
               AND character_maximum_length > 16) THEN
        ALTER TABLE video_streams ALTER COLUMN status TYPE VARCHAR(16);
    END IF;

    -- stream_url: VARCHAR(500) NOT NULL → TEXT (移除 NOT NULL)
    IF EXISTS (SELECT 1 FROM information_schema.columns
               WHERE table_name = 'video_streams' AND column_name = 'stream_url'
               AND data_type = 'character varying') THEN
        -- 先扩大为 TEXT，再移除非空约束
        ALTER TABLE video_streams ALTER COLUMN stream_url TYPE TEXT;
        ALTER TABLE video_streams ALTER COLUMN stream_url DROP NOT NULL;
    END IF;
END $$;

-- Step 3: 添加 channel 列（如果不存在）
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns
                   WHERE table_name = 'video_streams' AND column_name = 'channel') THEN
        ALTER TABLE video_streams ADD COLUMN channel INTEGER DEFAULT 1;
    END IF;
END $$;

-- Step 4: 切换时间戳类型 TIMESTAMP → TIMESTAMPTZ
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM information_schema.columns
               WHERE table_name = 'video_streams' AND column_name = 'created_at'
               AND data_type = 'timestamp without time zone') THEN
        ALTER TABLE video_streams ALTER COLUMN created_at TYPE TIMESTAMPTZ;
    END IF;

    IF EXISTS (SELECT 1 FROM information_schema.columns
               WHERE table_name = 'video_streams' AND column_name = 'updated_at'
               AND data_type = 'timestamp without time zone') THEN
        ALTER TABLE video_streams ALTER COLUMN updated_at TYPE TIMESTAMPTZ;
    END IF;
END $$;

-- Step 5: 删除旧的唯一约束（如果存在）并添加新的 UNIQUE(device_id, channel)
DO $$
BEGIN
    -- 删除可能存在的旧唯一约束（如果之前有 UNIQUE(stream_id) 之类的）
    IF EXISTS (SELECT 1 FROM pg_constraint WHERE conname = 'video_streams_device_id_channel_key') THEN
        ALTER TABLE video_streams DROP CONSTRAINT video_streams_device_id_channel_key;
    END IF;

    -- 添加新的唯一约束
    ALTER TABLE video_streams ADD CONSTRAINT video_streams_device_id_channel_key UNIQUE (device_id, channel);
EXCEPTION
    WHEN duplicate_table THEN
        -- 约束已存在，跳过
        RAISE NOTICE 'Constraint video_streams_device_id_channel_key already exists, skipping.';
END $$;

-- Step 6: 更新现有数据，设置已验证的默认值
UPDATE video_streams
SET channel = 1
WHERE channel IS NULL;

UPDATE video_streams
SET stream_type = 'jt1078'
WHERE stream_type IS NULL OR stream_type = 'live';
