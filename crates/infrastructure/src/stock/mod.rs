//! Adaptateurs PostgreSQL (`SQLx`) du sous-domaine **Stock, Multi-dépôts, Ventes comptoir,
//! Transferts & Inventaires** (`ADR-0004` : verrouillage pessimiste ordonné, Transactional Outbox,
//! idempotence et pagination keyset).

mod mutations;
mod reads;
mod transfers_inventories;

pub use reads::{PgInventoryRepository, PgOutboxConsumer, PgStockRepository, PgTransferRepository};

use crate::audit_repos::{AuditWriteFaultHook, insert_audit_event_in_tx};
use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Postgres, Transaction};
use std::collections::HashMap;
use std::sync::Arc;
use sunustock_application::{
    AppError, CancelInventoryCommand, CancelTransferCommand, CreateSaleCommand,
    CreateTransferCommand, IDEMPOTENCY_TTL_HOURS, OpenInventoryCommand, ReceiveTransferCommand,
    RecordAdjustmentCommand, RecordInventoryCountsCommand, RecordOutputCommand, StockUnitOfWork,
    ValidateInventoryCommand,
};
use sunustock_domain::{
    AuditEvent, BatchId, BatchNumber, BoxFuture, DomainError, DomainEvent, Lot, Money,
    MovementType, ProductId, Quantity, SignedQuantity, StockMovementId, StockStatus, UserId,
    WarehouseId, evaluate_lot_near_expiry,
};
use sunustock_shared::{
    InventorySessionDto, SaleDto, StockMovementDto, StockMutationResponse, TransferDto,
};
use uuid::Uuid;

/// Hook de test permettant d'injecter une panne en milieu de transaction
/// pour prouver le rollback atomique complet (transfert, validation d'inventaire, outbox).
pub type StockMidTxHook = Arc<dyn Fn() -> Result<(), AppError> + Send + Sync>;

/// Unité de travail ACID PostgreSQL pour toutes les mutations de stock (`ADR-0004`).
#[derive(Clone)]
pub struct PgStockUnitOfWork {
    pool: PgPool,
    transfer_mid_tx_hook: Option<StockMidTxHook>,
    inventory_validate_mid_tx_hook: Option<StockMidTxHook>,
    audit_fault_hook: Option<AuditWriteFaultHook>,
}

impl PgStockUnitOfWork {
    /// Instancie l'unité de travail sur un pool PostgreSQL.
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            transfer_mid_tx_hook: None,
            inventory_validate_mid_tx_hook: None,
            audit_fault_hook: None,
        }
    }

    /// Attache un hook d'injection de panne à mi-transaction lors d'un transfert (tests d'atomicité).
    #[must_use]
    pub fn with_transfer_mid_tx_hook(mut self, hook: StockMidTxHook) -> Self {
        self.transfer_mid_tx_hook = Some(hook);
        self
    }

    /// Attache un hook d'injection de panne à mi-transaction lors d'une validation d'inventaire.
    #[must_use]
    pub fn with_inventory_validate_mid_tx_hook(mut self, hook: StockMidTxHook) -> Self {
        self.inventory_validate_mid_tx_hook = Some(hook);
        self
    }

    /// Attache un hook d'injection d'erreur d'audit (tests d'atomicité métier + audit).
    #[must_use]
    pub fn with_audit_fault_hook(mut self, hook: AuditWriteFaultHook) -> Self {
        self.audit_fault_hook = Some(hook);
        self
    }
}

