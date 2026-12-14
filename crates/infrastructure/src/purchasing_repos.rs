//! Dépôts PostgreSQL (`SQLx`) et `UnitOfWork` atomique du sous-domaine **Approvisionnement**.
//!
//! Implémente `SupplierRepository`, `PurchaseOrderRepository` et `PurchasingUnitOfWork`
//! en respectant strictement l'ordre global de verrouillage `ADR-0004` :
//! `purchase_orders -> purchase_order_lines (product_id ASC) -> products (id ASC)`
//! `-> stock_levels (product_id ASC, warehouse_id ASC, batch_id ASC NULLS FIRST) -> audit_log`.

use crate::audit_repos::{AuditWriteFaultHook, AuditedTx, insert_audit_event_in_tx};
use chrono::{DateTime, Datelike, NaiveDate, Utc};
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use std::collections::{BTreeMap, HashMap};
use std::str::FromStr;
use std::sync::Arc;
use sunustock_application::{
    AppError, CancelPurchaseOrderCommand, CreatePurchaseOrderCommand, NewOrderLineCommand,
    PurchaseOrderCursor, PurchaseOrderListQuery, PurchaseOrderPage, PurchaseOrderRepository,
    PurchasingUnitOfWork, ReceiveLineCommand, ReceivePurchaseOrderCommand,
    SettlePurchaseOrderCommand, SupplierCursor, SupplierListQuery, SupplierPage,
    SupplierRepository, UpdatePurchaseOrderCommand, ValidatePurchaseOrderCommand,
};
use sunustock_domain::{
    AuditAction, AuditEvent, AuditResourceType, BatchId, BoxFuture, DomainError, DomainEvent,
    Email, Lot, Money, MovementType, OrderLine, PhoneNumber, ProductId, PurchaseOrder,
    PurchaseOrderId, PurchaseOrderLineId, PurchaseOrderNumber, PurchaseOrderStatus, Quantity,
    StockMovementId, Supplier, SupplierCode, SupplierId, SupplierName, TaxRate, UserId,
    WarehouseId, compute_purchase_order_totals, dakar_date, evaluate_lot_near_expiry,
    recalculate_cump, validate_receipt_batch,
};
use sunustock_shared::{
    GoodsReceiptDto, PurchaseOrderDto, PurchaseOrderHistoryItemDto, PurchaseOrderHistoryResponse,
    PurchaseOrderLineDto, PurchaseOrderSummaryDto,
};
use uuid::Uuid;

/// Seuil `pg_trgm.word_similarity_threshold` appliqué en `SET LOCAL` sur la recherche fournisseurs.
const SUPPLIER_TRGM_THRESHOLD: f32 = 0.25;

/// Hook optionnel déclenché au milieu d'une transaction de réception (après la 1re ligne créditée,
/// avant le `COMMIT`) pour tester le rollback atomique réel en base de données.
pub type ReceiveMidTxHook = Arc<dyn Fn() -> Result<(), AppError> + Send + Sync>;

// =============================================================================
// 1. Dépôt PostgreSQL des fournisseurs (`suppliers`)
// =============================================================================

#[derive(sqlx::FromRow)]
struct SupplierDbRow {
    id: Uuid,
    code: String,
    name: String,
    contact_name: Option<String>,
    phone: String,
    email: Option<String>,
    address: Option<String>,
    wave_phone: Option<String>,
    wave_phone_changed_at: Option<DateTime<Utc>>,
    payment_terms_days: i16,
    lead_time_days: i16,
    is_active: bool,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    deleted_at: Option<DateTime<Utc>>,
}

impl TryFrom<SupplierDbRow> for Supplier {
    type Error = AppError;

    fn try_from(row: SupplierDbRow) -> Result<Self, Self::Error> {
        let code = SupplierCode::parse(&row.code)
            .map_err(|err| AppError::Internal(format!("code fournisseur corrompu: {err}")))?;
        let name = SupplierName::parse(&row.name)
            .map_err(|err| AppError::Internal(format!("nom fournisseur corrompu: {err}")))?;
        let phone = PhoneNumber::parse(&row.phone)
            .map_err(|err| AppError::Internal(format!("téléphone fournisseur corrompu: {err}")))?;
        let email = row
            .email
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(Email::parse)
            .transpose()
            .map_err(|err| AppError::Internal(format!("email fournisseur corrompu: {err}")))?;
        let wave_phone = row
            .wave_phone
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(PhoneNumber::parse)
            .transpose()
            .map_err(|err| AppError::Internal(format!("wave_phone corrompu: {err}")))?;

        Ok(Self {
            id: SupplierId::from_uuid(row.id),
            code,
            name,
            contact_name: row.contact_name,
            phone,
            email,
            address: row.address,
            wave_phone,
            wave_phone_changed_at: row.wave_phone_changed_at,
            payment_terms_days: row.payment_terms_days,
            lead_time_days: row.lead_time_days,
            is_active: row.is_active,
            created_at: row.created_at,
            updated_at: row.updated_at,
            deleted_at: row.deleted_at,
        })
    }
}

/// Dépôt PostgreSQL des fournisseurs (`suppliers`) avec atomicité d'audit (`AuditedTx`).
#[derive(Clone)]
pub struct PgSupplierRepository {
    pool: PgPool,
    audit_fault_hook: Option<AuditWriteFaultHook>,
}

impl PgSupplierRepository {
    /// Crée le dépôt à partir du pool `SQLx`.
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            audit_fault_hook: None,
        }
    }

    /// Attache un hook d'injection d'erreur d'audit (tests d'atomicité uniquement).
    #[must_use]
    pub fn with_audit_fault_hook(mut self, hook: AuditWriteFaultHook) -> Self {
        self.audit_fault_hook = Some(hook);
        self
    }
}

