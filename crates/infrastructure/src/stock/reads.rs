//! Adaptateurs de lecture (`PgStockRepository`, `PgTransferRepository`, `PgInventoryRepository`)
//! et consommateur de test du Transactional Outbox (`PgOutboxConsumer`).

use chrono::{DateTime, NaiveDate, Utc};
use sqlx::{PgPool, Postgres, Transaction};
use std::collections::BTreeMap;
use sunustock_application::{
    AppError, DomainEventOutboxConsumer, InventoryRepository, OutboxEventRecord, StockLevelFilter,
    StockMovementCursor, StockMovementPage, StockMovementQuery, StockRepository,
    TransferListFilter, TransferRepository,
};
use sunustock_domain::{
    BoxFuture, CategoryId, InventorySessionId, ProductId, Quantity, StockStatus, TransferId,
    UserId, WarehouseId,
};
use sunustock_shared::{
    InventoryCountLineDto, InventorySessionDto, StockBatchLevelDto, StockLevelDto,
    StockMovementDto, TransferDto, TransferLineDto,
};
use uuid::Uuid;

/// Dépôt de lecture des niveaux de stock et du grand livre des mouvements.
#[derive(Clone)]
pub struct PgStockRepository {
    pool: PgPool,
}

impl PgStockRepository {
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

impl StockRepository for PgStockRepository {
    fn list_levels(
        &self,
        filter: StockLevelFilter,
    ) -> BoxFuture<'_, Result<Vec<StockLevelDto>, AppError>> {
        Box::pin(async move { execute_list_levels(&self.pool, filter).await })
    }

    fn list_movements(
        &self,
        query: StockMovementQuery,
    ) -> BoxFuture<'_, Result<StockMovementPage, AppError>> {
        Box::pin(async move { execute_list_movements(&self.pool, query).await })
    }
}

/// Dépôt de lecture des transferts inter-dépôts.
#[derive(Clone)]
pub struct PgTransferRepository {
    pool: PgPool,
}

impl PgTransferRepository {
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

impl TransferRepository for PgTransferRepository {
    fn list(
        &self,
        filter: TransferListFilter,
    ) -> BoxFuture<'_, Result<Vec<TransferDto>, AppError>> {
        Box::pin(async move { execute_list_transfers(&self.pool, filter).await })
    }

    fn find_by_id(&self, id: TransferId) -> BoxFuture<'_, Result<Option<TransferDto>, AppError>> {
        Box::pin(async move {
            let mut tx = self
                .pool
                .begin()
                .await
                .map_err(|err| AppError::Internal(err.to_string()))?;
            let res = load_transfer_detail_in_tx(&mut tx, id.as_uuid()).await?;
            tx.commit()
                .await
                .map_err(|err| AppError::Internal(err.to_string()))?;
            Ok(res)
        })
    }
}

/// Dépôt de lecture des sessions d'inventaire physique.
#[derive(Clone)]
pub struct PgInventoryRepository {
    pool: PgPool,
}

impl PgInventoryRepository {
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

impl InventoryRepository for PgInventoryRepository {
    fn find_by_id(
        &self,
        id: InventorySessionId,
    ) -> BoxFuture<'_, Result<Option<InventorySessionDto>, AppError>> {
        Box::pin(async move {
            let mut tx = self
                .pool
                .begin()
                .await
                .map_err(|err| AppError::Internal(err.to_string()))?;
            let res = load_inventory_detail_in_tx(&mut tx, id.as_uuid()).await?;
            tx.commit()
                .await
                .map_err(|err| AppError::Internal(err.to_string()))?;
            Ok(res)
        })
    }
}

/// Consommateur de test PostgreSQL du Transactional Outbox (`SELECT ... FOR UPDATE SKIP LOCKED`).
///
/// Préfigure le consommateur asynchrone `sunustock-worker` du P10.
#[derive(Clone)]
pub struct PgOutboxConsumer {
    pool: PgPool,
}