impl StockUnitOfWork for PgStockUnitOfWork {
    fn create_sale(&self, cmd: CreateSaleCommand) -> BoxFuture<'_, Result<SaleDto, AppError>> {
        let pool = self.pool.clone();
        let audit_hook = self.audit_fault_hook.clone();
        Box::pin(
            async move { mutations::execute_create_sale(&pool, cmd, audit_hook.as_ref()).await },
        )
    }

    fn record_output(
        &self,
        cmd: RecordOutputCommand,
    ) -> BoxFuture<'_, Result<StockMutationResponse, AppError>> {
        let pool = self.pool.clone();
        let audit_hook = self.audit_fault_hook.clone();
        Box::pin(
            async move { mutations::execute_record_output(&pool, cmd, audit_hook.as_ref()).await },
        )
    }

    fn record_adjustment(
        &self,
        cmd: RecordAdjustmentCommand,
    ) -> BoxFuture<'_, Result<StockMutationResponse, AppError>> {
        let pool = self.pool.clone();
        let audit_hook = self.audit_fault_hook.clone();
        Box::pin(async move {
            mutations::execute_record_adjustment(&pool, cmd, audit_hook.as_ref()).await
        })
    }

    fn create_transfer(
        &self,
        cmd: CreateTransferCommand,
    ) -> BoxFuture<'_, Result<TransferDto, AppError>> {
        let pool = self.pool.clone();
        let hook = self.transfer_mid_tx_hook.clone();
        let audit_hook = self.audit_fault_hook.clone();
        Box::pin(async move {
            transfers_inventories::execute_create_transfer(
                &pool,
                cmd,
                hook.as_ref(),
                audit_hook.as_ref(),
            )
            .await
        })
    }

    fn receive_transfer(
        &self,
        cmd: ReceiveTransferCommand,
    ) -> BoxFuture<'_, Result<TransferDto, AppError>> {
        let pool = self.pool.clone();
        let hook = self.transfer_mid_tx_hook.clone();
        let audit_hook = self.audit_fault_hook.clone();
        Box::pin(async move {
            transfers_inventories::execute_receive_transfer(
                &pool,
                cmd,
                hook.as_ref(),
                audit_hook.as_ref(),
            )
            .await
        })
    }

    fn cancel_transfer(
        &self,
        cmd: CancelTransferCommand,
    ) -> BoxFuture<'_, Result<TransferDto, AppError>> {
        let pool = self.pool.clone();
        let audit_hook = self.audit_fault_hook.clone();
        Box::pin(async move {
            transfers_inventories::execute_cancel_transfer(&pool, cmd, audit_hook.as_ref()).await
        })
    }

    fn open_inventory(
        &self,
        cmd: OpenInventoryCommand,
    ) -> BoxFuture<'_, Result<InventorySessionDto, AppError>> {
        let pool = self.pool.clone();
        let audit_hook = self.audit_fault_hook.clone();
        Box::pin(async move {
            transfers_inventories::execute_open_inventory(&pool, cmd, audit_hook.as_ref()).await
        })
    }

    fn record_inventory_counts(
        &self,
        cmd: RecordInventoryCountsCommand,
    ) -> BoxFuture<'_, Result<InventorySessionDto, AppError>> {
        let pool = self.pool.clone();
        let audit_hook = self.audit_fault_hook.clone();
        Box::pin(async move {
            transfers_inventories::execute_record_inventory_counts(&pool, cmd, audit_hook.as_ref())
                .await
        })
    }

    fn validate_inventory(
        &self,
        cmd: ValidateInventoryCommand,
    ) -> BoxFuture<'_, Result<InventorySessionDto, AppError>> {
        let pool = self.pool.clone();
        let hook = self.inventory_validate_mid_tx_hook.clone();
        let audit_hook = self.audit_fault_hook.clone();
        Box::pin(async move {
            transfers_inventories::execute_validate_inventory(
                &pool,
                cmd,
                hook.as_ref(),
                audit_hook.as_ref(),
            )
            .await
        })
    }

    fn cancel_inventory(
        &self,
        cmd: CancelInventoryCommand,
    ) -> BoxFuture<'_, Result<InventorySessionDto, AppError>> {
        let pool = self.pool.clone();
        let audit_hook = self.audit_fault_hook.clone();
        Box::pin(async move {
            transfers_inventories::execute_cancel_inventory(&pool, cmd, audit_hook.as_ref()).await
        })
    }
}

// =============================================================================
// Helpers partagés transactionnels (verrous ADR-0004, idempotence, mouvements, outbox, audit)
// =============================================================================

#[derive(Debug, Clone)]
pub(super) struct LockedProduct {
    pub id: Uuid,
    pub sku: String,
    pub name: String,
    pub allow_fractional: bool,
    pub is_perishable: bool,
    pub is_archived: bool,
    pub avg_purchase_price_centimes: i64,
    pub sale_price_centimes: i64,
    pub vat_rate_bps: i16,
    pub min_stock_threshold_millis: i64,
}

