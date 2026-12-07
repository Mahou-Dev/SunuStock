//! Adaptateur PostgreSQL (`SQLx`) en lecture cohérente `REPEATABLE READ READ ONLY`
//! pour la génération des exports PDF et Excel (`.xlsx`).

use crate::purchasing_repos::load_purchase_order_detail;
use chrono::NaiveDate;
use sqlx::{PgPool, Postgres, Transaction};
use std::str::FromStr;
use sunustock_application::{
    AppError, InventorySnapshotQuery, ProductsExportQuery, PurchaseOrderSnapshot,
    PurchaseOrdersExportQuery, ReportQueryRepository, StockMovementsExportQuery,
};
use sunustock_domain::{
    BoxFuture, CategoryId, InventoryReportLine, ProductExportRow, ProductId,
    PurchaseOrderExportRow, PurchaseOrderId, PurchaseOrderStatus, StockMovementExportRow,
    WarehouseId, dakar_naive_date_start_utc,
};
use uuid::Uuid;

/// Dépôt PostgreSQL des lectures snapshot (`REPEATABLE READ READ ONLY`) pour les rapports.
#[derive(Clone)]
pub struct PgReportQueryRepository {
    pool: PgPool,
}

impl PgReportQueryRepository {
    /// Crée le dépôt à partir du pool `SQLx`.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn db_err(context: &str, err: &sqlx::Error) -> AppError {
    AppError::Internal(format!("{context}: {err}"))
}

fn to_warehouse_filter(allowed: Option<&Vec<WarehouseId>>) -> (bool, Vec<Uuid>) {
    match allowed {
        None => (false, Vec::new()),
        Some(list) => (true, list.iter().map(|w| w.as_uuid()).collect()),
    }
}

async fn begin_repeatable_read_only(pool: &PgPool) -> Result<Transaction<'_, Postgres>, AppError> {
    let mut tx = pool.begin().await.map_err(|e| db_err("begin tx", &e))?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await
        .map_err(|e| db_err("set repeatable read only", &e))?;
    Ok(tx)
}

async fn query_realtime_inventory(
    tx: &mut Transaction<'_, Postgres>,
    filter_wh: bool,
    wh_ids: &[Uuid],
    cat_uuid: Option<Uuid>,
    as_of_date: NaiveDate,
    limit: i64,
) -> Result<Vec<InventoryReportLine>, AppError> {
    let rows = sqlx::query!(
        r#"
        SELECT
            w.id AS "warehouse_id!",
            w.code AS "warehouse_code!",
            w.name AS "warehouse_name!",
            c.id AS "category_id!",
            c.name AS "category_name!",
            p.id AS "product_id!",
            p.sku AS "sku!",
            p.name AS "product_name!",
            p.unit::TEXT AS "unit!",
            pb.batch_number AS "batch_number?",
            pb.expiry_date AS "expiry_date?",
            (pb.id IS NOT NULL AND pb.expiry_date IS NOT NULL AND pb.expiry_date < $5::DATE) AS "is_expired!",
            (sl.quantity * 1000)::BIGINT AS "quantity_millis!",
            p.avg_purchase_price_centimes AS "cump_centimes!",
            ROUND(sl.quantity * p.avg_purchase_price_centimes)::BIGINT AS "stock_value_centimes!"
        FROM stock_levels sl
        JOIN warehouses w
            ON w.id = sl.warehouse_id
           AND w.is_active = TRUE
           AND w.deleted_at IS NULL
        JOIN products p
            ON p.id = sl.product_id
           AND p.is_archived = FALSE
           AND p.deleted_at IS NULL
        JOIN categories c ON c.id = p.category_id
        LEFT JOIN product_batches pb ON pb.id = sl.batch_id
        WHERE sl.quantity > 0
          AND ($1::BOOL = FALSE OR sl.warehouse_id = ANY($2::UUID[]))
          AND ($3::UUID IS NULL OR p.category_id = $3::UUID)
        ORDER BY w.code ASC, c.name ASC, p.sku ASC, pb.expiry_date ASC NULLS LAST, pb.batch_number ASC NULLS LAST
        LIMIT $4::BIGINT
        "#,
        filter_wh,
        wh_ids,
        cat_uuid,
        limit,
        as_of_date
    )
    .fetch_all(&mut **tx)
    .await
    .map_err(|e| db_err("fetch_inventory_snapshot(realtime)", &e))?;

    Ok(rows
        .into_iter()
        .map(|r| InventoryReportLine {
            warehouse_id: WarehouseId::from_uuid(r.warehouse_id),
            warehouse_code: r.warehouse_code,
            warehouse_name: r.warehouse_name,
            category_id: CategoryId::from_uuid(r.category_id),
            category_name: r.category_name,
            product_id: ProductId::from_uuid(r.product_id),
            sku: r.sku,
            product_name: r.product_name,
            unit: r.unit,
            batch_number: r.batch_number,
            expiry_date: r.expiry_date,
            is_expired: r.is_expired,
            quantity_millis: r.quantity_millis,
            avg_purchase_price_centimes: r.cump_centimes,
            stock_value_centimes: r.stock_value_centimes,
        })
        .collect())
}

