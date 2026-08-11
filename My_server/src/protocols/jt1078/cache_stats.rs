//! JT1078 帧头布局缓存统计
//!
//! 提供 `HeaderCacheStats` 快照结构体与全局计数器，
//! 用于监控帧头解析缓存的命中率。
//!
//! 注意：帧头布局缓存本身尚未实现（预留优化项），
//! 当前计数写入接口未接入；待缓存落地后再补充对应的 record 函数。

use serde::Serialize;
use std::sync::atomic::{AtomicU64, Ordering};

// ── 全局原子计数器 ──────────────────────────────────────────────

static TOTAL_CALLS: AtomicU64 = AtomicU64::new(0);
static HITS: AtomicU64 = AtomicU64::new(0);
static MISSES: AtomicU64 = AtomicU64::new(0);
static WRITES: AtomicU64 = AtomicU64::new(0);
static INVALIDATES: AtomicU64 = AtomicU64::new(0);
static TTL_EXPIRES: AtomicU64 = AtomicU64::new(0);
static LAYOUT_MISMATCHES: AtomicU64 = AtomicU64::new(0);
static SIM_COLLISIONS: AtomicU64 = AtomicU64::new(0);
static VALIDATION_FAILS: AtomicU64 = AtomicU64::new(0);
static CACHE_ENTRIES: AtomicU64 = AtomicU64::new(0);

// ── 缓存布局（预留，供 from_bytes 集成使用）─────────────────────

/// 缓存失效原因（预留，待帧头布局缓存实现后使用）
#[allow(dead_code)]
#[derive(Debug, Clone, Copy)]
pub enum InvalidateReason {
    TtlExpired,
    LayoutMismatch,
    SimCollision,
    ValidationFail,
}

// ── 统计快照 ────────────────────────────────────────────────────

/// JT1078 帧头布局缓存统计快照
#[derive(Debug, Clone, Serialize)]
pub struct HeaderCacheStats {
    pub total_calls: u64,
    pub hits: u64,
    pub misses: u64,
    pub writes: u64,
    pub invalidates: u64,
    pub ttl_expires: u64,
    pub layout_mismatches: u64,
    pub sim_collisions: u64,
    pub validation_fails: u64,
    pub cache_entries: usize,
    pub hit_rate: f64,
}

impl HeaderCacheStats {
    /// 生成可读摘要
    pub fn summary(&self) -> String {
        format!(
            "total_calls={} hits={} misses={} writes={} invalidates={} hit_rate={:.2}% cache_entries={}",
            self.total_calls,
            self.hits,
            self.misses,
            self.writes,
            self.invalidates,
            self.hit_rate * 100.0,
            self.cache_entries,
        )
    }
}

/// 获取全局缓存统计快照
pub fn get_header_cache_stats() -> HeaderCacheStats {
    let total_calls = TOTAL_CALLS.load(Ordering::Relaxed);
    let hits = HITS.load(Ordering::Relaxed);
    let misses = MISSES.load(Ordering::Relaxed);
    let hit_rate = if total_calls > 0 {
        hits as f64 / total_calls as f64
    } else {
        0.0
    };
    HeaderCacheStats {
        total_calls,
        hits,
        misses,
        writes: WRITES.load(Ordering::Relaxed),
        invalidates: INVALIDATES.load(Ordering::Relaxed),
        ttl_expires: TTL_EXPIRES.load(Ordering::Relaxed),
        layout_mismatches: LAYOUT_MISMATCHES.load(Ordering::Relaxed),
        sim_collisions: SIM_COLLISIONS.load(Ordering::Relaxed),
        validation_fails: VALIDATION_FAILS.load(Ordering::Relaxed),
        cache_entries: CACHE_ENTRIES.load(Ordering::Relaxed) as usize,
        hit_rate,
    }
}

/// 重置全局计数器（不清空缓存条目本身）
pub fn reset_header_cache_stats() {
    TOTAL_CALLS.store(0, Ordering::Relaxed);
    HITS.store(0, Ordering::Relaxed);
    MISSES.store(0, Ordering::Relaxed);
    WRITES.store(0, Ordering::Relaxed);
    INVALIDATES.store(0, Ordering::Relaxed);
    TTL_EXPIRES.store(0, Ordering::Relaxed);
    LAYOUT_MISMATCHES.store(0, Ordering::Relaxed);
    SIM_COLLISIONS.store(0, Ordering::Relaxed);
    VALIDATION_FAILS.store(0, Ordering::Relaxed);
    // CACHE_ENTRIES 不清零 — 缓存条目本身保留
}