impl SupplierRepository for PgSupplierRepository {
    fn find_by_id(&self, id: SupplierId) -> BoxFuture<'_, Result<Option<Supplier>, AppError>> {
        Box::pin(async move {
            let row = sqlx::query_as!(
                SupplierDbRow,
                r#"
                SELECT
                    id,
                    code,
                    name,
                    contact_name,
                    phone,
                    email::TEXT AS email,
                    address,
                    wave_phone,
                    wave_phone_changed_at,
                    payment_terms_days,
                    lead_time_days,
                    is_active,
                    created_at,
                    updated_at,
                    deleted_at
                FROM suppliers
                WHERE id = $1
                "#,
                id.as_uuid()
            )
            .fetch_optional(&self.pool)
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;

            row.map(Supplier::try_from).transpose()
        })
    }

    fn list(&self, query: &SupplierListQuery) -> BoxFuture<'_, Result<SupplierPage, AppError>> {
        let query = query.clone();
        Box::pin(async move {
            let mut tx = self
                .pool
                .begin()
                .await
                .map_err(|err| AppError::Internal(err.to_string()))?;

            if query.query.is_some() {
                sqlx::query!(
                    "SELECT set_config('pg_trgm.word_similarity_threshold', $1::TEXT, true)",
                    SUPPLIER_TRGM_THRESHOLD.to_string()
                )
                .fetch_one(&mut *tx)
                .await
                .map_err(|err| AppError::Internal(err.to_string()))?;
            }

            let fetch_limit = i64::from(query.limit) + 1;
            let cursor_name = query.cursor.as_ref().map(|c| c.name.clone());
            let cursor_id = query.cursor.as_ref().map(|c| c.id);

            let rows = sqlx::query_as!(
                SupplierDbRow,
                r#"
                SELECT
                    id,
                    code,
                    name,
                    contact_name,
                    phone,
                    email::TEXT AS email,
                    address,
                    wave_phone,
                    wave_phone_changed_at,
                    payment_terms_days,
                    lead_time_days,
                    is_active,
                    created_at,
                    updated_at,
                    deleted_at
                FROM suppliers
                WHERE ($1::BOOLEAN IS FALSE OR (is_active = TRUE AND deleted_at IS NULL))
                  AND (
                      $2::TEXT IS NULL
                      OR $2 <% name
                      OR name ILIKE '%' || $2 || '%'
                      OR code ILIKE '%' || $2 || '%'
                  )
                  AND (
                      $3::TEXT IS NULL
                      OR (name, id) > ($3, $4::UUID)
                  )
                ORDER BY name ASC, id ASC
                LIMIT $5
                "#,
                query.active_only,
                query.query.as_deref(),
                cursor_name.as_deref(),
                cursor_id,
                fetch_limit
            )
            .fetch_all(&mut *tx)
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;

            tx.commit()
                .await
                .map_err(|err| AppError::Internal(err.to_string()))?;

            let limit_usize = usize::try_from(query.limit).unwrap_or(20);
            let has_more = rows.len() > limit_usize;
            let mut items: Vec<Supplier> = rows
                .into_iter()
                .take(limit_usize)
                .map(Supplier::try_from)
                .collect::<Result<_, _>>()?;

            let next_cursor = if has_more {
                items
                    .last()
                    .map(|last| SupplierCursor::from_supplier(last).encode())
                    .transpose()?
            } else {
                None
            };
            items.shrink_to_fit();

            Ok(SupplierPage {
                items,
                next_cursor,
                has_more,
            })
        })
    }

    fn create(
        &self,
        supplier: &Supplier,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<Supplier, AppError>> {
        let supplier = supplier.clone();
        let audit = audit.clone();
        Box::pin(async move {
            let mut tx =
                AuditedTx::begin_with_fault_hook(&self.pool, self.audit_fault_hook.clone()).await?;
            let email_str = supplier.email.as_ref().map(|e| e.as_str().to_owned());
            let wave_str = supplier.wave_phone.as_ref().map(|p| p.as_str().to_owned());

            let row = sqlx::query_as!(
                SupplierDbRow,
                r#"
                INSERT INTO suppliers (
                    id, code, name, contact_name, phone, email, address,
                    wave_phone, wave_phone_changed_at, payment_terms_days, lead_time_days, is_active, created_at, updated_at, deleted_at
                )
                VALUES ($1, $2, $3, $4, $5, $6::TEXT::CITEXT, $7, $8, $9, $10, $11, $12, $13, $14, $15)
                RETURNING
                    id, code, name, contact_name, phone, email::TEXT AS email,
                    address, wave_phone, wave_phone_changed_at, payment_terms_days, lead_time_days, is_active,
                    created_at, updated_at, deleted_at
                "#,
                supplier.id.as_uuid(),
                supplier.code.as_str(),
                supplier.name.as_str(),
                supplier.contact_name.as_deref(),
                supplier.phone.as_str(),
                email_str.as_deref(),
                supplier.address.as_deref(),
                wave_str.as_deref(),
                supplier.wave_phone_changed_at,
                supplier.payment_terms_days,
                supplier.lead_time_days,
                supplier.is_active,
                supplier.created_at,
                supplier.updated_at,
                supplier.deleted_at
            )
            .fetch_one(tx.conn())
            .await
            .map_err(|err| map_supplier_db_error(&err))?;

            let created = Supplier::try_from(row)?;
            tx.commit_with_audit(&[audit]).await?;
            Ok(created)
        })
    }

    fn update(
        &self,
        supplier: &Supplier,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<Supplier, AppError>> {
        let supplier = supplier.clone();
        let audit = audit.clone();
        Box::pin(async move {
            let mut tx =
                AuditedTx::begin_with_fault_hook(&self.pool, self.audit_fault_hook.clone()).await?;
            let email_str = supplier.email.as_ref().map(|e| e.as_str().to_owned());
            let wave_str = supplier.wave_phone.as_ref().map(|p| p.as_str().to_owned());

            let row = sqlx::query_as!(
                SupplierDbRow,
                r#"
                UPDATE suppliers
                SET code = $2,
                    name = $3,
                    contact_name = $4,
                    phone = $5,
                    email = $6::TEXT::CITEXT,
                    address = $7,
                    wave_phone = $8,
                    wave_phone_changed_at = $9,
                    payment_terms_days = $10,
                    lead_time_days = $11,
                    is_active = $12,
                    deleted_at = $13
                WHERE id = $1
                RETURNING
                    id, code, name, contact_name, phone, email::TEXT AS email,
                    address, wave_phone, wave_phone_changed_at, payment_terms_days, lead_time_days, is_active,
                    created_at, updated_at, deleted_at
                "#,
                supplier.id.as_uuid(),
                supplier.code.as_str(),
                supplier.name.as_str(),
                supplier.contact_name.as_deref(),
                supplier.phone.as_str(),
                email_str.as_deref(),
                supplier.address.as_deref(),
                wave_str.as_deref(),
                supplier.wave_phone_changed_at,
                supplier.payment_terms_days,
                supplier.lead_time_days,
                supplier.is_active,
                supplier.deleted_at
            )
            .fetch_optional(tx.conn())
            .await
            .map_err(|err| map_supplier_db_error(&err))?
            .ok_or(AppError::NotFound {
                resource: "supplier",
            })?;

            let saved = Supplier::try_from(row)?;
            tx.commit_with_audit(&[audit]).await?;
            Ok(saved)
        })
    }

    fn has_history(&self, id: SupplierId) -> BoxFuture<'_, Result<bool, AppError>> {
        Box::pin(async move {
            let row = sqlx::query!(
                r#"
                SELECT (
                    EXISTS (SELECT 1 FROM purchase_orders WHERE supplier_id = $1)
                    OR EXISTS (SELECT 1 FROM supplier_payments WHERE supplier_id = $1)
                ) AS "has_history!"
                "#,
                id.as_uuid()
            )
            .fetch_one(&self.pool)
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;

            Ok(row.has_history)
        })
    }

    fn archive(
        &self,
        id: SupplierId,
        deleted_at: DateTime<Utc>,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<(), AppError>> {
        let audit = audit.clone();
        Box::pin(async move {
            let mut tx =
                AuditedTx::begin_with_fault_hook(&self.pool, self.audit_fault_hook.clone()).await?;
            let res = sqlx::query!(
                r#"
                UPDATE suppliers
                SET is_active = FALSE, deleted_at = $2
                WHERE id = $1
                "#,
                id.as_uuid(),
                deleted_at
            )
            .execute(tx.conn())
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;

            if res.rows_affected() == 0 {
                return Err(AppError::NotFound {
                    resource: "supplier",
                });
            }
            tx.commit_with_audit(&[audit]).await
        })
    }

    fn delete_physically(
        &self,
        id: SupplierId,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<(), AppError>> {
        let audit = audit.clone();
        Box::pin(async move {
            let mut tx =
                AuditedTx::begin_with_fault_hook(&self.pool, self.audit_fault_hook.clone()).await?;
            let res = sqlx::query!(
                r#"
                DELETE FROM suppliers
                WHERE id = $1
                "#,
                id.as_uuid()
            )
            .execute(tx.conn())
            .await
            .map_err(|err| map_supplier_db_error(&err))?;

            if res.rows_affected() == 0 {
                return Err(AppError::NotFound {
                    resource: "supplier",
                });
            }
            tx.commit_with_audit(&[audit]).await
        })
    }
}

fn map_supplier_db_error(err: &sqlx::Error) -> AppError {
    if let sqlx::Error::Database(db_err) = err {
        let code_cow = db_err.code();
        match code_cow.as_deref() {
            Some("23505") => {
                return AppError::Conflict("un fournisseur avec ce code existe déjà".to_owned());
            }
            Some("23503") => {
                return AppError::Conflict(
                    "impossible de supprimer physiquement ce fournisseur car des enregistrements y font référence"
                        .to_owned(),
                );
            }
            _ => {}
        }
    }
    AppError::Internal(err.to_string())
}

// =============================================================================
// 2. Dépôt PostgreSQL en lecture des bons de commande (`purchase_orders`)
// =============================================================================

/// Dépôt PostgreSQL des requêtes de lecture des bons de commande et de leur historique.
#[derive(Clone)]
pub struct PgPurchaseOrderRepository {
    pool: PgPool,
}

impl PgPurchaseOrderRepository {
    /// Crée le dépôt à partir du pool `SQLx`.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

impl PurchaseOrderRepository for PgPurchaseOrderRepository {
    fn find_detail_by_id(
        &self,
        id: PurchaseOrderId,
    ) -> BoxFuture<'_, Result<Option<PurchaseOrderDto>, AppError>> {
        Box::pin(async move {
            let mut conn = self
                .pool
                .acquire()
                .await
                .map_err(|err| AppError::Internal(err.to_string()))?;
            load_purchase_order_detail(&mut conn, id).await
        })
    }

    fn list(
        &self,
        query: &PurchaseOrderListQuery,
    ) -> BoxFuture<'_, Result<PurchaseOrderPage, AppError>> {
        let query = query.clone();
        Box::pin(async move {
            let fetch_limit = i64::from(query.limit) + 1;
            let status_str = query.status.map(|s| s.as_str().to_owned());
            let supplier_uuid = query.supplier_id.map(SupplierId::as_uuid);
            let cursor_ts = query.cursor.as_ref().map(|c| c.created_at);
            let cursor_id = query.cursor.as_ref().map(|c| c.id);

            let rows = sqlx::query!(
                r#"
                SELECT
                    po.id,
                    po.order_number,
                    po.status::TEXT AS "status!",
                    po.version,
                    po.supplier_id,
                    s.name AS supplier_name,
                    po.warehouse_id,
                    w.name AS warehouse_name,
                    (SELECT COUNT(*) FROM purchase_order_lines pol WHERE pol.purchase_order_id = po.id) AS "line_count!",
                    po.subtotal_centimes,
                    po.vat_centimes,
                    po.total_centimes,
                    po.created_at,
                    po.updated_at
                FROM purchase_orders po
                INNER JOIN suppliers s ON s.id = po.supplier_id
                INNER JOIN warehouses w ON w.id = po.warehouse_id
                WHERE ($1::TEXT IS NULL OR po.status::TEXT = $1)
                  AND ($2::UUID IS NULL OR po.supplier_id = $2)
                  AND ($3::TIMESTAMPTZ IS NULL OR po.created_at >= $3)
                  AND ($4::TIMESTAMPTZ IS NULL OR po.created_at <= $4)
                  AND (
                      $5::TIMESTAMPTZ IS NULL
                      OR (po.created_at, po.id) < ($5, $6::UUID)
                  )
                ORDER BY po.created_at DESC, po.id DESC
                LIMIT $7
                "#,
                status_str.as_deref(),
                supplier_uuid,
                query.from,
                query.to,
                cursor_ts,
                cursor_id,
                fetch_limit
            )
            .fetch_all(&self.pool)
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;

            let limit_usize = usize::try_from(query.limit).unwrap_or(20);
            let has_more = rows.len() > limit_usize;
            let items: Vec<PurchaseOrderSummaryDto> = rows
                .into_iter()
                .take(limit_usize)
                .map(|r| PurchaseOrderSummaryDto {
                    id: r.id,
                    order_number: r.order_number,
                    status: r.status,
                    version: r.version,
                    supplier_id: r.supplier_id,
                    supplier_name: r.supplier_name,
                    warehouse_id: r.warehouse_id,
                    warehouse_name: r.warehouse_name,
                    line_count: r.line_count,
                    subtotal_centimes: r.subtotal_centimes,
                    vat_centimes: r.vat_centimes,
                    total_centimes: r.total_centimes,
                    created_at: r.created_at,
                    updated_at: r.updated_at,
                })
                .collect();

            let next_cursor = if has_more {
                items
                    .last()
                    .map(|last| PurchaseOrderCursor::from_summary(last).encode())
                    .transpose()?
            } else {
                None
            };

            Ok(PurchaseOrderPage {
                items,
                next_cursor,
                has_more,
            })
        })
    }

    fn list_history(
        &self,
        id: PurchaseOrderId,
    ) -> BoxFuture<'_, Result<Option<PurchaseOrderHistoryResponse>, AppError>> {
        Box::pin(async move {
            let po_row = sqlx::query!(
                r#"
                SELECT id, order_number
                FROM purchase_orders
                WHERE id = $1
                "#,
                id.as_uuid()
            )
            .fetch_optional(&self.pool)
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;

            let Some(po_row) = po_row else {
                return Ok(None);
            };

            let rows = sqlx::query!(
                r#"
                SELECT
                    h.id,
                    h.purchase_order_id,
                    h.from_status::TEXT AS from_status,
                    h.to_status::TEXT AS "to_status!",
                    h.changed_by,
                    u.full_name AS "changed_by_name?",
                    h.reason,
                    h.metadata,
                    h.changed_at
                FROM purchase_order_status_history h
                LEFT JOIN users u ON u.id = h.changed_by
                WHERE h.purchase_order_id = $1
                ORDER BY h.changed_at ASC, h.id ASC
                "#,
                id.as_uuid()
            )
            .fetch_all(&self.pool)
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;

            let items = rows
                .into_iter()
                .map(|r| PurchaseOrderHistoryItemDto {
                    id: r.id,
                    purchase_order_id: r.purchase_order_id,
                    from_status: r.from_status,
                    to_status: r.to_status,
                    changed_by: r.changed_by,
                    changed_by_name: r.changed_by_name,
                    reason: r.reason,
                    metadata: r.metadata,
                    changed_at: r.changed_at,
                })
                .collect();

            Ok(Some(PurchaseOrderHistoryResponse {
                purchase_order_id: po_row.id,
                order_number: po_row.order_number,
                items,
            }))
        })
    }
}

