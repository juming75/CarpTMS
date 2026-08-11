//! 货物管理域路由
//!
//! 订单、财务、称重、载重标定等货运相关路由。

pub mod finance;
pub mod orders;
pub mod weighing;
pub mod weight_calibration;

use actix_web::web;

/// 配置货物域所有路由（在认证 scope 内调用）
pub fn configure_cargo_routes(cfg: &mut web::ServiceConfig) {
    cfg.configure(orders::configure_order_routes)
        .configure(finance::configure_finance_routes)
        .configure(weighing::configure_weighing_routes)
        .configure(weight_calibration::configure_weight_calibration_routes);
}