#[derive(Debug, Clone)]
pub(super) struct LockedStockRow {
    pub id: Uuid,
    pub product_id: Uuid,
    pub warehouse_id: Uuid,
    pub batch_id: Option<Uuid>,
    pub batch_number: Option<String>,
    pub expiry_date: Option<NaiveDate>,
    pub batch_unit_cost_centimes: Option<i64>,
    pub quantity_millis: i64,
}

#[derive(Debug, Clone)]
pub(super) struct ActiveWarehouse {
    pub id: Uuid,
    pub code: String,
}

pub(super) async fn begin_stock_tx(
    pool: &PgPool,
) -> Result<Transaction<'static, Postgres>, AppError> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|err| AppError::Internal(format!("ouverture transaction stock: {err}")))?;
    sqlx::query("SET LOCAL lock_timeout = '5s'")
        .execute(&mut *tx)
        .await
        .map_err(|err| AppError::Internal(format!("configuration lock_timeout: {err}")))?;
    Ok(tx)
}

pub(super) fn sha256_hex(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    hex::encode(hasher.finalize())
}

pub(super) fn deterministic_sale_idempotency_uuid(raw_key: Option<&str>) -> Uuid {
    match raw_key {
        Some(key) => {
            if let Ok(parsed) = Uuid::parse_str(key) {
                return parsed;
            }
            let mut hasher = Sha256::new();
            hasher.update(b"sunustock:sale-idempotency:");
            hasher.update(key.as_bytes());
            let digest = hasher.finalize();
            let mut bytes = [0u8; 16];
            bytes.copy_from_slice(&digest[..16]);
            // Marque version 5 / variant RFC 4122 pour produire un UUID déterministe valide
            bytes[6] = (bytes[6] & 0x0f) | 0x50;
            bytes[8] = (bytes[8] & 0x3f) | 0x80;
            Uuid::from_bytes(bytes)
        }
        None => Uuid::now_v7(),
    }
}

/// Vérifie et sérialise une clé d'idempotence dans la transaction courante (`ADR-0004` étape 1).
pub(super) async fn check_idempotency_in_tx<T: DeserializeOwned>(
    tx: &mut Transaction<'_, Postgres>,
    scope: &str,
    key: &str,
    request_hash: &str,
    now: DateTime<Utc>,
) -> Result<Option<T>, AppError> {
    let lock_name = format!("idem:{scope}:{key}");
    sqlx::query!("SELECT pg_advisory_xact_lock(hashtext($1))", lock_name)
        .execute(&mut **tx)
        .await
        .map_err(|err| AppError::Internal(format!("verrou idempotence: {err}")))?;

    let existing = sqlx::query!(
        r#"
        SELECT request_hash, response_body, expires_at
        FROM idempotency_keys
        WHERE scope = $1 AND idempotency_key = $2
        "#,
        scope,
        key
    )
    .fetch_optional(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(format!("lecture idempotency_keys: {err}")))?;

    let Some(row) = existing else {
        return Ok(None);
    };

    if row.expires_at <= now {
        sqlx::query!(
            "DELETE FROM idempotency_keys WHERE scope = $1 AND idempotency_key = $2",
            scope,
            key
        )
        .execute(&mut **tx)
        .await
        .map_err(|err| AppError::Internal(format!("purge clé idempotence expirée: {err}")))?;
        return Ok(None);
    }

    if row.request_hash != request_hash {
        return Err(AppError::Conflict(
            "cette clé Idempotency-Key a déjà été utilisée avec un contenu de requête différent"
                .to_owned(),
        ));
    }

    let cached: T = serde_json::from_value(row.response_body)
        .map_err(|err| AppError::Internal(format!("désérialisation réponse idempotente: {err}")))?;
    Ok(Some(cached))
}

