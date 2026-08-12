//! Phone → Vehicle 缓存
//!
//! 避免每次位置写入都查 DB 解析 phone → vehicle_id。
//! 启动时预热，运行时 LRU 淘汰。

use dashmap::DashMap;
use std::time::Instant;
use tracing::info;

/// phone → vehicle_id 缓存
pub struct PhoneVehicleCache {
    map: DashMap<String, CachedMapping>,
    pool: sqlx::PgPool,
    ttl: std::time::Duration,
}

struct CachedMapping {
    vehicle_id: i32,
    inserted_at: Instant,
}

impl PhoneVehicleCache {
    pub fn new(pool: sqlx::PgPool, ttl_secs: u64) -> Self {
        Self {
            map: DashMap::new(),
            pool,
            ttl: std::time::Duration::from_secs(ttl_secs),
        }
    }

    /// 查找 phone → vehicle_id (缓存命中时零 DB 查询)
    pub async fn resolve(&self, phone: &str) -> Option<i32> {
        // 1. 查内存缓存
        if let Some(entry) = self.map.get(phone) {
            if entry.inserted_at.elapsed() < self.ttl {
                return Some(entry.vehicle_id);
            }
            // 过期，删除
            drop(entry);
            self.map.remove(phone);
        }

        // 2. 缓存 miss，查 DB
        let vid = self.query_vehicle_id(phone).await?;
        self.insert(phone, vid);
        Some(vid)
    }

    /// 插入缓存
    pub fn insert(&self, phone: &str, vehicle_id: i32) {
        self.map.insert(
            phone.to_string(),
            CachedMapping {
                vehicle_id,
                inserted_at: Instant::now(),
            },
        );
    }

    /// 预热缓存 — 启动时加载所有 phone → vehicle_id 映射
    pub async fn warm_up(&self) -> Result<(), sqlx::Error> {
        info!("[PhoneVehicleCache] Warming up cache...");

        // 从 vehicles 表加载
        let rows: Vec<(Option<String>, Option<String>, i32)> = sqlx::query_as(
            "SELECT terminal_no, sim_card_no, vehicle_id FROM vehicles WHERE terminal_no IS NOT NULL OR sim_card_no IS NOT NULL"
        )
        .fetch_all(&self.pool)
        .await?;

        let mut count = 0;
        for (terminal_no, sim_card_no, vehicle_id) in rows {
            if let Some(tn) = terminal_no {
                let stripped = tn.trim_start_matches('0');
                if !stripped.is_empty() {
                    self.insert(stripped, vehicle_id);
                    count += 1;
                }
            }
            if let Some(sim) = sim_card_no {
                let stripped = sim
                    .trim_start_matches('0')
                    .replace('-', "")
                    .replace(' ', "");
                if !stripped.is_empty() {
                    self.insert(&stripped, vehicle_id);
                    count += 1;
                }
            }
        }

        // 从 vehicle_terminals 表加载
        let term_rows: Vec<(Option<String>, Option<String>, i32)> = sqlx::query_as(
            "SELECT terminal_no, sim_card_no, vehicle_id FROM vehicle_terminals WHERE terminal_no IS NOT NULL OR sim_card_no IS NOT NULL"
        )
        .fetch_all(&self.pool)
        .await?;

        for (terminal_no, sim_card_no, vehicle_id) in term_rows {
            if let Some(tn) = terminal_no {
                let stripped = tn.trim_start_matches('0');
                if !stripped.is_empty() && !self.map.contains_key(stripped) {
                    self.insert(stripped, vehicle_id);
                    count += 1;
                }
            }
            if let Some(sim) = sim_card_no {
                let stripped = sim
                    .trim_start_matches('0')
                    .replace('-', "")
                    .replace(' ', "");
                if !stripped.is_empty() && !self.map.contains_key(&stripped) {
                    self.insert(&stripped, vehicle_id);
                    count += 1;
                }
            }
        }

        info!(
            "[PhoneVehicleCache] Warm-up complete: {} mappings loaded",
            count
        );
        Ok(())
    }

    /// 缓存大小
    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// 直接查 DB
    async fn query_vehicle_id(&self, phone: &str) -> Option<i32> {
        // [P0修复] 同时用 stripped 和 raw phone 匹配，双保险
        // 1. vehicles 表 stripped 列
        let result: Option<(Option<i32>,)> = sqlx::query_as(
            r#"SELECT vehicle_id FROM vehicles
               WHERE terminal_no_stripped = $1
                  OR sim_card_no_stripped = $1
               LIMIT 1"#,
        )
        .bind(phone)
        .fetch_optional(&self.pool)
        .await
        .ok()?;

        if let Some((Some(vid),)) = result {
            return Some(vid);
        }

        // 2. 回退：vehicles 表原始列
        let result: Option<(Option<i32>,)> = sqlx::query_as(
            r#"SELECT vehicle_id FROM vehicles
               WHERE terminal_no = $1
                  OR sim_card_no = $1
               LIMIT 1"#,
        )
        .bind(phone)
        .fetch_optional(&self.pool)
        .await
        .ok()?;

        if let Some((Some(vid),)) = result {
            return Some(vid);
        }

        // 3. vehicle_terminals 表 stripped 列
        let result: Option<(Option<i32>,)> = sqlx::query_as(
            r#"SELECT vehicle_id FROM vehicle_terminals
               WHERE terminal_no_stripped = $1
                  OR sim_card_no_stripped = $1
               LIMIT 1"#,
        )
        .bind(phone)
        .fetch_optional(&self.pool)
        .await
        .ok()?;

        if let Some((Some(vid),)) = result {
            return Some(vid);
        }

        // 4. 最终回退：vehicle_terminals 原始列
        let result: Option<(Option<i32>,)> = sqlx::query_as(
            r#"SELECT vehicle_id FROM vehicle_terminals
               WHERE terminal_no = $1
                  OR sim_card_no = $1
               LIMIT 1"#,
        )
        .bind(phone)
        .fetch_optional(&self.pool)
        .await
        .ok()?;

        result.and_then(|r| r.0)
    }
}

/// 实现 PhoneVehicleResolver trait
#[async_trait::async_trait]
impl crate::domain::iot::traits::PhoneVehicleResolver for PhoneVehicleCache {
    async fn resolve(&self, phone: &str) -> Option<i32> {
        self.resolve(phone).await
    }

    async fn warm_up(&self) -> crate::domain::iot::traits::DomainResult<()> {
        self.warm_up()
            .await
            .map_err(|e| crate::domain::iot::traits::DomainError::Database(e.to_string()))
    }
}