impl PgOutboxConsumer {
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

impl DomainEventOutboxConsumer for PgOutboxConsumer {
    fn claim_and_mark_published(
        &self,
        batch_size: i64,
    ) -> BoxFuture<'_, Result<Vec<OutboxEventRecord>, AppError>> {
        Box::pin(async move {
            let limit = batch_size.clamp(1, 500);
            let rows = sqlx::query!(
                r#"
                WITH claimed AS (
                    SELECT id
                    FROM domain_events_outbox
                    WHERE published_at IS NULL
                    ORDER BY created_at ASC, id ASC
                    LIMIT $1
                    FOR UPDATE SKIP LOCKED
                )
                UPDATE domain_events_outbox o
                SET published_at = now(),
                    attempts = o.attempts + 1
                FROM claimed
                WHERE o.id = claimed.id
                RETURNING
                    o.id,
                    o.aggregate_type,
                    o.aggregate_id,
                    o.event_type,
                    o.payload,
                    o.occurred_at,
                    o.published_at,
                    o.attempts
                "#,
                limit
            )
            .fetch_all(&self.pool)
            .await
            .map_err(|err| AppError::Internal(format!("consommation outbox: {err}")))?;

            Ok(rows
                .into_iter()
                .map(|r| OutboxEventRecord {
                    id: r.id,
                    aggregate_type: r.aggregate_type,
                    aggregate_id: r.aggregate_id,
                    event_type: r.event_type,
                    payload: r.payload,
                    occurred_at: r.occurred_at,
                    published_at: r.published_at,
                    attempts: r.attempts,
                })
                .collect())
        })
    }

    fn count_pending(&self) -> BoxFuture<'_, Result<i64, AppError>> {
        Box::pin(async move {
            sqlx::query_scalar!(
                r#"SELECT COUNT(*) AS "cnt!" FROM domain_events_outbox WHERE published_at IS NULL"#
            )
            .fetch_one(&self.pool)
            .await
            .map_err(|err| AppError::Internal(format!("comptage outbox: {err}")))
        })
    }
}

// =============================================================================
// Implémentation `GET /api/v1/stock/levels`
// =============================================================================

