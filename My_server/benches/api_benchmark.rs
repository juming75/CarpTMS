//! API端点性能基准测试
//! 对关键API端点进行压力测试
//!
//! 注意：此基准测试需要先启动后端服务器

#[cfg(test)]
pub mod benchmarks {
    use std::time::Instant;

    fn get_base_url() -> String {
        "http://localhost:8082".to_string()
    }

    #[test]
    fn bench_health_check() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let base_url = get_base_url();

        let start = Instant::now();
        for _ in 0..100 {
            let _resp = rt.block_on(async {
                let client = reqwest::Client::new();
                client.get(format!("{}/api/health", base_url)).send().await
            });
        }
        let elapsed = start.elapsed();
        println!("Health check (100 iterations): {:?}", elapsed);
    }

    #[test]
    fn bench_login_validation() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let base_url = get_base_url();

        let start = Instant::now();
        for _ in 0..50 {
            let _resp = rt.block_on(async {
                let client = reqwest::Client::new();
                client
                    .post(format!("{}/api/auth/login", base_url))
                    .json(&serde_json::json!({
                        "username": "test_user",
                        "password": "test_pass"
                    }))
                    .send()
                    .await
            });
        }
        let elapsed = start.elapsed();
        println!("Login validation (50 iterations): {:?}", elapsed);
    }

    #[test]
    fn bench_vehicle_list_query() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let base_url = get_base_url();

        let start = Instant::now();
        for _ in 0..50 {
            let _resp = rt.block_on(async {
                let client = reqwest::Client::new();
                client
                    .get(format!("{}/api/vehicles?page=1&page_size=20", base_url))
                    .header("Authorization", "Bearer test_token")
                    .send()
                    .await
            });
        }
        let elapsed = start.elapsed();
        println!("Vehicle list query (50 iterations): {:?}", elapsed);
    }
}
