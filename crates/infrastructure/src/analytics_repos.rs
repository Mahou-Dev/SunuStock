//! Dépôt PostgreSQL (`SQLx`) en lecture directe indexée pour le sous-domaine **Analytique** (`AN3`).
//!
//! Principes stricts appliqués sur chaque requête :
//! - Tout découpage calendaire et toute borne horaire utilisent le fuseau **`Africa/Dakar`**.
//! - Les retours clients (`movement_type = 'customer_return'`) sont déduits **à la date du retour**
//!   (`m.occurred_at`), jamais rétroactivement sur la date de vente, via une CTE séparée + `UNION ALL`
//!   (aucune multiplication de lignes lors de retours partiels multiples sur une même ligne de vente).
//! - La marge brute HT (`AN4`) est calculée **en HT et arrondie par ligne/retour** selon
//!   l'arrondi entier symétrique (*half-away-from-zero*) avant agrégation.

use chrono::{DateTime, Duration, NaiveDate, Utc};
use sqlx::PgPool;
use sunustock_application::{
    AnalyticsRepository, AppError, DormantProductsQuery, MarginQuery, RawCategoryMarginRow,
    RawDailyProductMovement, RawDormantProductRow, RawMarginBucketRow, RawMarginProjection,
    RawReorderCandidate, RawReorderDataset, RawSalesBucketRow, RawStockValueProjection,
    RawSummaryMetrics, RawTopProductRow, ReorderForecastQuery, SalesSeriesQuery, StockValueQuery,
    SummaryMetricsQuery, TopProductsQuery,
};
use sunustock_domain::{
    BoxFuture, CategoryId, DEFAULT_SUPPLIER_LEAD_TIME_DAYS, LeadTimeSource, ProductId, UserId,
    WarehouseId, dakar_naive_date_start_utc,
};
use sunustock_shared::{StockValueCategoryDto, StockValueWarehouseDto};
use uuid::Uuid;

/// Dépôt PostgreSQL `SQLx` pour les indicateurs analytiques temps réel.
#[derive(Clone)]
pub struct PgAnalyticsRepository {
    pool: PgPool,
}

impl PgAnalyticsRepository {
    /// Instancie le dépôt à partir du pool `PgPool`.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn to_warehouse_filter(allowed: Option<&Vec<WarehouseId>>) -> (bool, Vec<Uuid>) {
    match allowed {
        None => (false, Vec::new()),
        Some(list) => (true, list.iter().map(|w| w.as_uuid()).collect()),
    }
}

fn db_err(context: &str, err: &sqlx::Error) -> AppError {
    AppError::Internal(format!("{context}: {err}"))
}

// =============================================================================
// Valeur du stock
// =============================================================================

async fn query_stock_value_by_warehouse(
    pool: &PgPool,
    filter_wh: bool,
    wh_ids: &[Uuid],
    as_of_date: NaiveDate,
) -> Result<Vec<StockValueWarehouseDto>, AppError> {
    let rows = sqlx::query!(
        r#"
        SELECT
            w.id AS "warehouse_id!",
            w.code AS "warehouse_code!",
            w.name AS "warehouse_name!",
            COALESCE(SUM(CASE
                WHEN sl.id IS NOT NULL AND (pb.id IS NULL OR pb.expiry_date IS NULL OR pb.expiry_date >= $3::DATE)
                THEN ROUND(sl.quantity * p.avg_purchase_price_centimes)::BIGINT
                ELSE 0
            END), 0)::BIGINT AS "sellable_val!: i64",
            COALESCE(SUM(CASE
                WHEN sl.id IS NOT NULL AND pb.expiry_date IS NOT NULL AND pb.expiry_date < $3::DATE
                THEN ROUND(sl.quantity * p.avg_purchase_price_centimes)::BIGINT
                ELSE 0
            END), 0)::BIGINT AS "expired_val!: i64",
            COALESCE(SUM(CASE
                WHEN sl.id IS NOT NULL
                THEN ROUND(sl.quantity * p.avg_purchase_price_centimes)::BIGINT
                ELSE 0
            END), 0)::BIGINT AS "total_val!: i64",
            COALESCE(SUM(CASE
                WHEN sl.id IS NOT NULL AND (pb.id IS NULL OR pb.expiry_date IS NULL OR pb.expiry_date >= $3::DATE)
                THEN (sl.quantity * 1000)::BIGINT
                ELSE 0
            END), 0)::BIGINT AS "sellable_qty_millis!: i64",
            COALESCE(SUM(CASE
                WHEN sl.id IS NOT NULL AND pb.expiry_date IS NOT NULL AND pb.expiry_date < $3::DATE
                THEN (sl.quantity * 1000)::BIGINT
                ELSE 0
            END), 0)::BIGINT AS "expired_qty_millis!: i64",
            COALESCE(SUM(CASE
                WHEN sl.id IS NOT NULL
                THEN (sl.quantity * 1000)::BIGINT
                ELSE 0
            END), 0)::BIGINT AS "total_qty_millis!: i64",
            COUNT(DISTINCT CASE WHEN sl.quantity > 0 THEN sl.product_id END)::BIGINT AS "product_count!: i64"
        FROM warehouses w
        LEFT JOIN stock_levels sl
            ON sl.warehouse_id = w.id
           AND sl.quantity > 0
        LEFT JOIN products p
            ON p.id = sl.product_id
           AND p.is_archived = FALSE
           AND p.deleted_at IS NULL
        LEFT JOIN product_batches pb
            ON pb.id = sl.batch_id
        WHERE w.deleted_at IS NULL
          AND w.is_active = TRUE
          AND ($1::BOOL = FALSE OR w.id = ANY($2::UUID[]))
        GROUP BY w.id, w.code, w.name
        ORDER BY 6 DESC, w.code ASC
        "#,
        filter_wh,
        wh_ids,
        as_of_date
    )
    .fetch_all(pool)
    .await
    .map_err(|e| db_err("fetch_stock_value(by_warehouse)", &e))?;

    Ok(rows
        .into_iter()
        .map(|r| StockValueWarehouseDto {
            warehouse_id: r.warehouse_id,
            warehouse_code: r.warehouse_code,
            warehouse_name: r.warehouse_name,
            sellable_stock_value_centimes: r.sellable_val,
            expired_stock_value_centimes: r.expired_val,
            total_physical_stock_value_centimes: r.total_val,
            sellable_quantity_millis: r.sellable_qty_millis,
            expired_quantity_millis: r.expired_qty_millis,
            total_physical_quantity_millis: r.total_qty_millis,
            product_count: r.product_count,
        })
        .collect())
}

async fn query_stock_value_by_category(
    pool: &PgPool,
    filter_wh: bool,
    wh_ids: &[Uuid],
    as_of_date: NaiveDate,
) -> Result<Vec<StockValueCategoryDto>, AppError> {
    let rows = sqlx::query!(
        r#"
        SELECT
            c.id AS "category_id!",
            c.name AS "category_name!",
            COALESCE(SUM(CASE
                WHEN pb.id IS NULL OR pb.expiry_date IS NULL OR pb.expiry_date >= $3::DATE
                THEN ROUND(sl.quantity * p.avg_purchase_price_centimes)::BIGINT
                ELSE 0
            END), 0)::BIGINT AS "sellable_val!: i64",
            COALESCE(SUM(CASE
                WHEN pb.expiry_date IS NOT NULL AND pb.expiry_date < $3::DATE
                THEN ROUND(sl.quantity * p.avg_purchase_price_centimes)::BIGINT
                ELSE 0
            END), 0)::BIGINT AS "expired_val!: i64",
            COALESCE(SUM(ROUND(sl.quantity * p.avg_purchase_price_centimes))::BIGINT, 0)::BIGINT AS "total_val!: i64",
            COALESCE(SUM((sl.quantity * 1000)::BIGINT), 0)::BIGINT AS "total_qty_millis!: i64",
            COUNT(DISTINCT p.id)::BIGINT AS "product_count!: i64"
        FROM stock_levels sl
        JOIN warehouses w
            ON w.id = sl.warehouse_id
           AND w.deleted_at IS NULL
           AND w.is_active = TRUE
        JOIN products p
            ON p.id = sl.product_id
           AND p.is_archived = FALSE
           AND p.deleted_at IS NULL
        JOIN categories c
            ON c.id = p.category_id
           AND c.deleted_at IS NULL
        LEFT JOIN product_batches pb
            ON pb.id = sl.batch_id
        WHERE sl.quantity > 0
          AND ($1::BOOL = FALSE OR sl.warehouse_id = ANY($2::UUID[]))
        GROUP BY c.id, c.name
        ORDER BY 5 DESC, c.name ASC
        "#,
        filter_wh,
        wh_ids,
        as_of_date
    )
    .fetch_all(pool)
    .await
    .map_err(|e| db_err("fetch_stock_value(by_category)", &e))?;

    Ok(rows
        .into_iter()
        .map(|r| StockValueCategoryDto {
            category_id: r.category_id,
            category_name: r.category_name,
            sellable_stock_value_centimes: r.sellable_val,
            expired_stock_value_centimes: r.expired_val,
            total_physical_stock_value_centimes: r.total_val,
            total_physical_quantity_millis: r.total_qty_millis,
            product_count: r.product_count,
        })
        .collect())
}

