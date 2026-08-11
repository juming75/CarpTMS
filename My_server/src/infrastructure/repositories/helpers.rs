//! Repository row-mapping helpers with schema mismatch warnings.
//!
//! These helpers replace bare `.unwrap_or()` / `.unwrap_or_default()` /
//! `.unwrap_or_else(|| now())` patterns that silently swallow column-absence
//! errors and produce fake data (e.g. `now()` for a missing `create_time`).
//!
//! The helpers:
//! - `get_or_default_warn` – for `T: Default` fields; logs a **warning**.
//! - `get_or_val_warn` – for fields with a specific fallback; logs a **warning**.
//! - `get_date_or_sentinel` – for `NaiveDateTime` fields; logs an **error**
//!   and returns the Unix epoch (1970-01-01) so downstream consumers
//!   can clearly distinguish "schema mismatch" from "recent data".

use chrono::NaiveDateTime;

/// Log a warning and return the type's default when a column read fails.
///
/// Use this for fields whose `Default` value equals the intended fallback
/// (e.g. `i32 → 0`, `f64 → 0.0`, `String → ""`, `bool → false`).
pub fn get_or_default_warn<T: Default>(
    table: &str,
    col: &str,
    result: Result<T, sqlx::Error>,
) -> T {
    result.unwrap_or_else(|e| {
        tracing::warn!(
            "Column '{}' error in table '{}', using default: {}",
            col,
            table,
            e
        );
        T::default()
    })
}

/// Log a warning and return a custom fallback when a column read fails.
///
/// Use this when the fallback value is not the type's `Default`
/// (e.g. `unwrap_or(1)`, `unwrap_or(true)`, `unwrap_or(None)`).
pub fn get_or_val_warn<T>(
    table: &str,
    col: &str,
    result: Result<T, sqlx::Error>,
    fallback: T,
) -> T {
    result.unwrap_or_else(|e| {
        tracing::warn!(
            "Column '{}' error in table '{}', using fallback: {}",
            col,
            table,
            e
        );
        fallback
    })
}

/// Read an `Option<T>` column with a warning on failure.
///
/// Most nullable columns use `.ok()` which silently discards errors.
/// This helper logs the warning so schema mismatches are visible.
pub fn get_option_warn<T>(
    table: &str,
    col: &str,
    result: Result<Option<T>, sqlx::Error>,
) -> Option<T> {
    result.unwrap_or_else(|e| {
        tracing::warn!(
            "Column '{}' error in table '{}' (nullable), defaulting to None: {}",
            col,
            table,
            e
        );
        None
    })
}

/// Log an **error** and return the Unix epoch sentinel when a **date**
/// column is missing.
///
/// "Missing date" is a schema-level problem that MUST be fixed.
/// Returning `1970-01-01 00:00:00 UTC` makes the problem visible
/// to downstream consumers (reports, UI) instead of silently serving
/// `chrono::Utc::now()` as fake data.
///
/// # When to use
/// - `create_time` / `created_at` that should be populated by the DB
/// - `register_date` / `inspection_date` – business dates that must not
///   be invented when the column is absent
pub fn get_date_or_sentinel(
    table: &str,
    col: &str,
    result: Result<NaiveDateTime, sqlx::Error>,
) -> NaiveDateTime {
    result.unwrap_or_else(|e| {
        tracing::error!(
            "CRITICAL: Column '{}' MISSING in table '{}' (schema mismatch), using epoch sentinel: {}",
            col,
            table,
            e
        );
        // Unix epoch 1970-01-01T00:00:00 – an impossible real-world date
        // that signals "data anomaly" to any downstream reader.
        chrono::DateTime::UNIX_EPOCH.naive_utc()
    })
}

/// Same as `get_date_or_sentinel` but for `DateTime<Utc>` fields.
///
/// Use this when the column naturally stores `TIMESTAMPTZ` and the entity
/// field is `chrono::DateTime<chrono::Utc>`.
pub fn get_datetime_or_sentinel(
    table: &str,
    col: &str,
    result: Result<chrono::DateTime<chrono::Utc>, sqlx::Error>,
) -> chrono::DateTime<chrono::Utc> {
    result.unwrap_or_else(|e| {
        tracing::error!(
            "CRITICAL: Column '{}' MISSING in table '{}' (schema mismatch), using epoch sentinel: {}",
            col,
            table,
            e
        );
        chrono::DateTime::UNIX_EPOCH
    })
}