#[allow(clippy::too_many_lines)]
async fn execute_list_levels(
    pool: &PgPool,
    filter: StockLevelFilter,
) -> Result<Vec<StockLevelDto>, AppError> {
    let wh_ids_opt: Option<Vec<Uuid>> = filter
        .warehouse_ids
        .as_ref()
        .map(|list| list.iter().map(|w| w.as_uuid()).collect());
    if let Some(ref whs) = wh_ids_opt
        && whs.is_empty()
    {
        return Ok(Vec::new());
    }

    let prod_id = filter.product_id.map(ProductId::as_uuid);
    let cat_id = filter.category_id.map(CategoryId::as_uuid);

    let rows = sqlx::query!(
        r#"
        SELECT
            p.id AS product_id,
            p.sku AS product_sku,
            p.name AS product_name,
            p.category_id,
            p.unit::TEXT AS "unit!",
            p.is_perishable,
            p.sale_price_centimes,
            p.avg_purchase_price_centimes,
            (p.min_stock_threshold * 1000)::BIGINT AS "min_stock_threshold_millis!",
            w.id AS warehouse_id,
            w.code AS warehouse_code,
            w.name AS warehouse_name,
            sl.batch_id AS "batch_id?",
            pb.batch_number AS "batch_number?",
            pb.expiry_date AS "expiry_date?",
            COALESCE((sl.quantity * 1000)::BIGINT, 0) AS "quantity_millis!"
        FROM products p
        CROSS JOIN warehouses w
        LEFT JOIN stock_levels sl
            ON sl.product_id = p.id AND sl.warehouse_id = w.id
        LEFT JOIN product_batches pb
            ON pb.id = sl.batch_id
        WHERE p.is_archived = FALSE
          AND w.is_active = TRUE
          AND w.deleted_at IS NULL
          AND ($1::UUID IS NULL OR p.id = $1)
          AND ($2::UUID[] IS NULL OR w.id = ANY($2))
          AND (
              $3::UUID IS NULL
              OR p.category_id IN (
                  SELECT c.id FROM categories c WHERE c.id = $3 OR c.parent_id = $3
              )
          )
        ORDER BY p.name ASC, w.code ASC, pb.expiry_date ASC NULLS LAST, sl.batch_id ASC NULLS FIRST
        "#,
        prod_id,
        wh_ids_opt.as_deref(),
        cat_id
    )
    .fetch_all(pool)
    .await
    .map_err(|err| AppError::Internal(format!("lecture niveaux de stock: {err}")))?;

    let mut grouped: BTreeMap<(String, String, Uuid, Uuid), StockLevelDto> = BTreeMap::new();
    for row in rows {
        let key = (
            row.product_name.clone(),
            row.warehouse_code.clone(),
            row.product_id,
            row.warehouse_id,
        );
        let entry = grouped.entry(key).or_insert_with(|| StockLevelDto {
            product_id: row.product_id,
            product_sku: row.product_sku.clone(),
            product_name: row.product_name.clone(),
            category_id: row.category_id,
            unit: row.unit.clone(),
            is_perishable: row.is_perishable,
            warehouse_id: row.warehouse_id,
            warehouse_code: row.warehouse_code.clone(),
            warehouse_name: row.warehouse_name.clone(),
            total_quantity_millis: 0,
            available_valid_quantity_millis: 0,
            expired_quantity_millis: 0,
            min_stock_threshold_millis: row.min_stock_threshold_millis,
            stock_status: StockStatus::OutOfStock.as_str().to_owned(),
            sale_price_centimes: row.sale_price_centimes,
            avg_purchase_price_centimes: filter
                .include_cost
                .then_some(row.avg_purchase_price_centimes),
            stock_value_centimes: None,
            batches: Vec::new(),
        });

        if row.quantity_millis > 0 || row.batch_id.is_some() {
            let is_expired = row.expiry_date.is_some_and(|exp| exp < filter.today);
            entry.total_quantity_millis += row.quantity_millis;
            if is_expired {
                entry.expired_quantity_millis += row.quantity_millis;
            } else {
                entry.available_valid_quantity_millis += row.quantity_millis;
            }
            if let Some(bid) = row.batch_id
                && row.quantity_millis > 0
            {
                entry.batches.push(StockBatchLevelDto {
                    batch_id: bid,
                    batch_number: row.batch_number.unwrap_or_default(),
                    expiry_date: row.expiry_date,
                    is_expired,
                    quantity_millis: row.quantity_millis,
                });
            }
        }
    }

    let mut result = Vec::with_capacity(grouped.len());
    for mut item in grouped.into_values() {
        let valid_qty =
            Quantity::from_millis(item.available_valid_quantity_millis).unwrap_or(Quantity::ZERO);
        let threshold_qty =
            Quantity::from_millis(item.min_stock_threshold_millis).unwrap_or(Quantity::ZERO);
        let computed_status = StockStatus::evaluate(valid_qty, threshold_qty);
        computed_status.as_str().clone_into(&mut item.stock_status);

        if filter.include_cost
            && let Some(cump) = item.avg_purchase_price_centimes
        {
            let val = (i128::from(item.total_quantity_millis) * i128::from(cump) + 500) / 1_000;
            item.stock_value_centimes = i64::try_from(val).ok();
        }

        if let Some(expected_status) = filter.stock_status
            && computed_status != expected_status
        {
            continue;
        }
        result.push(item);
    }

    Ok(result)
}

// =============================================================================
// Implémentation `GET /api/v1/stock/movements` (keyset index-friendly < 150 ms)
// =============================================================================