/// Persiste la réponse idempotente dans la même transaction que la mutation.
#[allow(clippy::too_many_arguments)]
pub(super) async fn save_idempotency_in_tx<T: Serialize>(
    tx: &mut Transaction<'_, Postgres>,
    scope: &str,
    key: &str,
    actor_id: UserId,
    request_hash: &str,
    status_code: i16,
    response: &T,
    now: DateTime<Utc>,
) -> Result<(), AppError> {
    let body = serde_json::to_value(response)
        .map_err(|err| AppError::Internal(format!("sérialisation réponse idempotente: {err}")))?;
    let expires_at = now + Duration::hours(IDEMPOTENCY_TTL_HOURS);
    sqlx::query!(
        r#"
        INSERT INTO idempotency_keys (
            scope, idempotency_key, actor_id, request_hash, status_code, response_body, created_at, expires_at
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
        "#,
        scope,
        key,
        actor_id.as_uuid(),
        request_hash,
        status_code,
        body,
        now,
        expires_at
    )
    .execute(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(format!("écriture idempotency_keys: {err}")))?;
    Ok(())
}

pub(super) async fn verify_active_warehouse_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    warehouse_id: WarehouseId,
) -> Result<ActiveWarehouse, AppError> {
    sqlx::query_as!(
        ActiveWarehouse,
        r#"
        SELECT id, code
        FROM warehouses
        WHERE id = $1 AND is_active = TRUE AND deleted_at IS NULL
        "#,
        warehouse_id.as_uuid()
    )
    .fetch_optional(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(format!("vérification dépôt actif: {err}")))?
    .ok_or(AppError::NotFound {
        resource: "warehouse",
    })
}

/// Verrouille les produits concernés dans l'ordre canonique `id ASC FOR KEY SHARE` (`ADR-0004`).
pub(super) async fn lock_products_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    product_ids: &[Uuid],
) -> Result<HashMap<Uuid, LockedProduct>, AppError> {
    let mut sorted = product_ids.to_vec();
    sorted.sort();
    sorted.dedup();

    let rows = sqlx::query_as!(
        LockedProduct,
        r#"
        SELECT
            id,
            sku,
            name,
            allow_fractional,
            is_perishable,
            is_archived,
            avg_purchase_price_centimes,
            sale_price_centimes,
            vat_rate_bps,
            (min_stock_threshold * 1000)::BIGINT AS "min_stock_threshold_millis!"
        FROM products
        WHERE id = ANY($1)
        ORDER BY id ASC
        FOR KEY SHARE
        "#,
        &sorted
    )
    .fetch_all(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(format!("verrouillage produits: {err}")))?;

    let by_id: HashMap<Uuid, LockedProduct> = rows.into_iter().map(|r| (r.id, r)).collect();
    for pid in &sorted {
        if !by_id.contains_key(pid) {
            return Err(AppError::NotFound {
                resource: "product",
            });
        }
    }
    Ok(by_id)
}

/// Verrouille les lignes `stock_levels` dans l'ordre canonique global `ADR-0004` :
/// `(product_id ASC, warehouse_id ASC, batch_id ASC NULLS FIRST) FOR UPDATE OF sl`.
pub(super) async fn lock_stock_levels_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    product_ids: &[Uuid],
    warehouse_ids: &[Uuid],
) -> Result<Vec<LockedStockRow>, AppError> {
    let mut sorted_pids = product_ids.to_vec();
    sorted_pids.sort();
    sorted_pids.dedup();
    let mut sorted_whs = warehouse_ids.to_vec();
    sorted_whs.sort();
    sorted_whs.dedup();

    sqlx::query_as!(
        LockedStockRow,
        r#"
        SELECT
            sl.id,
            sl.product_id,
            sl.warehouse_id,
            sl.batch_id,
            pb.batch_number AS "batch_number?",
            pb.expiry_date AS "expiry_date?",
            pb.unit_cost_centimes AS "batch_unit_cost_centimes?",
            (sl.quantity * 1000)::BIGINT AS "quantity_millis!"
        FROM stock_levels sl
        LEFT JOIN product_batches pb ON pb.id = sl.batch_id
        WHERE sl.product_id = ANY($1)
          AND sl.warehouse_id = ANY($2)
        ORDER BY sl.product_id ASC, sl.warehouse_id ASC, sl.batch_id ASC NULLS FIRST
        FOR UPDATE OF sl
        "#,
        &sorted_pids,
        &sorted_whs
    )
    .fetch_all(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(format!("verrouillage stock_levels: {err}")))
}

