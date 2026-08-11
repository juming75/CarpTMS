//! 租户上下文
//!
//! 定义租户标识和请求级租户上下文，通过 actix-web 扩展在请求链中传递。

use serde::{Deserialize, Serialize};
use std::fmt;

/// 租户 ID (新类型模式)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TenantId(pub i32);

impl TenantId {
    /// 创建租户 ID
    pub fn new(id: i32) -> Self {
        Self(id)
    }

    /// 系统级租户 (平台管理员)
    pub fn system() -> Self {
        Self(0)
    }

    /// 是否为系统级租户
    pub fn is_system(&self) -> bool {
        self.0 == 0
    }

    /// 获取原始 i32 值
    pub fn as_i32(&self) -> i32 {
        self.0
    }
}

impl fmt::Display for TenantId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "tenant-{}", self.0)
    }
}

impl From<i32> for TenantId {
    fn from(id: i32) -> Self {
        Self(id)
    }
}

/// 租户上下文 — 每个请求关联的租户信息
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TenantContext {
    /// 租户 ID
    pub tenant_id: TenantId,
    /// 租户名称
    pub tenant_name: String,
    /// 用户 ID (当前请求者)
    pub user_id: Option<i32>,
    /// 部门 ID (数据范围控制)
    pub department_id: Option<i32>,
    /// 数据范围
    pub data_scope: DataScope,
    /// 是否为超级管理员 (跨租户访问)
    pub is_super_admin: bool,
}

impl TenantContext {
    /// 创建租户上下文
    pub fn new(tenant_id: TenantId, tenant_name: impl Into<String>) -> Self {
        Self {
            tenant_id,
            tenant_name: tenant_name.into(),
            user_id: None,
            department_id: None,
            data_scope: DataScope::SelfOnly,
            is_super_admin: false,
        }
    }

    /// 附加用户信息
    pub fn with_user(mut self, user_id: i32, department_id: Option<i32>) -> Self {
        self.user_id = Some(user_id);
        self.department_id = department_id;
        self
    }

    /// 设置数据范围
    pub fn with_data_scope(mut self, scope: DataScope) -> Self {
        self.data_scope = scope;
        self
    }

    /// 标记为超级管理员
    pub fn as_super_admin(mut self) -> Self {
        self.is_super_admin = true;
        self
    }

    /// 是否可以访问指定租户的数据
    pub fn can_access_tenant(&self, target: TenantId) -> bool {
        self.is_super_admin || self.tenant_id == target
    }

    /// 生成 SQL WHERE 子句中的租户过滤条件
    pub fn tenant_filter(&self, table_alias: Option<&str>) -> String {
        if self.is_super_admin {
            return "1=1".to_string();
        }
        let prefix = table_alias.map(|a| format!("{}.", a)).unwrap_or_default();
        // 注意：prefix 已包含点分隔符，此处不可再拼接 "."
        format!("{}tenant_id = {}", prefix, self.tenant_id.0)
    }
}

/// 数据范围 — 控制用户可见数据层级
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DataScope {
    /// 全部数据 (租户内)
    All,
    /// 本部门数据
    Department,
    /// 本部门及以下部门
    DepartmentAndBelow,
    /// 仅本人数据
    SelfOnly,
}

impl DataScope {
    /// 生成 SQL WHERE 子句中的数据范围过滤
    pub fn user_filter(&self, user_id: i32, department_id: Option<i32>) -> String {
        match self {
            Self::All => "1=1".to_string(),
            Self::Department => {
                match department_id {
                    Some(dept) => format!("department_id = {}", dept),
                    None => "1=0".to_string(), // 无部门则不可见
                }
            },
            Self::DepartmentAndBelow => match department_id {
                Some(dept) => format!(
                    "department_id IN (SELECT id FROM departments WHERE path LIKE '{}%')",
                    dept
                ),
                None => "1=0".to_string(),
            },
            Self::SelfOnly => format!("created_by = {}", user_id),
        }
    }
}

impl Default for TenantContext {
    fn default() -> Self {
        Self {
            tenant_id: TenantId::system(),
            tenant_name: "system".to_string(),
            user_id: None,
            department_id: None,
            data_scope: DataScope::SelfOnly,
            is_super_admin: true,
        }
    }
}

/// actix-web 请求扩展中的租户上下文 key
// 通过 req.extensions().get::<TenantContext>() 访问

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tenant_id() {
        let id = TenantId::new(42);
        assert_eq!(id.as_i32(), 42);
        assert!(!id.is_system());
        assert_eq!(id.to_string(), "tenant-42");

        let sys = TenantId::system();
        assert!(sys.is_system());
    }

    #[test]
    fn test_tenant_context_filter() {
        let ctx = TenantContext::new(TenantId::new(5), "test-org");
        assert_eq!(ctx.tenant_filter(None), "tenant_id = 5");
        assert_eq!(ctx.tenant_filter(Some("v")), "v.tenant_id = 5");
    }

    #[test]
    fn test_super_admin_bypass() {
        let ctx = TenantContext::default();
        assert!(ctx.can_access_tenant(TenantId::new(999)));
        assert_eq!(ctx.tenant_filter(None), "1=1");
    }

    #[test]
    fn test_data_scope_filter() {
        let scope = DataScope::SelfOnly;
        assert_eq!(scope.user_filter(42, None), "created_by = 42");

        let scope = DataScope::Department;
        assert_eq!(scope.user_filter(42, Some(10)), "department_id = 10");
    }
}
