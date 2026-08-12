use sqlx::PgPool;

#[tokio::main]
async fn main() {
    let db_url = std::env::var("DATABASE_URL")
        .expect("DATABASE_URL must be set (e.g. export DATABASE_URL=postgres://user:pass@host:5432/carptms_db)");
    println!("Connecting to database...");

    match PgPool::connect(&db_url).await {
        Ok(pool) => {
            // Show both password columns
            println!("=== Current state of admin user ===");
            let row = sqlx::query_as::<_, (String, String)>(
                "SELECT password, password_hash FROM users WHERE user_name = 'admin'",
            )
            .fetch_one(&pool)
            .await;

            match row {
                Ok((pw, ph)) => {
                    println!("password column     : {}", pw);
                    println!("password_hash column: {}", ph);
                },
                Err(e) => println!("Query error: {:?}", e),
            }

            // The login query uses 'password' column aliased as 'password_hash'
            let new_hash = "$argon2id$v=19$m=19456,t=2,p=1$DR1UDAAx6xTOOeXcLr8IfQ$iQ5+sNdmuwfl2MNZ+11ihYXHPPfyc4nj9Qylx19nPMI";

            println!("\n=== Updating PASSWORD column (the one actually used by login) ===");
            let result = sqlx::query("UPDATE users SET password = $1 WHERE user_name = 'admin'")
                .bind(new_hash)
                .execute(&pool)
                .await;

            match result {
                Ok(r) => {
                    println!("Updated {} rows", r.rows_affected());

                    // Verify
                    let v = sqlx::query_as::<_, (String, String, String)>(
                        "SELECT password, substring(password from 1 for 30), password_hash FROM users WHERE user_name = 'admin'"
                    )
                    .fetch_one(&pool)
                    .await;
                    match v {
                        Ok((full, _prefix, _ph)) => {
                            println!("\nAfter update:");
                            println!("  password column (full): {}", full);
                            println!(
                                "  password starts with $argon2id: {}",
                                full.starts_with("$argon2id")
                            );
                        },
                        Err(e) => println!("Verify error: {:?}", e),
                    }
                },
                Err(e) => println!("Update error: {:?}", e),
            }
        },
        Err(e) => {
            println!("Connection failed: {:?}", e);
            std::process::exit(1);
        },
    }
}