async fn query_stock_status_counts(
    pool: &PgPool,
    filter_wh: bool,
    wh_ids: &[Uuid],
) -> Result<(i64, i64), AppError> {
    let status_counts = sqlx::query!(
        r#"
        WITH prod_stock AS (
            SELECT
                p.id,
                (p.min_stock_threshold * 1000)::BIGINT AS min_threshold_millis,
                COALESCE(SUM((sl.quantity * 1000)::BIGINT), 0)::BIGINT AS total_qty_millis
            FROM products p
            LEFT JOIN stock_levels sl
                ON sl.product_id = p.id
               AND ($1::BOOL = FALSE OR sl.warehouse_id = ANY($2::UUID[]))
            WHERE p.is_archived = FALSE
              AND p.deleted_at IS NULL
            GROUP BY p.id, p.min_stock_threshold
        )
        SELECT
            COUNT(*) FILTER (
                WHERE total_qty_millis > 0
                  AND min_threshold_millis > 0
                  AND total_qty_millis <= min_threshold_millis
            )::BIGINT AS "low_count!: i64",
            COUNT(*) FILTER (WHERE total_qty_millis <= 0)::BIGINT AS "out_count!: i64"
        FROM prod_stock
        "#,
        filter_wh,
        wh_ids
    )
    .fetch_one(pool)
    .await
    .map_err(|e| db_err("fetch_stock_value(status_counts)", &e))?;

    Ok((status_counts.low_count, status_counts.out_count))
}

// =============================================================================
// Top produits vendus
// =============================================================================

#[allow(clippy::too_many_arguments)]
async fn query_top_products(
    pool: &PgPool,
    prev_start_utc: DateTime<Utc>,
    curr_start_utc: DateTime<Utc>,
    curr_end_utc: DateTime<Utc>,
    filter_wh: bool,
    wh_ids: &[Uuid],
    sort_by: &str,
    limit: i64,
) -> Result<Vec<RawTopProductRow>, AppError> {
    let rows = sqlx::query!(
        r#"
        WITH raw_lines AS (
            SELECT
                sl.product_id, (s.sold_at >= $2::TIMESTAMPTZ AND s.sold_at < $3::TIMESTAMPTZ) AS is_current,
                (sl.quantity * 1000)::BIGINT AS signed_qty_millis, sl.line_total_centimes AS signed_ttc,
                DIV(sl.line_total_centimes::NUMERIC * 10000 + DIV(10000 + sl.vat_rate_bps, 2), 10000 + sl.vat_rate_bps)::BIGINT AS signed_ht,
                ROUND(sl.quantity * sl.unit_cost_centimes::NUMERIC)::BIGINT AS signed_cogs_ht,
                1::BIGINT AS sale_lines_cnt, 0::BIGINT AS return_cnt
            FROM sale_lines sl
            JOIN sales s ON s.id = sl.sale_id
            WHERE s.status <> 'returned'::sale_status AND s.sold_at >= $1::TIMESTAMPTZ AND s.sold_at < $3::TIMESTAMPTZ
              AND ($4::BOOL = FALSE OR s.warehouse_id = ANY($5::UUID[]))
            UNION ALL
            SELECT
                m.product_id, (m.occurred_at >= $2::TIMESTAMPTZ AND m.occurred_at < $3::TIMESTAMPTZ) AS is_current,
                -((m.quantity * 1000)::BIGINT) AS signed_qty_millis, -ret_calc.ret_ttc AS signed_ttc,
                -(DIV(ret_calc.ret_ttc::NUMERIC * 10000 + DIV(10000 + ret_calc.vat_bps, 2), 10000 + ret_calc.vat_bps)::BIGINT) AS signed_ht,
                -(ROUND(m.quantity * ret_calc.unit_cost::NUMERIC)::BIGINT) AS signed_cogs_ht,
                0::BIGINT AS sale_lines_cnt, 1::BIGINT AS return_cnt
            FROM stock_movements m
            JOIN products p ON p.id = m.product_id
            LEFT JOIN sales s_ref ON s_ref.id = m.reference_id
            LEFT JOIN LATERAL (
                SELECT COALESCE(SUM(sl.line_total_centimes), 0)::BIGINT AS total_ttc,
                       COALESCE(SUM(sl.quantity), 0)::NUMERIC AS total_qty,
                       MAX(sl.vat_rate_bps)::SMALLINT AS vat_bps, MAX(sl.unit_cost_centimes)::BIGINT AS unit_cost
                FROM sale_lines sl WHERE sl.sale_id = m.reference_id AND sl.product_id = m.product_id
            ) sl_ref ON m.reference_id IS NOT NULL
            CROSS JOIN LATERAL (
                SELECT
                    CASE WHEN m.unit_price_centimes IS NOT NULL THEN ROUND(m.quantity * m.unit_price_centimes::NUMERIC)::BIGINT
                         WHEN COALESCE(sl_ref.total_qty, 0) > 0 THEN ROUND((m.quantity * sl_ref.total_ttc::NUMERIC) / sl_ref.total_qty)::BIGINT
                         ELSE ROUND(m.quantity * p.sale_price_centimes::NUMERIC)::BIGINT END AS ret_ttc,
                    COALESCE(sl_ref.vat_bps, p.vat_rate_bps) AS vat_bps,
                    CASE WHEN m.unit_cost_centimes > 0 THEN m.unit_cost_centimes ELSE COALESCE(sl_ref.unit_cost, p.avg_purchase_price_centimes) END AS unit_cost
            ) ret_calc
            WHERE m.movement_type = 'customer_return'::movement_type
              AND (s_ref.id IS NULL OR s_ref.status <> 'returned'::sale_status)
              AND m.occurred_at >= $1::TIMESTAMPTZ AND m.occurred_at < $3::TIMESTAMPTZ
              AND ($4::BOOL = FALSE OR m.warehouse_id = ANY($5::UUID[]))
        ),
        agg AS (
            SELECT product_id,
                COALESCE(SUM(signed_qty_millis) FILTER (WHERE is_current), 0)::BIGINT AS curr_qty,
                COALESCE(SUM(signed_ttc) FILTER (WHERE is_current), 0)::BIGINT AS curr_ttc,
                COALESCE(SUM(signed_ht) FILTER (WHERE is_current), 0)::BIGINT AS curr_ht,
                COALESCE(SUM(signed_ht - signed_cogs_ht) FILTER (WHERE is_current), 0)::BIGINT AS curr_margin_ht,
                COALESCE(SUM(sale_lines_cnt) FILTER (WHERE is_current), 0)::BIGINT AS curr_sales,
                COALESCE(SUM(return_cnt) FILTER (WHERE is_current), 0)::BIGINT AS curr_returns,
                COALESCE(SUM(signed_qty_millis) FILTER (WHERE NOT is_current), 0)::BIGINT AS prev_qty,
                COALESCE(SUM(signed_ttc) FILTER (WHERE NOT is_current), 0)::BIGINT AS prev_ttc,
                COALESCE(SUM(signed_ht) FILTER (WHERE NOT is_current), 0)::BIGINT AS prev_ht
            FROM raw_lines GROUP BY product_id
            HAVING COALESCE(SUM(sale_lines_cnt) FILTER (WHERE is_current), 0) > 0
                OR COALESCE(SUM(return_cnt) FILTER (WHERE is_current), 0) > 0
        )
        SELECT a.product_id AS "product_id!", p.sku AS "sku!", p.name AS "product_name!", c.name AS "category_name!",
            a.curr_qty AS "curr_qty!: i64", a.curr_ttc AS "curr_ttc!: i64", a.curr_ht AS "curr_ht!: i64",
            a.curr_margin_ht AS "curr_margin_ht!: i64", a.curr_sales AS "curr_sales!: i64", a.curr_returns AS "curr_returns!: i64",
            a.prev_qty AS "prev_qty!: i64", a.prev_ttc AS "prev_ttc!: i64", a.prev_ht AS "prev_ht!: i64"
        FROM agg a
        JOIN products p ON p.id = a.product_id JOIN categories c ON c.id = p.category_id
        ORDER BY CASE WHEN $6::TEXT = 'quantity' THEN a.curr_qty ELSE a.curr_ttc END DESC, a.curr_ttc DESC, p.sku ASC
        LIMIT $7::BIGINT
        "#,
        prev_start_utc, curr_start_utc, curr_end_utc, filter_wh, wh_ids, sort_by, limit
    )
    .fetch_all(pool)
    .await
    .map_err(|e| db_err("fetch_top_products", &e))?;

    Ok(rows
        .into_iter()
        .map(|r| RawTopProductRow {
            product_id: ProductId::from_uuid(r.product_id),
            sku: r.sku,
            product_name: r.product_name,
            category_name: r.category_name,
            net_quantity_millis: r.curr_qty,
            net_revenue_ttc_centimes: r.curr_ttc,
            net_revenue_ht_centimes: r.curr_ht,
            margin_ht_centimes: r.curr_margin_ht,
            sale_count: r.curr_sales,
            return_count: r.curr_returns,
            previous_net_quantity_millis: r.prev_qty,
            previous_net_revenue_ttc_centimes: r.prev_ttc,
            previous_net_revenue_ht_centimes: r.prev_ht,
        })
        .collect())
}

