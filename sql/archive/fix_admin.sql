DELETE FROM users;
INSERT INTO users (user_name, password, full_name, phone_number, email, status, user_group_id)
VALUES ('admin', '$argon2id$v=19$m=19456,t=2,p=1$7ISKUfkUUiNeu0AwzZaWMg$nBDczu5uI3Brzf3+jcyj071XqEYRXtnVv1p8VsOm2Zs', '绯荤粺绠＄悊鍛?, '13800138000', 'admin@carptms.com', 1, 1);
