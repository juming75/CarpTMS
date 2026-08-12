//! 排班管理路由（前端 Scheduling.vue 的 /api/schedules 契约）
//!
//! 表结构见 migrations/20260812000001_create_schedules.sql

use actix_web::{web, HttpResponse};
use serde::Deserialize;
use serde_json::json;
use sqlx::Row;

use crate::errors::{success_response, AppResult};
use crate::schemas::PagedResponse;

#[derive(Debug, Deserialize)]
pub struct ScheduleQuery {
    pub page: Option<i32>,
    pub page_size: Option<i32>,
    pub driver_id: Option<i32>,
    pub vehicle_id: Option<i32>,
    pub schedule_date: Option<String>,
    pub shift: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ScheduleCreate {
    pub driver_id: i32,
    pub vehicle_id: i32,
    pub schedule_date: String,
    pub shift: Option<String>,
    pub start_time: Option<String>,
    pub end_time: Option<String>,
    pub route: Option<String>,
    pub remark: Option<String>,
    pub status: Option<i32>,
}

#[derive(Debug, Deserialize)]
pub struct ScheduleUpdate {
    pub driver_id: Option<i32>,
    pub vehicle_id: Option<i32>,
    pub schedule_date: Option<String>,
    pub shift: Option<String>,
    pub start_time: Option<String>,
    pub end_time: Option<String>,
    pub route: Option<String>,
    pub remark: Option<String>,
    pub status: Option<i32>,
}

/// GET /api/schedules — 排班列表（关联司机姓名与车牌）
#[utoipa::path(
    get,
    path = "/api/v1/schedules",
    tag = "Schedules",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_schedules(
    pool: web::Data<sqlx::PgPool>,
    query: web::Query<ScheduleQuery>,
) -> AppResult<HttpResponse> {
    let page = query.page.unwrap_or(1).max(1);
    let page_size = query.page_size.unwrap_or(20).clamp(1, 200);
    let offset = (page - 1) * page_size;

    let rows = sqlx::query(
        r#"SELECT s.schedule_id, s.driver_id, COALESCE(d.driver_name, '') AS driver_name,
                  s.vehicle_id, COALESCE(v.license_plate, '') AS license_plate,
                  s.schedule_date, s.shift, s.start_time, s.end_time,
                  s.route, s.status, s.remark
           FROM schedules s
           LEFT JOIN drivers d ON d.driver_id = s.driver_id
           LEFT JOIN vehicles v ON v.vehicle_id = s.vehicle_id
           WHERE ($1::int IS NULL OR s.driver_id = $1)
             AND ($2::int IS NULL OR s.vehicle_id = $2)
             AND ($3::date IS NULL OR s.schedule_date = $3::date)
             AND ($4::text IS NULL OR s.shift = $4)
           ORDER BY s.schedule_date DESC, s.schedule_id DESC
           LIMIT $5 OFFSET $6"#,
    )
    .bind(query.driver_id)
    .bind(query.vehicle_id)
    .bind(&query.schedule_date)
    .bind(&query.shift)
    .bind(page_size)
    .bind(offset)
    .fetch_all(pool.get_ref())
    .await
    .unwrap_or_default();

    let total: (i64,) = sqlx::query_as(
        r#"SELECT COUNT(*) FROM schedules s
           WHERE ($1::int IS NULL OR s.driver_id = $1)
             AND ($2::int IS NULL OR s.vehicle_id = $2)
             AND ($3::date IS NULL OR s.schedule_date = $3::date)
             AND ($4::text IS NULL OR s.shift = $4)"#,
    )
    .bind(query.driver_id)
    .bind(query.vehicle_id)
    .bind(&query.schedule_date)
    .bind(&query.shift)
    .fetch_one(pool.get_ref())
    .await
    .unwrap_or((0,));

    let list: Vec<serde_json::Value> = rows
        .iter()
        .map(|r| {
            json!({
                "schedule_id": r.get::<i32, _>("schedule_id"),
                "driver_id": r.get::<i32, _>("driver_id"),
                "driver_name": r.get::<String, _>("driver_name"),
                "vehicle_id": r.get::<i32, _>("vehicle_id"),
                "license_plate": r.get::<String, _>("license_plate"),
                "schedule_date": r.get::<chrono::NaiveDate, _>("schedule_date").format("%Y-%m-%d").to_string(),
                "shift": r.get::<String, _>("shift"),
                "start_time": r.get::<String, _>("start_time"),
                "end_time": r.get::<String, _>("end_time"),
                "route": r.get::<String, _>("route"),
                "status": r.get::<i32, _>("status"),
                "remark": r.get::<String, _>("remark")
            })
        })
        .collect();

    let pages = ((total.0 as f64) / (page_size as f64)).ceil() as i32;
    Ok(success_response(Some(PagedResponse {
        list,
        total: total.0,
        page,
        page_size,
        pages,
    })))
}

/// POST /api/schedules — 创建排班
#[utoipa::path(
    post,
    path = "/api/v1/schedules",
    tag = "Schedules",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn create_schedule(
    pool: web::Data<sqlx::PgPool>,
    body: web::Json<ScheduleCreate>,
) -> AppResult<HttpResponse> {
    let row = sqlx::query(
        r#"INSERT INTO schedules
               (driver_id, vehicle_id, schedule_date, shift, start_time, end_time, route, remark, status)
           VALUES ($1, $2, $3::date, $4, $5, $6, $7, $8, $9)
           RETURNING schedule_id"#,
    )
    .bind(body.driver_id)
    .bind(body.vehicle_id)
    .bind(&body.schedule_date)
    .bind(body.shift.clone().unwrap_or_else(|| "morning".to_string()))
    .bind(body.start_time.clone().unwrap_or_default())
    .bind(body.end_time.clone().unwrap_or_default())
    .bind(body.route.clone().unwrap_or_default())
    .bind(body.remark.clone().unwrap_or_default())
    .bind(body.status.unwrap_or(1))
    .fetch_one(pool.get_ref())
    .await
    .map_err(|e| {
        crate::errors::AppError::db_error("创建排班失败", Some(&e.to_string()))
    })?;

    Ok(success_response(Some(json!({
        "schedule_id": row.get::<i32, _>("schedule_id")
    }))))
}

/// PUT /api/schedules/{schedule_id} — 更新排班（仅更新提供的字段）
#[utoipa::path(
    put,
    path = "/api/v1/schedules/{schedule_id}",
    tag = "Schedules",
    params(("schedule_id" = i32, Path, description = "排班ID")),
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn update_schedule(
    pool: web::Data<sqlx::PgPool>,
    path: web::Path<i32>,
    body: web::Json<ScheduleUpdate>,
) -> AppResult<HttpResponse> {
    let schedule_id = path.into_inner();

    let affected = sqlx::query(
        r#"UPDATE schedules SET
               driver_id = COALESCE($1, driver_id),
               vehicle_id = COALESCE($2, vehicle_id),
               schedule_date = COALESCE($3::date, schedule_date),
               shift = COALESCE($4, shift),
               start_time = COALESCE($5, start_time),
               end_time = COALESCE($6, end_time),
               route = COALESCE($7, route),
               remark = COALESCE($8, remark),
               status = COALESCE($9, status),
               update_time = NOW()
           WHERE schedule_id = $10"#,
    )
    .bind(body.driver_id)
    .bind(body.vehicle_id)
    .bind(&body.schedule_date)
    .bind(&body.shift)
    .bind(&body.start_time)
    .bind(&body.end_time)
    .bind(&body.route)
    .bind(&body.remark)
    .bind(body.status)
    .bind(schedule_id)
    .execute(pool.get_ref())
    .await
    .map_err(|e| crate::errors::AppError::db_error("更新排班失败", Some(&e.to_string())))?;

    if affected.rows_affected() == 0 {
        return Err(crate::errors::AppError::resource_not_found(&format!(
            "排班记录不存在: schedule_id={}",
            schedule_id
        )));
    }

    Ok(success_response(Some(
        json!({ "schedule_id": schedule_id }),
    )))
}

/// DELETE /api/schedules/{schedule_id} — 删除排班
#[utoipa::path(
    delete,
    path = "/api/v1/schedules/{schedule_id}",
    tag = "Schedules",
    params(("schedule_id" = i32, Path, description = "排班ID")),
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn delete_schedule(
    pool: web::Data<sqlx::PgPool>,
    path: web::Path<i32>,
) -> AppResult<HttpResponse> {
    let schedule_id = path.into_inner();

    let affected = sqlx::query("DELETE FROM schedules WHERE schedule_id = $1")
        .bind(schedule_id)
        .execute(pool.get_ref())
        .await
        .map_err(|e| crate::errors::AppError::db_error("删除排班失败", Some(&e.to_string())))?;

    if affected.rows_affected() == 0 {
        return Err(crate::errors::AppError::resource_not_found(&format!(
            "排班记录不存在: schedule_id={}",
            schedule_id
        )));
    }

    Ok(success_response(Some(
        json!({ "schedule_id": schedule_id }),
    )))
}

pub fn configure_schedule_routes(cfg: &mut web::ServiceConfig) {
    cfg.route("/schedules", web::get().to(get_schedules))
        .route("/schedules", web::post().to(create_schedule))
        .route("/schedules/{schedule_id}", web::put().to(update_schedule))
        .route(
            "/schedules/{schedule_id}",
            web::delete().to(delete_schedule),
        );
}