// =============================================================================
// Séries de CA & Marge brute HT
// =============================================================================

async fn query_sales_series(
    pool: &PgPool,
    start_utc: DateTime<Utc>,
    end_utc: DateTime<Utc>,
    filter_wh: bool,
    wh_ids: &[Uuid],
    gran: &str,
    seller_id: Option<Uuid>,
) -> Result<Vec<RawSalesBucketRow>, AppError> {
    let rows = sqlx::query!(
        r#"
        WITH sale_events AS (
            SELECT
                CASE WHEN $5::TEXT = 'monthly'
                    THEN DATE_TRUNC('month', s.sold_at AT TIME ZONE 'Africa/Dakar')::DATE
                    ELSE (s.sold_at AT TIME ZONE 'Africa/Dakar')::DATE
                END AS bucket_date,
                sl.line_total_centimes::BIGINT AS gross_ttc,
                0::BIGINT AS returns_ttc,
                sl.line_total_centimes::BIGINT AS signed_ttc,
                DIV(sl.line_total_centimes::NUMERIC * 10000 + DIV(10000 + sl.vat_rate_bps, 2), 10000 + sl.vat_rate_bps)::BIGINT AS signed_ht,
                s.id AS sale_doc_id,
                NULL::UUID AS return_doc_id
            FROM sales s
            JOIN sale_lines sl ON sl.sale_id = s.id
            WHERE s.status <> 'returned'::sale_status
              AND s.sold_at >= $1::TIMESTAMPTZ
              AND s.sold_at < $2::TIMESTAMPTZ
              AND ($3::BOOL = FALSE OR s.warehouse_id = ANY($4::UUID[]))
              AND ($6::UUID IS NULL OR s.seller_id = $6::UUID)

            UNION ALL

            SELECT
                CASE WHEN $5::TEXT = 'monthly'
                    THEN DATE_TRUNC('month', m.occurred_at AT TIME ZONE 'Africa/Dakar')::DATE
                    ELSE (m.occurred_at AT TIME ZONE 'Africa/Dakar')::DATE
                END AS bucket_date,
                0::BIGINT AS gross_ttc,
                ret_calc.ret_ttc AS returns_ttc,
                -ret_calc.ret_ttc AS signed_ttc,
                -(DIV(ret_calc.ret_ttc::NUMERIC * 10000 + DIV(10000 + ret_calc.vat_bps, 2), 10000 + ret_calc.vat_bps)::BIGINT) AS signed_ht,
                NULL::UUID AS sale_doc_id,
                m.id AS return_doc_id
            FROM stock_movements m
            JOIN products p ON p.id = m.product_id
            LEFT JOIN sales s_ref ON s_ref.id = m.reference_id
            LEFT JOIN LATERAL (
                SELECT
                    COALESCE(SUM(sl.line_total_centimes), 0)::BIGINT AS total_ttc,
                    COALESCE(SUM(sl.quantity), 0)::NUMERIC AS total_qty,
                    MAX(sl.vat_rate_bps)::SMALLINT AS vat_bps
                FROM sale_lines sl
                WHERE sl.sale_id = m.reference_id
                  AND sl.product_id = m.product_id
            ) sl_ref ON m.reference_id IS NOT NULL
            CROSS JOIN LATERAL (
                SELECT
                    CASE
                        WHEN m.unit_price_centimes IS NOT NULL THEN ROUND(m.quantity * m.unit_price_centimes::NUMERIC)::BIGINT
                        WHEN COALESCE(sl_ref.total_qty, 0) > 0 THEN ROUND((m.quantity * sl_ref.total_ttc::NUMERIC) / sl_ref.total_qty)::BIGINT
                        ELSE ROUND(m.quantity * p.sale_price_centimes::NUMERIC)::BIGINT
                    END AS ret_ttc,
                    COALESCE(sl_ref.vat_bps, p.vat_rate_bps) AS vat_bps
            ) ret_calc
            WHERE m.movement_type = 'customer_return'::movement_type
              AND (s_ref.id IS NULL OR s_ref.status <> 'returned'::sale_status)
              AND m.occurred_at >= $1::TIMESTAMPTZ
              AND m.occurred_at < $2::TIMESTAMPTZ
              AND ($3::BOOL = FALSE OR m.warehouse_id = ANY($4::UUID[]))
              AND ($6::UUID IS NULL OR COALESCE(s_ref.seller_id, m.user_id) = $6::UUID)
        )
        SELECT
            bucket_date AS "bucket_date!: NaiveDate",
            COALESCE(SUM(gross_ttc), 0)::BIGINT AS "gross_sales_ttc!: i64",
            COALESCE(SUM(returns_ttc), 0)::BIGINT AS "returns_deducted_ttc!: i64",
            COALESCE(SUM(signed_ttc), 0)::BIGINT AS "revenue_ttc!: i64",
            COALESCE(SUM(signed_ht), 0)::BIGINT AS "revenue_ht!: i64",
            COALESCE(SUM(signed_ttc - signed_ht), 0)::BIGINT AS "vat!: i64",
            COUNT(DISTINCT sale_doc_id)::BIGINT AS "sale_count!: i64",
            COUNT(DISTINCT return_doc_id)::BIGINT AS "return_count!: i64"
        FROM sale_events
        GROUP BY bucket_date
        ORDER BY bucket_date ASC
        "#,
        start_utc,
        end_utc,
        filter_wh,
        wh_ids,
        gran,
        seller_id
    )
    .fetch_all(pool)
    .await
    .map_err(|e| db_err("fetch_sales_series", &e))?;

    Ok(rows
        .into_iter()
        .map(|r| RawSalesBucketRow {
            bucket_date: r.bucket_date,
            gross_sales_ttc_centimes: r.gross_sales_ttc,
            returns_deducted_ttc_centimes: r.returns_deducted_ttc,
            revenue_ttc_centimes: r.revenue_ttc,
            revenue_ht_centimes: r.revenue_ht,
            vat_centimes: r.vat,
            sale_count: r.sale_count,
            return_count: r.return_count,
        })
        .collect())
}

