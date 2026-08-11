//! 安全的幂等管理员初始化 — 从环境变量读取凭据，使用 ON CONFLICT 避免重复插入
//!
//! 使用方式：
//!   set DATABASE_URL=postgres://user:pass@host:5432/carptms_db
//!   set ADMIN_PASSWORD=admin123
//!   cargo run --example safe_init_admin

use sqlx::PgPool;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let db_url = std::env::var("DATABASE_URL").expect("DATABASE_URL must be set");
    let admin_pwd = std::env::var("ADMIN_PASSWORD").unwrap_or_else(|_| "admin123".to_string());

    let pool = PgPool::connect(&db_url).await?;
    println!("Connected to database");

    // 使用 ON CONFLICT 确保幂等，不会重复插入或删除已有数据
    sqlx::query(
        "INSERT INTO user_groups (group_id, group_name, description)
         VALUES (1, 'admin', '系统管理员组')
         ON CONFLICT (group_id) DO NOTHING",
    )
    .execute(&pool)
    .await?;
    println!("User group 'admin' ensured");

    // 使用 carptms 的 hash_password 生成 Argon2 哈希
    use argon2::password_hash::{PasswordHasher, SaltString};
    use argon2::Argon2;
    let salt = SaltString::generate(&mut rand::thread_rng());
    let hash = Argon2::default()
        .hash_password(admin_pwd.as_bytes(), &salt)
        .map_err(|e| format!("hash failed: {}", e))?
        .to_string();

    sqlx::query(
        "INSERT INTO users (user_name, password, full_name, user_group_id, status)
         VALUES ('admin', $1, '系统管理员', 1, 1)
         ON CONFLICT (user_name) DO UPDATE SET password = $1, status = 1",
    )
    .bind(&hash)
    .execute(&pool)
    .await?;

    println!("Admin user ensured (password updated if exists)");
    println!("Done — no tables were dropped, no data was deleted.");
    Ok(())
}
