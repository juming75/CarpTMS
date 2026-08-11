use argon2::password_hash::{PasswordHasher, SaltString};
use argon2::Argon2;

fn main() {
    let password = "admin123";
    let argon2 = Argon2::default();
    let salt = SaltString::generate(&mut rand::thread_rng());
    let hash = argon2.hash_password(password.as_bytes(), &salt).unwrap();
    println!("{}", hash);
}