pub(super) fn build_domain_lots(
    product: &LockedProduct,
    warehouse_id: Uuid,
    locked_rows: &[LockedStockRow],
) -> Result<Vec<Lot>, AppError> {
    let mut lots = Vec::new();
    for row in locked_rows {
        if row.product_id != product.id || row.warehouse_id != warehouse_id {
            continue;
        }
        let Some(bid) = row.batch_id else {
            continue;
        };
        let bnum_raw = row.batch_number.as_deref().unwrap_or("LOT");
        let bnum = BatchNumber::parse(bnum_raw)
            .map_err(|err| AppError::Internal(format!("lot invalide en base: {err}")))?;
        let avail = Quantity::from_millis(row.quantity_millis)
            .map_err(|err| AppError::Internal(format!("quantité lot invalide: {err}")))?;
        let cost = Money::from_centimes(
            row.batch_unit_cost_centimes
                .unwrap_or(product.avg_purchase_price_centimes),
        )
        .map_err(|err| AppError::Internal(format!("coût lot invalide: {err}")))?;
        lots.push(Lot {
            batch_id: BatchId::from_uuid(bid),
            product_id: ProductId::from_uuid(product.id),
            batch_number: bnum,
            expiry_date: row.expiry_date,
            available_qty: avail,
            unit_cost: cost,
        });
    }
    Ok(lots)
}

pub(super) async fn next_document_number_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    doc_type: &str,
    prefix: &str,
    now: DateTime<Utc>,
) -> Result<String, AppError> {
    let year = i16::try_from(chrono::Datelike::year(&now))
        .map_err(|_| AppError::Internal("année hors bornes i16".to_owned()))?;
    sqlx::query_scalar!(
        r#"SELECT next_document_number($1, $2, $3) AS "doc_num!""#,
        doc_type,
        prefix,
        year
    )
    .fetch_one(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(format!("génération numéro {prefix}: {err}")))
}

/// Décrémente une ligne `stock_levels` déjà verrouillée (`CHECK (quantity >= 0)`).
pub(super) async fn decrement_stock_level_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    stock_level_id: Uuid,
    qty_millis: i64,
) -> Result<i64, AppError> {
    let balance = sqlx::query_scalar!(
        r#"
        UPDATE stock_levels
        SET quantity = quantity - ($2::BIGINT::NUMERIC / 1000)::NUMERIC(14, 3),
            version = version + 1
        WHERE id = $1
        RETURNING (quantity * 1000)::BIGINT AS "balance_after_millis!"
        "#,
        stock_level_id,
        qty_millis
    )
    .fetch_one(&mut **tx)
    .await
    .map_err(|err| {
        if let sqlx::Error::Database(ref db_err) = err
            && db_err.code().as_deref() == Some("23514")
        {
            return AppError::Conflict("stock insuffisant (contrainte stock >= 0)".to_owned());
        }
        AppError::Internal(format!("décrément stock_levels: {err}"))
    })?;
    Ok(balance)
}

/// Crédite (ou crée via UPSERT `NULLS NOT DISTINCT`) une ligne `stock_levels`.
pub(super) async fn credit_stock_level_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    product_id: Uuid,
    warehouse_id: Uuid,
    batch_id: Option<Uuid>,
    qty_millis: i64,
) -> Result<(Uuid, i64), AppError> {
    let row = sqlx::query!(
        r#"
        INSERT INTO stock_levels (product_id, warehouse_id, batch_id, quantity)
        VALUES ($1, $2, $3, ($4::BIGINT::NUMERIC / 1000)::NUMERIC(14, 3))
        ON CONFLICT (product_id, warehouse_id, batch_id)
        DO UPDATE SET
            quantity = stock_levels.quantity + EXCLUDED.quantity,
            version = stock_levels.version + 1
        RETURNING id, (quantity * 1000)::BIGINT AS "balance_after_millis!"
        "#,
        product_id,
        warehouse_id,
        batch_id,
        qty_millis
    )
    .fetch_one(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(format!("crédit stock_levels: {err}")))?;
    Ok((row.id, row.balance_after_millis))
}

