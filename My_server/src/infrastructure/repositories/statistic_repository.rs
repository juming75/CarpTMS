//! 统计分析仓库实现

use std::sync::Arc;

use sqlx::PgPool;
use sqlx::Row;

use crate::domain::entities::statistic::{
    Statistic, StatisticQuery, StatisticSummary, StatisticTrendPoint, StatisticUpdateRequest,
};
use crate::domain::use_cases::statistic::StatisticRepository;
use crate::errors::{AppError, AppResult};

/// 统计分析仓库实现
#[derive(Clone)]
pub struct StatisticRepositoryImpl {
    db: Arc<PgPool>,
}

impl StatisticRepositoryImpl {
    /// 创建统计分析仓库实例
    pub fn new(db: Arc<PgPool>) -> Self {
        Self { db }
    }
}

#[async_trait::async_trait]
impl StatisticRepository for StatisticRepositoryImpl {
    async fn create(&self, statistic: &Statistic) -> AppResult<Statistic> {
        let result = sqlx::query_as::<_, Statistic>(
            r#"INSERT INTO statistics (
                stat_type,
                value,
                unit,
                category,
                sub_category,
                period,
                period_start,
                period_end,
                create_time,
                update_time
            ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
            RETURNING *"#,
        )
        .bind(&statistic.stat_type)
        .bind(statistic.value)
        .bind(&statistic.unit)
        .bind(&statistic.category)
        .bind(&statistic.sub_category)
        .bind(&statistic.period)
        .bind(statistic.period_start)
        .bind(statistic.period_end)
        .bind(statistic.create_time)
        .bind(statistic.update_time)
        .fetch_one(&*self.db)
        .await
        .map_err(|e| AppError::db_error("Failed to create statistic", Some(&e.to_string())))?;

        Ok(result)
    }

    async fn get_by_id(&self, id: i32) -> AppResult<Option<Statistic>> {
        let statistic = sqlx::query_as::<_, Statistic>(
            r#"SELECT
                id,
                stat_type,
                value,
                unit,
                category,
                sub_category,
                period,
                period_start,
                period_end,
                create_time,
                update_time
            FROM statistics
            WHERE id = $1"#,
        )
        .bind(id)
        .fetch_optional(&*self.db)
        .await
        .map_err(|e| AppError::db_error("Failed to get statistic by id", Some(&e.to_string())))?;

        Ok(statistic)
    }

    async fn get_by_query(&self, query: &StatisticQuery) -> AppResult<(Vec<Statistic>, i64)> {
        // 构建动态查询条件
        let mut conditions = Vec::new();
        let mut idx: u32 = 0;
        let mut next_bind = || {
            idx += 1;
            format!("${idx}")
        };

        let stat_type_bind = query.stat_type.as_ref().map(|_v| {
            let b = next_bind();
            (b.clone(), format!("stat_type = {b}"))
        });
        if let Some((_, cond)) = &stat_type_bind {
            conditions.push(cond.clone());
        }
        let category_bind = query.category.as_ref().map(|_v| {
            let b = next_bind();
            (b.clone(), format!("category = {b}"))
        });
        if let Some((_, cond)) = &category_bind {
            conditions.push(cond.clone());
        }
        let sub_cat_bind = query.sub_category.as_ref().map(|_v| {
            let b = next_bind();
            (b.clone(), format!("sub_category = {b}"))
        });
        if let Some((_, cond)) = &sub_cat_bind {
            conditions.push(cond.clone());
        }
        let period_bind = query.period.as_ref().map(|_v| {
            let b = next_bind();
            (b.clone(), format!("period = {b}"))
        });
        if let Some((_, cond)) = &period_bind {
            conditions.push(cond.clone());
        }
        let start_bind = query.start_date.as_ref().map(|_v| {
            let b = next_bind();
            (b.clone(), format!("period_start >= {b}"))
        });
        if let Some((_, cond)) = &start_bind {
            conditions.push(cond.clone());
        }
        let end_bind = query.end_date.as_ref().map(|_v| {
            let b = next_bind();
            (b.clone(), format!("period_end <= {b}"))
        });
        if let Some((_, cond)) = &end_bind {
            conditions.push(cond.clone());
        }

        let where_clause = if conditions.is_empty() {
            String::from("WHERE 1=1")
        } else {
            format!("WHERE {}", conditions.join(" AND "))
        };

        let page = query.page.unwrap_or(1).max(1);
        let page_size = query.page_size.unwrap_or(20).min(100);
        let offset = (page - 1) * page_size;

        let count_sql = format!("SELECT COUNT(*)::bigint FROM statistics {where_clause}");
        let data_sql = format!(
            "SELECT id, stat_type, value, unit, category, sub_category, period, period_start, period_end, create_time, update_time FROM statistics {where_clause} ORDER BY create_time DESC LIMIT ${p0} OFFSET ${p1}",
            p0 = idx + 1, p1 = idx + 2
        );

        // Build query dynamically
        let mut count_q = sqlx::query(&count_sql);
        let mut data_q = sqlx::query_as::<_, Statistic>(&data_sql);

        if let Some(v) = &query.stat_type {
            count_q = count_q.bind(v);
            data_q = data_q.bind(v);
        }
        if let Some(v) = &query.category {
            count_q = count_q.bind(v);
            data_q = data_q.bind(v);
        }
        if let Some(v) = &query.sub_category {
            count_q = count_q.bind(v);
            data_q = data_q.bind(v);
        }
        if let Some(v) = &query.period {
            count_q = count_q.bind(v);
            data_q = data_q.bind(v);
        }
        if let Some(v) = &query.start_date {
            count_q = count_q.bind(v);
            data_q = data_q.bind(v);
        }
        if let Some(v) = &query.end_date {
            count_q = count_q.bind(v);
            data_q = data_q.bind(v);
        }
        data_q = data_q.bind(page_size).bind(offset);

        let total: i64 = count_q
            .fetch_one(&*self.db)
            .await
            .map(|r| r.get(0))
            .map_err(|e| AppError::db_error("Failed to count statistics", Some(&e.to_string())))?;

        let items = data_q
            .fetch_all(&*self.db)
            .await
            .map_err(|e| AppError::db_error("Failed to query statistics", Some(&e.to_string())))?;

        Ok((items, total))
    }

