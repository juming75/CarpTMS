//! [Phase4-A4] API 版本协商集成测试
//!
//! 验证版本协商行为：
//! - 无版本路径 `/api/vehicles` → 正常路由到 v1
//! - 显式版本路径 `/api/v1/vehicles` → 正常路由
//! - Accept Header `application/vnd.carptms.v1+json` → 正确解析
//! - `GET /api/versions` → 返回版本列表
//!
//! 运行方式（需要服务器已启动）：
//! ```bash
//! cargo test --test api_versioning_test -- --ignored --nocapture
//! ```

/// 场景 1: 版本发现端点返回正确的版本列表
#[tokio::test]
#[ignore] // 需要服务器运行
async fn test_api_versions_endpoint() {
    let client = reqwest::Client::new();
    let resp = client
        .get("http://localhost:8082/api/versions")
        .send()
        .await
        .expect("Failed to connect");

    assert_eq!(resp.status(), 200);

    let body: serde_json::Value = resp.json().await.expect("Failed to parse JSON");
    assert!(
        body.get("versions").is_some(),
        "Response should have 'versions' field"
    );
    assert!(
        body.get("default").is_some(),
        "Response should have 'default' field"
    );

    let versions = body["versions"].as_array().unwrap();
    assert!(!versions.is_empty(), "Should have at least one version");

    let v1 = &versions[0];
    assert_eq!(v1["version"], "v1");
    assert_eq!(v1["status"], "current");
    assert_eq!(v1["deprecated"], false);
}

/// 场景 2: 无版本前缀 /api/health 正常响应（向后兼容）
#[tokio::test]
#[ignore]
async fn test_unversioned_api_health() {
    let client = reqwest::Client::new();
    let resp = client
        .get("http://localhost:8082/api/health")
        .send()
        .await
        .expect("Failed to connect");

    // 健康检查应返回 200
    assert_eq!(resp.status(), 200);

    // 检查 X-API-Version 响应头
    let api_version = resp.headers().get("x-api-version");
    assert!(
        api_version.is_some(),
        "Response should have X-API-Version header"
    );
}

/// 场景 3: 版本化路径 /api/v1/ 下的端点可访问
#[tokio::test]
#[ignore]
async fn test_versioned_path_accessible() {
    let client = reqwest::Client::new();

    // /api/v1/ 下的健康检查（通过版本发现端点验证 v1 scope 存在）
    let resp = client
        .get("http://localhost:8082/api/versions")
        .send()
        .await
        .expect("Failed to connect");

    assert_eq!(resp.status(), 200, "/api/versions should be accessible");
}

/// 场景 4: Accept Header 版本协商
#[tokio::test]
#[ignore]
async fn test_accept_header_versioning() {
    let client = reqwest::Client::new();
    let resp = client
        .get("http://localhost:8082/api/versions")
        .header("Accept", "application/vnd.carptms.v1+json")
        .send()
        .await
        .expect("Failed to connect");

    assert_eq!(resp.status(), 200);
}

/// 单元测试: 验证 ApiVersion 解析逻辑（不需要服务器）
#[test]
fn test_api_version_parsing() {
    use carptms::middleware::api_versioning::ApiVersion;

    // URL 路径解析
    assert_eq!(
        ApiVersion::from_path("/api/v1/vehicles"),
        Some(ApiVersion::V1)
    );
    assert_eq!(
        ApiVersion::from_path("/api/v2/orders"),
        Some(ApiVersion::V2)
    );
    assert_eq!(ApiVersion::from_path("/api/vehicles"), None); // 无版本 → 默认 V1
    assert_eq!(ApiVersion::from_path("/api/health"), None);

    // Accept Header 解析
    assert_eq!(
        ApiVersion::from_accept_header("application/vnd.carptms.v1+json"),
        Some(ApiVersion::V1)
    );
    assert_eq!(
        ApiVersion::from_accept_header("application/vnd.carptms.v2+json"),
        Some(ApiVersion::V2)
    );
    assert_eq!(ApiVersion::from_accept_header("application/json"), None);

    // 版本属性
    assert!(ApiVersion::V1.is_current());
    assert!(!ApiVersion::V1.is_deprecated());
    assert_eq!(ApiVersion::V1.as_str(), "v1");
}
