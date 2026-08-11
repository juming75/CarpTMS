//! schemas 公共层 — 反序列化辅助函数、通用分页、ApiResponse 再导出

use chrono::{DateTime, NaiveDateTime, Utc};
use serde::{de, Deserialize, Deserializer};
use std::str::FromStr;
use validator::ValidationError;

/// 灵活的 DateTime<Utc> 反序列化器（Option 版）：同时接受含时区（Z）和不含时区的 ISO 格式
pub(crate) fn deserialize_dt_utc_option<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<DateTime<Utc>>, D::Error> {
    let s = Option::<String>::deserialize(deserializer)?;
    match s {
        None => Ok(None),
        Some(s) => Ok(Some(parse_datetime(&s)?)),
    }
}

fn parse_datetime<E: de::Error>(s: &str) -> Result<DateTime<Utc>, E> {
    if let Ok(fixed) = DateTime::parse_from_rfc3339(s) {
        return Ok(fixed.with_timezone(&Utc));
    }
    if let Ok(naive) = NaiveDateTime::from_str(s) {
        return Ok(DateTime::from_naive_utc_and_offset(naive, Utc));
    }
    let s_normalized = s.replace(' ', "T");
    if let Ok(naive) = NaiveDateTime::from_str(&s_normalized) {
        return Ok(DateTime::from_naive_utc_and_offset(naive, Utc));
    }
    Err(E::custom(format!("Invalid datetime format: {s}")))
}

/// 灵活的 NaiveDateTime 反序列化器：支持 ISO 8601（带Z/时区偏移）和标准格式
pub(crate) fn deserialize_naive_dt_option<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<NaiveDateTime>, D::Error> {
    let s = Option::<String>::deserialize(deserializer)?;
    match s {
        None => Ok(None),
        Some(s) => {
            if let Ok(dt) = NaiveDateTime::from_str(&s) {
                return Ok(Some(dt));
            }
            let s_no_z = s.trim_end_matches('Z');
            if let Ok(dt) = NaiveDateTime::from_str(s_no_z) {
                return Ok(Some(dt));
            }
            let s_cleaned = strip_timezone_offset(s_no_z);
            if !std::ptr::eq(s_cleaned.as_str(), s_no_z) {
                if let Ok(dt) = NaiveDateTime::from_str(&s_cleaned) {
                    return Ok(Some(dt));
                }
            }
            let s_with_t = s.replace(' ', "T");
            if let Ok(dt) = NaiveDateTime::from_str(&s_with_t) {
                return Ok(Some(dt));
            }
            Err(de::Error::custom(format!(
                "Invalid NaiveDateTime format: {s}"
            )))
        },
    }
}

fn strip_timezone_offset(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let len = chars.len();
    if len < 5 {
        return s.to_string();
    }
    for i in (0..len.saturating_sub(4)).rev() {
        if chars[i] == '+' || chars[i] == '-' {
            let remaining = &chars[i..];
            if remaining.len() >= 5
                && matches!(remaining[0], '+' | '-')
                && remaining.get(1).map_or(false, |c| c.is_ascii_digit())
                && remaining.get(2).map_or(false, |c| c.is_ascii_digit())
                && matches!(remaining.get(3), Some(&':'))
                && remaining.get(4).map_or(false, |c| c.is_ascii_digit())
                && remaining.len() > 5
                && remaining.get(5).map_or(false, |c| c.is_ascii_digit())
            {
                return s[..i].to_string();
            }
        }
    }
    s.to_string()
}

pub(crate) fn validate_optional_password(password: &str) -> Result<(), ValidationError> {
    if !password.is_empty() && password.len() < 8 {
        let mut err = ValidationError::new("length");
        err.message = Some("Password must be between 8 and 100 characters".into());
        return Err(err);
    }
    Ok(())
}

pub fn default_page() -> i32 {
    1
}

pub fn default_page_size() -> i32 {
    20
}
