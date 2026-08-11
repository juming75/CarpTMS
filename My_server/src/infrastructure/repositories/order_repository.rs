//! / 订单仓库PostgreSQL实现

use anyhow::Result;
use sqlx::{PgPool, Row};
use std::sync::Arc;

use crate::domain::entities::order::{
    Order, OrderCreate, OrderItem, OrderItemCreate, OrderItemUpdate, OrderQuery, OrderUpdate,
};
use crate::domain::use_cases::order::OrderRepository;
use crate::utils::safe_query_builder::{SafeParam, SafeQueryBuilder};

use super::helpers;

/// 订单仓库PostgreSQL实现
pub struct PgOrderRepository {
    pool: Arc<PgPool>,
}

impl PgOrderRepository {
    /// 创建订单仓库实例
    pub fn new(pool: Arc<PgPool>) -> Self {
        Self { pool }
    }
}

#[async_trait::async_trait]
impl OrderRepository for PgOrderRepository {
    /// 获取订单列表
    async fn get_orders(&self, query: OrderQuery) -> Result<(Vec<Order>, i64), anyhow::Error> {
        let page = query.page.unwrap_or(1);
        let page_size = query.page_size.unwrap_or(20);
        let offset = (page - 1) * page_size;

        let mut builder = SafeQueryBuilder::new("orders").with_allowed_columns(vec![
            "order_no",
            "vehicle_id",
            "customer_name",
            "order_status",
            "origin",
            "destination",
        ]);

        if let Some(order_no) = &query.order_no {
            if !order_no.is_empty() {
                builder.add_where("order_no", "LIKE", format!("%{}%", order_no));
            }
        }

        if let Some(vehicle_id) = query.vehicle_id {
            builder.add_where("vehicle_id", "=", vehicle_id);
        }

        if let Some(customer_name) = &query.customer_name {
            if !customer_name.is_empty() {
                builder.add_where("customer_name", "LIKE", format!("%{}%", customer_name));
            }
        }

        if let Some(order_status) = query.order_status {
            builder.add_where("order_status", "=", order_status);
        }

        if let Some(origin) = &query.origin {
            if !origin.is_empty() {
                builder.add_where("origin", "LIKE", format!("%{}%", origin));
            }
        }

        if let Some(destination) = &query.destination {
            if !destination.is_empty() {
                builder.add_where("destination", "LIKE", format!("%{}%", destination));
            }
        }

        builder.order_by("order_id", "DESC");
        builder.limit(page_size as u32);
        builder.offset(offset as u32);

        let (count_sql, count_params) = builder.build_count();
        let mut count_sqlx_query = sqlx::query_scalar::<_, i64>(&count_sql);
        for param in &count_params {
            count_sqlx_query = match param {
                SafeParam::String(s) => count_sqlx_query.bind(s.clone()),
                SafeParam::I32(n) => count_sqlx_query.bind(*n),
                SafeParam::I64(n) => count_sqlx_query.bind(*n),
                SafeParam::Bool(b) => count_sqlx_query.bind(*b),
                SafeParam::F64(f) => count_sqlx_query.bind(*f),
            };
        }
        let total_count = count_sqlx_query.fetch_one(&*self.pool).await?;

        let (data_sql, data_params) = builder.build_select(&[]);
        let mut sqlx_query = sqlx::query(&data_sql);
        for param in &data_params {
            sqlx_query = match param {
                SafeParam::String(s) => sqlx_query.bind(s.clone()),
                SafeParam::I32(n) => sqlx_query.bind(*n),
                SafeParam::I64(n) => sqlx_query.bind(*n),
                SafeParam::Bool(b) => sqlx_query.bind(*b),
                SafeParam::F64(f) => sqlx_query.bind(*f),
            };
        }

        let orders = sqlx_query
            .fetch_all(&*self.pool)
            .await?
            .into_iter()
            .map(|row| {
                let table = "orders";
                Order {
                    order_id: helpers::get_or_default_warn(
                        table,
                        "order_id",
                        row.try_get("order_id"),
                    ),
                    order_no: helpers::get_or_default_warn(
                        table,
                        "order_no",
                        row.try_get("order_no"),
                    ),
                    vehicle_id: helpers::get_or_default_warn(
                        table,
                        "vehicle_id",
                        row.try_get("vehicle_id"),
                    ),
                    driver_id: helpers::get_option_warn(
                        table,
                        "driver_id",
                        row.try_get("driver_id"),
                    ),
                    customer_name: helpers::get_or_default_warn(
                        table,
                        "customer_name",
                        row.try_get("customer_name"),
                    ),
                    customer_phone: helpers::get_or_default_warn(
                        table,
                        "customer_phone",
                        row.try_get("customer_phone"),
                    ),
                    origin: helpers::get_or_default_warn(table, "origin", row.try_get("origin")),
                    destination: helpers::get_or_default_warn(
                        table,
                        "destination",
                        row.try_get("destination"),
                    ),
                    cargo_type: helpers::get_or_default_warn(
                        table,
                        "cargo_type",
                        row.try_get("cargo_type"),
                    ),
                    cargo_weight: helpers::get_or_default_warn(
                        table,
                        "cargo_weight",
                        row.try_get("cargo_weight"),
                    ),
                    cargo_volume: helpers::get_or_default_warn(
                        table,
                        "cargo_volume",
                        row.try_get("cargo_volume"),
                    ),
                    cargo_count: helpers::get_or_default_warn(
                        table,
                        "cargo_count",
                        row.try_get("cargo_count"),
                    ),
                    order_amount: helpers::get_or_default_warn(
                        table,
                        "order_amount",
                        row.try_get("order_amount"),
                    ),
                    order_status: helpers::get_or_val_warn(
                        table,
                        "order_status",
                        row.try_get("order_status"),
                        1,
                    ),
                    departure_time: helpers::get_option_warn(
                        table,
                        "departure_time",
                        row.try_get("departure_time"),
                    ),
                    arrival_time: helpers::get_option_warn(
                        table,
                        "arrival_time",
                        row.try_get("arrival_time"),
                    ),
                    remark: helpers::get_option_warn(table, "remark", row.try_get("remark")),
                    create_user_id: helpers::get_or_val_warn(
                        table,
                        "create_user_id",
                        row.try_get("create_user_id"),
                        1,
                    ),
                    create_time: helpers::get_date_or_sentinel(
                        table,
                        "create_time",
                        row.try_get("create_time"),
                    ),
                    update_time: helpers::get_option_warn(
                        table,
                        "update_time",
                        row.try_get("update_time"),
                    ),
                }
            })
            .collect::<Vec<Order>>();

        Ok((orders, total_count))
    }