// =============================================================================
// 3. Unité de travail transactionnelle (`PgPurchasingUnitOfWork`)
// =============================================================================

/// Unité de travail PostgreSQL exécutant chaque transition et réception dans une transaction atomique.
#[derive(Clone)]
pub struct PgPurchasingUnitOfWork {
    pool: PgPool,
    receive_mid_tx_hook: Option<ReceiveMidTxHook>,
}

impl PgPurchasingUnitOfWork {
    /// Crée l'unité de travail de production (sans hook d'injection de panne).
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self {
            pool,
            receive_mid_tx_hook: None,
        }
    }

    /// Crée une unité de travail équipée d'un hook déclenché en milieu de transaction de réception
    /// (utilisé uniquement en test d'intégration pour prouver le rollback atomique PostgreSQL).
    #[must_use]
    pub fn with_receive_mid_tx_hook(pool: PgPool, hook: ReceiveMidTxHook) -> Self {
        Self {
            pool,
            receive_mid_tx_hook: Some(hook),
        }
    }
}

impl PurchasingUnitOfWork for PgPurchasingUnitOfWork {
    fn create_purchase_order(
        &self,
        cmd: CreatePurchaseOrderCommand,
    ) -> BoxFuture<'_, Result<PurchaseOrderDto, AppError>> {
        Box::pin(async move {
            let mut tx = self
                .pool
                .begin()
                .await
                .map_err(|err| AppError::Internal(err.to_string()))?;

            verify_active_supplier(&mut tx, cmd.supplier_id).await?;
            verify_active_warehouse(&mut tx, cmd.warehouse_id).await?;
            verify_orderable_products(&mut tx, &cmd.lines).await?;

            let year = i16::try_from(cmd.now.year())
                .map_err(|_| AppError::Internal("année hors bornes SMALLINT".to_owned()))?;
            let number_row = sqlx::query!(
                r#"SELECT next_purchase_order_number($1) AS "order_number!""#,
                year
            )
            .fetch_one(&mut *tx)
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;

            let parsed_number = PurchaseOrderNumber::parse(&number_row.order_number)
                .map_err(|err| AppError::Internal(format!("numéro BC généré invalide: {err}")))?;

            sqlx::query!(
                r#"
                INSERT INTO purchase_orders (
                    id, order_number, supplier_id, warehouse_id, status, version,
                    subtotal_centimes, vat_centimes, total_centimes,
                    created_by, created_at, updated_at
                )
                VALUES ($1, $2, $3, $4, 'draft'::purchase_order_status, 1, $5, $6, $7, $8, $9, $9)
                "#,
                cmd.id.as_uuid(),
                parsed_number.as_str(),
                cmd.supplier_id.as_uuid(),
                cmd.warehouse_id.as_uuid(),
                cmd.totals.subtotal_centimes.centimes(),
                cmd.totals.vat_centimes.centimes(),
                cmd.totals.total_centimes.centimes(),
                cmd.actor_id.as_uuid(),
                cmd.now
            )
            .execute(&mut *tx)
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;

            insert_order_lines_in_tx(&mut tx, cmd.id, &cmd.lines).await?;

            insert_status_history_in_tx(
                &mut tx,
                cmd.id,
                None,
                PurchaseOrderStatus::Draft,
                Some(cmd.actor_id),
                None,
                Some(json!({ "line_count": cmd.lines.len() })),
                cmd.now,
            )
            .await?;

            let audit = cmd.request_ctx.build_audit_event(
                Some(cmd.actor_id),
                AuditAction::PurchaseOrderCreated,
                AuditResourceType::PurchaseOrder,
                Some(cmd.id.as_uuid()),
                None,
                Some(json!({
                    "order_number": parsed_number.as_str(),
                    "status": "draft",
                    "version": 1,
                    "supplier_id": cmd.supplier_id.as_uuid(),
                    "warehouse_id": cmd.warehouse_id.as_uuid(),
                    "total_centimes": cmd.totals.total_centimes.centimes(),
                    "line_count": cmd.lines.len(),
                })),
                cmd.now,
            );
            insert_audit_event_in_tx(&mut tx, &audit).await?;

            let detail = load_purchase_order_detail(&mut tx, cmd.id)
                .await?
                .ok_or_else(|| AppError::Internal("BC fraîchement créé introuvable".to_owned()))?;

            tx.commit()
                .await
                .map_err(|err| AppError::Internal(err.to_string()))?;

            Ok(detail)
        })
    }

    fn update_purchase_order(
        &self,
        cmd: UpdatePurchaseOrderCommand,
    ) -> BoxFuture<'_, Result<PurchaseOrderDto, AppError>> {
        Box::pin(async move {
            let mut tx = self
                .pool
                .begin()
                .await
                .map_err(|err| AppError::Internal(err.to_string()))?;

            let header = lock_purchase_order_header(&mut tx, cmd.id).await?;
            let status = parse_db_status(&header.status)?;
            if !status.is_editable() {
                return Err(AppError::Conflict(
                    DomainError::PurchaseOrderLocked(status).to_string(),
                ));
            }
            ensure_matching_version(&header.order_number, cmd.expected_version, header.version)?;

            let before = json!({
                "status": header.status,
                "version": header.version,
                "supplier_id": header.supplier_id,
                "warehouse_id": header.warehouse_id,
                "subtotal_centimes": header.subtotal_centimes,
                "vat_centimes": header.vat_centimes,
                "total_centimes": header.total_centimes,
            });

            let next_supplier = cmd
                .supplier_id
                .unwrap_or_else(|| SupplierId::from_uuid(header.supplier_id));
            let next_warehouse = cmd
                .warehouse_id
                .unwrap_or_else(|| WarehouseId::from_uuid(header.warehouse_id));

            if cmd.supplier_id.is_some() {
                verify_active_supplier(&mut tx, next_supplier).await?;
            }
            if cmd.warehouse_id.is_some() {
                verify_active_warehouse(&mut tx, next_warehouse).await?;
            }

            let (next_sub, next_vat, next_tot) =
                replace_draft_lines_if_needed(&mut tx, &header, &cmd).await?;

            let next_version = header.version + 1;
            sqlx::query!(
                r#"
                UPDATE purchase_orders
                SET supplier_id = $2,
                    warehouse_id = $3,
                    subtotal_centimes = $4,
                    vat_centimes = $5,
                    total_centimes = $6,
                    version = $7
                WHERE id = $1
                "#,
                cmd.id.as_uuid(),
                next_supplier.as_uuid(),
                next_warehouse.as_uuid(),
                next_sub,
                next_vat,
                next_tot,
                next_version
            )
            .execute(&mut *tx)
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;

            let audit = cmd.request_ctx.build_audit_event(
                Some(cmd.actor_id),
                AuditAction::PurchaseOrderUpdated,
                AuditResourceType::PurchaseOrder,
                Some(cmd.id.as_uuid()),
                Some(before),
                Some(json!({
                    "version": next_version,
                    "supplier_id": next_supplier.as_uuid(),
                    "warehouse_id": next_warehouse.as_uuid(),
                    "subtotal_centimes": next_sub,
                    "vat_centimes": next_vat,
                    "total_centimes": next_tot,
                })),
                cmd.now,
            );
            insert_audit_event_in_tx(&mut tx, &audit).await?;

            let detail = load_purchase_order_detail(&mut tx, cmd.id)
                .await?
                .ok_or_else(|| AppError::Internal("BC mis à jour introuvable".to_owned()))?;

            tx.commit()
                .await
                .map_err(|err| AppError::Internal(err.to_string()))?;

            Ok(detail)
        })
    }

    fn validate_purchase_order(
        &self,
        cmd: ValidatePurchaseOrderCommand,
    ) -> BoxFuture<'_, Result<PurchaseOrderDto, AppError>> {
        Box::pin(async move {
            let mut tx = self
                .pool
                .begin()
                .await
                .map_err(|err| AppError::Internal(err.to_string()))?;

            let header = lock_purchase_order_header(&mut tx, cmd.id).await?;
            let current_status = parse_db_status(&header.status)?;
            current_status
                .ensure_transition(PurchaseOrderStatus::Validated)
                .map_err(|err| AppError::Conflict(err.to_string()))?;
            ensure_matching_version(&header.order_number, cmd.expected_version, header.version)?;

            let lines = lock_purchase_order_lines(&mut tx, cmd.id).await?;
            if lines.is_empty() {
                return Err(AppError::Validation {
                    field: "lines",
                    message: DomainError::EmptyPurchaseOrder.to_string(),
                });
            }

            // Re-vérifier fournisseur, dépôt et absence de produits archivés au moment du verrouillage
            verify_active_supplier(&mut tx, SupplierId::from_uuid(header.supplier_id)).await?;
            verify_active_warehouse(&mut tx, WarehouseId::from_uuid(header.warehouse_id)).await?;
            let product_ids: Vec<Uuid> = lines.iter().map(|l| l.product_id.as_uuid()).collect();
            verify_product_ids_not_archived(&mut tx, &product_ids).await?;

            // Recompute & verify totals integrity
            let totals = compute_purchase_order_totals(&lines)
                .map_err(|err| AppError::Internal(err.to_string()))?;
            let next_version = header.version + 1;

            sqlx::query!(
                r#"
                UPDATE purchase_orders
                SET status = 'validated'::purchase_order_status,
                    subtotal_centimes = $2,
                    vat_centimes = $3,
                    total_centimes = $4,
                    validated_by = $5,
                    validated_at = $6,
                    version = $7
                WHERE id = $1
                "#,
                cmd.id.as_uuid(),
                totals.subtotal_centimes.centimes(),
                totals.vat_centimes.centimes(),
                totals.total_centimes.centimes(),
                cmd.actor_id.as_uuid(),
                cmd.now,
                next_version
            )
            .execute(&mut *tx)
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;

            insert_status_history_in_tx(
                &mut tx,
                cmd.id,
                Some(current_status),
                PurchaseOrderStatus::Validated,
                Some(cmd.actor_id),
                None,
                Some(json!({
                    "line_count": lines.len(),
                    "total_centimes": totals.total_centimes.centimes(),
                })),
                cmd.now,
            )
            .await?;

            let audit = cmd.request_ctx.build_audit_event(
                Some(cmd.actor_id),
                AuditAction::PurchaseOrderValidated,
                AuditResourceType::PurchaseOrder,
                Some(cmd.id.as_uuid()),
                Some(json!({ "status": current_status.as_str(), "version": header.version })),
                Some(json!({
                    "status": "validated",
                    "version": next_version,
                    "validated_at": cmd.now,
                    "total_centimes": totals.total_centimes.centimes(),
                })),
                cmd.now,
            );
            insert_audit_event_in_tx(&mut tx, &audit).await?;

            let detail = load_purchase_order_detail(&mut tx, cmd.id)
                .await?
                .ok_or_else(|| AppError::Internal("BC validé introuvable".to_owned()))?;

            tx.commit()
                .await
                .map_err(|err| AppError::Internal(err.to_string()))?;

            Ok(detail)
        })
    }

    fn cancel_purchase_order(
        &self,
        cmd: CancelPurchaseOrderCommand,
    ) -> BoxFuture<'_, Result<PurchaseOrderDto, AppError>> {
        Box::pin(async move {
            let mut tx = self
                .pool
                .begin()
                .await
                .map_err(|err| AppError::Internal(err.to_string()))?;

            let header = lock_purchase_order_header(&mut tx, cmd.id).await?;
            let current_status = parse_db_status(&header.status)?;
            ensure_matching_version(&header.order_number, cmd.expected_version, header.version)?;

            let lines = lock_purchase_order_lines(&mut tx, cmd.id).await?;
            let aggregate = build_domain_po(&header, lines)?;
            let validated_reason = aggregate
                .ensure_can_cancel(&cmd.reason)
                .map_err(|err| map_domain_po_error(&err))?;

            let next_version = header.version + 1;
            sqlx::query!(
                r#"
                UPDATE purchase_orders
                SET status = 'cancelled'::purchase_order_status,
                    cancelled_at = $2,
                    cancellation_reason = $3,
                    version = $4
                WHERE id = $1
                "#,
                cmd.id.as_uuid(),
                cmd.now,
                validated_reason,
                next_version
            )
            .execute(&mut *tx)
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;

            insert_status_history_in_tx(
                &mut tx,
                cmd.id,
                Some(current_status),
                PurchaseOrderStatus::Cancelled,
                Some(cmd.actor_id),
                Some(&validated_reason),
                None,
                cmd.now,
            )
            .await?;

            let audit = cmd.request_ctx.build_audit_event(
                Some(cmd.actor_id),
                AuditAction::PurchaseOrderCancelled,
                AuditResourceType::PurchaseOrder,
                Some(cmd.id.as_uuid()),
                Some(json!({ "status": current_status.as_str(), "version": header.version })),
                Some(json!({
                    "status": "cancelled",
                    "version": next_version,
                    "reason": validated_reason,
                })),
                cmd.now,
            );
            insert_audit_event_in_tx(&mut tx, &audit).await?;

            let detail = load_purchase_order_detail(&mut tx, cmd.id)
                .await?
                .ok_or_else(|| AppError::Internal("BC annulé introuvable".to_owned()))?;

            tx.commit()
                .await
                .map_err(|err| AppError::Internal(err.to_string()))?;

            Ok(detail)
        })
    }

    fn receive_purchase_order(
        &self,
        cmd: ReceivePurchaseOrderCommand,
    ) -> BoxFuture<'_, Result<PurchaseOrderDto, AppError>> {
        let mid_tx_hook = self.receive_mid_tx_hook.clone();
        Box::pin(async move {
            let mut tx = self
                .pool
                .begin()
                .await
                .map_err(|err| AppError::Internal(err.to_string()))?;

            // ADR-0004 (1) : Verrou sur purchase_orders
            let header = lock_purchase_order_header(&mut tx, cmd.id).await?;
            let current_status = parse_db_status(&header.status)?;
            if !current_status.is_receivable() {
                return Err(AppError::Conflict(
                    DomainError::InvalidPurchaseOrderTransition {
                        from: current_status,
                        to: PurchaseOrderStatus::Received,
                    }
                    .to_string(),
                ));
            }
            ensure_matching_version(&header.order_number, cmd.expected_version, header.version)?;

            let target_warehouse_id = cmd
                .warehouse_id
                .unwrap_or_else(|| WarehouseId::from_uuid(header.warehouse_id));
            verify_active_warehouse(&mut tx, target_warehouse_id).await?;

            // ADR-0004 (2) : Verrou sur purchase_order_lines (ORDER BY product_id ASC)
            let po_lines = lock_purchase_order_lines(&mut tx, cmd.id).await?;
            let line_map: BTreeMap<Uuid, OrderLine> = po_lines
                .iter()
                .map(|line| (line.product_id.as_uuid(), line.clone()))
                .collect();

            // Tri déterministe des lignes entrantes par product_id ASC (ADR-0004)
            let mut sorted_receipt_lines = cmd.lines.clone();
            sorted_receipt_lines.sort_by_key(|line| line.product_id.as_uuid());

            let updated_lines_vec = apply_receipt_deltas_in_memory(
                &header.order_number,
                &line_map,
                &sorted_receipt_lines,
            )?;
            let aggregate = build_domain_po(&header, po_lines)?;
            let next_status = aggregate
                .evaluate_reception_status(
                    &updated_lines_vec,
                    cmd.close_remainder,
                    cmd.close_remainder_reason.as_deref(),
                )
                .map_err(|err| map_domain_po_error(&err))?;

            // ADR-0004 (3 & 4) : Traitement atomique des lignes réceptionnées (products -> stock_levels)
            let receipt_id = if sorted_receipt_lines.is_empty() {
                None
            } else {
                let rid = execute_receive_lines_in_tx(
                    &mut tx,
                    &cmd,
                    target_warehouse_id,
                    &sorted_receipt_lines,
                    &line_map,
                    mid_tx_hook.as_ref(),
                )
                .await?;
                Some(rid)
            };

            finalize_reception_in_tx(
                &mut tx,
                &header,
                current_status,
                next_status,
                &cmd,
                target_warehouse_id,
                receipt_id,
                &updated_lines_vec,
            )
            .await?;

            let detail = load_purchase_order_detail(&mut tx, cmd.id)
                .await?
                .ok_or_else(|| AppError::Internal("BC réceptionné introuvable".to_owned()))?;

            tx.commit()
                .await
                .map_err(|err| AppError::Internal(err.to_string()))?;

            Ok(detail)
        })
    }

    fn settle_purchase_order(
        &self,
        cmd: SettlePurchaseOrderCommand,
    ) -> BoxFuture<'_, Result<PurchaseOrderDto, AppError>> {
        Box::pin(async move {
            let mut tx = self
                .pool
                .begin()
                .await
                .map_err(|err| AppError::Internal(err.to_string()))?;

            let header = lock_purchase_order_header(&mut tx, cmd.id).await?;
            let current_status = parse_db_status(&header.status)?;
            current_status
                .ensure_transition(PurchaseOrderStatus::Settled)
                .map_err(|err| AppError::Conflict(err.to_string()))?;
            ensure_matching_version(&header.order_number, cmd.expected_version, header.version)?;

            // Amendement 8 : vérification autoritaire du statut payé à l'intérieur de la transaction
            // sous verrous ADR-0004 (`purchase_orders` déjà verrouillé -> `supplier_payments ORDER BY id ASC`)
            crate::payments::verify_po_settled_payments_in_tx(
                &mut tx,
                cmd.id,
                header.total_centimes,
            )
            .await?;

            let next_version = header.version + 1;
            sqlx::query!(
                r#"
                UPDATE purchase_orders
                SET status = 'settled'::purchase_order_status,
                    settled_at = $2,
                    version = $3
                WHERE id = $1
                "#,
                cmd.id.as_uuid(),
                cmd.now,
                next_version
            )
            .execute(&mut *tx)
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;

            insert_status_history_in_tx(
                &mut tx,
                cmd.id,
                Some(current_status),
                PurchaseOrderStatus::Settled,
                Some(cmd.actor_id),
                None,
                None,
                cmd.now,
            )
            .await?;

            let audit = cmd.request_ctx.build_audit_event(
                Some(cmd.actor_id),
                AuditAction::PurchaseOrderSettled,
                AuditResourceType::PurchaseOrder,
                Some(cmd.id.as_uuid()),
                Some(json!({ "status": current_status.as_str(), "version": header.version })),
                Some(json!({
                    "status": "settled",
                    "version": next_version,
                    "settled_at": cmd.now,
                })),
                cmd.now,
            );
            insert_audit_event_in_tx(&mut tx, &audit).await?;

            let detail = load_purchase_order_detail(&mut tx, cmd.id)
                .await?
                .ok_or_else(|| AppError::Internal("BC soldé introuvable".to_owned()))?;

            tx.commit()
                .await
                .map_err(|err| AppError::Internal(err.to_string()))?;

            Ok(detail)
        })
    }
}

