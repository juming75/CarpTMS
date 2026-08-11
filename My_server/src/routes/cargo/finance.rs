use actix_web::{web, HttpResponse};
use chrono::{TimeZone, Utc};
use std::sync::Arc;
use tracing::{error, info, warn};

use crate::application::services::finance_service::FinanceService;
use crate::domain::entities::finance::{
    FinanceCostQuery, FinanceInvoiceQuery, FinanceStatisticsQuery,
};
use crate::errors::{
    created_response_with_message, success_response_with_message, AppError, AppResult,
};
use crate::schemas::{
    FinanceCostCreate, FinanceCostResponse, FinanceCostUpdate, FinanceInvoiceCreate,
    FinanceInvoiceResponse, FinanceInvoiceUpdate, FinanceStatisticsResponse, PagedResponse,
};

// 获取费用列表(支持分页和筛选)
#[utoipa::path(
    path = "/api/finance/costs",
    get,
    responses(
        (status = 200, description = "Finance costs fetched successfully", body = ApiResponse<PagedResponse<FinanceCostResponse>>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn get_finance_costs(
    finance_service: web::Data<Arc<dyn FinanceService>>,
    query: web::Query<FinanceCostQuery>,
) -> AppResult<HttpResponse> {
    let query = query.into_inner();
    let page = query.page.unwrap_or(1);
    let page_size = query.page_size.unwrap_or(20);

    match finance_service.get_finance_costs(query).await {
        Ok((costs, total)) => {
            let cost_responses: Vec<FinanceCostResponse> = costs
                .into_iter()
                .map(|cost| FinanceCostResponse {
                    cost_id: cost.cost_id,
                    cost_type: cost.cost_type,
                    amount: cost.amount,
                    description: cost.description,
                    cost_date: cost.cost_date.format("%Y-%m-%d").to_string(),
                    create_time: Utc.from_utc_datetime(&cost.create_time),
                    update_time: cost.update_time.map(|t| Utc.from_utc_datetime(&t)),
                })
                .collect::<Vec<FinanceCostResponse>>();

            let pages = if total % page_size as i64 == 0 {
                total / page_size as i64
            } else {
                total / page_size as i64 + 1
            };

            Ok(success_response_with_message(
                "Finance costs fetched successfully",
                PagedResponse {
                    list: cost_responses,
                    total,
                    page,
                    page_size,
                    pages: pages as i32,
                },
            ))
        },
        Err(e) => {
            error!("Failed to fetch finance costs: {:?}", e);
            Err(AppError::db_error("Failed to fetch finance costs", None))
        },
    }
}

// 创建费用
#[utoipa::path(
    path = "/api/finance/costs",
    post,
    request_body = FinanceCostCreate,
    responses(
        (status = 201, description = "Finance cost created successfully", body = ApiResponse<FinanceCostResponse>),
        (status = 400, description = "Invalid request parameters", body = ApiResponse<()>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn create_finance_cost(
    finance_service: web::Data<Arc<dyn FinanceService>>,
    cost: web::Json<FinanceCostCreate>,
) -> AppResult<HttpResponse> {
    let cost_data = cost.into_inner();
    let description = cost_data.description.clone();
    info!("Creating finance cost: {}", description);

    match finance_service
        .create_finance_cost(crate::domain::entities::finance::FinanceCostCreate {
            cost_type: cost_data.cost_type,
            amount: cost_data.amount,
            description: cost_data.description,
            cost_date: cost_data.cost_date,
        })
        .await
    {
        Ok(cost) => {
            let response = FinanceCostResponse {
                cost_id: cost.cost_id,
                cost_type: cost.cost_type,
                amount: cost.amount,
                description: cost.description,
                cost_date: cost.cost_date.format("%Y-%m-%d").to_string(),
                create_time: Utc.from_utc_datetime(&cost.create_time),
                update_time: cost.update_time.map(|t| Utc.from_utc_datetime(&t)),
            };

            info!(
                "Finance cost created successfully: {}",
                response.description
            );
            Ok(created_response_with_message(
                "Finance cost created successfully",
                response,
            ))
        },
        Err(e) => {
            error!("Failed to create finance cost: {:?}", e);
            Err(AppError::db_error("Failed to create finance cost", None))
        },
    }
}

// 获取费用详情
#[utoipa::path(
    path = "/api/finance/costs/{cost_id}",
    get,
    responses(
        (status = 200, description = "Finance cost fetched successfully", body = ApiResponse<FinanceCostResponse>),
        (status = 404, description = "Finance cost not found", body = ApiResponse<()>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn get_finance_cost(
    finance_service: web::Data<Arc<dyn FinanceService>>,
    cost_id: web::Path<i32>,
) -> AppResult<HttpResponse> {
    let cost_id = cost_id.into_inner();

    match finance_service.get_finance_cost(cost_id).await {
        Ok(Some(cost)) => {
            let response = FinanceCostResponse {
                cost_id: cost.cost_id,
                cost_type: cost.cost_type,
                amount: cost.amount,
                description: cost.description,
                cost_date: cost.cost_date.format("%Y-%m-%d").to_string(),
                create_time: Utc.from_utc_datetime(&cost.create_time),
                update_time: cost.update_time.map(|t| Utc.from_utc_datetime(&t)),
            };

            Ok(success_response_with_message(
                "Finance cost fetched successfully",
                response,
            ))
        },
        Ok(None) => {
            warn!("Finance cost not found: {}", cost_id);
            Err(AppError::not_found_error(
                "Finance cost not found".to_string(),
            ))
        },
        Err(e) => {
            error!("Failed to fetch finance cost: {:?}", e);
            Err(AppError::db_error("Failed to fetch finance cost", None))
        },
    }
}

// 更新费用
#[utoipa::path(
    path = "/api/finance/costs/{cost_id}",
    put,
    request_body = FinanceCostUpdate,
    responses(
        (status = 200, description = "Finance cost updated successfully", body = ApiResponse<FinanceCostResponse>),
        (status = 404, description = "Finance cost not found", body = ApiResponse<()>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn update_finance_cost(
    finance_service: web::Data<Arc<dyn FinanceService>>,
    cost_id: web::Path<i32>,
    cost: web::Json<FinanceCostUpdate>,
) -> AppResult<HttpResponse> {
    let cost_id = cost_id.into_inner();
    let cost_data = cost.into_inner();

    match finance_service
        .update_finance_cost(
            cost_id,
            crate::domain::entities::finance::FinanceCostUpdate {
                cost_type: cost_data.cost_type,
                amount: cost_data.amount,
                description: cost_data.description,
                cost_date: cost_data.cost_date,
            },
        )
        .await
    {
        Ok(Some(cost)) => {
            let response = FinanceCostResponse {
                cost_id: cost.cost_id,
                cost_type: cost.cost_type,
                amount: cost.amount,
                description: cost.description,
                cost_date: cost.cost_date.format("%Y-%m-%d").to_string(),
                create_time: Utc.from_utc_datetime(&cost.create_time),
                update_time: cost.update_time.map(|t| Utc.from_utc_datetime(&t)),
            };

            info!(
                "Finance cost updated successfully: {}",
                response.description
            );
            Ok(success_response_with_message(
                "Finance cost updated successfully",
                response,
            ))
        },
        Ok(None) => {
            warn!("Finance cost not found for update: {}", cost_id);
            Err(AppError::not_found_error(
                "Finance cost not found".to_string(),
            ))
        },
        Err(e) => {
            error!("Failed to update finance cost: {:?}", e);
            Err(AppError::db_error("Failed to update finance cost", None))
        },
    }
}

// 删除费用
#[utoipa::path(
    path = "/api/finance/costs/{cost_id}",
    delete,
    responses(
        (status = 200, description = "Finance cost deleted successfully", body = ApiResponse<()>),
        (status = 404, description = "Finance cost not found", body = ApiResponse<()>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn delete_finance_cost(
    finance_service: web::Data<Arc<dyn FinanceService>>,
    cost_id: web::Path<i32>,
) -> AppResult<HttpResponse> {
    let cost_id = cost_id.into_inner();

    match finance_service.delete_finance_cost(cost_id).await {
        Ok(true) => {
            info!("Finance cost deleted successfully: {}", cost_id);
            Ok(success_response_with_message(
                "Finance cost deleted successfully",
                (),
            ))
        },
        Ok(false) => {
            warn!("Finance cost not found for deletion: {}", cost_id);
            Err(AppError::not_found_error(
                "Finance cost not found".to_string(),
            ))
        },
        Err(e) => {
            error!("Failed to delete finance cost: {:?}", e);
            Err(AppError::db_error("Failed to delete finance cost", None))
        },
    }
}

// 获取发票列表(支持分页和筛选)
#[utoipa::path(
    path = "/api/finance/invoices",
    get,
    responses(
        (status = 200, description = "Finance invoices fetched successfully", body = ApiResponse<PagedResponse<FinanceInvoiceResponse>>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn get_finance_invoices(
    finance_service: web::Data<Arc<dyn FinanceService>>,
    query: web::Query<FinanceInvoiceQuery>,
) -> AppResult<HttpResponse> {
    let query = query.into_inner();
    let page = query.page.unwrap_or(1);
    let page_size = query.page_size.unwrap_or(20);

    match finance_service.get_finance_invoices(query).await {
        Ok((invoices, total)) => {
            let invoice_responses: Vec<FinanceInvoiceResponse> = invoices
                .into_iter()
                .map(|invoice| FinanceInvoiceResponse {
                    invoice_id: invoice.invoice_id,
                    invoice_number: invoice.invoice_number,
                    amount: invoice.amount,
                    invoice_date: invoice.invoice_date.format("%Y-%m-%d").to_string(),
                    description: invoice.description,
                    create_time: Utc.from_utc_datetime(&invoice.create_time),
                    update_time: invoice.update_time.map(|t| Utc.from_utc_datetime(&t)),
                })
                .collect::<Vec<FinanceInvoiceResponse>>();

            let pages = if total % page_size as i64 == 0 {
                total / page_size as i64
            } else {
                total / page_size as i64 + 1
            };

            Ok(success_response_with_message(
                "Finance invoices fetched successfully",
                PagedResponse {
                    list: invoice_responses,
                    total,
                    page,
                    page_size,
                    pages: pages as i32,
                },
            ))
        },
        Err(e) => {
            error!("Failed to fetch finance invoices: {:?}", e);
            Err(AppError::db_error("Failed to fetch finance invoices", None))
        },
    }
}

// 创建发票
#[utoipa::path(
    path = "/api/finance/invoices",
    post,
    request_body = FinanceInvoiceCreate,
    responses(
        (status = 201, description = "Finance invoice created successfully", body = ApiResponse<FinanceInvoiceResponse>),
        (status = 400, description = "Invalid request parameters", body = ApiResponse<()>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn create_finance_invoice(
    finance_service: web::Data<Arc<dyn FinanceService>>,
    invoice: web::Json<FinanceInvoiceCreate>,
) -> AppResult<HttpResponse> {
    let invoice_data = invoice.into_inner();
    let invoice_number = invoice_data.invoice_number.clone();
    info!("Creating finance invoice: {}", invoice_number);

    match finance_service
        .create_finance_invoice(crate::domain::entities::finance::FinanceInvoiceCreate {
            invoice_number: invoice_data.invoice_number,
            amount: invoice_data.amount,
            invoice_date: invoice_data.invoice_date,
            description: invoice_data.description,
        })
        .await
    {
        Ok(invoice) => {
            let response = FinanceInvoiceResponse {
                invoice_id: invoice.invoice_id,
                invoice_number: invoice.invoice_number,
                amount: invoice.amount,
                invoice_date: invoice.invoice_date.format("%Y-%m-%d").to_string(),
                description: invoice.description,
                create_time: Utc.from_utc_datetime(&invoice.create_time),
                update_time: invoice.update_time.map(|t| Utc.from_utc_datetime(&t)),
            };

            info!(
                "Finance invoice created successfully: {}",
                response.invoice_number
            );
            Ok(created_response_with_message(
                "Finance invoice created successfully",
                response,
            ))
        },
        Err(e) => {
            let error_msg = e.to_string();
            if error_msg.contains("Invoice number already exists") {
                return Err(AppError::bad_request("Invoice number already exists"));
            }
            error!("Failed to create finance invoice: {:?}", e);
            Err(AppError::db_error("Failed to create finance invoice", None))
        },
    }
}

// 获取发票详情
#[utoipa::path(
    path = "/api/finance/invoices/{invoice_id}",
    get,
    responses(
        (status = 200, description = "Finance invoice fetched successfully", body = ApiResponse<FinanceInvoiceResponse>),
        (status = 404, description = "Finance invoice not found", body = ApiResponse<()>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn get_finance_invoice(
    finance_service: web::Data<Arc<dyn FinanceService>>,
    invoice_id: web::Path<i32>,
) -> AppResult<HttpResponse> {
    let invoice_id = invoice_id.into_inner();

    match finance_service.get_finance_invoice(invoice_id).await {
        Ok(Some(invoice)) => {
            let response = FinanceInvoiceResponse {
                invoice_id: invoice.invoice_id,
                invoice_number: invoice.invoice_number,
                amount: invoice.amount,
                invoice_date: invoice.invoice_date.format("%Y-%m-%d").to_string(),
                description: invoice.description,
                create_time: Utc.from_utc_datetime(&invoice.create_time),
                update_time: invoice.update_time.map(|t| Utc.from_utc_datetime(&t)),
            };

            Ok(success_response_with_message(
                "Finance invoice fetched successfully",
                response,
            ))
        },
        Ok(None) => {
            warn!("Finance invoice not found: {}", invoice_id);
            Err(AppError::not_found_error(
                "Finance invoice not found".to_string(),
            ))
        },
        Err(e) => {
            error!("Failed to fetch finance invoice: {:?}", e);
            Err(AppError::db_error("Failed to fetch finance invoice", None))
        },
    }
}

// 更新发票
#[utoipa::path(
    path = "/api/finance/invoices/{invoice_id}",
    put,
    request_body = FinanceInvoiceUpdate,
    responses(
        (status = 200, description = "Finance invoice updated successfully", body = ApiResponse<FinanceInvoiceResponse>),
        (status = 400, description = "Invalid request parameters", body = ApiResponse<()>),
        (status = 404, description = "Finance invoice not found", body = ApiResponse<()>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn update_finance_invoice(
    finance_service: web::Data<Arc<dyn FinanceService>>,
    invoice_id: web::Path<i32>,
    invoice: web::Json<FinanceInvoiceUpdate>,
) -> AppResult<HttpResponse> {
    let invoice_id = invoice_id.into_inner();
    let invoice_data = invoice.into_inner();

    match finance_service
        .update_finance_invoice(
            invoice_id,
            crate::domain::entities::finance::FinanceInvoiceUpdate {
                invoice_number: invoice_data.invoice_number,
                amount: invoice_data.amount,
                invoice_date: invoice_data.invoice_date,
                description: invoice_data.description,
            },
        )
        .await
    {
        Ok(Some(invoice)) => {
            let response = FinanceInvoiceResponse {
                invoice_id: invoice.invoice_id,
                invoice_number: invoice.invoice_number,
                amount: invoice.amount,
                invoice_date: invoice.invoice_date.format("%Y-%m-%d").to_string(),
                description: invoice.description,
                create_time: Utc.from_utc_datetime(&invoice.create_time),
                update_time: invoice.update_time.map(|t| Utc.from_utc_datetime(&t)),
            };

            info!(
                "Finance invoice updated successfully: {}",
                response.invoice_number
            );
            Ok(success_response_with_message(
                "Finance invoice updated successfully",
                response,
            ))
        },
        Ok(None) => {
            warn!("Finance invoice not found for update: {}", invoice_id);
            Err(AppError::not_found_error(
                "Finance invoice not found".to_string(),
            ))
        },
        Err(e) => {
            let error_msg = e.to_string();
            if error_msg.contains("Invoice number already exists") {
                return Err(AppError::bad_request("Invoice number already exists"));
            }
            error!("Failed to update finance invoice: {:?}", e);
            Err(AppError::db_error("Failed to update finance invoice", None))
        },
    }
}

// 删除发票
#[utoipa::path(
    path = "/api/finance/invoices/{invoice_id}",
    delete,
    responses(
        (status = 200, description = "Finance invoice deleted successfully", body = ApiResponse<()>),
        (status = 404, description = "Finance invoice not found", body = ApiResponse<()>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn delete_finance_invoice(
    finance_service: web::Data<Arc<dyn FinanceService>>,
    invoice_id: web::Path<i32>,
) -> AppResult<HttpResponse> {
    let invoice_id = invoice_id.into_inner();

    match finance_service.delete_finance_invoice(invoice_id).await {
        Ok(true) => {
            info!("Finance invoice deleted successfully: {}", invoice_id);
            Ok(success_response_with_message(
                "Finance invoice deleted successfully",
                (),
            ))
        },
        Ok(false) => {
            warn!("Finance invoice not found for deletion: {}", invoice_id);
            Err(AppError::not_found_error(
                "Finance invoice not found".to_string(),
            ))
        },
        Err(e) => {
            error!("Failed to delete finance invoice: {:?}", e);
            Err(AppError::db_error("Failed to delete finance invoice", None))
        },
    }
}

// 获取财务统计数据
#[utoipa::path(
    path = "/api/finance/statistics",
    get,
    responses(
        (status = 200, description = "Finance statistics fetched successfully", body = ApiResponse<FinanceStatisticsResponse>),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn get_finance_statistics(
    finance_service: web::Data<Arc<dyn FinanceService>>,
    query: web::Query<FinanceStatisticsQuery>,
) -> AppResult<HttpResponse> {
    let query = query.into_inner();

    match finance_service.get_finance_statistics(query).await {
        Ok(statistics) => {
            let response = FinanceStatisticsResponse {
                total_cost: statistics.total_cost,
                total_invoice: statistics.total_invoice,
                balance: statistics.balance,
            };

            Ok(success_response_with_message(
                "Finance statistics fetched successfully",
                response,
            ))
        },
        Err(e) => {
            error!("Failed to fetch finance statistics: {:?}", e);
            Err(AppError::db_error(
                "Failed to fetch finance statistics",
                None,
            ))
        },
    }
}

// 导出财务数据
#[utoipa::path(
    path = "/api/finance/export",
    get,
    responses(
        (status = 200, description = "Finance data exported successfully", body = String),
        (status = 500, description = "Internal server error", body = ApiResponse<()>)
    )
)]
pub async fn export_finance_data(
    finance_service: web::Data<Arc<dyn FinanceService>>,
    query: web::Query<FinanceStatisticsQuery>,
) -> AppResult<HttpResponse> {
    let query = query.into_inner();

    let (costs, _cost_total) = match finance_service
        .get_finance_costs(FinanceCostQuery {
            page: None,
            page_size: None,
            cost_type: query.cost_type.clone(),
            start_date: query.start_date.clone(),
            end_date: query.end_date.clone(),
        })
        .await
    {
        Ok(data) => data,
        Err(e) => {
            error!("Failed to fetch costs for export: {:?}", e);
            return Err(AppError::db_error("Failed to fetch costs for export", None));
        },
    };

    let (invoices, _invoice_total) = match finance_service
        .get_finance_invoices(FinanceInvoiceQuery {
            page: None,
            page_size: None,
            invoice_number: None,
            start_date: query.start_date.clone(),
            end_date: query.end_date.clone(),
        })
        .await
    {
        Ok(data) => data,
        Err(e) => {
            error!("Failed to fetch invoices for export: {:?}", e);
            return Err(AppError::db_error(
                "Failed to fetch invoices for export",
                None,
            ));
        },
    };

    let mut csv_content = String::new();
    csv_content.push_str("类型,ID,费用类型/发票号,金额,日期,描述\n");

    for cost in &costs {
        csv_content.push_str(&format!(
            "费用,{},{},{:.2},{},{}\n",
            cost.cost_id,
            cost.cost_type,
            cost.amount,
            cost.cost_date.format("%Y-%m-%d"),
            cost.description.replace(',', "，")
        ));
    }

    for invoice in &invoices {
        csv_content.push_str(&format!(
            "发票,{},{},{:.2},{},{}\n",
            invoice.invoice_id,
            invoice.invoice_number,
            invoice.amount,
            invoice.invoice_date.format("%Y-%m-%d"),
            invoice.description.replace(',', "，")
        ));
    }

    let filename = format!(
        "finance_export_{}.csv",
        chrono::Local::now().format("%Y%m%d%H%M%S")
    );

    Ok(HttpResponse::Ok()
        .content_type("text/csv; charset=utf-8")
        .insert_header((
            "Content-Disposition",
            format!("attachment; filename=\"{}\"", filename),
        ))
        .body(csv_content))
}

// 配置财务路由
pub fn configure_finance_routes(cfg: &mut web::ServiceConfig) {
    cfg
        // 费用管理路由
        .route("/finance/costs", web::get().to(get_finance_costs))
        .route("/finance/costs", web::post().to(create_finance_cost))
        .route("/finance/costs/{cost_id}", web::get().to(get_finance_cost))
        .route(
            "/finance/costs/{cost_id}",
            web::put().to(update_finance_cost),
        )
        .route(
            "/finance/costs/{cost_id}",
            web::delete().to(delete_finance_cost),
        )
        // 发票管理路由
        .route("/finance/invoices", web::get().to(get_finance_invoices))
        .route("/finance/invoices", web::post().to(create_finance_invoice))
        .route(
            "/finance/invoices/{invoice_id}",
            web::get().to(get_finance_invoice),
        )
        .route(
            "/finance/invoices/{invoice_id}",
            web::put().to(update_finance_invoice),
        )
        .route(
            "/finance/invoices/{invoice_id}",
            web::delete().to(delete_finance_invoice),
        )
        // 统计路由
        .route("/finance/statistics", web::get().to(get_finance_statistics))
        // 导出路由
        .route("/finance/export", web::get().to(export_finance_data));
}