    /// 获取单个订单
    async fn get_order(&self, order_id: i32) -> Result<Option<Order>, anyhow::Error> {
        let order = sqlx::query(r#"SELECT * FROM orders WHERE order_id = $1"#)
            .bind(order_id)
            .fetch_optional(&*self.pool)
            .await?
            .map(|row| {
                let table = "orders";
                Order {
                    order_id: helpers::get_or_default_warn(
                        table,
                        "order_id",
                        row.try_get("order_id"),
                    ),
                    order_no: helpers::get_or_default_warn(
                        table,
                        "order_no",
                        row.try_get("order_no"),
                    ),
                    vehicle_id: helpers::get_or_default_warn(
                        table,
                        "vehicle_id",
                        row.try_get("vehicle_id"),
                    ),
                    driver_id: helpers::get_option_warn(
                        table,
                        "driver_id",
                        row.try_get("driver_id"),
                    ),
                    customer_name: helpers::get_or_default_warn(
                        table,
                        "customer_name",
                        row.try_get("customer_name"),
                    ),
                    customer_phone: helpers::get_or_default_warn(
                        table,
                        "customer_phone",
                        row.try_get("customer_phone"),
                    ),
                    origin: helpers::get_or_default_warn(table, "origin", row.try_get("origin")),
                    destination: helpers::get_or_default_warn(
                        table,
                        "destination",
                        row.try_get("destination"),
                    ),
                    cargo_type: helpers::get_or_default_warn(
                        table,
                        "cargo_type",
                        row.try_get("cargo_type"),
                    ),
                    cargo_weight: helpers::get_or_default_warn(
                        table,
                        "cargo_weight",
                        row.try_get("cargo_weight"),
                    ),
                    cargo_volume: helpers::get_or_default_warn(
                        table,
                        "cargo_volume",
                        row.try_get("cargo_volume"),
                    ),
                    cargo_count: helpers::get_or_default_warn(
                        table,
                        "cargo_count",
                        row.try_get("cargo_count"),
                    ),
                    order_amount: helpers::get_or_default_warn(
                        table,
                        "order_amount",
                        row.try_get("order_amount"),
                    ),
                    order_status: helpers::get_or_val_warn(
                        table,
                        "order_status",
                        row.try_get("order_status"),
                        1,
                    ),
                    departure_time: helpers::get_option_warn(
                        table,
                        "departure_time",
                        row.try_get("departure_time"),
                    ),
                    arrival_time: helpers::get_option_warn(
                        table,
                        "arrival_time",
                        row.try_get("arrival_time"),
                    ),
                    remark: helpers::get_option_warn(table, "remark", row.try_get("remark")),
                    create_user_id: helpers::get_or_val_warn(
                        table,
                        "create_user_id",
                        row.try_get("create_user_id"),
                        1,
                    ),
                    create_time: helpers::get_date_or_sentinel(
                        table,
                        "create_time",
                        row.try_get("create_time"),
                    ),
                    update_time: helpers::get_option_warn(
                        table,
                        "update_time",
                        row.try_get("update_time"),
                    ),
                }
            });

        Ok(order)
    }

    /// 创建订单
    async fn create_order(&self, order: OrderCreate) -> Result<Order, anyhow::Error> {
        let result = sqlx::query(
            r#"INSERT INTO orders (
                order_no, vehicle_id, driver_id, customer_name, customer_phone,
                origin, destination, cargo_type, cargo_weight, cargo_volume,
                cargo_count, order_amount, order_status, departure_time,
                arrival_time, remark, create_user_id
            ) VALUES (
                $1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17
            ) RETURNING *"#,
        )
        .bind(&order.order_no)
        .bind(order.vehicle_id)
        .bind(order.driver_id)
        .bind(&order.customer_name)
        .bind(&order.customer_phone)
        .bind(&order.origin)
        .bind(&order.destination)
        .bind(&order.cargo_type)
        .bind(order.cargo_weight)
        .bind(order.cargo_volume)
        .bind(order.cargo_count)
        .bind(order.order_amount)
        .bind(order.order_status)
        .bind(order.departure_time)
        .bind(order.arrival_time)
        .bind(&order.remark)
        .bind(order.create_user_id)
        .fetch_one(&*self.pool)
        .await;

        let o = match result {
            Ok(row) => {
                let table = "orders";
                Order {
                    order_id: helpers::get_or_default_warn(
                        table,
                        "order_id",
                        row.try_get("order_id"),
                    ),
                    order_no: helpers::get_or_default_warn(
                        table,
                        "order_no",
                        row.try_get("order_no"),
                    ),
                    vehicle_id: helpers::get_or_default_warn(
                        table,
                        "vehicle_id",
                        row.try_get("vehicle_id"),
                    ),
                    driver_id: helpers::get_option_warn(
                        table,
                        "driver_id",
                        row.try_get("driver_id"),
                    ),
                    customer_name: helpers::get_or_default_warn(
                        table,
                        "customer_name",
                        row.try_get("customer_name"),
                    ),
                    customer_phone: helpers::get_or_default_warn(
                        table,
                        "customer_phone",
                        row.try_get("customer_phone"),
                    ),
                    origin: helpers::get_or_default_warn(table, "origin", row.try_get("origin")),
                    destination: helpers::get_or_default_warn(
                        table,
                        "destination",
                        row.try_get("destination"),
                    ),
                    cargo_type: helpers::get_or_default_warn(
                        table,
                        "cargo_type",
                        row.try_get("cargo_type"),
                    ),
                    cargo_weight: helpers::get_or_default_warn(
                        table,
                        "cargo_weight",
                        row.try_get("cargo_weight"),
                    ),
                    cargo_volume: helpers::get_or_default_warn(
                        table,
                        "cargo_volume",
                        row.try_get("cargo_volume"),
                    ),
                    cargo_count: helpers::get_or_default_warn(
                        table,
                        "cargo_count",
                        row.try_get("cargo_count"),
                    ),
                    order_amount: helpers::get_or_default_warn(
                        table,
                        "order_amount",
                        row.try_get("order_amount"),
                    ),
                    order_status: helpers::get_or_val_warn(
                        table,
                        "order_status",
                        row.try_get("order_status"),
                        1,
                    ),
                    departure_time: helpers::get_option_warn(
                        table,
                        "departure_time",
                        row.try_get("departure_time"),
                    ),
                    arrival_time: helpers::get_option_warn(
                        table,
                        "arrival_time",
                        row.try_get("arrival_time"),
                    ),
                    remark: helpers::get_option_warn(table, "remark", row.try_get("remark")),
                    create_user_id: helpers::get_or_val_warn(
                        table,
                        "create_user_id",
                        row.try_get("create_user_id"),
                        1,
                    ),
                    create_time: helpers::get_date_or_sentinel(
                        table,
                        "create_time",
                        row.try_get("create_time"),
                    ),
                    update_time: helpers::get_option_warn(
                        table,
                        "update_time",
                        row.try_get("update_time"),
                    ),
                }
            },
            Err(e) => {
                return Err(anyhow::anyhow!("Failed to create order: {:?}", e));
            },
        };

        Ok(o)
    }