// =============================================================================
// Helpers transactionnels (ADR-0004, CUMP, lots, mouvements, audit)
// =============================================================================

struct LockedPoHeader {
    id: Uuid,
    order_number: String,
    supplier_id: Uuid,
    warehouse_id: Uuid,
    status: String,
    version: i64,
    subtotal_centimes: i64,
    vat_centimes: i64,
    total_centimes: i64,
    created_by: Uuid,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

struct LockedProductRow {
    id: Uuid,
    is_perishable: bool,
    is_archived: bool,
    avg_purchase_price_centimes: i64,
}

async fn lock_purchase_order_header(
    tx: &mut Transaction<'_, Postgres>,
    id: PurchaseOrderId,
) -> Result<LockedPoHeader, AppError> {
    sqlx::query_as!(
        LockedPoHeader,
        r#"
        SELECT
            id,
            order_number,
            supplier_id,
            warehouse_id,
            status::TEXT AS "status!",
            version,
            subtotal_centimes,
            vat_centimes,
            total_centimes,
            created_by,
            created_at,
            updated_at
        FROM purchase_orders
        WHERE id = $1
        FOR NO KEY UPDATE
        "#,
        id.as_uuid()
    )
    .fetch_optional(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(err.to_string()))?
    .ok_or(AppError::NotFound {
        resource: "purchase_order",
    })
}

async fn lock_purchase_order_lines(
    tx: &mut Transaction<'_, Postgres>,
    po_id: PurchaseOrderId,
) -> Result<Vec<OrderLine>, AppError> {
    let rows = sqlx::query!(
        r#"
        SELECT
            id,
            product_id,
            (ordered_quantity * 1000)::BIGINT AS "ordered_millis!",
            (received_quantity * 1000)::BIGINT AS "received_millis!",
            unit_cost_centimes,
            vat_rate_bps
        FROM purchase_order_lines
        WHERE purchase_order_id = $1
        ORDER BY product_id ASC
        FOR NO KEY UPDATE
        "#,
        po_id.as_uuid()
    )
    .fetch_all(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(err.to_string()))?;

    rows.into_iter()
        .map(|r| {
            OrderLine::new(
                PurchaseOrderLineId::from_uuid(r.id),
                ProductId::from_uuid(r.product_id),
                Quantity::from_millis(r.ordered_millis)
                    .map_err(|err| AppError::Internal(err.to_string()))?,
                Quantity::from_millis(r.received_millis)
                    .map_err(|err| AppError::Internal(err.to_string()))?,
                Money::from_centimes(r.unit_cost_centimes)
                    .map_err(|err| AppError::Internal(err.to_string()))?,
                TaxRate::from_bps(r.vat_rate_bps)
                    .map_err(|err| AppError::Internal(err.to_string()))?,
            )
            .map_err(|err| AppError::Internal(err.to_string()))
        })
        .collect()
}

async fn replace_draft_lines_if_needed(
    tx: &mut Transaction<'_, Postgres>,
    header: &LockedPoHeader,
    cmd: &UpdatePurchaseOrderCommand,
) -> Result<(i64, i64, i64), AppError> {
    if let Some(ref new_lines) = cmd.lines {
        verify_orderable_products(tx, new_lines).await?;
        sqlx::query!(
            "DELETE FROM purchase_order_lines WHERE purchase_order_id = $1",
            cmd.id.as_uuid()
        )
        .execute(&mut **tx)
        .await
        .map_err(|err| AppError::Internal(err.to_string()))?;
        insert_order_lines_in_tx(tx, cmd.id, new_lines).await?;

        let totals = cmd.totals.ok_or_else(|| {
            AppError::Internal("totaux manquants lors de la mise à jour des lignes".to_owned())
        })?;
        Ok((
            totals.subtotal_centimes.centimes(),
            totals.vat_centimes.centimes(),
            totals.total_centimes.centimes(),
        ))
    } else {
        Ok((
            header.subtotal_centimes,
            header.vat_centimes,
            header.total_centimes,
        ))
    }
}

fn apply_receipt_deltas_in_memory(
    order_number: &str,
    line_map: &BTreeMap<Uuid, OrderLine>,
    sorted_receipt_lines: &[ReceiveLineCommand],
) -> Result<Vec<OrderLine>, AppError> {
    let mut updated_line_map = line_map.clone();
    for req_line in sorted_receipt_lines {
        let Some(existing) = updated_line_map.get(&req_line.product_id.as_uuid()) else {
            return Err(AppError::Validation {
                field: "lines",
                message: format!(
                    "le produit {} ne figure pas sur le bon de commande {order_number}",
                    req_line.product_id
                ),
            });
        };
        let next_line = existing
            .apply_receipt(req_line.received_quantity)
            .map_err(|err| map_domain_po_error(&err))?;
        updated_line_map.insert(req_line.product_id.as_uuid(), next_line);
    }
    Ok(updated_line_map.into_values().collect())
}

#[allow(clippy::too_many_arguments)]
async fn finalize_reception_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    header: &LockedPoHeader,
    current_status: PurchaseOrderStatus,
    next_status: PurchaseOrderStatus,
    cmd: &ReceivePurchaseOrderCommand,
    target_warehouse_id: WarehouseId,
    receipt_id: Option<Uuid>,
    updated_lines_vec: &[OrderLine],
) -> Result<(), AppError> {
    let next_version = header.version + 1;
    let received_at_val = if next_status == PurchaseOrderStatus::Received {
        Some(cmd.now)
    } else {
        None
    };
    let status_str = next_status.as_str();

    sqlx::query!(
        r#"
        UPDATE purchase_orders
        SET status = $2::TEXT::purchase_order_status,
            received_at = COALESCE($3, received_at),
            version = $4
        WHERE id = $1
        "#,
        cmd.id.as_uuid(),
        status_str,
        received_at_val,
        next_version
    )
    .execute(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(err.to_string()))?;

    let lines_summary: Vec<Value> = updated_lines_vec
        .iter()
        .map(|l| {
            json!({
                "product_id": l.product_id.as_uuid(),
                "ordered_quantity_millis": l.ordered_quantity.millis(),
                "received_quantity_millis": l.received_quantity.millis(),
                "remaining_quantity_millis": l.remaining_quantity().millis(),
            })
        })
        .collect();

    let history_metadata = json!({
        "goods_receipt_id": receipt_id,
        "warehouse_id": target_warehouse_id.as_uuid(),
        "delivery_note_ref": cmd.delivery_note_ref,
        "close_remainder": cmd.close_remainder,
        "lines_summary": lines_summary,
    });

    insert_status_history_in_tx(
        tx,
        cmd.id,
        Some(current_status),
        next_status,
        Some(cmd.actor_id),
        cmd.close_remainder_reason.as_deref(),
        Some(history_metadata),
        cmd.now,
    )
    .await?;

    // ADR-0004 (5) : audit_log toujours en dernier avant COMMIT
    let audit_action = if cmd.close_remainder {
        AuditAction::PurchaseOrderReceiveCloseRemainder
    } else {
        AuditAction::PurchaseOrderReceived
    };
    let audit = cmd.request_ctx.build_audit_event(
        Some(cmd.actor_id),
        audit_action,
        AuditResourceType::PurchaseOrder,
        Some(cmd.id.as_uuid()),
        Some(json!({ "status": current_status.as_str(), "version": header.version })),
        Some(json!({
            "status": next_status.as_str(),
            "version": next_version,
            "close_remainder": cmd.close_remainder,
            "close_remainder_reason": cmd.close_remainder_reason,
            "goods_receipt_id": receipt_id,
            "warehouse_id": target_warehouse_id.as_uuid(),
            "lines_summary": lines_summary,
        })),
        cmd.now,
    );
    insert_audit_event_in_tx(tx, &audit).await
}

