//! /! Secret Manager Benchmark Tests
//!
//! Provides benchmark tests for secret manager and key rotation

#[cfg(test)]
pub mod benchmarks {
    use carptms::config::secret_manager::{
        KeyRotationConfig, SecretManager, SecretType, SecretVersion,
    };
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    fn create_test_secret_manager() -> SecretManager {
        SecretManager::new().expect("Failed to create secret manager")
    }

    #[test]
    fn bench_secret_manager_creation() {
        let start = Instant::now();
        for _ in 0..1000 {
            let _manager = SecretManager::new().expect("Failed to create");
        }
        let elapsed = start.elapsed();
        println!("Secret manager creation (1000 iterations): {:?}", elapsed);
        assert!(elapsed < Duration::from_secs(5));
    }

    #[test]
    fn bench_key_generation() {
        let start = Instant::now();
        for _ in 0..100 {
            let _key = SecretManager::generate_secure_key(32).expect("Failed to generate key");
        }
        let elapsed = start.elapsed();
        println!("Secure key generation 32B (100 iterations): {:?}", elapsed);
        assert!(elapsed < Duration::from_secs(2));
    }

    #[test]
    fn bench_key_generation_long() {
        let start = Instant::now();
        for _ in 0..100 {
            let _key = SecretManager::generate_secure_key(64).expect("Failed to generate key");
        }
        let elapsed = start.elapsed();
        println!("Secure key generation 64B (100 iterations): {:?}", elapsed);
        assert!(elapsed < Duration::from_secs(2));
    }

    #[test]
    fn bench_secret_rotation() {
        let manager = create_test_secret_manager();
        let start = Instant::now();
        for _ in 0..50 {
            let _version = manager
                .rotate_secret(SecretType::JwtSecret)
                .expect("Failed to rotate");
        }
        let elapsed = start.elapsed();
        println!("Secret rotation (50 iterations): {:?}", elapsed);
        assert!(elapsed < Duration::from_secs(5));
    }

    #[test]
    fn bench_get_active_secret() {
        let manager = create_test_secret_manager();
        let start = Instant::now();
        for _ in 0..1000 {
            let _secret = manager.get_active_secret(SecretType::JwtSecret);
        }
        let elapsed = start.elapsed();
        println!("Get active secret (1000 iterations): {:?}", elapsed);
        assert!(elapsed < Duration::from_secs(3));
    }

    #[test]
    fn bench_get_all_valid_secrets() {
        let manager = create_test_secret_manager();
        let start = Instant::now();
        for _ in 0..100 {
            let _secrets = manager.get_all_valid_secrets(SecretType::JwtSecret);
        }
        let elapsed = start.elapsed();
        println!("Get all valid secrets (100 iterations): {:?}", elapsed);
        assert!(elapsed < Duration::from_secs(2));
    }

    #[test]
    fn bench_rotation_config_default() {
        let start = Instant::now();
        for _ in 0..10000 {
            let _config = KeyRotationConfig::default();
        }
        let elapsed = start.elapsed();
        println!("Rotation config default (10000 iterations): {:?}", elapsed);
        assert!(elapsed < Duration::from_secs(1));
    }

    #[test]
    fn bench_rotation_config_serialization() {
        let config = KeyRotationConfig::default();

        let start = Instant::now();
        for _ in 0..5000 {
            let json = serde_json::to_string(&config).unwrap();
            let _parsed: KeyRotationConfig = serde_json::from_str(&json).unwrap();
        }
        let elapsed = start.elapsed();
        println!(
            "Rotation config serialization (5000 iterations): {:?}",
            elapsed
        );
        assert!(elapsed < Duration::from_secs(3));
    }

    #[test]
    fn bench_secret_type_enum_operations() {
        let start = Instant::now();
        for _ in 0..100000 {
            let _t1 = SecretType::JwtSecret;
            let _t2 = SecretType::ApiInternalKey;
            let _t3 = SecretType::EncryptionKey;
            let _t4 = SecretType::TerminalAuthKey;
        }
        let elapsed = start.elapsed();
        println!("Secret type enum (100000 iterations): {:?}", elapsed);
        assert!(elapsed < Duration::from_secs(2));
    }

    #[test]
    fn bench_secret_version_serialization() {
        let start = Instant::now();
        for i in 0..10000 {
            let _version = SecretVersion {
                version: i as u64,
                secret: format!("secret_key_{}", i),
                created_at: Instant::now(),
                expires_at: None,
                is_active: true,
            };
        }
        let elapsed = start.elapsed();
        println!("Secret version creation (10000 iterations): {:?}", elapsed);
        assert!(elapsed < Duration::from_secs(2));
    }

    #[test]
    fn bench_check_and_rotate() {
        let manager = create_test_secret_manager();
        let start = Instant::now();
        for _ in 0..1000 {
            let _ = manager.check_and_rotate(SecretType::JwtSecret);
        }
        let elapsed = start.elapsed();
        println!("Check and rotate (1000 iterations): {:?}", elapsed);
        assert!(elapsed < Duration::from_secs(3));
    }

    #[test]
    fn bench_concurrent_rotation_checks() {
        use std::thread;

        let manager = Arc::new(create_test_secret_manager());
        let mut handles = vec![];

        for i in 0..5 {
            let manager_clone = Arc::clone(&manager);
            let handle = thread::spawn(move || {
                for j in 0..20 {
                    let secret_type = match (i + j) % 3 {
                        0 => SecretType::JwtSecret,
                        1 => SecretType::ApiInternalKey,
                        _ => SecretType::EncryptionKey,
                    };
                    let _ = manager_clone.check_and_rotate(secret_type);
                }
            });
            handles.push(handle);
        }

        let start = Instant::now();
        for handle in handles {
            handle.join().unwrap();
        }
        let elapsed = start.elapsed();
        println!(
            "Concurrent rotation checks (5 threads x 20 iterations): {:?}",
            elapsed
        );
        assert!(elapsed < Duration::from_secs(10));
    }
}