    async fn update(&self, id: i32, statistic: &StatisticUpdateRequest) -> AppResult<Statistic> {
        let existing = self
            .get_by_id(id)
            .await?
            .ok_or_else(|| AppError::resource_not_found("Statistic not found"))?;

        let new_value = statistic.value.unwrap_or(existing.value);
        let new_unit = statistic.unit.as_deref().unwrap_or(&existing.unit);
        let new_category = statistic
            .category
            .as_deref()
            .or(existing.category.as_deref());
        let new_sub_category = statistic
            .sub_category
            .as_deref()
            .or(existing.sub_category.as_deref());

        let result = sqlx::query_as::<_, Statistic>(
            "UPDATE statistics SET value = $1, unit = $2, category = $3, sub_category = $4, update_time = NOW() WHERE id = $5 RETURNING *",
        )
        .bind(new_value)
        .bind(new_unit)
        .bind(new_category)
        .bind(new_sub_category)
        .bind(id)
        .fetch_optional(&*self.db)
        .await
        .map_err(|e| AppError::db_error("Failed to update statistic", Some(&e.to_string())))?
        .ok_or_else(|| AppError::resource_not_found("Statistic not found after update"))?;

        Ok(result)
    }

    async fn delete(&self, id: i32) -> AppResult<bool> {
        let result = sqlx::query("DELETE FROM statistics WHERE id = $1")
            .bind(id)
            .execute(&*self.db)
            .await
            .map_err(|e| AppError::db_error("Failed to delete statistic", Some(&e.to_string())))?;

        Ok(result.rows_affected() > 0)
    }

    async fn get_summary(&self, query: &StatisticQuery) -> AppResult<StatisticSummary> {
        // 构建与 get_by_query 相同的条件
        let mut conditions = Vec::new();
        if query.stat_type.is_some() {
            conditions.push(format!("stat_type = $1"));
        }
        if query.category.is_some() {
            conditions.push(format!("category = ${}", conditions.len() + 1));
        }
        if query.sub_category.is_some() {
            conditions.push(format!("sub_category = ${}", conditions.len() + 1));
        }
        if query.period.is_some() {
            conditions.push(format!("period = ${}", conditions.len() + 1));
        }
        if query.start_date.is_some() {
            conditions.push(format!("period_start >= ${}", conditions.len() + 1));
        }
        if query.end_date.is_some() {
            conditions.push(format!("period_end <= ${}", conditions.len() + 1));
        }

        let where_clause = if conditions.is_empty() {
            String::from("")
        } else {
            format!("WHERE {}", conditions.join(" AND "))
        };

        let sql = format!(
            "SELECT COUNT(*)::bigint, COALESCE(SUM(value), 0)::float8, COALESCE(AVG(value), 0)::float8, COALESCE(MIN(value), 0)::float8, COALESCE(MAX(value), 0)::float8 FROM statistics {where_clause}"
        );

        let mut q = sqlx::query(&sql);
        if let Some(v) = &query.stat_type {
            q = q.bind(v);
        }
        if let Some(v) = &query.category {
            q = q.bind(v);
        }
        if let Some(v) = &query.sub_category {
            q = q.bind(v);
        }
        if let Some(v) = &query.period {
            q = q.bind(v);
        }
        if let Some(v) = &query.start_date {
            q = q.bind(v);
        }
        if let Some(v) = &query.end_date {
            q = q.bind(v);
        }

        let row = q.fetch_one(&*self.db).await.map_err(|e| {
            AppError::db_error("Failed to get statistic summary", Some(&e.to_string()))
        })?;

        let summary = StatisticSummary {
            total_count: row.get::<i64, _>(0),
            total_value: row.get::<f64, _>(1),
            average_value: row.get::<f64, _>(2),
            min_value: row.get::<f64, _>(3),
            max_value: row.get::<f64, _>(4),
            period: query.period.clone().unwrap_or_else(|| "all".to_string()),
        };

        Ok(summary)
    }