async fn query_margin_series(
    pool: &PgPool,
    start_utc: DateTime<Utc>,
    end_utc: DateTime<Utc>,
    filter_wh: bool,
    wh_ids: &[Uuid],
    gran: &str,
) -> Result<Vec<RawMarginBucketRow>, AppError> {
    let series_rows = sqlx::query!(
        r#"
        WITH line_margins AS (
            SELECT
                CASE WHEN $5::TEXT = 'monthly'
                    THEN DATE_TRUNC('month', s.sold_at AT TIME ZONE 'Africa/Dakar')::DATE
                    ELSE (s.sold_at AT TIME ZONE 'Africa/Dakar')::DATE
                END AS bucket_date,
                sl.line_total_centimes::BIGINT AS signed_ttc,
                DIV(sl.line_total_centimes::NUMERIC * 10000 + DIV(10000 + sl.vat_rate_bps, 2), 10000 + sl.vat_rate_bps)::BIGINT AS signed_ht,
                ROUND(sl.quantity * sl.unit_cost_centimes::NUMERIC)::BIGINT AS signed_cogs_ht,
                CASE WHEN sl.unit_cost_centimes = 0 THEN 1::BIGINT ELSE 0::BIGINT END AS missing_cost
            FROM sales s
            JOIN sale_lines sl ON sl.sale_id = s.id
            WHERE s.status <> 'returned'::sale_status
              AND s.sold_at >= $1::TIMESTAMPTZ
              AND s.sold_at < $2::TIMESTAMPTZ
              AND ($3::BOOL = FALSE OR s.warehouse_id = ANY($4::UUID[]))

            UNION ALL

            SELECT
                CASE WHEN $5::TEXT = 'monthly'
                    THEN DATE_TRUNC('month', m.occurred_at AT TIME ZONE 'Africa/Dakar')::DATE
                    ELSE (m.occurred_at AT TIME ZONE 'Africa/Dakar')::DATE
                END AS bucket_date,
                -ret_calc.ret_ttc AS signed_ttc,
                -(DIV(ret_calc.ret_ttc::NUMERIC * 10000 + DIV(10000 + ret_calc.vat_bps, 2), 10000 + ret_calc.vat_bps)::BIGINT) AS signed_ht,
                -(ROUND(m.quantity * ret_calc.unit_cost::NUMERIC)::BIGINT) AS signed_cogs_ht,
                CASE WHEN ret_calc.unit_cost = 0 THEN 1::BIGINT ELSE 0::BIGINT END AS missing_cost
            FROM stock_movements m
            JOIN products p ON p.id = m.product_id
            LEFT JOIN sales s_ref ON s_ref.id = m.reference_id
            LEFT JOIN LATERAL (
                SELECT
                    COALESCE(SUM(sl.line_total_centimes), 0)::BIGINT AS total_ttc,
                    COALESCE(SUM(sl.quantity), 0)::NUMERIC AS total_qty,
                    MAX(sl.vat_rate_bps)::SMALLINT AS vat_bps,
                    MAX(sl.unit_cost_centimes)::BIGINT AS unit_cost
                FROM sale_lines sl
                WHERE sl.sale_id = m.reference_id
                  AND sl.product_id = m.product_id
            ) sl_ref ON m.reference_id IS NOT NULL
            CROSS JOIN LATERAL (
                SELECT
                    CASE
                        WHEN m.unit_price_centimes IS NOT NULL THEN ROUND(m.quantity * m.unit_price_centimes::NUMERIC)::BIGINT
                        WHEN COALESCE(sl_ref.total_qty, 0) > 0 THEN ROUND((m.quantity * sl_ref.total_ttc::NUMERIC) / sl_ref.total_qty)::BIGINT
                        ELSE ROUND(m.quantity * p.sale_price_centimes::NUMERIC)::BIGINT
                    END AS ret_ttc,
                    COALESCE(sl_ref.vat_bps, p.vat_rate_bps) AS vat_bps,
                    CASE
                        WHEN m.unit_cost_centimes > 0 THEN m.unit_cost_centimes
                        ELSE COALESCE(sl_ref.unit_cost, p.avg_purchase_price_centimes)
                    END AS unit_cost
            ) ret_calc
            WHERE m.movement_type = 'customer_return'::movement_type
              AND (s_ref.id IS NULL OR s_ref.status <> 'returned'::sale_status)
              AND m.occurred_at >= $1::TIMESTAMPTZ
              AND m.occurred_at < $2::TIMESTAMPTZ
              AND ($3::BOOL = FALSE OR m.warehouse_id = ANY($4::UUID[]))
        )
        SELECT
            bucket_date AS "bucket_date!: NaiveDate",
            COALESCE(SUM(signed_ttc), 0)::BIGINT AS "revenue_ttc!: i64",
            COALESCE(SUM(signed_ht), 0)::BIGINT AS "revenue_ht!: i64",
            COALESCE(SUM(signed_ttc - signed_ht), 0)::BIGINT AS "vat!: i64",
            COALESCE(SUM(signed_cogs_ht), 0)::BIGINT AS "cogs_ht!: i64",
            COALESCE(SUM(signed_ht - signed_cogs_ht), 0)::BIGINT AS "margin_ht!: i64",
            COALESCE(SUM(missing_cost), 0)::BIGINT AS "missing_cost!: i64"
        FROM line_margins
        GROUP BY bucket_date
        ORDER BY bucket_date ASC
        "#,
        start_utc,
        end_utc,
        filter_wh,
        wh_ids,
        gran
    )
    .fetch_all(pool)
    .await
    .map_err(|e| db_err("fetch_margin_analysis(series)", &e))?;

    Ok(series_rows
        .into_iter()
        .map(|r| RawMarginBucketRow {
            bucket_date: r.bucket_date,
            revenue_ttc_centimes: r.revenue_ttc,
            revenue_ht_centimes: r.revenue_ht,
            vat_centimes: r.vat,
            cogs_ht_centimes: r.cogs_ht,
            margin_ht_centimes: r.margin_ht,
            lines_without_cost_snapshot: r.missing_cost,
        })
        .collect())
}

async fn query_margin_by_category(
    pool: &PgPool,
    start_utc: DateTime<Utc>,
    end_utc: DateTime<Utc>,
    filter_wh: bool,
    wh_ids: &[Uuid],
) -> Result<Vec<RawCategoryMarginRow>, AppError> {
    let cat_rows = sqlx::query!(
        r#"
        WITH line_margins AS (
            SELECT
                p.category_id,
                sl.line_total_centimes::BIGINT AS signed_ttc,
                DIV(sl.line_total_centimes::NUMERIC * 10000 + DIV(10000 + sl.vat_rate_bps, 2), 10000 + sl.vat_rate_bps)::BIGINT AS signed_ht,
                ROUND(sl.quantity * sl.unit_cost_centimes::NUMERIC)::BIGINT AS signed_cogs_ht
            FROM sales s
            JOIN sale_lines sl ON sl.sale_id = s.id
            JOIN products p ON p.id = sl.product_id
            WHERE s.status <> 'returned'::sale_status
              AND s.sold_at >= $1::TIMESTAMPTZ
              AND s.sold_at < $2::TIMESTAMPTZ
              AND ($3::BOOL = FALSE OR s.warehouse_id = ANY($4::UUID[]))

            UNION ALL

            SELECT
                p.category_id,
                -ret_calc.ret_ttc AS signed_ttc,
                -(DIV(ret_calc.ret_ttc::NUMERIC * 10000 + DIV(10000 + ret_calc.vat_bps, 2), 10000 + ret_calc.vat_bps)::BIGINT) AS signed_ht,
                -(ROUND(m.quantity * ret_calc.unit_cost::NUMERIC)::BIGINT) AS signed_cogs_ht
            FROM stock_movements m
            JOIN products p ON p.id = m.product_id
            LEFT JOIN sales s_ref ON s_ref.id = m.reference_id
            LEFT JOIN LATERAL (
                SELECT
                    COALESCE(SUM(sl.line_total_centimes), 0)::BIGINT AS total_ttc,
                    COALESCE(SUM(sl.quantity), 0)::NUMERIC AS total_qty,
                    MAX(sl.vat_rate_bps)::SMALLINT AS vat_bps,
                    MAX(sl.unit_cost_centimes)::BIGINT AS unit_cost
                FROM sale_lines sl
                WHERE sl.sale_id = m.reference_id
                  AND sl.product_id = m.product_id
            ) sl_ref ON m.reference_id IS NOT NULL
            CROSS JOIN LATERAL (
                SELECT
                    CASE
                        WHEN m.unit_price_centimes IS NOT NULL THEN ROUND(m.quantity * m.unit_price_centimes::NUMERIC)::BIGINT
                        WHEN COALESCE(sl_ref.total_qty, 0) > 0 THEN ROUND((m.quantity * sl_ref.total_ttc::NUMERIC) / sl_ref.total_qty)::BIGINT
                        ELSE ROUND(m.quantity * p.sale_price_centimes::NUMERIC)::BIGINT
                    END AS ret_ttc,
                    COALESCE(sl_ref.vat_bps, p.vat_rate_bps) AS vat_bps,
                    CASE
                        WHEN m.unit_cost_centimes > 0 THEN m.unit_cost_centimes
                        ELSE COALESCE(sl_ref.unit_cost, p.avg_purchase_price_centimes)
                    END AS unit_cost
            ) ret_calc
            WHERE m.movement_type = 'customer_return'::movement_type
              AND (s_ref.id IS NULL OR s_ref.status <> 'returned'::sale_status)
              AND m.occurred_at >= $1::TIMESTAMPTZ
              AND m.occurred_at < $2::TIMESTAMPTZ
              AND ($3::BOOL = FALSE OR m.warehouse_id = ANY($4::UUID[]))
        )
        SELECT
            c.id AS "category_id!",
            c.name AS "category_name!",
            COALESCE(SUM(lm.signed_ttc), 0)::BIGINT AS "revenue_ttc!: i64",
            COALESCE(SUM(lm.signed_ht), 0)::BIGINT AS "revenue_ht!: i64",
            COALESCE(SUM(lm.signed_cogs_ht), 0)::BIGINT AS "cogs_ht!: i64",
            COALESCE(SUM(lm.signed_ht - lm.signed_cogs_ht), 0)::BIGINT AS "margin_ht!: i64"
        FROM line_margins lm
        JOIN categories c ON c.id = lm.category_id
        GROUP BY c.id, c.name
        ORDER BY 6 DESC, c.name ASC
        "#,
        start_utc,
        end_utc,
        filter_wh,
        wh_ids
    )
    .fetch_all(pool)
    .await
    .map_err(|e| db_err("fetch_margin_analysis(by_category)", &e))?;

    Ok(cat_rows
        .into_iter()
        .map(|r| RawCategoryMarginRow {
            category_id: CategoryId::from_uuid(r.category_id),
            category_name: r.category_name,
            revenue_ttc_centimes: r.revenue_ttc,
            revenue_ht_centimes: r.revenue_ht,
            cogs_ht_centimes: r.cogs_ht,
            margin_ht_centimes: r.margin_ht,
        })
        .collect())
}

