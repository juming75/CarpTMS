//! 安全的 unwrap/expect 替代方案
//!
//! 提供 Result/Option 的安全解包扩展方法，避免生产代码中的 panic。
//! 所有方法在失败时记录错误日志并返回合理的默认值或 None。
//!
//! # 使用示例
//! ```ignore
//! use crate::utils::safe_unwrap::{LogUnwrap, ResultExt};
//!
//! // 替代 .unwrap() — 失败时返回默认值
//! let count: u32 = parse_number(input).ok_or_log_default();
//!
//! // 替代 .expect("msg") — 失败时记录日志
//! let cfg = load_config()?;                   // 可在 Result 链中使用
//! let val = some_result.log_unwrap_or(0);     // 失败时返回默认值
//! ```

use std::fmt::Debug;
use tracing::{error, warn};

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// Option 安全解包
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// Option 安全解包扩展
pub trait LogUnwrap {
    type Inner;

    /// 记录错误日志后返回 None（不 panic）
    fn log_none(self, context: &str) -> Option<Self::Inner>;

    /// 记录警告日志后返回 None（预期可能为空的情况）
    fn warn_none(self, context: &str) -> Option<Self::Inner>;
}

impl<T> LogUnwrap for Option<T> {
    type Inner = T;

    #[track_caller]
    fn log_none(self, context: &str) -> Option<T> {
        match self {
            Some(v) => Some(v),
            None => {
                error!("[SafeUnwrap] Unexpected None: {context}");
                None
            },
        }
    }

    #[track_caller]
    fn warn_none(self, context: &str) -> Option<T> {
        match self {
            Some(v) => Some(v),
            None => {
                warn!("[SafeUnwrap] Option is None: {context}");
                None
            },
        }
    }
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// Result 安全解包
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// Result 安全解包扩展
pub trait ResultExt<T, E: Debug> {
    /// 记录错误日志后返回 None（替代 .ok()，带日志）
    fn ok_or_log(self, context: &str) -> Option<T>;

    /// 记录警告日志后返回 None（替代 .ok()，带日志）
    fn ok_or_warn(self, context: &str) -> Option<T>;

    /// 记录错误日志后返回默认值（替代 .unwrap_or()）
    fn log_unwrap_or(self, default: T, context: &str) -> T;
}

impl<T, E: Debug> ResultExt<T, E> for Result<T, E> {
    #[track_caller]
    fn ok_or_log(self, context: &str) -> Option<T> {
        match self {
            Ok(v) => Some(v),
            Err(e) => {
                error!("[SafeUnwrap] Result error: {context} | err={e:?}");
                None
            },
        }
    }

    #[track_caller]
    fn ok_or_warn(self, context: &str) -> Option<T> {
        match self {
            Ok(v) => Some(v),
            Err(e) => {
                warn!("[SafeUnwrap] Result warning: {context} | err={e:?}");
                None
            },
        }
    }

    #[track_caller]
    fn log_unwrap_or(self, default: T, context: &str) -> T {
        match self {
            Ok(v) => v,
            Err(e) => {
                error!("[SafeUnwrap] Result error, using default: {context} | err={e:?}");
                default
            },
        }
    }
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 用于 Mutex/RwLock 的安全解包（PoisonError 处理）
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// Mutex/RwLock 安全解包 — 处理 PoisonError（其他线程 panic 时持有锁）
pub trait LockUnwrap {
    type Inner;

    /// 安全获取锁内容（处理 PoisonError）
    fn recover_poison(self, context: &str) -> Option<Self::Inner>;
}

impl<T> LockUnwrap for std::sync::LockResult<T> {
    type Inner = T;

    #[track_caller]
    fn recover_poison(self, context: &str) -> Option<T> {
        match self {
            Ok(v) => Some(v),
            Err(poison) => {
                error!("[SafeUnwrap] Mutex poisoned (another thread panicked): {context}");
                // 尝试恢复被污染的数据
                Some(poison.into_inner())
            },
        }
    }
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 测试辅助（仅 test 环境使用）
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_option_log_none() {
        let some: Option<i32> = Some(42);
        assert_eq!(some.log_none("test"), Some(42));

        let none: Option<i32> = None;
        assert_eq!(none.log_none("test"), None);
    }

    #[test]
    fn test_result_ok_or_log() {
        let ok: Result<i32, &str> = Ok(42);
        assert_eq!(ok.ok_or_log("test"), Some(42));

        let err: Result<i32, &str> = Err("fail");
        assert_eq!(err.ok_or_log("test"), None);
    }

    #[test]
    fn test_result_log_unwrap_or() {
        let ok: Result<i32, &str> = Ok(42);
        assert_eq!(ok.log_unwrap_or(0, "test"), 42);

        let err: Result<i32, &str> = Err("fail");
        assert_eq!(err.log_unwrap_or(99, "test"), 99);
    }

    #[test]
    fn test_lock_recover_poison() {
        let ok: std::sync::LockResult<i32> = Ok(42);
        assert_eq!(ok.recover_poison("test"), Some(42));
    }
}
