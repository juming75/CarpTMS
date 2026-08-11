//! 生成密码哈希值的工具
use argon2::{
    password_hash::{PasswordHasher, SaltString},
    Argon2,
};

fn main() {
    let passwords = vec!["admin123", "123", "admin"];

    for pwd in passwords {
        let salt = SaltString::generate(&mut rand::thread_rng());
        let argon2 = Argon2::default();
        match argon2.hash_password(pwd.as_bytes(), &salt) {
            Ok(hash) => {
                println!("密码 '{}' 的 Argon2id 哈希:", pwd);
                println!("{}", hash);
                println!();
            },
            Err(e) => {
                eprintln!("生成 '{}' 的哈希失败: {}", pwd, e);
            },
        }
    }
}