async fn query_historical_inventory(
    tx: &mut Transaction<'_, Postgres>,
    filter_wh: bool,
    wh_ids: &[Uuid],
    cat_uuid: Option<Uuid>,
    as_of_date: NaiveDate,
    limit: i64,
) -> Result<Vec<InventoryReportLine>, AppError> {
    let next_day = as_of_date
        .succ_opt()
        .ok_or_else(|| AppError::Internal("as_of_date overflow".to_owned()))?;
    let end_exclusive_utc =
        dakar_naive_date_start_utc(next_day).map_err(|e| AppError::Internal(e.to_string()))?;

    let rows = sqlx::query!(
        r#"
        WITH balances AS (
            SELECT
                m.warehouse_id,
                m.product_id,
                m.batch_id,
                SUM(m.quantity) AS qty
            FROM stock_movements m
            WHERE m.occurred_at < $5::TIMESTAMPTZ
              AND ($1::BOOL = FALSE OR m.warehouse_id = ANY($2::UUID[]))
            GROUP BY m.warehouse_id, m.product_id, m.batch_id
            HAVING SUM(m.quantity) > 0
        )
        SELECT
            w.id AS "warehouse_id!",
            w.code AS "warehouse_code!",
            w.name AS "warehouse_name!",
            c.id AS "category_id!",
            c.name AS "category_name!",
            p.id AS "product_id!",
            p.sku AS "sku!",
            p.name AS "product_name!",
            p.unit::TEXT AS "unit!",
            pb.batch_number AS "batch_number?",
            pb.expiry_date AS "expiry_date?",
            (pb.id IS NOT NULL AND pb.expiry_date IS NOT NULL AND pb.expiry_date < $6::DATE) AS "is_expired!",
            (b.qty * 1000)::BIGINT AS "quantity_millis!",
            p.avg_purchase_price_centimes AS "cump_centimes!",
            ROUND(b.qty * p.avg_purchase_price_centimes)::BIGINT AS "stock_value_centimes!"
        FROM balances b
        JOIN warehouses w
            ON w.id = b.warehouse_id
           AND w.is_active = TRUE
           AND w.deleted_at IS NULL
        JOIN products p
            ON p.id = b.product_id
           AND p.is_archived = FALSE
           AND p.deleted_at IS NULL
        JOIN categories c ON c.id = p.category_id
        LEFT JOIN product_batches pb ON pb.id = b.batch_id
        WHERE ($3::UUID IS NULL OR p.category_id = $3::UUID)
        ORDER BY w.code ASC, c.name ASC, p.sku ASC, pb.expiry_date ASC NULLS LAST, pb.batch_number ASC NULLS LAST
        LIMIT $4::BIGINT
        "#,
        filter_wh,
        wh_ids,
        cat_uuid,
        limit,
        end_exclusive_utc,
        as_of_date
    )
    .fetch_all(&mut **tx)
    .await
    .map_err(|e| db_err("fetch_inventory_snapshot(historical)", &e))?;

    Ok(rows
        .into_iter()
        .map(|r| InventoryReportLine {
            warehouse_id: WarehouseId::from_uuid(r.warehouse_id),
            warehouse_code: r.warehouse_code,
            warehouse_name: r.warehouse_name,
            category_id: CategoryId::from_uuid(r.category_id),
            category_name: r.category_name,
            product_id: ProductId::from_uuid(r.product_id),
            sku: r.sku,
            product_name: r.product_name,
            unit: r.unit,
            batch_number: r.batch_number,
            expiry_date: r.expiry_date,
            is_expired: r.is_expired,
            quantity_millis: r.quantity_millis,
            avg_purchase_price_centimes: r.cump_centimes,
            stock_value_centimes: r.stock_value_centimes,
        })
        .collect())
}