/// Crée ou récupère un lot périssable dans `product_batches` (pour ajustement positif / inventaire).
pub(super) async fn upsert_perishable_batch_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    product_id: Uuid,
    batch_number: &str,
    expiry_date: NaiveDate,
    qty_millis: i64,
    unit_cost_centimes: i64,
    now: DateTime<Utc>,
) -> Result<Uuid, AppError> {
    let existing = sqlx::query!(
        r#"
        SELECT id, expiry_date
        FROM product_batches
        WHERE product_id = $1 AND batch_number = $2
        FOR UPDATE
        "#,
        product_id,
        batch_number
    )
    .fetch_optional(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(format!("recherche lot périssable: {err}")))?;

    if let Some(row) = existing {
        if row.expiry_date != Some(expiry_date) {
            return Err(AppError::Conflict(format!(
                "le lot '{batch_number}' existe déjà avec une date de péremption différente ({:?})",
                row.expiry_date
            )));
        }
        return Ok(row.id);
    }

    let bid = Uuid::now_v7();
    let effective_received = qty_millis.max(1);
    sqlx::query!(
        r#"
        INSERT INTO product_batches (
            id, product_id, batch_number, expiry_date, received_quantity, unit_cost_centimes, created_at
        )
        VALUES ($1, $2, $3, $4, ($5::BIGINT::NUMERIC / 1000)::NUMERIC(14, 3), $6, $7)
        "#,
        bid,
        product_id,
        batch_number,
        expiry_date,
        effective_received,
        unit_cost_centimes,
        now
    )
    .execute(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(format!("création lot périssable: {err}")))?;
    Ok(bid)
}

pub(super) struct NewMovementParams<'a> {
    pub movement_type: MovementType,
    pub signed_qty: SignedQuantity,
    pub balance_after_millis: i64,
    pub unit_cost_centimes: i64,
    pub unit_price_centimes: Option<i64>,
    pub product: &'a LockedProduct,
    pub warehouse: &'a ActiveWarehouse,
    pub batch_id: Option<Uuid>,
    pub batch_number: Option<String>,
    pub expiry_date: Option<NaiveDate>,
    pub reason: Option<&'a str>,
    pub reference_type: &'a str,
    pub reference_id: Option<Uuid>,
    pub actor_id: UserId,
    pub occurred_at: DateTime<Utc>,
}

/// Insère une ligne immuable dans `stock_movements` et retourne `(StockMovementDto, DomainEvent::StockChanged)`.
pub(super) async fn insert_movement_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    params: NewMovementParams<'_>,
) -> Result<(StockMovementDto, DomainEvent), AppError> {
    let mvt_id = StockMovementId::new();
    let mvt_type_str = params.movement_type.as_str();
    let signed_millis = params.signed_qty.signed_millis();

    sqlx::query!(
        r#"
        INSERT INTO stock_movements (
            id, movement_type, quantity, unit_cost_centimes, unit_price_centimes,
            balance_after, product_id, warehouse_id, batch_id,
            reason, reference_type, reference_id, user_id, occurred_at
        )
        VALUES (
            $1,
            $2::TEXT::movement_type,
            ($3::BIGINT::NUMERIC / 1000)::NUMERIC(14, 3),
            $4,
            $5,
            ($6::BIGINT::NUMERIC / 1000)::NUMERIC(14, 3),
            $7, $8, $9, $10, $11, $12, $13, $14
        )
        "#,
        mvt_id.as_uuid(),
        mvt_type_str,
        signed_millis,
        params.unit_cost_centimes,
        params.unit_price_centimes,
        params.balance_after_millis,
        params.product.id,
        params.warehouse.id,
        params.batch_id,
        params.reason,
        params.reference_type,
        params.reference_id,
        params.actor_id.as_uuid(),
        params.occurred_at
    )
    .execute(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(format!("écriture stock_movements: {err}")))?;

    let dto = StockMovementDto {
        id: mvt_id.as_uuid(),
        movement_type: mvt_type_str.to_owned(),
        signed_quantity_millis: signed_millis,
        balance_after_millis: params.balance_after_millis,
        unit_cost_centimes: Some(params.unit_cost_centimes),
        unit_price_centimes: params.unit_price_centimes,
        product_id: params.product.id,
        product_sku: params.product.sku.clone(),
        product_name: params.product.name.clone(),
        warehouse_id: params.warehouse.id,
        warehouse_code: params.warehouse.code.clone(),
        batch_id: params.batch_id,
        batch_number: params.batch_number,
        expiry_date: params.expiry_date,
        reason: params.reason.map(ToOwned::to_owned),
        reference_type: Some(params.reference_type.to_owned()),
        reference_id: params.reference_id,
        user_id: params.actor_id.as_uuid(),
        occurred_at: params.occurred_at,
    };

    let event = DomainEvent::StockChanged {
        product_id: ProductId::from_uuid(params.product.id),
        warehouse_id: WarehouseId::from_uuid(params.warehouse.id),
        batch_id: params.batch_id.map(BatchId::from_uuid),
        movement_id: mvt_id,
        movement_type: params.movement_type,
        signed_quantity_millis: signed_millis,
        balance_after_millis: params.balance_after_millis,
        reference_type: params.reference_type.to_owned(),
        reference_id: params.reference_id,
        actor_id: params.actor_id,
        occurred_at: params.occurred_at,
    };

    Ok((dto, event))
}