struct MovementRow {
    id: Uuid,
    movement_type: String,
    signed_quantity_millis: i64,
    balance_after_millis: i64,
    unit_cost_centimes: i64,
    unit_price_centimes: Option<i64>,
    product_id: Uuid,
    product_sku: String,
    product_name: String,
    warehouse_id: Uuid,
    warehouse_code: String,
    batch_id: Option<Uuid>,
    batch_number: Option<String>,
    expiry_date: Option<NaiveDate>,
    reason: Option<String>,
    reference_type: Option<String>,
    reference_id: Option<Uuid>,
    user_id: Uuid,
    occurred_at: DateTime<Utc>,
}

#[allow(clippy::too_many_lines)]
async fn execute_list_movements(
    pool: &PgPool,
    query: StockMovementQuery,
) -> Result<StockMovementPage, AppError> {
    let fetch_limit = i64::from(query.limit) + 1;
    let mvt_type_str = query.movement_type.map(|m| m.as_str().to_owned());
    let prod_id = query.product_id.map(ProductId::as_uuid);
    let wh_id = query.warehouse_id.map(WarehouseId::as_uuid);
    let uid = query.user_id.map(UserId::as_uuid);
    let cursor_ts = query.cursor.as_ref().map(|c| c.occurred_at);
    let cursor_id = query.cursor.as_ref().map(|c| c.id);

    // Sélectionne la requête statique compilée la plus adaptée aux index B-Tree keyset
    // (`idx_stock_movements_*_occurred_id`) afin d'éviter un Seq Scan même avec filtres optionnels.
    let rows: Vec<MovementRow> = if mvt_type_str.is_none()
        && prod_id.is_none()
        && wh_id.is_none()
        && uid.is_none()
        && query.from.is_none()
        && query.to.is_none()
        && cursor_ts.is_none()
    {
        sqlx::query_as!(
            MovementRow,
            r#"
            SELECT
                sm.id,
                sm.movement_type::TEXT AS "movement_type!",
                (sm.quantity * 1000)::BIGINT AS "signed_quantity_millis!",
                (sm.balance_after * 1000)::BIGINT AS "balance_after_millis!",
                sm.unit_cost_centimes,
                sm.unit_price_centimes,
                sm.product_id,
                p.sku AS product_sku,
                p.name AS product_name,
                sm.warehouse_id,
                w.code AS warehouse_code,
                sm.batch_id,
                pb.batch_number AS "batch_number?",
                pb.expiry_date AS "expiry_date?",
                sm.reason,
                sm.reference_type,
                sm.reference_id,
                sm.user_id,
                sm.occurred_at
            FROM stock_movements sm
            JOIN products p ON p.id = sm.product_id
            JOIN warehouses w ON w.id = sm.warehouse_id
            LEFT JOIN product_batches pb ON pb.id = sm.batch_id
            ORDER BY sm.occurred_at DESC, sm.id DESC
            LIMIT $1
            "#,
            fetch_limit
        )
        .fetch_all(pool)
        .await
        .map_err(|err| AppError::Internal(format!("lecture mouvements globaux: {err}")))?
    } else if let (Some(ts), Some(cid)) = (cursor_ts, cursor_id) {
        sqlx::query_as!(
            MovementRow,
            r#"
            SELECT
                sm.id,
                sm.movement_type::TEXT AS "movement_type!",
                (sm.quantity * 1000)::BIGINT AS "signed_quantity_millis!",
                (sm.balance_after * 1000)::BIGINT AS "balance_after_millis!",
                sm.unit_cost_centimes,
                sm.unit_price_centimes,
                sm.product_id,
                p.sku AS product_sku,
                p.name AS product_name,
                sm.warehouse_id,
                w.code AS warehouse_code,
                sm.batch_id,
                pb.batch_number AS "batch_number?",
                pb.expiry_date AS "expiry_date?",
                sm.reason,
                sm.reference_type,
                sm.reference_id,
                sm.user_id,
                sm.occurred_at
            FROM stock_movements sm
            JOIN products p ON p.id = sm.product_id
            JOIN warehouses w ON w.id = sm.warehouse_id
            LEFT JOIN product_batches pb ON pb.id = sm.batch_id
            WHERE (sm.occurred_at, sm.id) < ($1, $2)
              AND ($3::TEXT IS NULL OR sm.movement_type = $3::TEXT::movement_type)
              AND ($4::UUID IS NULL OR sm.product_id = $4)
              AND ($5::UUID IS NULL OR sm.warehouse_id = $5)
              AND ($6::UUID IS NULL OR sm.user_id = $6)
              AND ($7::TIMESTAMPTZ IS NULL OR sm.occurred_at >= $7)
              AND ($8::TIMESTAMPTZ IS NULL OR sm.occurred_at <= $8)
            ORDER BY sm.occurred_at DESC, sm.id DESC
            LIMIT $9
            "#,
            ts,
            cid,
            mvt_type_str,
            prod_id,
            wh_id,
            uid,
            query.from,
            query.to,
            fetch_limit
        )
        .fetch_all(pool)
        .await
        .map_err(|err| AppError::Internal(format!("lecture mouvements paginés: {err}")))?
    } else {
        sqlx::query_as!(
            MovementRow,
            r#"
            SELECT
                sm.id,
                sm.movement_type::TEXT AS "movement_type!",
                (sm.quantity * 1000)::BIGINT AS "signed_quantity_millis!",
                (sm.balance_after * 1000)::BIGINT AS "balance_after_millis!",
                sm.unit_cost_centimes,
                sm.unit_price_centimes,
                sm.product_id,
                p.sku AS product_sku,
                p.name AS product_name,
                sm.warehouse_id,
                w.code AS warehouse_code,
                sm.batch_id,
                pb.batch_number AS "batch_number?",
                pb.expiry_date AS "expiry_date?",
                sm.reason,
                sm.reference_type,
                sm.reference_id,
                sm.user_id,
                sm.occurred_at
            FROM stock_movements sm
            JOIN products p ON p.id = sm.product_id
            JOIN warehouses w ON w.id = sm.warehouse_id
            LEFT JOIN product_batches pb ON pb.id = sm.batch_id
            WHERE ($1::TEXT IS NULL OR sm.movement_type = $1::TEXT::movement_type)
              AND ($2::UUID IS NULL OR sm.product_id = $2)
              AND ($3::UUID IS NULL OR sm.warehouse_id = $3)
              AND ($4::UUID IS NULL OR sm.user_id = $4)
              AND ($5::TIMESTAMPTZ IS NULL OR sm.occurred_at >= $5)
              AND ($6::TIMESTAMPTZ IS NULL OR sm.occurred_at <= $6)
            ORDER BY sm.occurred_at DESC, sm.id DESC
            LIMIT $7
            "#,
            mvt_type_str,
            prod_id,
            wh_id,
            uid,
            query.from,
            query.to,
            fetch_limit
        )
        .fetch_all(pool)
        .await
        .map_err(|err| AppError::Internal(format!("lecture mouvements filtrés: {err}")))?
    };

    let limit_usize = usize::try_from(query.limit).unwrap_or(25);
    let has_more = rows.len() > limit_usize;
    let items: Vec<StockMovementDto> = rows
        .into_iter()
        .take(limit_usize)
        .map(|r| StockMovementDto {
            id: r.id,
            movement_type: r.movement_type,
            signed_quantity_millis: r.signed_quantity_millis,
            balance_after_millis: r.balance_after_millis,
            unit_cost_centimes: Some(r.unit_cost_centimes),
            unit_price_centimes: r.unit_price_centimes,
            product_id: r.product_id,
            product_sku: r.product_sku,
            product_name: r.product_name,
            warehouse_id: r.warehouse_id,
            warehouse_code: r.warehouse_code,
            batch_id: r.batch_id,
            batch_number: r.batch_number,
            expiry_date: r.expiry_date,
            reason: r.reason,
            reference_type: r.reference_type,
            reference_id: r.reference_id,
            user_id: r.user_id,
            occurred_at: r.occurred_at,
        })
        .collect();

    let next_cursor = if has_more {
        items
            .last()
            .map(|last| StockMovementCursor::from_dto(last).encode())
            .transpose()?
    } else {
        None
    };

    Ok(StockMovementPage {
        items,
        next_cursor,
        has_more,
    })
}

