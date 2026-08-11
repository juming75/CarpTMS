-- Create admin user with DDD schema
INSERT INTO users (id, username, email, password, is_active, created_at, updated_at)
VALUES (
    '00000000-0000-0000-0000-000000000001',
    'admin',
    'admin@carptms.com',
    '$argon2id$v=19$m=19456,t=2,p=1$x4xOQrM2JizaVknB2aUB+Q$otTRSd2h2FIfiCaJLH37oJxHisRmSV3pjHHhavBnvlA',
    true,
    NOW(),
    NOW()
)
ON CONFLICT (username) DO UPDATE SET
    password = '$argon2id$v=19$m=19456,t=2,p=1$x4xOQrM2JizaVknB2aUB+Q$otTRSd2h2FIfiCaJLH37oJxHisRmSV3pjHHhavBnvlA',
    updated_at = NOW();
