-- 20260622: Add protocol_version column for terminal protocol selection
-- 终端协议版本: JT808-2011/JT808-2013/JT808-2019/GB28181

BEGIN;

ALTER TABLE vehicles ADD COLUMN IF NOT EXISTS protocol_version VARCHAR(20) DEFAULT 'JT808-2019';

COMMIT;