/// Évalue après mutation le solde valide du dépôt pour `(product, warehouse)`, son `StockStatus`
/// canonique P6, et ajoute les éventuels `StockBelowThreshold` / `LotNearExpiry` à `events`.
pub(super) async fn collect_threshold_and_expiry_events_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    product: &LockedProduct,
    warehouse_id: Uuid,
    today: NaiveDate,
    occurred_at: DateTime<Utc>,
    events: &mut Vec<DomainEvent>,
) -> Result<(i64, StockStatus), AppError> {
    let rows = sqlx::query!(
        r#"
        SELECT
            sl.batch_id,
            pb.batch_number AS "batch_number?",
            pb.expiry_date AS "expiry_date?",
            pb.unit_cost_centimes AS "unit_cost_centimes?",
            (sl.quantity * 1000)::BIGINT AS "quantity_millis!"
        FROM stock_levels sl
        LEFT JOIN product_batches pb ON pb.id = sl.batch_id
        WHERE sl.product_id = $1 AND sl.warehouse_id = $2
        "#,
        product.id,
        warehouse_id
    )
    .fetch_all(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(format!("calcul solde dépôt: {err}")))?;

    let mut total_valid_millis: i64 = 0;
    for r in &rows {
        let is_expired = r.expiry_date.is_some_and(|exp| exp < today);
        if !is_expired {
            total_valid_millis = total_valid_millis
                .checked_add(r.quantity_millis)
                .ok_or_else(|| AppError::Internal("overflow solde dépôt".to_owned()))?;
        }
        if r.quantity_millis > 0
            && let (Some(bid), Some(bnum_str), Some(exp)) =
                (r.batch_id, r.batch_number.as_deref(), r.expiry_date)
            && let (Ok(bnum), Ok(qty), Ok(cost)) = (
                BatchNumber::parse(bnum_str),
                Quantity::from_millis(r.quantity_millis),
                Money::from_centimes(
                    r.unit_cost_centimes
                        .unwrap_or(product.avg_purchase_price_centimes),
                ),
            )
        {
            let lot = Lot {
                batch_id: BatchId::from_uuid(bid),
                product_id: ProductId::from_uuid(product.id),
                batch_number: bnum,
                expiry_date: Some(exp),
                available_qty: qty,
                unit_cost: cost,
            };
            if let Some(near_expiry_evt) = evaluate_lot_near_expiry(
                &lot,
                WarehouseId::from_uuid(warehouse_id),
                today,
                occurred_at,
            ) {
                events.push(near_expiry_evt);
            }
        }
    }

    // Seuil effectif : règle d'alerte produit×dépôt si configurée, sinon min_stock_threshold du produit
    let rule_threshold: Option<i64> = sqlx::query_scalar!(
        r#"
        SELECT (min_threshold * 1000)::BIGINT AS "min_threshold_millis?"
        FROM alert_rules
        WHERE rule_type = 'low_stock'::alert_rule_type
          AND is_active = TRUE
          AND product_id = $1
          AND (warehouse_id = $2 OR warehouse_id IS NULL)
        ORDER BY warehouse_id NULLS LAST
        LIMIT 1
        "#,
        product.id,
        warehouse_id
    )
    .fetch_optional(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(format!("lecture seuil alerte: {err}")))?
    .flatten();

    let effective_threshold_millis = rule_threshold.unwrap_or(product.min_stock_threshold_millis);
    let valid_qty = Quantity::from_millis(total_valid_millis)
        .map_err(|err| AppError::Internal(err.to_string()))?;
    let threshold_qty = Quantity::from_millis(effective_threshold_millis)
        .map_err(|err| AppError::Internal(err.to_string()))?;

    let status = StockStatus::evaluate(valid_qty, threshold_qty);
    if StockStatus::triggers_low_stock_alert(valid_qty, threshold_qty) {
        events.push(DomainEvent::StockBelowThreshold {
            product_id: ProductId::from_uuid(product.id),
            warehouse_id: WarehouseId::from_uuid(warehouse_id),
            available_quantity_millis: total_valid_millis,
            min_threshold_millis: effective_threshold_millis,
            stock_status: status,
            occurred_at,
        });
    }

    Ok((total_valid_millis, status))
}

