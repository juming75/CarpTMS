//! / 依赖注入模块

// Phase 4.2: AppContainer 统一 DI 容器（替代全局 OnceLock）
pub mod app_container;
pub use app_container::AppContainer;

// 导出容器实现（旧版类型擦除 DI，Phase4-B4 后已无业务调用方，保留仅为兼容）
#[deprecated(
    since = "1.2.0",
    note = "Phase4-B4: 请使用 AppContainer + ServiceContainer 替代旧版类型擦除容器"
)]
pub mod container;
#[allow(deprecated)]
pub use container::{
    get_global_container, init_global_container, is_registered, resolve, Container,
    ContainerBuilder, Module,
};
