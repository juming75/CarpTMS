-- ============================================================
-- 车辆视频通道字段扩展
-- 添加 video_channel_count (视频通道总数) 和 enabled_channels (启用通道列表)
-- ============================================================

ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS video_channel_count INTEGER NOT NULL DEFAULT 8;
ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS enabled_channels VARCHAR(255);

COMMENT ON COLUMN vehicles.video_channel_count IS '车辆视频通道总数（默认8通道，与三一平台一致）';
COMMENT ON COLUMN vehicles.enabled_channels IS '启用的视频通道列表，逗号分隔，如 "1,2,3,4,5,6,7,8"';
