//! 租户感知查询构建器
//!
//! 为 SQL 查询自动添加租户过滤条件，防止跨租户数据泄露。

use super::context::{DataScope, TenantContext};

/// 租户感知查询构建器
///
/// 在构建 SQL 查询时自动注入 `WHERE tenant_id = ?` 条件。
#[derive(Debug, Clone)]
pub struct TenantScopedQuery {
    context: TenantContext,
}

impl TenantScopedQuery {
    /// 从租户上下文创建查询构建器
    pub fn new(context: TenantContext) -> Self {
        Self { context }
    }

    /// 生成租户过滤 WHERE 子句
    pub fn tenant_where(&self, table_alias: Option<&str>) -> String {
        self.context.tenant_filter(table_alias)
    }

    /// 生成数据范围过滤 WHERE 子句
    pub fn scope_where(&self, table_alias: Option<&str>) -> String {
        if self.context.is_super_admin {
            return "1=1".to_string();
        }

        let user_id = self.context.user_id.unwrap_or(0);
        let dept_filter = self
            .context
            .data_scope
            .user_filter(user_id, self.context.department_id);

        // 组合: tenant 过滤 + data scope 过滤
        format!("{} AND {}", self.tenant_where(table_alias), dept_filter)
    }

    /// 为 SELECT 查询添加租户隔离
    ///
    /// # 示例
    /// ```ignore
    /// let query = TenantScopedQuery::new(ctx);
    /// let sql = query.apply_select(
    ///     "SELECT id, name, phone FROM vehicles",
    ///     Some("v"),
    ///     None,
    /// );
    /// // 结果: "SELECT id, name, phone FROM vehicles v WHERE v.tenant_id = 5"
    /// ```
    pub fn apply_select(
        &self,
        base_sql: &str,
        table_alias: Option<&str>,
        extra_where: Option<&str>,
    ) -> String {
        let where_clause = self.scope_where(table_alias);
        let mut sql = format!("{} WHERE {}", base_sql, where_clause);

        if let Some(extra) = extra_where {
            sql.push_str(&format!(" AND {}", extra));
        }

        sql
    }

    /// 为 INSERT 语句注入 tenant_id 列
    pub fn apply_insert(&self, table: &str, columns: &[&str], values_placeholder: &str) -> String {
        let mut cols: Vec<&str> = columns.to_vec();
        if !self.context.is_super_admin && !cols.contains(&"tenant_id") {
            cols.push("tenant_id");
        }
        let cols_str = cols.join(", ");
        format!(
            "INSERT INTO {} ({}) VALUES {}",
            table, cols_str, values_placeholder
        )
    }

    /// 为 UPDATE 语句添加租户隔离
    pub fn apply_update(
        &self,
        base_sql: &str,
        table_alias: Option<&str>,
        extra_where: Option<&str>,
    ) -> String {
        self.apply_select(base_sql, table_alias, extra_where)
            .replacen("SELECT", "UPDATE", 1)
    }

    /// 验证当前租户是否有权访问目标记录
    pub fn check_access(&self, record_tenant_id: i32, record_creator: Option<i32>) -> bool {
        // 超级管理员可访问所有
        if self.context.is_super_admin {
            return true;
        }

        // 租户隔离检查
        if self.context.tenant_id.as_i32() != record_tenant_id {
            return false;
        }

        // 数据范围检查
        match self.context.data_scope {
            DataScope::All => true,
            DataScope::Department => {
                // 需要在查询层检查 department_id
                true
            },
            DataScope::DepartmentAndBelow => true,
            DataScope::SelfOnly => {
                let user_id = self.context.user_id.unwrap_or(0);
                record_creator == Some(user_id)
            },
        }
    }
}

/// SQL 注入防护: 验证表名合法性
pub fn validate_table_name(table: &str) -> Result<(), TenantSecurityError> {
    // 只允许字母、数字、下划线
    if table.chars().all(|c| c.is_alphanumeric() || c == '_') && !table.is_empty() {
        Ok(())
    } else {
        Err(TenantSecurityError::InvalidTableName(table.to_string()))
    }
}

/// 租户安全错误
#[derive(Debug, thiserror::Error)]
pub enum TenantSecurityError {
    #[error("Invalid table name: {0}")]
    InvalidTableName(String),

    #[error("Tenant access denied: tenant {0}")]
    AccessDenied(i32),

    #[error("Missing tenant context")]
    MissingContext,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tenant::context::TenantId;

    #[test]
    fn test_tenant_scoped_select() {
        let ctx = TenantContext::new(TenantId::new(5), "test-org")
            .with_user(42, None)
            .with_data_scope(DataScope::All);
        let query = TenantScopedQuery::new(ctx);

        let sql = query.apply_select("SELECT id, name FROM vehicles", Some("v"), None);
        assert!(sql.contains("v.tenant_id = 5"));
    }

    #[test]
    fn test_super_admin_no_filter() {
        let ctx = TenantContext::default(); // super admin
        let query = TenantScopedQuery::new(ctx);

        let sql = query.apply_select("SELECT * FROM vehicles", None, None);
        assert!(sql.contains("1=1"));
    }

    #[test]
    fn test_self_only_scope() {
        let ctx = TenantContext::new(TenantId::new(5), "test-org")
            .with_user(42, None)
            .with_data_scope(DataScope::SelfOnly);
        let query = TenantScopedQuery::new(ctx);

        let filter = query.scope_where(None);
        assert!(filter.contains("tenant_id = 5"));
        assert!(filter.contains("created_by = 42"));
    }

    #[test]
    fn test_validate_table_name() {
        assert!(validate_table_name("vehicles").is_ok());
        assert!(validate_table_name("gps_history").is_ok());
        assert!(validate_table_name("vehicles; DROP TABLE").is_err());
    }
}