// =============================================================================
// Lecture des transferts et des sessions d'inventaire (aussi réutilisée en tx)
// =============================================================================

async fn execute_list_transfers(
    pool: &PgPool,
    filter: TransferListFilter,
) -> Result<Vec<TransferDto>, AppError> {
    let status_str = filter.status.map(|s| s.as_str().to_owned());
    let wh_id = filter.warehouse_id.map(WarehouseId::as_uuid);

    let ids: Vec<Uuid> = sqlx::query_scalar!(
        r#"
        SELECT id
        FROM transfers
        WHERE ($1::TEXT IS NULL OR status = $1::TEXT::transfer_status)
          AND ($2::UUID IS NULL OR source_warehouse_id = $2 OR destination_warehouse_id = $2)
        ORDER BY created_at DESC, id DESC
        LIMIT 100
        "#,
        status_str,
        wh_id
    )
    .fetch_all(pool)
    .await
    .map_err(|err| AppError::Internal(format!("liste transferts: {err}")))?;

    let mut tx = pool
        .begin()
        .await
        .map_err(|err| AppError::Internal(err.to_string()))?;
    let mut items = Vec::with_capacity(ids.len());
    for id in ids {
        if let Some(dto) = load_transfer_detail_in_tx(&mut tx, id).await? {
            items.push(dto);
        }
    }
    tx.commit()
        .await
        .map_err(|err| AppError::Internal(err.to_string()))?;
    Ok(items)
}