/// Écrit tous les événements de domaine dans `domain_events_outbox` **dans la même transaction**.
pub(super) async fn insert_outbox_events_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    events: &[DomainEvent],
) -> Result<(), AppError> {
    for evt in events {
        let payload = serde_json::to_value(evt)
            .map_err(|err| AppError::Internal(format!("sérialisation événement outbox: {err}")))?;
        sqlx::query!(
            r#"
            INSERT INTO domain_events_outbox (
                id, aggregate_type, aggregate_id, event_type, payload, occurred_at
            )
            VALUES ($1, $2, $3, $4, $5, $6)
            "#,
            Uuid::now_v7(),
            evt.aggregate_type(),
            evt.aggregate_id(),
            evt.event_type(),
            payload,
            evt.occurred_at()
        )
        .execute(&mut **tx)
        .await
        .map_err(|err| AppError::Internal(format!("écriture domain_events_outbox: {err}")))?;
    }
    Ok(())
}

/// Écrit un [`AuditEvent`] typé et rédigé dans `audit_log` (**toujours en dernier avant `COMMIT`**).
pub(super) async fn insert_stock_audit_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    fault_hook: Option<&AuditWriteFaultHook>,
    event: &AuditEvent,
) -> Result<(), AppError> {
    if let Some(hook) = fault_hook {
        hook(event)?;
    }
    insert_audit_event_in_tx(tx, event).await
}

pub(super) fn map_stock_domain_error(err: &DomainError) -> AppError {
    match err {
        DomainError::InsufficientStock { .. }
        | DomainError::ArchivedProductMovementForbidden(_)
        | DomainError::InvalidTransferTransition { .. }
        | DomainError::InvalidInventoryTransition { .. }
        | DomainError::EmptyInventorySession => AppError::Conflict(err.to_string()),
        DomainError::DiscountExceedsSellerLimit { .. } => AppError::Forbidden,
        _ => AppError::Validation {
            field: "stock",
            message: err.to_string(),
        },
    }
}

pub(super) fn ensure_product_accepts_movement(product: &LockedProduct) -> Result<(), AppError> {
    if product.is_archived {
        return Err(AppError::Conflict(
            DomainError::ArchivedProductMovementForbidden(ProductId::from_uuid(product.id))
                .to_string(),
        ));
    }
    Ok(())
}

pub(super) fn ensure_quantity_respects_fractional(
    product: &LockedProduct,
    qty: Quantity,
) -> Result<(), AppError> {
    if !product.allow_fractional && !qty.is_whole() {
        return Err(AppError::Validation {
            field: "quantity_millis",
            message: DomainError::FractionalQuantityNotAllowed(ProductId::from_uuid(product.id))
                .to_string(),
        });
    }
    Ok(())
}

pub(super) fn audit_payload_summary(
    product_id: Uuid,
    warehouse_id: Uuid,
    signed_millis: i64,
    balance_after_millis: i64,
    reason: &str,
) -> Value {
    json!({
        "product_id": product_id,
        "warehouse_id": warehouse_id,
        "signed_quantity_millis": signed_millis,
        "balance_after_millis": balance_after_millis,
        "reason": reason,
    })
}