    /// 更新订单
    async fn update_order(
        &self,
        order_id: i32,
        order: OrderUpdate,
    ) -> Result<Option<Order>, anyhow::Error> {
        let result = sqlx::query(
            r#"UPDATE orders
               SET
                   order_no = COALESCE($1, order_no),
                   vehicle_id = COALESCE($2, vehicle_id),
                   driver_id = COALESCE($3, driver_id),
                   customer_name = COALESCE($4, customer_name),
                   customer_phone = COALESCE($5, customer_phone),
                   origin = COALESCE($6, origin),
                   destination = COALESCE($7, destination),
                   cargo_type = COALESCE($8, cargo_type),
                   cargo_weight = COALESCE($9, cargo_weight),
                   cargo_volume = COALESCE($10, cargo_volume),
                   cargo_count = COALESCE($11, cargo_count),
                   order_amount = COALESCE($12, order_amount),
                   order_status = COALESCE($13, order_status),
                   departure_time = COALESCE($14, departure_time),
                   arrival_time = COALESCE($15, arrival_time),
                   remark = COALESCE($16, remark),
                   update_time = CURRENT_TIMESTAMP
               WHERE order_id = $17
               RETURNING *"#,
        )
        .bind(&order.order_no)
        .bind(order.vehicle_id)
        .bind(order.driver_id)
        .bind(&order.customer_name)
        .bind(&order.customer_phone)
        .bind(&order.origin)
        .bind(&order.destination)
        .bind(&order.cargo_type)
        .bind(order.cargo_weight)
        .bind(order.cargo_volume)
        .bind(order.cargo_count)
        .bind(order.order_amount)
        .bind(order.order_status)
        .bind(order.departure_time)
        .bind(order.arrival_time)
        .bind(&order.remark)
        .bind(order_id)
        .fetch_optional(&*self.pool)
        .await;

        match result {
            Ok(Some(row)) => {
                let table = "orders";
                let order = Order {
                    order_id: helpers::get_or_default_warn(
                        table,
                        "order_id",
                        row.try_get("order_id"),
                    ),
                    order_no: helpers::get_or_default_warn(
                        table,
                        "order_no",
                        row.try_get("order_no"),
                    ),
                    vehicle_id: helpers::get_or_default_warn(
                        table,
                        "vehicle_id",
                        row.try_get("vehicle_id"),
                    ),
                    driver_id: helpers::get_option_warn(
                        table,
                        "driver_id",
                        row.try_get("driver_id"),
                    ),
                    customer_name: helpers::get_or_default_warn(
                        table,
                        "customer_name",
                        row.try_get("customer_name"),
                    ),
                    customer_phone: helpers::get_or_default_warn(
                        table,
                        "customer_phone",
                        row.try_get("customer_phone"),
                    ),
                    origin: helpers::get_or_default_warn(table, "origin", row.try_get("origin")),
                    destination: helpers::get_or_default_warn(
                        table,
                        "destination",
                        row.try_get("destination"),
                    ),
                    cargo_type: helpers::get_or_default_warn(
                        table,
                        "cargo_type",
                        row.try_get("cargo_type"),
                    ),
                    cargo_weight: helpers::get_or_default_warn(
                        table,
                        "cargo_weight",
                        row.try_get("cargo_weight"),
                    ),
                    cargo_volume: helpers::get_or_default_warn(
                        table,
                        "cargo_volume",
                        row.try_get("cargo_volume"),
                    ),
                    cargo_count: helpers::get_or_default_warn(
                        table,
                        "cargo_count",
                        row.try_get("cargo_count"),
                    ),
                    order_amount: helpers::get_or_default_warn(
                        table,
                        "order_amount",
                        row.try_get("order_amount"),
                    ),
                    order_status: helpers::get_or_val_warn(
                        table,
                        "order_status",
                        row.try_get("order_status"),
                        1,
                    ),
                    departure_time: helpers::get_option_warn(
                        table,
                        "departure_time",
                        row.try_get("departure_time"),
                    ),
                    arrival_time: helpers::get_option_warn(
                        table,
                        "arrival_time",
                        row.try_get("arrival_time"),
                    ),
                    remark: helpers::get_option_warn(table, "remark", row.try_get("remark")),
                    create_user_id: helpers::get_or_val_warn(
                        table,
                        "create_user_id",
                        row.try_get("create_user_id"),
                        1,
                    ),
                    create_time: helpers::get_date_or_sentinel(
                        table,
                        "create_time",
                        row.try_get("create_time"),
                    ),
                    update_time: helpers::get_option_warn(
                        table,
                        "update_time",
                        row.try_get("update_time"),
                    ),
                };

                Ok(Some(order))
            },
            Ok(None) => Ok(None),
            Err(e) => Err(anyhow::anyhow!("Failed to update order: {:?}", e)),
        }
    }