async fn execute_receive_lines_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    cmd: &ReceivePurchaseOrderCommand,
    target_warehouse_id: WarehouseId,
    sorted_receipt_lines: &[ReceiveLineCommand],
    line_map: &BTreeMap<Uuid, OrderLine>,
    mid_tx_hook: Option<&ReceiveMidTxHook>,
) -> Result<Uuid, AppError> {
    let product_ids: Vec<Uuid> = sorted_receipt_lines
        .iter()
        .map(|l| l.product_id.as_uuid())
        .collect();

    // ADR-0004 (3) : Verrou sur products (ORDER BY id ASC FOR NO KEY UPDATE)
    let locked_products = sqlx::query_as!(
        LockedProductRow,
        r#"
        SELECT id, is_perishable, is_archived, avg_purchase_price_centimes
        FROM products
        WHERE id = ANY($1)
        ORDER BY id ASC
        FOR NO KEY UPDATE
        "#,
        &product_ids
    )
    .fetch_all(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(err.to_string()))?;

    let products_by_id: HashMap<Uuid, LockedProductRow> =
        locked_products.into_iter().map(|p| (p.id, p)).collect();

    // ADR-0004 (4) : Verrou sur stock_levels (ORDER BY product_id ASC, warehouse_id ASC, batch_id ASC NULLS FIRST FOR UPDATE)
    let locked_stock = sqlx::query!(
        r#"
        SELECT
            product_id,
            (quantity * 1000)::BIGINT AS "quantity_millis!"
        FROM stock_levels
        WHERE product_id = ANY($1)
        ORDER BY product_id ASC, warehouse_id ASC, batch_id ASC NULLS FIRST
        FOR UPDATE
        "#,
        &product_ids
    )
    .fetch_all(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(err.to_string()))?;

    let mut global_stock_millis: HashMap<Uuid, i64> = HashMap::new();
    for row in locked_stock {
        let entry = global_stock_millis.entry(row.product_id).or_insert(0);
        *entry = entry
            .checked_add(row.quantity_millis)
            .ok_or_else(|| AppError::Internal("dépassement cumul stock global".to_owned()))?;
    }

    let receipt_id = Uuid::now_v7();
    sqlx::query!(
        r#"
        INSERT INTO goods_receipts (
            id, purchase_order_id, warehouse_id, received_by, delivery_note_ref, notes, received_at
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7)
        "#,
        receipt_id,
        cmd.id.as_uuid(),
        target_warehouse_id.as_uuid(),
        cmd.actor_id.as_uuid(),
        cmd.delivery_note_ref.as_deref(),
        cmd.notes.as_deref(),
        cmd.now
    )
    .execute(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(err.to_string()))?;

    let today = cmd.now.date_naive();
    for (idx, req_line) in sorted_receipt_lines.iter().enumerate() {
        apply_single_receive_line_in_tx(
            tx,
            cmd,
            receipt_id,
            target_warehouse_id,
            req_line,
            &products_by_id,
            line_map,
            &global_stock_millis,
            today,
        )
        .await?;

        // Hook d'injection de panne après la 1re ligne créditée (test rollback atomique)
        if idx == 0
            && let Some(hook) = mid_tx_hook
        {
            hook()?;
        }
    }

    Ok(receipt_id)
}

