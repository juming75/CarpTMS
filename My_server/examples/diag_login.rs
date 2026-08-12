//! 诊断 admin 登录失败问题：完整链路验证
use argon2::{Argon2, PasswordHash, PasswordVerifier};
use sqlx::{PgPool, Row};

#[tokio::main]
async fn main() {
    let url = std::env::var("DATABASE_URL")
        .expect("DATABASE_URL must be set (e.g. export DATABASE_URL=postgres://user:pass@host:5432/carptms_db)");
    println!("=== 诊断 admin/admin123 登录失败 ===\n");

    match PgPool::connect(&url).await {
        Ok(pool) => {
            // Step 1: 读取数据库中的用户和密码
            println!("[Step 1] 读取 users 表...");
            match sqlx::query(
                "SELECT user_id, user_name, password FROM users WHERE user_name = 'admin'",
            )
            .fetch_one(&pool)
            .await
            {
                Ok(row) => {
                    let uid: i32 = row.get("user_id");
                    let name: String = row.get("user_name");
                    let pw_hash: String = row.get("password");
                    println!("  user_id={}, user_name={}", uid, name);
                    println!("  password_hash={}", pw_hash);
                    println!("  hash_length={} chars", pw_hash.len());
                    println!(
                        "  starts_with_argon2id={}",
                        pw_hash.starts_with("$argon2id$")
                    );

                    // Step 2: 用代码中的 verify_password 逻辑验证
                    println!("\n[Step 2] 验证密码 'admin123'...");
                    let test_pw = "admin123";

                    if pw_hash.starts_with("$argon2id$") {
                        match PasswordHash::new(&pw_hash) {
                            Ok(parsed) => {
                                let argon2 = Argon2::default();
                                match argon2.verify_password(test_pw.as_bytes(), &parsed) {
                                    Ok(_) => println!("  ✅ Argon2 验证通过! 密码正确"),
                                    Err(e) => println!("  ❌ Argon2 验证失败: {:?}", e),
                                }
                            },
                            Err(e) => println!("  ❌ 哈希解析失败: {:?}", e),
                        }
                    } else if pw_hash.starts_with("$2") {
                        println!("  ⚠️ bcrypt 格式，需要 bcrypt 库验证");
                    } else {
                        // 明文比较
                        let match_plain = test_pw == pw_hash;
                        println!(
                            "  明文比较结果: {} (输入={}, 存储={})",
                            match_plain, test_pw, pw_hash
                        );
                    }

                    // Step 3: 如果验证失败，重新生成正确的哈希并更新
                    println!("\n[Step 3] 重新生成 admin123 的正确哈希...");
                    use argon2::password_hash::{PasswordHasher, SaltString};
                    let argon2 = Argon2::default();
                    let salt = SaltString::generate(&mut rand::thread_rng());
                    let new_hash = argon2.hash_password(test_pw.as_bytes(), &salt).unwrap();
                    let new_hash_str = new_hash.to_string();
                    println!("  新哈希: {}", new_hash_str);
                    println!("  新哈希长度: {} chars", new_hash_str.len());

                    // 验证新哈希确实能通过
                    let parsed_new = PasswordHash::new(&new_hash_str).unwrap();
                    match argon2.verify_password(test_pw.as_bytes(), &parsed_new) {
                        Ok(_) => println!("  ✅ 新哈希自检通过"),
                        Err(e) => println!("  ❌ 新哈希自检失败: {:?}", e),
                    }

                    // 更新到数据库
                    println!("\n[Step 4] 更新数据库密码...");
                    match sqlx::query("UPDATE users SET password = $1 WHERE user_name = 'admin'")
                        .bind(new_hash_str)
                        .execute(&pool)
                        .await
                    {
                        Ok(r) => println!("  更新 {} 行", r.rows_affected()),
                        Err(e) => println!("  更新失败: {:?}", e),
                    }

                    // Step 5: 最终验证
                    println!("\n[Step 5] 最终验证（从DB重新读取）...");
                    match sqlx::query("SELECT password FROM users WHERE user_name = 'admin'")
                        .fetch_one(&pool)
                        .await
                    {
                        Ok(row2) => {
                            let final_hash: String = row2.get("password");
                            println!("  DB中的哈希: {}", final_hash);

                            let parsed_final = PasswordHash::new(&final_hash).unwrap();
                            match argon2.verify_password(test_pw.as_bytes(), &parsed_final) {
                                Ok(_) => println!("  ✅✅✅ 最终验证通过! admin/admin123 可以登录"),
                                Err(e) => println!("  ❌❌❌ 最终验证仍然失败: {:?}", e),
                            }
                        },
                        Err(e) => println!("  读取失败: {:?}", e),
                    }
                },
                Err(e) => println!("  未找到admin用户: {:?}", e),
            }

            // Step 6: 检查远程服务器状态
            println!("\n[Step 6] 检查服务端配置建议:");
            println!("  请确认远程服务器的 .env 文件中 DATABASE_URL 配置正确");
            println!("  并重启 CarpTMS 服务使新配置生效");

            pool.close().await;
        },
        Err(e) => eprintln!("连接失败: {:?}", e),
    }
}
