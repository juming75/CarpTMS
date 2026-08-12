//! 导出 OpenAPI 契约（openapi.json）
//!
//! 用途：前端 `generate:api` 类型生成与 CI 契约漂移检测的统一数据源。
//! 后端 handler 的 `#[utoipa::path]` 标注是唯一事实来源，本工具在编译期
//! 收集全部已注册端点并落盘，无需启动服务器。
//!
//! 用法：`cargo run --features simulated --bin export_openapi [-- OUTPUT_PATH]`
//! 默认输出：`../My_client/openapi.json`
//!
//! 注意：契约基线包含 simulated 端点，导出时务必带 `--features simulated`（CI 同理）。

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let doc = carptms::docs::openapi::merged_openapi();
    let path_count = doc.paths.paths.len();
    let json = doc.to_pretty_json()?;

    let out = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "../My_client/openapi.json".to_string());
    std::fs::write(&out, json.as_bytes())?;

    println!("OpenAPI exported: {} path entries -> {}", path_count, out);
    Ok(())
}
