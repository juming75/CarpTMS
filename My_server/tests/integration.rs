//! 集成测试入口
//!
//! Cargo 只自动发现 `tests/` 根目录下的 `.rs` 文件。
//! 此文件将 `tests/integration/` 子目录中的测试模块纳入编译。

mod integration {
    mod audit_log_test;
    mod gb28181_sip_test;
    mod gps_track_export_test;
    mod monitoring_test;
    mod vehicle_export_test;
}
