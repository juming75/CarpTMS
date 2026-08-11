use argon2::password_hash::{PasswordHasher, SaltString};
use argon2::Argon2;
use sqlx::postgres::PgPoolOptions;
use std::env;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let database_url = env::var("DATABASE_URL").unwrap_or_else(|_| {
        "postgres://postgres:Ju!ctyun@192.168.0.146:5432/carptms_db".to_string()
    });
    let username = env::args().nth(1).unwrap_or_else(|| "admin".to_string());
    let password = env::args().nth(2).unwrap_or_else(|| "Ju!ctyun".to_string());

    println!("Connecting to database...");
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect(&database_url)
        .await?;

    println!("Generating Argon2 hash for password '{}'...", password);
    let salt = SaltString::generate(&mut rand::thread_rng());
    let argon2 = Argon2::default();
    let hash = argon2
        .hash_password(password.as_bytes(), &salt)
        .map_err(|e| format!("Hash failed: {}", e))?
        .to_string();

    println!("Hash: {}", hash);

    let result = sqlx::query("UPDATE users SET password_hash = $1 WHERE user_name = $2")
        .bind(&hash)
        .bind(&username)
        .execute(&pool)
        .await?;

    println!("Rows affected: {}", result.rows_affected());

    if result.rows_affected() == 0 {
        println!(
            "No user found with user_name '{}'. Trying user_id=2...",
            username
        );
        let result2 = sqlx::query("UPDATE users SET password_hash = $1 WHERE user_id = 2")
            .bind(&hash)
            .execute(&pool)
            .await?;
        println!("Rows affected (user_id=2): {}", result2.rows_affected());
    }

    println!(
        "Done! Password for '{}' has been reset to '{}'",
        username, password
    );
    Ok(())
}