impl ReportQueryRepository for PgReportQueryRepository {
    fn fetch_inventory_snapshot(
        &self,
        query: &InventorySnapshotQuery,
    ) -> BoxFuture<'_, Result<Vec<InventoryReportLine>, AppError>> {
        let query = query.clone();
        Box::pin(async move {
            let mut tx = begin_repeatable_read_only(&self.pool).await?;
            let (filter_wh, wh_ids) = to_warehouse_filter(query.allowed_warehouses.as_ref());
            let cat_uuid = query.category_id.map(CategoryId::as_uuid);
            let limit = i64::try_from(query.fetch_limit).unwrap_or(i64::MAX);

            let out = if query.as_of_dakar_date >= query.today_dakar {
                query_realtime_inventory(
                    &mut tx,
                    filter_wh,
                    &wh_ids,
                    cat_uuid,
                    query.as_of_dakar_date,
                    limit,
                )
                .await?
            } else {
                query_historical_inventory(
                    &mut tx,
                    filter_wh,
                    &wh_ids,
                    cat_uuid,
                    query.as_of_dakar_date,
                    limit,
                )
                .await?
            };

            tx.commit()
                .await
                .map_err(|e| db_err("commit snapshot", &e))?;
            Ok(out)
        })
    }

    fn fetch_purchase_order_snapshot(
        &self,
        id: PurchaseOrderId,
    ) -> BoxFuture<'_, Result<Option<PurchaseOrderSnapshot>, AppError>> {
        Box::pin(async move {
            let mut tx = begin_repeatable_read_only(&self.pool).await?;
            let Some(detail) = load_purchase_order_detail(&mut tx, id).await? else {
                tx.commit()
                    .await
                    .map_err(|e| db_err("commit po empty", &e))?;
                return Ok(None);
            };
            let sup_row = sqlx::query!(
                r#"
                SELECT s.email::TEXT AS "email?"
                FROM suppliers s
                WHERE s.id = $1
                "#,
                detail.supplier_id
            )
            .fetch_optional(&mut *tx)
            .await
            .map_err(|e| db_err("fetch_purchase_order_snapshot(supplier)", &e))?;

            tx.commit()
                .await
                .map_err(|e| db_err("commit po snapshot", &e))?;
            let warehouse_id = WarehouseId::from_uuid(detail.warehouse_id);
            Ok(Some(PurchaseOrderSnapshot {
                detail,
                supplier_email: sup_row.and_then(|r| r.email),
                warehouse_id,
            }))
        })
    }

    fn fetch_products_export(
        &self,
        query: &ProductsExportQuery,
    ) -> BoxFuture<'_, Result<Vec<ProductExportRow>, AppError>> {
        let query = query.clone();
        Box::pin(async move {
            let mut tx = begin_repeatable_read_only(&self.pool).await?;
            let (filter_wh, wh_ids) = to_warehouse_filter(query.allowed_warehouses.as_ref());
            let cat_uuid = query.category_id.map(CategoryId::as_uuid);
            let limit = i64::try_from(query.fetch_limit).unwrap_or(i64::MAX);

            let rows = sqlx::query!(
                r#"
                SELECT
                    p.sku AS "sku!",
                    p.barcode AS "barcode?",
                    p.name AS "name!",
                    c.name AS "category_name!",
                    p.unit::TEXT AS "unit!",
                    p.allow_fractional AS "allow_fractional!",
                    p.is_perishable AS "is_perishable!",
                    p.avg_purchase_price_centimes AS "cump_centimes!",
                    p.sale_price_centimes AS "sale_price_centimes!",
                    p.vat_rate_bps AS "vat_rate_bps!",
                    (p.min_stock_threshold * 1000)::BIGINT AS "min_stock_threshold_millis!",
                    COALESCE(SUM(sl.quantity * 1000)::BIGINT, 0)::BIGINT AS "total_quantity_millis!",
                    COALESCE(ROUND(SUM(sl.quantity) * p.avg_purchase_price_centimes)::BIGINT, 0)::BIGINT AS "stock_value_centimes!",
                    p.is_archived AS "is_archived!",
                    p.created_at AS "created_at!"
                FROM products p
                JOIN categories c ON c.id = p.category_id
                LEFT JOIN (
                    stock_levels sl
                    JOIN warehouses w
                      ON w.id = sl.warehouse_id
                     AND w.is_active = TRUE
                     AND w.deleted_at IS NULL
                ) ON sl.product_id = p.id
                  AND ($1::BOOL = FALSE OR sl.warehouse_id = ANY($2::UUID[]))
                WHERE p.deleted_at IS NULL
                  AND ($3::BOOL = TRUE OR p.is_archived = FALSE)
                  AND ($4::UUID IS NULL OR p.category_id = $4::UUID)
                GROUP BY p.id, c.name
                ORDER BY p.sku ASC
                LIMIT $5::BIGINT
                "#,
                filter_wh,
                &wh_ids,
                query.include_archived,
                cat_uuid,
                limit
            )
            .fetch_all(&mut *tx)
            .await
            .map_err(|e| db_err("fetch_products_export", &e))?;

            tx.commit()
                .await
                .map_err(|e| db_err("commit products snapshot", &e))?;

            Ok(rows
                .into_iter()
                .map(|r| ProductExportRow {
                    sku: r.sku,
                    barcode: r.barcode,
                    name: r.name,
                    category_name: r.category_name,
                    unit: r.unit,
                    allow_fractional: r.allow_fractional,
                    is_perishable: r.is_perishable,
                    avg_purchase_price_centimes: r.cump_centimes,
                    sale_price_centimes: r.sale_price_centimes,
                    vat_rate_bps: r.vat_rate_bps,
                    min_stock_threshold_millis: r.min_stock_threshold_millis,
                    total_quantity_millis: r.total_quantity_millis,
                    stock_value_centimes: r.stock_value_centimes,
                    is_archived: r.is_archived,
                    created_at: r.created_at,
                })
                .collect())
        })
    }

    fn fetch_stock_movements_export(
        &self,
        query: &StockMovementsExportQuery,
    ) -> BoxFuture<'_, Result<Vec<StockMovementExportRow>, AppError>> {
        let query = query.clone();
        Box::pin(async move {
            let mut tx = begin_repeatable_read_only(&self.pool).await?;
            let (filter_wh, wh_ids) = to_warehouse_filter(query.allowed_warehouses.as_ref());
            let prod_uuid = query.product_id.map(ProductId::as_uuid);
            let mvt_str = query.movement_type.map(|m| m.as_str().to_owned());
            let limit = i64::try_from(query.fetch_limit).unwrap_or(i64::MAX);

            let rows = sqlx::query!(
                r#"
                SELECT
                    m.occurred_at AS "occurred_at!",
                    m.movement_type::TEXT AS "movement_type!",
                    w.code AS "warehouse_code!",
                    w.name AS "warehouse_name!",
                    p.sku AS "sku!",
                    p.name AS "product_name!",
                    pb.batch_number AS "batch_number?",
                    (m.quantity * 1000)::BIGINT AS "signed_quantity_millis!",
                    (m.balance_after * 1000)::BIGINT AS "balance_after_millis!",
                    m.unit_cost_centimes AS "unit_cost_centimes!",
                    m.unit_price_centimes AS "unit_price_centimes?",
                    m.reason AS "reason?",
                    m.reference_type AS "reference_type?",
                    u.email::TEXT AS "actor_email!"
                FROM stock_movements m
                JOIN warehouses w ON w.id = m.warehouse_id
                JOIN products p ON p.id = m.product_id
                LEFT JOIN product_batches pb ON pb.id = m.batch_id
                JOIN users u ON u.id = m.user_id
                WHERE m.occurred_at >= $1::TIMESTAMPTZ
                  AND m.occurred_at < $2::TIMESTAMPTZ
                  AND ($3::BOOL = FALSE OR m.warehouse_id = ANY($4::UUID[]))
                  AND ($5::UUID IS NULL OR m.product_id = $5::UUID)
                  AND ($6::TEXT IS NULL OR m.movement_type::TEXT = $6::TEXT)
                ORDER BY m.occurred_at DESC, m.id DESC
                LIMIT $7::BIGINT
                "#,
                query.from_utc,
                query.to_exclusive_utc,
                filter_wh,
                &wh_ids,
                prod_uuid,
                mvt_str.as_deref(),
                limit
            )
            .fetch_all(&mut *tx)
            .await
            .map_err(|e| db_err("fetch_stock_movements_export", &e))?;

            tx.commit()
                .await
                .map_err(|e| db_err("commit movements snapshot", &e))?;

            Ok(rows
                .into_iter()
                .map(|r| StockMovementExportRow {
                    occurred_at: r.occurred_at,
                    movement_type: r.movement_type,
                    warehouse_code: r.warehouse_code,
                    warehouse_name: r.warehouse_name,
                    sku: r.sku,
                    product_name: r.product_name,
                    batch_number: r.batch_number,
                    signed_quantity_millis: r.signed_quantity_millis,
                    balance_after_millis: r.balance_after_millis,
                    unit_cost_centimes: r.unit_cost_centimes,
                    unit_price_centimes: r.unit_price_centimes,
                    reason: r.reason,
                    reference_type: r.reference_type,
                    actor_email: r.actor_email,
                })
                .collect())
        })
    }

    fn fetch_purchase_orders_export(
        &self,
        query: &PurchaseOrdersExportQuery,
    ) -> BoxFuture<'_, Result<Vec<PurchaseOrderExportRow>, AppError>> {
        let query = query.clone();
        Box::pin(async move {
            let mut tx = begin_repeatable_read_only(&self.pool).await?;
            let (filter_wh, wh_ids) = to_warehouse_filter(query.allowed_warehouses.as_ref());
            let sup_uuid = query.supplier_id.map(sunustock_domain::SupplierId::as_uuid);
            let status_str = query.status.map(|s| s.as_str().to_owned());
            let limit = i64::try_from(query.fetch_limit).unwrap_or(i64::MAX);

            let rows = sqlx::query!(
                r#"
                SELECT
                    po.order_number AS "order_number!",
                    po.status::TEXT AS "status!",
                    s.code AS "supplier_code!",
                    s.name AS "supplier_name!",
                    w.code AS "warehouse_code!",
                    w.name AS "warehouse_name!",
                    (SELECT COUNT(*) FROM purchase_order_lines pol WHERE pol.purchase_order_id = po.id)::BIGINT AS "line_count!",
                    po.subtotal_centimes AS "subtotal_centimes!",
                    po.vat_centimes AS "vat_centimes!",
                    po.total_centimes AS "total_centimes!",
                    u.full_name AS "created_by_name!",
                    po.created_at AS "created_at!",
                    po.validated_at AS "validated_at?",
                    po.received_at AS "received_at?",
                    po.settled_at AS "settled_at?",
                    po.cancelled_at AS "cancelled_at?"
                FROM purchase_orders po
                JOIN suppliers s ON s.id = po.supplier_id
                JOIN warehouses w ON w.id = po.warehouse_id
                JOIN users u ON u.id = po.created_by
                WHERE ($1::TIMESTAMPTZ IS NULL OR po.created_at >= $1::TIMESTAMPTZ)
                  AND ($2::TIMESTAMPTZ IS NULL OR po.created_at < $2::TIMESTAMPTZ)
                  AND ($3::BOOL = FALSE OR po.warehouse_id = ANY($4::UUID[]))
                  AND ($5::UUID IS NULL OR po.supplier_id = $5::UUID)
                  AND ($6::TEXT IS NULL OR po.status::TEXT = $6::TEXT)
                ORDER BY po.created_at DESC, po.id DESC
                LIMIT $7::BIGINT
                "#,
                query.from_utc,
                query.to_exclusive_utc,
                filter_wh,
                &wh_ids,
                sup_uuid,
                status_str.as_deref(),
                limit
            )
            .fetch_all(&mut *tx)
            .await
            .map_err(|e| db_err("fetch_purchase_orders_export", &e))?;

            tx.commit()
                .await
                .map_err(|e| db_err("commit po list snapshot", &e))?;

            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                let status = PurchaseOrderStatus::from_str(&r.status)
                    .map_err(|e| AppError::Internal(format!("statut BC invalide en base: {e}")))?;
                out.push(PurchaseOrderExportRow {
                    order_number: r.order_number,
                    status,
                    supplier_code: r.supplier_code,
                    supplier_name: r.supplier_name,
                    warehouse_code: r.warehouse_code,
                    warehouse_name: r.warehouse_name,
                    line_count: r.line_count,
                    subtotal_centimes: r.subtotal_centimes,
                    vat_centimes: r.vat_centimes,
                    total_centimes: r.total_centimes,
                    created_by_name: r.created_by_name,
                    created_at: r.created_at,
                    validated_at: r.validated_at,
                    received_at: r.received_at,
                    settled_at: r.settled_at,
                    cancelled_at: r.cancelled_at,
                });
            }
            Ok(out)
        })
    }
}