pub(super) async fn load_transfer_detail_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    transfer_id: Uuid,
) -> Result<Option<TransferDto>, AppError> {
    let header = sqlx::query!(
        r#"
        SELECT
            t.id,
            t.reference,
            t.source_warehouse_id,
            ws.code AS source_warehouse_code,
            t.destination_warehouse_id,
            wd.code AS destination_warehouse_code,
            t.status::TEXT AS "status!",
            t.version,
            t.requested_by,
            t.received_by,
            t.cancelled_by,
            t.notes,
            t.cancellation_reason,
            t.shipped_at,
            t.received_at,
            t.cancelled_at
        FROM transfers t
        JOIN warehouses ws ON ws.id = t.source_warehouse_id
        JOIN warehouses wd ON wd.id = t.destination_warehouse_id
        WHERE t.id = $1
        "#,
        transfer_id
    )
    .fetch_optional(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(format!("lecture en-tête transfert: {err}")))?;

    let Some(h) = header else {
        return Ok(None);
    };

    let lines = sqlx::query!(
        r#"
        SELECT
            tl.id,
            tl.product_id,
            p.sku AS product_sku,
            p.name AS product_name,
            tl.batch_id,
            pb.batch_number AS "batch_number?",
            pb.expiry_date AS "expiry_date?",
            (tl.quantity * 1000)::BIGINT AS "quantity_millis!"
        FROM transfer_lines tl
        JOIN products p ON p.id = tl.product_id
        LEFT JOIN product_batches pb ON pb.id = tl.batch_id
        WHERE tl.transfer_id = $1
        ORDER BY tl.product_id ASC, pb.expiry_date ASC NULLS LAST, tl.batch_id ASC NULLS FIRST
        "#,
        transfer_id
    )
    .fetch_all(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(format!("lecture lignes transfert: {err}")))?;

    Ok(Some(TransferDto {
        id: h.id,
        reference: h.reference,
        source_warehouse_id: h.source_warehouse_id,
        source_warehouse_code: h.source_warehouse_code,
        destination_warehouse_id: h.destination_warehouse_id,
        destination_warehouse_code: h.destination_warehouse_code,
        status: h.status,
        version: h.version,
        requested_by: h.requested_by,
        received_by: h.received_by,
        cancelled_by: h.cancelled_by,
        notes: h.notes,
        cancellation_reason: h.cancellation_reason,
        shipped_at: h.shipped_at,
        received_at: h.received_at,
        cancelled_at: h.cancelled_at,
        lines: lines
            .into_iter()
            .map(|l| TransferLineDto {
                id: l.id,
                product_id: l.product_id,
                product_sku: l.product_sku,
                product_name: l.product_name,
                batch_id: l.batch_id,
                batch_number: l.batch_number,
                expiry_date: l.expiry_date,
                quantity_millis: l.quantity_millis,
            })
            .collect(),
    }))
}