// =============================================================================
// Produits dormants & Prévision de réapprovisionnement
// =============================================================================

async fn query_dormant_products(
    pool: &PgPool,
    filter_wh: bool,
    wh_ids: &[Uuid],
    cutoff_utc: DateTime<Utc>,
    as_of_utc: DateTime<Utc>,
) -> Result<Vec<RawDormantProductRow>, AppError> {
    let rows = sqlx::query!(
        r#"
        WITH prod_stock AS (
            SELECT
                sl.product_id,
                SUM((sl.quantity * 1000)::BIGINT)::BIGINT AS stock_qty_millis,
                SUM(ROUND(sl.quantity * p.avg_purchase_price_centimes)::BIGINT)::BIGINT AS stock_val_centimes
            FROM stock_levels sl
            JOIN warehouses w
                ON w.id = sl.warehouse_id
               AND w.deleted_at IS NULL
               AND w.is_active = TRUE
            JOIN products p
                ON p.id = sl.product_id
               AND p.is_archived = FALSE
               AND p.deleted_at IS NULL
            WHERE sl.quantity > 0
              AND ($1::BOOL = FALSE OR sl.warehouse_id = ANY($2::UUID[]))
            GROUP BY sl.product_id
            HAVING SUM(sl.quantity) > 0
        ),
        last_sales AS (
            SELECT
                sl.product_id,
                MAX(s.sold_at) AS last_sale_at
            FROM sale_lines sl
            JOIN sales s ON s.id = sl.sale_id
            WHERE s.status <> 'returned'::sale_status
              AND s.sold_at <= $4::TIMESTAMPTZ
              AND ($1::BOOL = FALSE OR s.warehouse_id = ANY($2::UUID[]))
            GROUP BY sl.product_id
        )
        SELECT
            p.id AS "product_id!",
            p.sku AS "sku!",
            p.name AS "product_name!",
            c.id AS "category_id!",
            c.name AS "category_name!",
            ps.stock_qty_millis AS "stock_qty_millis!",
            ps.stock_val_centimes AS "stock_val_centimes!",
            ls.last_sale_at AS "last_sale_at?"
        FROM prod_stock ps
        JOIN products p ON p.id = ps.product_id
        JOIN categories c ON c.id = p.category_id
        LEFT JOIN last_sales ls ON ls.product_id = ps.product_id
        WHERE ls.last_sale_at IS NULL
           OR ls.last_sale_at < $3::TIMESTAMPTZ
        ORDER BY ps.stock_val_centimes DESC, ls.last_sale_at ASC NULLS FIRST, p.sku ASC
        "#,
        filter_wh,
        wh_ids,
        cutoff_utc,
        as_of_utc
    )
    .fetch_all(pool)
    .await
    .map_err(|e| db_err("fetch_dormant_products", &e))?;

    Ok(rows
        .into_iter()
        .map(|r| RawDormantProductRow {
            product_id: ProductId::from_uuid(r.product_id),
            sku: r.sku,
            product_name: r.product_name,
            category_id: CategoryId::from_uuid(r.category_id),
            category_name: r.category_name,
            stock_quantity_millis: r.stock_qty_millis,
            stock_value_centimes: r.stock_val_centimes,
            last_sale_at: r.last_sale_at,
        })
        .collect())
}

async fn query_reorder_candidates(
    pool: &PgPool,
    filter_wh: bool,
    wh_ids: &[Uuid],
) -> Result<Vec<RawReorderCandidate>, AppError> {
    let cand_rows = sqlx::query!(
        r#"
        WITH prod_stock AS (
            SELECT
                sl.product_id,
                COALESCE(SUM((sl.quantity * 1000)::BIGINT), 0)::BIGINT AS current_qty_millis
            FROM stock_levels sl
            JOIN warehouses w
                ON w.id = sl.warehouse_id
               AND w.deleted_at IS NULL
               AND w.is_active = TRUE
            WHERE ($1::BOOL = FALSE OR sl.warehouse_id = ANY($2::UUID[]))
            GROUP BY sl.product_id
        ),
        in_order AS (
            SELECT
                pol.product_id,
                COALESCE(SUM(((pol.ordered_quantity - pol.received_quantity) * 1000)::BIGINT), 0)::BIGINT AS in_order_millis
            FROM purchase_order_lines pol
            JOIN purchase_orders po ON po.id = pol.purchase_order_id
            WHERE po.status IN ('validated'::purchase_order_status, 'partially_received'::purchase_order_status)
              AND ($1::BOOL = FALSE OR po.warehouse_id = ANY($2::UUID[]))
            GROUP BY pol.product_id
        )
        SELECT
            p.id AS "product_id!",
            p.sku AS "sku!",
            p.name AS "product_name!",
            c.name AS "category_name!",
            p.allow_fractional AS "allow_fractional!",
            COALESCE(ps.current_qty_millis, 0)::BIGINT AS "current_stock_millis!: i64",
            (p.min_stock_threshold * 1000)::BIGINT AS "min_stock_threshold_millis!: i64",
            COALESCE(io.in_order_millis, 0)::BIGINT AS "in_order_quantity_millis!: i64",
            p.avg_purchase_price_centimes AS "avg_cump_centimes!",
            last_po.supplier_id AS "last_supplier_id?",
            last_po.supplier_name AS "last_supplier_name?",
            last_po.lead_time_days AS "last_lead_time_days?",
            last_po.unit_cost_centimes AS "last_unit_cost_centimes?"
        FROM products p
        JOIN categories c ON c.id = p.category_id AND c.deleted_at IS NULL
        LEFT JOIN prod_stock ps ON ps.product_id = p.id
        LEFT JOIN in_order io ON io.product_id = p.id
        LEFT JOIN LATERAL (
            SELECT
                s.id AS supplier_id,
                s.name AS supplier_name,
                s.lead_time_days,
                pol.unit_cost_centimes
            FROM purchase_order_lines pol
            JOIN purchase_orders po ON po.id = pol.purchase_order_id
            JOIN suppliers s ON s.id = po.supplier_id
            WHERE pol.product_id = p.id
              AND po.status <> 'cancelled'::purchase_order_status
              AND ($1::BOOL = FALSE OR po.warehouse_id = ANY($2::UUID[]))
            ORDER BY po.created_at DESC, po.id DESC
            LIMIT 1
        ) last_po ON TRUE
        WHERE p.is_archived = FALSE
          AND p.deleted_at IS NULL
        ORDER BY p.sku ASC
        "#,
        filter_wh,
        wh_ids
    )
    .fetch_all(pool)
    .await
    .map_err(|e| db_err("fetch_reorder_dataset(candidates)", &e))?;

    Ok(cand_rows
        .into_iter()
        .map(|r| {
            let (lead_time_days, lead_time_source) = match r.last_lead_time_days {
                Some(days) => (days, LeadTimeSource::SupplierConfigured),
                None => (
                    DEFAULT_SUPPLIER_LEAD_TIME_DAYS,
                    LeadTimeSource::DefaultFallback,
                ),
            };
            let suggested_unit_cost_centimes = r
                .last_unit_cost_centimes
                .filter(|&c| c > 0)
                .unwrap_or(r.avg_cump_centimes);
            RawReorderCandidate {
                product_id: ProductId::from_uuid(r.product_id),
                sku: r.sku,
                product_name: r.product_name,
                category_name: r.category_name,
                allow_fractional: r.allow_fractional,
                current_stock_millis: r.current_stock_millis,
                min_stock_threshold_millis: r.min_stock_threshold_millis,
                in_order_quantity_millis: r.in_order_quantity_millis,
                lead_time_days,
                lead_time_source,
                last_supplier_id: r.last_supplier_id,
                last_supplier_name: r.last_supplier_name,
                suggested_unit_cost_centimes,
            }
        })
        .collect())
}

