//! 组织管理域路由
//!
//! 组织单位、部门、角色、用户、组织设置、分组模板等。

pub mod departments;
pub mod group_templates;
pub mod organization_settings;
pub mod organizations;
pub mod roles;
pub mod users;

use actix_web::web;

/// 配置组织域所有路由（在认证 scope 内调用）
pub fn configure_organization_routes(cfg: &mut web::ServiceConfig) {
    cfg.configure(organizations::configure_organizations_routes)
        .configure(departments::configure_departments_routes)
        .configure(roles::configure_roles_routes)
        .configure(users::configure_users_routes)
        .configure(organization_settings::configure_organization_settings_routes)
        .configure(group_templates::configure_group_template_routes);
}