    /// 删除订单
    async fn delete_order(&self, order_id: i32) -> Result<bool, anyhow::Error> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| anyhow::anyhow!("Failed to begin transaction: {}", e))?;

        sqlx::query(r#"DELETE FROM order_items WHERE order_id = $1"#)
            .bind(order_id)
            .execute(&mut *tx)
            .await?;

        let order_result = sqlx::query(r#"DELETE FROM orders WHERE order_id = $1"#)
            .bind(order_id)
            .execute(&mut *tx)
            .await?;

        tx.commit()
            .await
            .map_err(|e| anyhow::anyhow!("Failed to commit transaction: {}", e))?;

        Ok(order_result.rows_affected() > 0)
    }

    /// 获取订单项列表
    async fn get_order_items(&self, order_id: i32) -> Result<Vec<OrderItem>, anyhow::Error> {
        let items =
            sqlx::query(r#"SELECT * FROM order_items WHERE order_id = $1 ORDER BY item_id"#)
                .bind(order_id)
                .fetch_all(&*self.pool)
                .await?
                .into_iter()
                .map(|row| {
                    let table = "order_items";
                    OrderItem {
                        item_id: helpers::get_or_default_warn(
                            table,
                            "item_id",
                            row.try_get("item_id"),
                        ),
                        order_id: helpers::get_or_default_warn(
                            table,
                            "order_id",
                            row.try_get("order_id"),
                        ),
                        item_name: helpers::get_or_default_warn(
                            table,
                            "item_name",
                            row.try_get("item_name"),
                        ),
                        item_description: helpers::get_option_warn(
                            table,
                            "item_description",
                            row.try_get("item_description"),
                        ),
                        quantity: helpers::get_or_default_warn(
                            table,
                            "quantity",
                            row.try_get("quantity"),
                        ),
                        unit_price: helpers::get_or_default_warn(
                            table,
                            "unit_price",
                            row.try_get("unit_price"),
                        ),
                        total_price: helpers::get_or_default_warn(
                            table,
                            "total_price",
                            row.try_get("total_price"),
                        ),
                        create_time: helpers::get_date_or_sentinel(
                            table,
                            "create_time",
                            row.try_get("create_time"),
                        ),
                        update_time: helpers::get_option_warn(
                            table,
                            "update_time",
                            row.try_get("update_time"),
                        ),
                    }
                })
                .collect::<Vec<OrderItem>>();

        Ok(items)
    }

    /// 创建订单项
    async fn create_order_item(&self, item: OrderItemCreate) -> Result<OrderItem, anyhow::Error> {
        // 计算总价
        let total_price = item.quantity as f64 * item.unit_price;

        let result = sqlx::query(
            r#"INSERT INTO order_items (
                order_id, item_name, item_description, quantity, unit_price, total_price
            ) VALUES (
                $1, $2, $3, $4, $5, $6
            ) RETURNING *"#,
        )
        .bind(item.order_id)
        .bind(&item.item_name)
        .bind(&item.item_description)
        .bind(item.quantity)
        .bind(item.unit_price)
        .bind(total_price)
        .fetch_one(&*self.pool)
        .await;

        let i = match result {
            Ok(row) => {
                let table = "order_items";
                OrderItem {
                    item_id: helpers::get_or_default_warn(table, "item_id", row.try_get("item_id")),
                    order_id: helpers::get_or_default_warn(
                        table,
                        "order_id",
                        row.try_get("order_id"),
                    ),
                    item_name: helpers::get_or_default_warn(
                        table,
                        "item_name",
                        row.try_get("item_name"),
                    ),
                    item_description: helpers::get_option_warn(
                        table,
                        "item_description",
                        row.try_get("item_description"),
                    ),
                    quantity: helpers::get_or_default_warn(
                        table,
                        "quantity",
                        row.try_get("quantity"),
                    ),
                    unit_price: helpers::get_or_default_warn(
                        table,
                        "unit_price",
                        row.try_get("unit_price"),
                    ),
                    total_price: helpers::get_or_default_warn(
                        table,
                        "total_price",
                        row.try_get("total_price"),
                    ),
                    create_time: helpers::get_date_or_sentinel(
                        table,
                        "create_time",
                        row.try_get("create_time"),
                    ),
                    update_time: helpers::get_option_warn(
                        table,
                        "update_time",
                        row.try_get("update_time"),
                    ),
                }
            },
            Err(e) => {
                return Err(anyhow::anyhow!("Failed to create order item: {:?}", e));
            },
        };

        Ok(i)
    }

    /// 更新订单项
    async fn update_order_item(
        &self,
        item_id: i32,
        item: OrderItemUpdate,
    ) -> Result<Option<OrderItem>, anyhow::Error> {
        let result = sqlx::query(
            r#"UPDATE order_items
               SET
                   item_name = COALESCE($1, item_name),
                   item_description = COALESCE($2, item_description),
                   quantity = COALESCE($3, quantity),
                   unit_price = COALESCE($4, unit_price),
                   total_price = COALESCE($3, quantity) * COALESCE($4, unit_price),
                   update_time = CURRENT_TIMESTAMP
               WHERE item_id = $5
               RETURNING *"#,
        )
        .bind(&item.item_name)
        .bind(&item.item_description)
        .bind(item.quantity)
        .bind(item.unit_price)
        .bind(item_id)
        .fetch_optional(&*self.pool)
        .await;

        match result {
            Ok(Some(row)) => {
                let table = "order_items";
                let order_item = OrderItem {
                    item_id: helpers::get_or_default_warn(table, "item_id", row.try_get("item_id")),
                    order_id: helpers::get_or_default_warn(
                        table,
                        "order_id",
                        row.try_get("order_id"),
                    ),
                    item_name: helpers::get_or_default_warn(
                        table,
                        "item_name",
                        row.try_get("item_name"),
                    ),
                    item_description: helpers::get_option_warn(
                        table,
                        "item_description",
                        row.try_get("item_description"),
                    ),
                    quantity: helpers::get_or_default_warn(
                        table,
                        "quantity",
                        row.try_get("quantity"),
                    ),
                    unit_price: helpers::get_or_default_warn(
                        table,
                        "unit_price",
                        row.try_get("unit_price"),
                    ),
                    total_price: helpers::get_or_default_warn(
                        table,
                        "total_price",
                        row.try_get("total_price"),
                    ),
                    create_time: helpers::get_date_or_sentinel(
                        table,
                        "create_time",
                        row.try_get("create_time"),
                    ),
                    update_time: helpers::get_option_warn(
                        table,
                        "update_time",
                        row.try_get("update_time"),
                    ),
                };

                Ok(Some(order_item))
            },
            Ok(None) => Ok(None),
            Err(e) => Err(anyhow::anyhow!("Failed to update order item: {:?}", e)),
        }
    }

    /// 删除订单项
    async fn delete_order_item(&self, item_id: i32) -> Result<bool, anyhow::Error> {
        let result = sqlx::query(r#"DELETE FROM order_items WHERE item_id = $1"#)
            .bind(item_id)
            .execute(&*self.pool)
            .await?;

        Ok(result.rows_affected() > 0)
    }
}