async fn query_reorder_daily_movements(
    pool: &PgPool,
    start_utc: DateTime<Utc>,
    end_utc: DateTime<Utc>,
    filter_wh: bool,
    wh_ids: &[Uuid],
) -> Result<Vec<RawDailyProductMovement>, AppError> {
    let mov_rows = sqlx::query!(
        r#"
        SELECT
            m.product_id AS "product_id!",
            (m.occurred_at AT TIME ZONE 'Africa/Dakar')::DATE AS "day_dakar!: NaiveDate",
            GREATEST(
                COALESCE(SUM(CASE
                    WHEN m.movement_type = 'sale'::movement_type THEN -((m.quantity * 1000)::BIGINT)
                    WHEN m.movement_type = 'customer_return'::movement_type THEN -((m.quantity * 1000)::BIGINT)
                    ELSE 0
                END), 0),
                0
            )::BIGINT AS "sold_millis!: i64",
            COALESCE(SUM(CASE
                WHEN m.quantity > 0 AND m.movement_type <> 'customer_return'::movement_type
                THEN (m.quantity * 1000)::BIGINT
                ELSE 0
            END), 0)::BIGINT AS "received_millis!: i64",
            COALESCE(SUM((m.quantity * 1000)::BIGINT), 0)::BIGINT AS "net_change_millis!: i64"
        FROM stock_movements m
        WHERE m.occurred_at >= $1::TIMESTAMPTZ
          AND m.occurred_at < $2::TIMESTAMPTZ
          AND ($3::BOOL = FALSE OR m.warehouse_id = ANY($4::UUID[]))
        GROUP BY m.product_id, (m.occurred_at AT TIME ZONE 'Africa/Dakar')::DATE
        "#,
        start_utc,
        end_utc,
        filter_wh,
        wh_ids
    )
    .fetch_all(pool)
    .await
    .map_err(|e| db_err("fetch_reorder_dataset(daily_movements)", &e))?;

    Ok(mov_rows
        .into_iter()
        .map(|r| RawDailyProductMovement {
            product_id: ProductId::from_uuid(r.product_id),
            day_dakar: r.day_dakar,
            sold_millis: r.sold_millis,
            received_millis: r.received_millis,
            net_change_millis: r.net_change_millis,
        })
        .collect())
}

// =============================================================================
// Synthèse KPI dashboard
// =============================================================================

#[allow(clippy::too_many_arguments)]
async fn query_summary_sales_part(
    pool: &PgPool,
    earliest: DateTime<Utc>,
    latest: DateTime<Utc>,
    filter_wh: bool,
    wh_ids: &[Uuid],
    seller_id: Option<Uuid>,
    today_start: DateTime<Utc>,
    today_end: DateTime<Utc>,
    curr_start: DateTime<Utc>,
    curr_end: DateTime<Utc>,
    prev_start: DateTime<Utc>,
    prev_end: DateTime<Utc>,
) -> Result<RawSummaryMetrics, AppError> {
    let sales_row = sqlx::query!(
        r#"
        WITH ev AS (
            SELECT
                s.sold_at AS ts, sl.line_total_centimes::BIGINT AS signed_ttc,
                DIV(sl.line_total_centimes::NUMERIC * 10000 + DIV(10000 + sl.vat_rate_bps, 2), 10000 + sl.vat_rate_bps)::BIGINT AS signed_ht,
                ROUND(sl.quantity * sl.unit_cost_centimes::NUMERIC)::BIGINT AS signed_cogs,
                0::BIGINT AS returns_ttc, s.id AS sale_doc_id, NULL::UUID AS return_doc_id
            FROM sales s JOIN sale_lines sl ON sl.sale_id = s.id
            WHERE s.status <> 'returned'::sale_status AND s.sold_at >= $1::TIMESTAMPTZ AND s.sold_at < $2::TIMESTAMPTZ
              AND ($3::BOOL = FALSE OR s.warehouse_id = ANY($4::UUID[]))
              AND ($5::UUID IS NULL OR s.seller_id = $5::UUID)
            UNION ALL
            SELECT
                m.occurred_at AS ts, -ret_calc.ret_ttc AS signed_ttc,
                -(DIV(ret_calc.ret_ttc::NUMERIC * 10000 + DIV(10000 + ret_calc.vat_bps, 2), 10000 + ret_calc.vat_bps)::BIGINT) AS signed_ht,
                -(ROUND(m.quantity * ret_calc.unit_cost::NUMERIC)::BIGINT) AS signed_cogs,
                ret_calc.ret_ttc AS returns_ttc, NULL::UUID AS sale_doc_id, m.id AS return_doc_id
            FROM stock_movements m JOIN products p ON p.id = m.product_id LEFT JOIN sales s_ref ON s_ref.id = m.reference_id
            LEFT JOIN LATERAL (
                SELECT COALESCE(SUM(sl.line_total_centimes), 0)::BIGINT AS total_ttc,
                       COALESCE(SUM(sl.quantity), 0)::NUMERIC AS total_qty,
                       MAX(sl.vat_rate_bps)::SMALLINT AS vat_bps, MAX(sl.unit_cost_centimes)::BIGINT AS unit_cost
                FROM sale_lines sl WHERE sl.sale_id = m.reference_id AND sl.product_id = m.product_id
            ) sl_ref ON m.reference_id IS NOT NULL
            CROSS JOIN LATERAL (
                SELECT
                    CASE WHEN m.unit_price_centimes IS NOT NULL THEN ROUND(m.quantity * m.unit_price_centimes::NUMERIC)::BIGINT
                         WHEN COALESCE(sl_ref.total_qty, 0) > 0 THEN ROUND((m.quantity * sl_ref.total_ttc::NUMERIC) / sl_ref.total_qty)::BIGINT
                         ELSE ROUND(m.quantity * p.sale_price_centimes::NUMERIC)::BIGINT END AS ret_ttc,
                    COALESCE(sl_ref.vat_bps, p.vat_rate_bps) AS vat_bps,
                    CASE WHEN m.unit_cost_centimes > 0 THEN m.unit_cost_centimes ELSE COALESCE(sl_ref.unit_cost, p.avg_purchase_price_centimes) END AS unit_cost
            ) ret_calc
            WHERE m.movement_type = 'customer_return'::movement_type
              AND (s_ref.id IS NULL OR s_ref.status <> 'returned'::sale_status)
              AND m.occurred_at >= $1::TIMESTAMPTZ AND m.occurred_at < $2::TIMESTAMPTZ
              AND ($3::BOOL = FALSE OR m.warehouse_id = ANY($4::UUID[]))
              AND ($5::UUID IS NULL OR COALESCE(s_ref.seller_id, m.user_id) = $5::UUID)
        )
        SELECT
            COALESCE(SUM(signed_ttc) FILTER (WHERE ts >= $6::TIMESTAMPTZ AND ts < $7::TIMESTAMPTZ), 0)::BIGINT AS "today_ttc!: i64",
            COALESCE(SUM(signed_ht) FILTER (WHERE ts >= $6::TIMESTAMPTZ AND ts < $7::TIMESTAMPTZ), 0)::BIGINT AS "today_ht!: i64",
            COUNT(DISTINCT sale_doc_id) FILTER (WHERE ts >= $6::TIMESTAMPTZ AND ts < $7::TIMESTAMPTZ)::BIGINT AS "today_sales!: i64",
            COALESCE(SUM(signed_ttc) FILTER (WHERE ts >= $8::TIMESTAMPTZ AND ts < $9::TIMESTAMPTZ), 0)::BIGINT AS "period_ttc!: i64",
            COALESCE(SUM(signed_ht) FILTER (WHERE ts >= $8::TIMESTAMPTZ AND ts < $9::TIMESTAMPTZ), 0)::BIGINT AS "period_ht!: i64",
            COALESCE(SUM(signed_ht - signed_cogs) FILTER (WHERE ts >= $8::TIMESTAMPTZ AND ts < $9::TIMESTAMPTZ), 0)::BIGINT AS "period_margin_ht!: i64",
            COUNT(DISTINCT sale_doc_id) FILTER (WHERE ts >= $8::TIMESTAMPTZ AND ts < $9::TIMESTAMPTZ)::BIGINT AS "period_sales!: i64",
            COUNT(DISTINCT return_doc_id) FILTER (WHERE ts >= $8::TIMESTAMPTZ AND ts < $9::TIMESTAMPTZ)::BIGINT AS "period_returns!: i64",
            COALESCE(SUM(returns_ttc) FILTER (WHERE ts >= $8::TIMESTAMPTZ AND ts < $9::TIMESTAMPTZ), 0)::BIGINT AS "period_returns_ttc!: i64",
            COALESCE(SUM(signed_ttc) FILTER (WHERE ts >= $10::TIMESTAMPTZ AND ts < $11::TIMESTAMPTZ), 0)::BIGINT AS "prev_ttc!: i64"
        FROM ev
        "#,
        earliest, latest, filter_wh, wh_ids, seller_id,
        today_start, today_end, curr_start, curr_end, prev_start, prev_end
    )
    .fetch_one(pool)
    .await
    .map_err(|e| db_err("fetch_summary_metrics(sales)", &e))?;

    Ok(RawSummaryMetrics {
        today_revenue_ttc_centimes: sales_row.today_ttc,
        today_revenue_ht_centimes: sales_row.today_ht,
        today_sale_count: sales_row.today_sales,
        period_revenue_ttc_centimes: sales_row.period_ttc,
        period_revenue_ht_centimes: sales_row.period_ht,
        period_margin_ht_centimes: sales_row.period_margin_ht,
        period_sale_count: sales_row.period_sales,
        period_return_count: sales_row.period_returns,
        period_returns_deducted_ttc_centimes: sales_row.period_returns_ttc,
        previous_period_revenue_ttc_centimes: sales_row.prev_ttc,
        ..Default::default()
    })
}

