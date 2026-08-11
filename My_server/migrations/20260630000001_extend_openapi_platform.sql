-- 扩展 OpenAPI 平台表结构，支持一网统管 API 的 MD5 签名认证和自定义推送配置

ALTER TABLE openapi_platforms
ADD COLUMN IF NOT EXISTS app_secret VARCHAR(255) DEFAULT '',
ADD COLUMN IF NOT EXISTS auth_type VARCHAR(50) DEFAULT 'bearer',
ADD COLUMN IF NOT EXISTS push_endpoint VARCHAR(500) DEFAULT '',
ADD COLUMN IF NOT EXISTS event_types TEXT DEFAULT '[]';

-- 创建索引优化查询
CREATE INDEX IF NOT EXISTS idx_openapi_platforms_auth_type ON openapi_platforms(auth_type);

COMMENT ON COLUMN openapi_platforms.app_secret IS '应用密钥，用于MD5签名认证';
COMMENT ON COLUMN openapi_platforms.auth_type IS '认证类型：bearer-标准Bearer认证，md5_signature-MD5签名认证';
COMMENT ON COLUMN openapi_platforms.push_endpoint IS '自定义推送端点URL';
COMMENT ON COLUMN openapi_platforms.event_types IS '订阅的事件类型列表，JSON数组格式';