#[allow(clippy::too_many_lines)]
pub(super) async fn load_inventory_detail_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    session_id: Uuid,
) -> Result<Option<InventorySessionDto>, AppError> {
    let header = sqlx::query!(
        r#"
        SELECT
            s.id,
            s.reference,
            s.warehouse_id,
            w.code AS warehouse_code,
            w.name AS warehouse_name,
            s.status::TEXT AS "status!",
            s.version,
            s.notes,
            s.opened_by,
            s.validated_by,
            s.cancelled_by,
            s.cancellation_reason,
            s.opened_at,
            s.validated_at,
            s.cancelled_at
        FROM inventory_sessions s
        JOIN warehouses w ON w.id = s.warehouse_id
        WHERE s.id = $1
        "#,
        session_id
    )
    .fetch_optional(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(format!("lecture session inventaire: {err}")))?;

    let Some(h) = header else {
        return Ok(None);
    };

    let rows = sqlx::query!(
        r#"
        SELECT
            l.id,
            l.product_id,
            p.sku AS product_sku,
            p.name AS product_name,
            l.batch_id,
            pb.batch_number AS "batch_number?",
            pb.expiry_date AS "expiry_date?",
            (l.theoretical_quantity * 1000)::BIGINT AS "theoretical_millis!",
            (l.counted_quantity * 1000)::BIGINT AS "counted_millis!",
            (l.variance_quantity * 1000)::BIGINT AS "variance_millis!",
            l.unit_cost_centimes,
            l.variance_value_centimes,
            l.reason,
            l.counted_by,
            l.counted_at
        FROM inventory_count_lines l
        JOIN products p ON p.id = l.product_id
        LEFT JOIN product_batches pb ON pb.id = l.batch_id
        WHERE l.session_id = $1
        ORDER BY p.name ASC, pb.expiry_date ASC NULLS LAST, l.batch_id ASC NULLS FIRST
        "#,
        session_id
    )
    .fetch_all(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(format!("lecture lignes inventaire: {err}")))?;

    let mut total_variance_value_centimes: i64 = 0;
    let mut lines = Vec::with_capacity(rows.len());
    for r in rows {
        total_variance_value_centimes =
            total_variance_value_centimes.saturating_add(r.variance_value_centimes);
        lines.push(InventoryCountLineDto {
            id: r.id,
            product_id: r.product_id,
            product_sku: r.product_sku,
            product_name: r.product_name,
            batch_id: r.batch_id,
            batch_number: r.batch_number,
            expiry_date: r.expiry_date,
            theoretical_quantity_millis: r.theoretical_millis,
            counted_quantity_millis: r.counted_millis,
            variance_quantity_millis: r.variance_millis,
            unit_cost_centimes: r.unit_cost_centimes,
            variance_value_centimes: r.variance_value_centimes,
            reason: r.reason,
            counted_by: r.counted_by,
            counted_at: r.counted_at,
        });
    }

    Ok(Some(InventorySessionDto {
        id: h.id,
        reference: h.reference,
        warehouse_id: h.warehouse_id,
        warehouse_code: h.warehouse_code,
        warehouse_name: h.warehouse_name,
        status: h.status,
        version: h.version,
        notes: h.notes,
        opened_by: h.opened_by,
        validated_by: h.validated_by,
        cancelled_by: h.cancelled_by,
        cancellation_reason: h.cancellation_reason,
        opened_at: h.opened_at,
        validated_at: h.validated_at,
        cancelled_at: h.cancelled_at,
        total_variance_value_centimes,
        lines,
    }))
}