async fn query_summary_ops_part(
    pool: &PgPool,
    filter_wh: bool,
    wh_ids: &[Uuid],
    as_of_dakar_date: NaiveDate,
    dormant_cutoff_utc: DateTime<Utc>,
    base: &mut RawSummaryMetrics,
) -> Result<(), AppError> {
    let ops_row = sqlx::query!(
        r#"
        WITH stock_agg AS (
            SELECT
                COALESCE(SUM(CASE
                    WHEN pb.id IS NULL OR pb.expiry_date IS NULL OR pb.expiry_date >= $3::DATE
                    THEN ROUND(sl.quantity * p.avg_purchase_price_centimes)::BIGINT
                    ELSE 0
                END), 0)::BIGINT AS sellable_val,
                COALESCE(SUM(CASE
                    WHEN pb.expiry_date IS NOT NULL AND pb.expiry_date < $3::DATE
                    THEN ROUND(sl.quantity * p.avg_purchase_price_centimes)::BIGINT
                    ELSE 0
                END), 0)::BIGINT AS expired_val,
                COALESCE(SUM(ROUND(sl.quantity * p.avg_purchase_price_centimes)::BIGINT), 0)::BIGINT AS total_val
            FROM stock_levels sl
            JOIN warehouses w ON w.id = sl.warehouse_id AND w.deleted_at IS NULL AND w.is_active = TRUE
            JOIN products p ON p.id = sl.product_id AND p.is_archived = FALSE AND p.deleted_at IS NULL
            LEFT JOIN product_batches pb ON pb.id = sl.batch_id
            WHERE sl.quantity > 0
              AND ($1::BOOL = FALSE OR sl.warehouse_id = ANY($2::UUID[]))
        ),
        prod_counts AS (
            SELECT
                p.id,
                (p.min_stock_threshold * 1000)::BIGINT AS min_t,
                COALESCE(SUM((sl.quantity * 1000)::BIGINT), 0)::BIGINT AS qty_m
            FROM products p
            LEFT JOIN stock_levels sl
                ON sl.product_id = p.id
               AND ($1::BOOL = FALSE OR sl.warehouse_id = ANY($2::UUID[]))
            WHERE p.is_archived = FALSE
              AND p.deleted_at IS NULL
            GROUP BY p.id, p.min_stock_threshold
        ),
        dormant_cnt AS (
            SELECT COUNT(*)::BIGINT AS cnt
            FROM prod_counts pc
            WHERE pc.qty_m > 0
              AND NOT EXISTS (
                SELECT 1
                FROM sale_lines sl
                JOIN sales s ON s.id = sl.sale_id
                WHERE sl.product_id = pc.id
                  AND s.status <> 'returned'::sale_status
                  AND s.sold_at >= $4::TIMESTAMPTZ
                  AND ($1::BOOL = FALSE OR s.warehouse_id = ANY($2::UUID[]))
            )
        ),
        alert_cnts AS (
            SELECT
                COUNT(*)::BIGINT AS open_alerts,
                COUNT(*) FILTER (WHERE a.alert_type IN ('low_stock'::alert_type_kind, 'out_of_stock'::alert_type_kind))::BIGINT AS reorder_alerts
            FROM alerts a
            WHERE a.status IN ('open'::alert_status, 'acknowledged'::alert_status)
              AND ($1::BOOL = FALSE OR a.warehouse_id = ANY($2::UUID[]))
        ),
        po_cnt AS (
            SELECT COUNT(*)::BIGINT AS cnt
            FROM purchase_orders po
            WHERE po.status IN ('draft'::purchase_order_status, 'validated'::purchase_order_status, 'partially_received'::purchase_order_status)
              AND ($1::BOOL = FALSE OR po.warehouse_id = ANY($2::UUID[]))
        )
        SELECT
            sa.sellable_val AS "sellable_val!: i64",
            sa.expired_val AS "expired_val!: i64",
            sa.total_val AS "total_val!: i64",
            (SELECT COUNT(*) FROM prod_counts WHERE qty_m > 0 AND min_t > 0 AND qty_m <= min_t)::BIGINT AS "low_stock_cnt!: i64",
            (SELECT COUNT(*) FROM prod_counts WHERE qty_m <= 0)::BIGINT AS "out_of_stock_cnt!: i64",
            (SELECT open_alerts FROM alert_cnts)::BIGINT AS "open_alerts_cnt!: i64",
            (SELECT cnt FROM dormant_cnt)::BIGINT AS "dormant_cnt!: i64",
            (SELECT reorder_alerts FROM alert_cnts)::BIGINT AS "reorder_alerts_cnt!: i64",
            (SELECT cnt FROM po_cnt)::BIGINT AS "pending_po_cnt!: i64"
        FROM stock_agg sa
        "#,
        filter_wh,
        wh_ids,
        as_of_dakar_date,
        dormant_cutoff_utc
    )
    .fetch_one(pool)
    .await
    .map_err(|e| db_err("fetch_summary_metrics(ops)", &e))?;

    base.sellable_stock_value_centimes = ops_row.sellable_val;
    base.expired_stock_value_centimes = ops_row.expired_val;
    base.total_physical_stock_value_centimes = ops_row.total_val;
    base.low_stock_products_count = ops_row.low_stock_cnt;
    base.out_of_stock_products_count = ops_row.out_of_stock_cnt;
    base.open_alerts_count = ops_row.open_alerts_cnt;
    base.dormant_products_count = ops_row.dormant_cnt;
    base.reorder_alerts_count = ops_row.reorder_alerts_cnt;
    base.pending_purchase_orders_count = ops_row.pending_po_cnt;
    Ok(())
}