    async fn get_trend(&self, query: &StatisticQuery) -> AppResult<Vec<StatisticTrendPoint>> {
        // 构建条件，按时间段聚合
        let mut conditions = Vec::new();
        if query.stat_type.is_some() {
            conditions.push(format!("stat_type = $1"));
        }
        if query.category.is_some() {
            conditions.push(format!("category = ${}", conditions.len() + 1));
        }
        if query.sub_category.is_some() {
            conditions.push(format!("sub_category = ${}", conditions.len() + 1));
        }
        if query.period.is_some() {
            conditions.push(format!("period = ${}", conditions.len() + 1));
        }
        if query.start_date.is_some() {
            conditions.push(format!("period_start >= ${}", conditions.len() + 1));
        }
        if query.end_date.is_some() {
            conditions.push(format!("period_end <= ${}", conditions.len() + 1));
        }

        let where_clause = if conditions.is_empty() {
            String::from("")
        } else {
            format!("WHERE {}", conditions.join(" AND "))
        };

        let sql = format!(
            "SELECT period, SUM(value)::float8 as total_value, MIN(period_start) as p_start FROM statistics {where_clause} GROUP BY period ORDER BY p_start"
        );

        let mut q = sqlx::query(&sql);
        if let Some(v) = &query.stat_type {
            q = q.bind(v);
        }
        if let Some(v) = &query.category {
            q = q.bind(v);
        }
        if let Some(v) = &query.sub_category {
            q = q.bind(v);
        }
        if let Some(v) = &query.period {
            q = q.bind(v);
        }
        if let Some(v) = &query.start_date {
            q = q.bind(v);
        }
        if let Some(v) = &query.end_date {
            q = q.bind(v);
        }

        let rows = q.fetch_all(&*self.db).await.map_err(|e| {
            AppError::db_error("Failed to get statistic trend", Some(&e.to_string()))
        })?;

        let points: Vec<StatisticTrendPoint> = rows
            .iter()
            .map(|r| {
                let period: String = r.get("period");
                let value: f64 = r.get("total_value");
                let date: chrono::NaiveDateTime = r.get("p_start");
                StatisticTrendPoint {
                    period,
                    value,
                    date: chrono::DateTime::from_naive_utc_and_offset(date, chrono::Utc),
                }
            })
            .collect();

        Ok(points)
    }

    async fn batch_create(&self, statistics: &[Statistic]) -> AppResult<Vec<Statistic>> {
        if statistics.is_empty() {
            return Ok(vec![]);
        }

        // 构建批量插入查询
        let placeholders = statistics
            .iter()
            .enumerate()
            .map(|(i, _)| {
                let start = i * 10 + 1;
                format!(
                    "(${}, ${}, ${}, ${}, ${}, ${}, ${}, ${}, ${}, ${})",
                    start,
                    start + 1,
                    start + 2,
                    start + 3,
                    start + 4,
                    start + 5,
                    start + 6,
                    start + 7,
                    start + 8,
                    start + 9
                )
            })
            .collect::<Vec<_>>()
            .join(", ");

        let query = format!(
            r#"INSERT INTO statistics (
                stat_type,
                value,
                unit,
                category,
                sub_category,
                period,
                period_start,
                period_end,
                create_time,
                update_time
            ) VALUES {}
            RETURNING *"#,
            placeholders
        );

        // 构建参数
        let mut query_builder = sqlx::query_as::<_, Statistic>(&query);
        for stat in statistics {
            query_builder = query_builder
                .bind(&stat.stat_type)
                .bind(stat.value)
                .bind(&stat.unit)
                .bind(&stat.category)
                .bind(&stat.sub_category)
                .bind(&stat.period)
                .bind(stat.period_start)
                .bind(stat.period_end)
                .bind(stat.create_time)
                .bind(stat.update_time);
        }

        let result = query_builder.fetch_all(&*self.db).await.map_err(|e| {
            AppError::db_error("Failed to batch create statistics", Some(&e.to_string()))
        })?;

        Ok(result)
    }
}