#[allow(clippy::too_many_arguments)]
async fn apply_single_receive_line_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    cmd: &ReceivePurchaseOrderCommand,
    receipt_id: Uuid,
    target_warehouse_id: WarehouseId,
    req_line: &ReceiveLineCommand,
    products_by_id: &HashMap<Uuid, LockedProductRow>,
    line_map: &BTreeMap<Uuid, OrderLine>,
    global_stock_millis: &HashMap<Uuid, i64>,
    today: NaiveDate,
) -> Result<(), AppError> {
    let pid_uuid = req_line.product_id.as_uuid();
    let prod = products_by_id.get(&pid_uuid).ok_or_else(|| {
        AppError::Internal(format!("produit {pid_uuid} absent après verrouillage"))
    })?;
    if prod.is_archived {
        return Err(AppError::Conflict(
            DomainError::ArchivedProductMovementForbidden(req_line.product_id).to_string(),
        ));
    }

    let order_line = line_map
        .get(&pid_uuid)
        .ok_or_else(|| AppError::Internal(format!("ligne BC absente pour {pid_uuid}")))?;
    let unit_cost = order_line.unit_cost;

    let batch_spec = validate_receipt_batch(
        req_line.product_id,
        prod.is_perishable,
        req_line.batch_number.as_deref(),
        req_line.expiry_date,
        today,
    )
    .map_err(|err| map_batch_domain_error(&err))?;

    let batch_id = if let Some((batch_num, expiry_date)) = batch_spec {
        let bid = upsert_receipt_batch(
            tx,
            req_line.product_id,
            batch_num.as_str(),
            expiry_date,
            req_line.received_quantity.millis(),
            unit_cost.centimes(),
            cmd.now,
        )
        .await?;
        Some(bid)
    } else {
        None
    };

    // Recalcul CUMP (RG-10) basé sur le stock global verrouillé avant crédit
    let current_global_qty =
        Quantity::from_millis(global_stock_millis.get(&pid_uuid).copied().unwrap_or(0))
            .map_err(|err| AppError::Internal(err.to_string()))?;
    let current_cump = Money::from_centimes(prod.avg_purchase_price_centimes)
        .map_err(|err| AppError::Internal(err.to_string()))?;
    let new_cump = recalculate_cump(
        current_global_qty,
        current_cump,
        req_line.received_quantity,
        unit_cost,
    )
    .map_err(|err| AppError::Internal(err.to_string()))?;

    sqlx::query!(
        "UPDATE products SET avg_purchase_price_centimes = $2 WHERE id = $1",
        pid_uuid,
        new_cump.centimes()
    )
    .execute(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(err.to_string()))?;

    credit_stock_and_movement_in_tx(
        tx,
        pid_uuid,
        target_warehouse_id.as_uuid(),
        batch_id,
        req_line.batch_number.as_deref(),
        req_line.expiry_date,
        req_line.received_quantity.millis(),
        unit_cost.centimes(),
        receipt_id,
        cmd.actor_id.as_uuid(),
        cmd.now,
        order_line.id.as_uuid(),
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn credit_stock_and_movement_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    product_id: Uuid,
    warehouse_id: Uuid,
    batch_id: Option<Uuid>,
    batch_number: Option<&str>,
    expiry_date: Option<NaiveDate>,
    received_millis: i64,
    unit_cost_centimes: i64,
    receipt_id: Uuid,
    actor_id: Uuid,
    occurred_at: DateTime<Utc>,
    order_line_id: Uuid,
) -> Result<(), AppError> {
    // Crédit stock_levels (PG 16 UNIQUE NULLS NOT DISTINCT)
    let stock_row = sqlx::query!(
        r#"
        INSERT INTO stock_levels (product_id, warehouse_id, batch_id, quantity)
        VALUES ($1, $2, $3, ($4::BIGINT::NUMERIC / 1000)::NUMERIC(14, 3))
        ON CONFLICT (product_id, warehouse_id, batch_id)
        DO UPDATE SET
            quantity = stock_levels.quantity + EXCLUDED.quantity,
            version = stock_levels.version + 1
        RETURNING (quantity * 1000)::BIGINT AS "balance_after_millis!"
        "#,
        product_id,
        warehouse_id,
        batch_id,
        received_millis
    )
    .fetch_one(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(err.to_string()))?;

    // Écriture immuable dans stock_movements (RG-07)
    let movement_id = sqlx::query_scalar!(
        r#"
        INSERT INTO stock_movements (
            movement_type, quantity, unit_cost_centimes, balance_after,
            product_id, warehouse_id, batch_id, reference_type, reference_id,
            user_id, occurred_at
        )
        VALUES (
            'reception'::movement_type,
            ($1::BIGINT::NUMERIC / 1000)::NUMERIC(14, 3),
            $2,
            ($3::BIGINT::NUMERIC / 1000)::NUMERIC(14, 3),
            $4, $5, $6, 'goods_receipt', $7, $8, $9
        )
        RETURNING id
        "#,
        received_millis,
        unit_cost_centimes,
        stock_row.balance_after_millis,
        product_id,
        warehouse_id,
        batch_id,
        receipt_id,
        actor_id,
        occurred_at
    )
    .fetch_one(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(err.to_string()))?;

    // Mise à jour purchase_order_lines.received_quantity
    sqlx::query!(
        r#"
        UPDATE purchase_order_lines
        SET received_quantity = received_quantity + ($2::BIGINT::NUMERIC / 1000)::NUMERIC(14, 3)
        WHERE id = $1
        "#,
        order_line_id,
        received_millis
    )
    .execute(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(err.to_string()))?;

    // ADR-0004 (6) & AL4 : écriture atomique dans `domain_events_outbox` (avant `audit_log`)
    enqueue_reception_outbox_events_in_tx(
        tx,
        product_id,
        warehouse_id,
        batch_id,
        batch_number,
        expiry_date,
        movement_id,
        received_millis,
        stock_row.balance_after_millis,
        unit_cost_centimes,
        receipt_id,
        actor_id,
        occurred_at,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn enqueue_reception_outbox_events_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    product_id: Uuid,
    warehouse_id: Uuid,
    batch_id: Option<Uuid>,
    batch_number: Option<&str>,
    expiry_date: Option<NaiveDate>,
    movement_id: Uuid,
    received_millis: i64,
    balance_after_millis: i64,
    unit_cost_centimes: i64,
    receipt_id: Uuid,
    actor_id: Uuid,
    occurred_at: DateTime<Utc>,
) -> Result<(), AppError> {
    let mut events = vec![DomainEvent::StockChanged {
        product_id: ProductId::from_uuid(product_id),
        warehouse_id: WarehouseId::from_uuid(warehouse_id),
        batch_id: batch_id.map(BatchId::from_uuid),
        movement_id: StockMovementId::from_uuid(movement_id),
        movement_type: MovementType::Reception,
        signed_quantity_millis: received_millis,
        balance_after_millis,
        reference_type: "goods_receipt".to_owned(),
        reference_id: Some(receipt_id),
        actor_id: UserId::from_uuid(actor_id),
        occurred_at,
    }];

    if let (Some(bid), Some(bnum_str), Some(exp)) = (batch_id, batch_number, expiry_date)
        && let (Ok(bnum), Ok(qty), Ok(cost)) = (
            sunustock_domain::BatchNumber::parse(bnum_str),
            Quantity::from_millis(balance_after_millis),
            Money::from_centimes(unit_cost_centimes),
        )
    {
        let lot = Lot {
            batch_id: BatchId::from_uuid(bid),
            product_id: ProductId::from_uuid(product_id),
            batch_number: bnum,
            expiry_date: Some(exp),
            available_qty: qty,
            unit_cost: cost,
        };
        if let Some(near_evt) = evaluate_lot_near_expiry(
            &lot,
            WarehouseId::from_uuid(warehouse_id),
            dakar_date(occurred_at),
            occurred_at,
        ) {
            events.push(near_evt);
        }
    }

    for evt in &events {
        let payload = serde_json::to_value(evt)
            .map_err(|err| AppError::Internal(format!("sérialisation outbox réception: {err}")))?;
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

async fn upsert_receipt_batch(
    tx: &mut Transaction<'_, Postgres>,
    product_id: ProductId,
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
        product_id.as_uuid(),
        batch_number
    )
    .fetch_optional(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(err.to_string()))?;

    if let Some(row) = existing {
        if row.expiry_date != Some(expiry_date) {
            return Err(AppError::Conflict(format!(
                "le lot '{batch_number}' existe déjà pour le produit {product_id} avec une autre date de péremption"
            )));
        }
        sqlx::query!(
            r#"
            UPDATE product_batches
            SET received_quantity = received_quantity + ($2::BIGINT::NUMERIC / 1000)::NUMERIC(14, 3),
                unit_cost_centimes = $3
            WHERE id = $1
            "#,
            row.id,
            qty_millis,
            unit_cost_centimes
        )
        .execute(&mut **tx)
        .await
        .map_err(|err| AppError::Internal(err.to_string()))?;
        return Ok(row.id);
    }

    let batch_id = Uuid::now_v7();
    sqlx::query!(
        r#"
        INSERT INTO product_batches (
            id, product_id, batch_number, expiry_date, received_quantity, unit_cost_centimes, created_at
        )
        VALUES ($1, $2, $3, $4, ($5::BIGINT::NUMERIC / 1000)::NUMERIC(14, 3), $6, $7)
        "#,
        batch_id,
        product_id.as_uuid(),
        batch_number,
        expiry_date,
        qty_millis,
        unit_cost_centimes,
        now
    )
    .execute(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(err.to_string()))?;

    Ok(batch_id)
}

async fn insert_order_lines_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    po_id: PurchaseOrderId,
    lines: &[NewOrderLineCommand],
) -> Result<(), AppError> {
    for line in lines {
        sqlx::query!(
            r#"
            INSERT INTO purchase_order_lines (
                id, purchase_order_id, product_id, ordered_quantity,
                received_quantity, unit_cost_centimes, vat_rate_bps
            )
            VALUES (
                $1, $2, $3,
                ($4::BIGINT::NUMERIC / 1000)::NUMERIC(14, 3),
                0,
                $5, $6
            )
            "#,
            line.id.as_uuid(),
            po_id.as_uuid(),
            line.product_id.as_uuid(),
            line.ordered_quantity.millis(),
            line.unit_cost.centimes(),
            line.tax_rate.bps()
        )
        .execute(&mut **tx)
        .await
        .map_err(|err| AppError::Internal(err.to_string()))?;
    }
    Ok(())
}

async fn verify_active_supplier(
    tx: &mut Transaction<'_, Postgres>,
    supplier_id: SupplierId,
) -> Result<(), AppError> {
    let row = sqlx::query!(
        r#"SELECT is_active, deleted_at FROM suppliers WHERE id = $1"#,
        supplier_id.as_uuid()
    )
    .fetch_optional(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(err.to_string()))?;

    match row {
        None => Err(AppError::Validation {
            field: "supplier_id",
            message: format!("fournisseur {supplier_id} introuvable"),
        }),
        Some(r) if !r.is_active || r.deleted_at.is_some() => Err(AppError::Conflict(
            DomainError::InactiveSupplier(supplier_id).to_string(),
        )),
        Some(_) => Ok(()),
    }
}

async fn verify_active_warehouse(
    tx: &mut Transaction<'_, Postgres>,
    warehouse_id: WarehouseId,
) -> Result<(), AppError> {
    let row = sqlx::query!(
        r#"SELECT is_active, deleted_at FROM warehouses WHERE id = $1"#,
        warehouse_id.as_uuid()
    )
    .fetch_optional(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(err.to_string()))?;

    match row {
        None => Err(AppError::Validation {
            field: "warehouse_id",
            message: format!("dépôt {warehouse_id} introuvable"),
        }),
        Some(r) if !r.is_active || r.deleted_at.is_some() => Err(AppError::Conflict(format!(
            "le dépôt {warehouse_id} est inactif ou archivé"
        ))),
        Some(_) => Ok(()),
    }
}

async fn verify_orderable_products(
    tx: &mut Transaction<'_, Postgres>,
    lines: &[NewOrderLineCommand],
) -> Result<(), AppError> {
    if lines.is_empty() {
        return Ok(());
    }
    let ids: Vec<Uuid> = lines.iter().map(|l| l.product_id.as_uuid()).collect();
    verify_product_ids_not_archived(tx, &ids).await
}

async fn verify_product_ids_not_archived(
    tx: &mut Transaction<'_, Postgres>,
    product_ids: &[Uuid],
) -> Result<(), AppError> {
    if product_ids.is_empty() {
        return Ok(());
    }
    let rows = sqlx::query!(
        r#"
        SELECT id, is_archived
        FROM products
        WHERE id = ANY($1)
        "#,
        product_ids
    )
    .fetch_all(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(err.to_string()))?;

    let by_id: HashMap<Uuid, bool> = rows.into_iter().map(|r| (r.id, r.is_archived)).collect();
    for &pid in product_ids {
        match by_id.get(&pid) {
            None => {
                return Err(AppError::Validation {
                    field: "lines",
                    message: format!("produit {pid} introuvable"),
                });
            }
            Some(true) => {
                return Err(AppError::Conflict(
                    DomainError::ArchivedProductMovementForbidden(ProductId::from_uuid(pid))
                        .to_string(),
                ));
            }
            Some(false) => {}
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn insert_status_history_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    po_id: PurchaseOrderId,
    from_status: Option<PurchaseOrderStatus>,
    to_status: PurchaseOrderStatus,
    changed_by: Option<UserId>,
    reason: Option<&str>,
    metadata: Option<Value>,
    changed_at: DateTime<Utc>,
) -> Result<(), AppError> {
    let from_str = from_status.map(PurchaseOrderStatus::as_str);
    let to_str = to_status.as_str();
    let actor_uuid = changed_by.map(UserId::as_uuid);

    sqlx::query!(
        r#"
        INSERT INTO purchase_order_status_history (
            id, purchase_order_id, from_status, to_status, changed_by, reason, metadata, changed_at
        )
        VALUES (
            $1, $2,
            $3::TEXT::purchase_order_status,
            $4::TEXT::purchase_order_status,
            $5, $6, $7, $8
        )
        "#,
        Uuid::now_v7(),
        po_id.as_uuid(),
        from_str,
        to_str,
        actor_uuid,
        reason,
        metadata,
        changed_at
    )
    .execute(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(err.to_string()))?;

    Ok(())
}

pub(crate) async fn load_purchase_order_detail(
    conn: &mut PgConnection,
    id: PurchaseOrderId,
) -> Result<Option<PurchaseOrderDto>, AppError> {
    let header = sqlx::query!(
        r#"
        SELECT
            po.id,
            po.order_number,
            po.status::TEXT AS "status!",
            po.version,
            po.supplier_id,
            s.code AS supplier_code,
            s.name AS supplier_name,
            s.phone AS supplier_phone,
            s.address AS supplier_address,
            po.warehouse_id,
            w.code AS warehouse_code,
            w.name AS warehouse_name,
            po.subtotal_centimes,
            po.vat_centimes,
            po.total_centimes,
            po.created_by,
            uc.full_name AS created_by_name,
            po.validated_by,
            uv.full_name AS "validated_by_name?",
            po.validated_at,
            po.received_at,
            po.settled_at,
            po.cancelled_at,
            po.cancellation_reason,
            po.created_at,
            po.updated_at
        FROM purchase_orders po
        INNER JOIN suppliers s ON s.id = po.supplier_id
        INNER JOIN warehouses w ON w.id = po.warehouse_id
        INNER JOIN users uc ON uc.id = po.created_by
        LEFT JOIN users uv ON uv.id = po.validated_by
        WHERE po.id = $1
        "#,
        id.as_uuid()
    )
    .fetch_optional(&mut *conn)
    .await
    .map_err(|err| AppError::Internal(err.to_string()))?;

    let Some(h) = header else {
        return Ok(None);
    };

    let lines = load_po_lines_dto(conn, id).await?;
    let receipts = load_po_receipts_dto(conn, id).await?;

    Ok(Some(PurchaseOrderDto {
        id: h.id,
        order_number: h.order_number,
        status: h.status,
        version: h.version,
        supplier_id: h.supplier_id,
        supplier_code: h.supplier_code,
        supplier_name: h.supplier_name,
        supplier_phone: h.supplier_phone,
        supplier_address: h.supplier_address,
        warehouse_id: h.warehouse_id,
        warehouse_code: h.warehouse_code,
        warehouse_name: h.warehouse_name,
        subtotal_centimes: h.subtotal_centimes,
        vat_centimes: h.vat_centimes,
        total_centimes: h.total_centimes,
        lines,
        receipts,
        created_by: h.created_by,
        created_by_name: h.created_by_name,
        validated_by: h.validated_by,
        validated_by_name: h.validated_by_name,
        validated_at: h.validated_at,
        received_at: h.received_at,
        settled_at: h.settled_at,
        cancelled_at: h.cancelled_at,
        cancellation_reason: h.cancellation_reason,
        created_at: h.created_at,
        updated_at: h.updated_at,
    }))
}

async fn load_po_lines_dto(
    conn: &mut PgConnection,
    id: PurchaseOrderId,
) -> Result<Vec<PurchaseOrderLineDto>, AppError> {
    let line_rows = sqlx::query!(
        r#"
        SELECT
            pol.id,
            pol.product_id,
            p.sku AS product_sku,
            p.name AS product_name,
            p.unit::TEXT AS "product_unit!",
            p.is_perishable,
            (pol.ordered_quantity * 1000)::BIGINT AS "ordered_millis!",
            (pol.received_quantity * 1000)::BIGINT AS "received_millis!",
            pol.unit_cost_centimes,
            pol.vat_rate_bps
        FROM purchase_order_lines pol
        INNER JOIN products p ON p.id = pol.product_id
        WHERE pol.purchase_order_id = $1
        ORDER BY pol.id ASC
        "#,
        id.as_uuid()
    )
    .fetch_all(&mut *conn)
    .await
    .map_err(|err| AppError::Internal(err.to_string()))?;

    let mut lines = Vec::with_capacity(line_rows.len());
    for r in line_rows {
        let domain_line = OrderLine::new(
            PurchaseOrderLineId::from_uuid(r.id),
            ProductId::from_uuid(r.product_id),
            Quantity::from_millis(r.ordered_millis)
                .map_err(|err| AppError::Internal(err.to_string()))?,
            Quantity::from_millis(r.received_millis)
                .map_err(|err| AppError::Internal(err.to_string()))?,
            Money::from_centimes(r.unit_cost_centimes)
                .map_err(|err| AppError::Internal(err.to_string()))?,
            TaxRate::from_bps(r.vat_rate_bps).map_err(|err| AppError::Internal(err.to_string()))?,
        )
        .map_err(|err| AppError::Internal(err.to_string()))?;

        let line_subtotal = domain_line
            .subtotal_ht_centimes()
            .map_err(|err| AppError::Internal(err.to_string()))?;
        let line_vat = domain_line
            .vat_centimes()
            .map_err(|err| AppError::Internal(err.to_string()))?;
        let line_total = domain_line
            .total_ttc_centimes()
            .map_err(|err| AppError::Internal(err.to_string()))?;

        lines.push(PurchaseOrderLineDto {
            id: r.id,
            product_id: r.product_id,
            product_sku: r.product_sku,
            product_name: r.product_name,
            product_unit: r.product_unit,
            is_perishable: r.is_perishable,
            ordered_quantity_millis: r.ordered_millis,
            received_quantity_millis: r.received_millis,
            remaining_quantity_millis: domain_line.remaining_quantity().millis(),
            unit_cost_centimes: r.unit_cost_centimes,
            vat_rate_bps: r.vat_rate_bps,
            line_subtotal_centimes: line_subtotal,
            line_vat_centimes: line_vat,
            line_total_centimes: line_total,
        });
    }
    Ok(lines)
}

async fn load_po_receipts_dto(
    conn: &mut PgConnection,
    id: PurchaseOrderId,
) -> Result<Vec<GoodsReceiptDto>, AppError> {
    let receipt_rows = sqlx::query!(
        r#"
        SELECT
            gr.id,
            gr.purchase_order_id,
            gr.warehouse_id,
            w.name AS warehouse_name,
            gr.received_by,
            u.full_name AS received_by_name,
            gr.delivery_note_ref,
            gr.notes,
            gr.received_at
        FROM goods_receipts gr
        INNER JOIN warehouses w ON w.id = gr.warehouse_id
        INNER JOIN users u ON u.id = gr.received_by
        WHERE gr.purchase_order_id = $1
        ORDER BY gr.received_at ASC, gr.id ASC
        "#,
        id.as_uuid()
    )
    .fetch_all(&mut *conn)
    .await
    .map_err(|err| AppError::Internal(err.to_string()))?;

    Ok(receipt_rows
        .into_iter()
        .map(|r| GoodsReceiptDto {
            id: r.id,
            purchase_order_id: r.purchase_order_id,
            warehouse_id: r.warehouse_id,
            warehouse_name: r.warehouse_name,
            received_by: r.received_by,
            received_by_name: r.received_by_name,
            delivery_note_ref: r.delivery_note_ref,
            notes: r.notes,
            received_at: r.received_at,
        })
        .collect())
}

fn parse_db_status(raw: &str) -> Result<PurchaseOrderStatus, AppError> {
    PurchaseOrderStatus::from_str(raw)
        .map_err(|err| AppError::Internal(format!("statut BC corrompu en base: {err}")))
}

fn ensure_matching_version(order_number: &str, expected: i64, actual: i64) -> Result<(), AppError> {
    if expected != actual {
        return Err(AppError::Conflict(format!(
            "conflit de version sur le bon de commande {order_number} : attendue {expected}, courante {actual}"
        )));
    }
    Ok(())
}

fn build_domain_po(
    header: &LockedPoHeader,
    lines: Vec<OrderLine>,
) -> Result<PurchaseOrder, AppError> {
    let status = parse_db_status(&header.status)?;
    let order_number = PurchaseOrderNumber::parse(&header.order_number)
        .map_err(|err| AppError::Internal(err.to_string()))?;
    let totals = sunustock_domain::PurchaseOrderTotals {
        subtotal_centimes: Money::from_centimes(header.subtotal_centimes)
            .map_err(|err| AppError::Internal(err.to_string()))?,
        vat_centimes: Money::from_centimes(header.vat_centimes)
            .map_err(|err| AppError::Internal(err.to_string()))?,
        total_centimes: Money::from_centimes(header.total_centimes)
            .map_err(|err| AppError::Internal(err.to_string()))?,
    };
    Ok(PurchaseOrder {
        id: PurchaseOrderId::from_uuid(header.id),
        order_number,
        supplier_id: SupplierId::from_uuid(header.supplier_id),
        warehouse_id: WarehouseId::from_uuid(header.warehouse_id),
        status,
        version: header.version,
        totals,
        lines,
        created_by: UserId::from_uuid(header.created_by),
        validated_by: None,
        validated_at: None,
        received_at: None,
        settled_at: None,
        cancelled_at: None,
        cancellation_reason: None,
        created_at: header.created_at,
        updated_at: header.updated_at,
    })
}

fn map_domain_po_error(err: &DomainError) -> AppError {
    match err {
        DomainError::ReasonTooShort { .. } => AppError::Validation {
            field: "reason",
            message: err.to_string(),
        },
        DomainError::EmptyPurchaseOrder => AppError::Validation {
            field: "lines",
            message: err.to_string(),
        },
        _ => AppError::Conflict(err.to_string()),
    }
}

fn map_batch_domain_error(err: &DomainError) -> AppError {
    let field = match err {
        DomainError::MissingBatchForPerishable(_) | DomainError::InvalidBatchNumber(_) => {
            "batch_number"
        }
        DomainError::MissingExpiryForPerishable(_)
        | DomainError::ExpiredBatchNotAllowed { .. }
        | DomainError::UnexpectedExpiryForNonPerishable(_) => "expiry_date",
        _ => "lines",
    };
    AppError::Validation {
        field,
        message: err.to_string(),
    }
}