// =============================================================================
// Implémentation du port hexagonal AnalyticsRepository
// =============================================================================

impl AnalyticsRepository for PgAnalyticsRepository {
    fn fetch_stock_value(
        &self,
        query: &StockValueQuery,
    ) -> BoxFuture<'_, Result<RawStockValueProjection, AppError>> {
        let query = query.clone();
        Box::pin(async move {
            let (filter_wh, wh_ids) = to_warehouse_filter(query.allowed_warehouses.as_ref());
            let by_warehouse = query_stock_value_by_warehouse(
                &self.pool,
                filter_wh,
                &wh_ids,
                query.as_of_dakar_date,
            )
            .await?;
            let by_category = query_stock_value_by_category(
                &self.pool,
                filter_wh,
                &wh_ids,
                query.as_of_dakar_date,
            )
            .await?;
            let (low_stock_products_count, out_of_stock_products_count) =
                query_stock_status_counts(&self.pool, filter_wh, &wh_ids).await?;

            Ok(RawStockValueProjection {
                by_warehouse,
                by_category,
                low_stock_products_count,
                out_of_stock_products_count,
            })
        })
    }

    fn fetch_top_products(
        &self,
        query: &TopProductsQuery,
    ) -> BoxFuture<'_, Result<Vec<RawTopProductRow>, AppError>> {
        let query = query.clone();
        Box::pin(async move {
            let prev_start_utc = query
                .previous_range
                .start_utc()
                .map_err(|e| AppError::Internal(e.to_string()))?;
            let curr_start_utc = query
                .range
                .start_utc()
                .map_err(|e| AppError::Internal(e.to_string()))?;
            let curr_end_utc = query
                .range
                .end_exclusive_utc()
                .map_err(|e| AppError::Internal(e.to_string()))?;
            let (filter_wh, wh_ids) = to_warehouse_filter(query.allowed_warehouses.as_ref());
            let limit_i64 = i64::try_from(query.limit).unwrap_or(10);

            query_top_products(
                &self.pool,
                prev_start_utc,
                curr_start_utc,
                curr_end_utc,
                filter_wh,
                &wh_ids,
                query.sort_by.as_str(),
                limit_i64,
            )
            .await
        })
    }

    fn fetch_sales_series(
        &self,
        query: &SalesSeriesQuery,
    ) -> BoxFuture<'_, Result<Vec<RawSalesBucketRow>, AppError>> {
        let query = query.clone();
        Box::pin(async move {
            let effective_from = query.range.from() - Duration::days(query.warmup_days);
            let start_utc = dakar_naive_date_start_utc(effective_from)
                .map_err(|e| AppError::Internal(e.to_string()))?;
            let end_utc = query
                .range
                .end_exclusive_utc()
                .map_err(|e| AppError::Internal(e.to_string()))?;
            let (filter_wh, wh_ids) = to_warehouse_filter(query.scope.allowed_warehouses.as_ref());
            let seller_id = query.scope.seller_id.map(UserId::as_uuid);

            query_sales_series(
                &self.pool,
                start_utc,
                end_utc,
                filter_wh,
                &wh_ids,
                query.granularity.as_str(),
                seller_id,
            )
            .await
        })
    }

    fn fetch_margin_analysis(
        &self,
        query: &MarginQuery,
    ) -> BoxFuture<'_, Result<RawMarginProjection, AppError>> {
        let query = query.clone();
        Box::pin(async move {
            let start_utc = query
                .range
                .start_utc()
                .map_err(|e| AppError::Internal(e.to_string()))?;
            let end_utc = query
                .range
                .end_exclusive_utc()
                .map_err(|e| AppError::Internal(e.to_string()))?;
            let (filter_wh, wh_ids) = to_warehouse_filter(query.allowed_warehouses.as_ref());

            let series = query_margin_series(
                &self.pool,
                start_utc,
                end_utc,
                filter_wh,
                &wh_ids,
                query.granularity.as_str(),
            )
            .await?;
            let by_category =
                query_margin_by_category(&self.pool, start_utc, end_utc, filter_wh, &wh_ids)
                    .await?;

            Ok(RawMarginProjection {
                series,
                by_category,
            })
        })
    }

    fn fetch_dormant_products(
        &self,
        query: &DormantProductsQuery,
    ) -> BoxFuture<'_, Result<Vec<RawDormantProductRow>, AppError>> {
        let query = query.clone();
        Box::pin(async move {
            let (filter_wh, wh_ids) = to_warehouse_filter(query.allowed_warehouses.as_ref());
            let cutoff_date = query.as_of_dakar_date - Duration::days(query.threshold_days - 1);
            let cutoff_utc = dakar_naive_date_start_utc(cutoff_date)
                .map_err(|e| AppError::Internal(e.to_string()))?;

            query_dormant_products(&self.pool, filter_wh, &wh_ids, cutoff_utc, query.as_of_utc)
                .await
        })
    }

    fn fetch_reorder_dataset(
        &self,
        query: &ReorderForecastQuery,
    ) -> BoxFuture<'_, Result<RawReorderDataset, AppError>> {
        let query = query.clone();
        Box::pin(async move {
            let start_utc = query
                .window_range
                .start_utc()
                .map_err(|e| AppError::Internal(e.to_string()))?;
            let end_utc = query
                .window_range
                .end_exclusive_utc()
                .map_err(|e| AppError::Internal(e.to_string()))?;
            let (filter_wh, wh_ids) = to_warehouse_filter(query.allowed_warehouses.as_ref());

            let candidates = query_reorder_candidates(&self.pool, filter_wh, &wh_ids).await?;
            let daily_movements =
                query_reorder_daily_movements(&self.pool, start_utc, end_utc, filter_wh, &wh_ids)
                    .await?;

            Ok(RawReorderDataset {
                candidates,
                daily_movements,
            })
        })
    }

    fn fetch_summary_metrics(
        &self,
        query: &SummaryMetricsQuery,
    ) -> BoxFuture<'_, Result<RawSummaryMetrics, AppError>> {
        let query = query.clone();
        Box::pin(async move {
            let today_start = query
                .today_range
                .start_utc()
                .map_err(|e| AppError::Internal(e.to_string()))?;
            let today_end = query
                .today_range
                .end_exclusive_utc()
                .map_err(|e| AppError::Internal(e.to_string()))?;
            let curr_start = query
                .range
                .start_utc()
                .map_err(|e| AppError::Internal(e.to_string()))?;
            let curr_end = query
                .range
                .end_exclusive_utc()
                .map_err(|e| AppError::Internal(e.to_string()))?;
            let prev_start = query
                .previous_range
                .start_utc()
                .map_err(|e| AppError::Internal(e.to_string()))?;
            let prev_end = query
                .previous_range
                .end_exclusive_utc()
                .map_err(|e| AppError::Internal(e.to_string()))?;
            let earliest = prev_start.min(curr_start).min(today_start);
            let latest = curr_end.max(today_end);
            let (filter_wh, wh_ids) = to_warehouse_filter(query.scope.allowed_warehouses.as_ref());
            let seller_id = query.scope.seller_id.map(UserId::as_uuid);

            let mut summary = query_summary_sales_part(
                &self.pool,
                earliest,
                latest,
                filter_wh,
                &wh_ids,
                seller_id,
                today_start,
                today_end,
                curr_start,
                curr_end,
                prev_start,
                prev_end,
            )
            .await?;

            if seller_id.is_none() {
                query_summary_ops_part(
                    &self.pool,
                    filter_wh,
                    &wh_ids,
                    query.as_of_dakar_date,
                    query.dormant_cutoff_utc,
                    &mut summary,
                )
                .await?;
            }

            Ok(summary)
        })
    }
}
