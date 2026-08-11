//! 业务用例集成测试入口
//!
//! Cargo 只自动发现 `tests/` 根目录下的 `.rs` 文件。
//! 此文件将 `tests/use_cases/` 子目录中的测试模块纳入编译。

mod use_cases {
    mod audit_test;
    mod device_test;
    mod driver_test;
    mod order_test;
    mod weighing_data_test;
}
