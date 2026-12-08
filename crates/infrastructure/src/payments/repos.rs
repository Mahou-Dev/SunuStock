//! Adaptateurs PostgreSQL (`SQLx`) du module **Paiements fournisseurs Wave** (`P13`).
//!
//! Ordre de verrouillage strict conforme à `ADR-0004` :
//! `purchase_orders (FOR NO KEY UPDATE)` → `supplier_payments (ORDER BY id ASC FOR NO KEY UPDATE)`
//! → `payment_status_history` → `wave_webhook_events` → `domain_events_outbox` → `audit_log`
//! (toujours en dernier avant `COMMIT`).

use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use sqlx::{PgPool, Postgres, Transaction};
use std::str::FromStr;
use sunustock_application::{
    AppError, ApplyReconciliationCommand, ApplyReconciliationOutcome, ApplyWaveWebhookCommand,
    ApplyWaveWebhookOutcome, FailGatewayInitiationCommand, FinalizeGatewayInitiationCommand,
    GatewayPaymentStatus, OpenPaymentDisputeCommand, PaymentReconcileSweepSummary,
    PaymentStatusProvider, PurchaseOrderPaymentsSnapshot, ReservePaymentCommand,
    ReservePaymentOutcome, ResolvePaymentDisputeCommand, SupplierPaymentRecord,
    SupplierPaymentRepository, SupplierPaymentService, SupplierPaymentUnitOfWork,
};
use sunustock_domain::{
    AuditAction, AuditEvent, AuditOutcome, AuditResourceType, BoxFuture, DisputeResolutionOutcome,
    DomainError, DomainEvent, PaymentAmount, PaymentId, PaymentIdempotencyKey, PaymentLedgerItem,
    PaymentReference, PaymentState, PaymentStatus, PaymentStatusHistoryEntry, PaymentSubStatus,
    PhoneNumber, PurchaseOrderId, PurchaseOrderPaymentSummary, PurchaseOrderStatus, SupplierId,
    SupplierPayment, UserId, WarehouseId, WavePhoneNumber, ensure_can_initiate_payment,
    ensure_po_ready_for_settlement, is_recent_wave_phone_change,
};
use uuid::Uuid;

use crate::audit_repos::insert_audit_event_in_tx;

// =============================================================================
// PaymentStatusProvider PostgreSQL (remplace UnavailablePaymentStatusProvider)
// =============================================================================

/// Implémentation PostgreSQL de [`PaymentStatusProvider`] (`RG-20`, Amendement 8).
#[derive(Clone)]
pub struct PgPaymentStatusProvider {
    pool: PgPool,
}

impl PgPaymentStatusProvider {
    /// Crée le fournisseur de statut de règlement à partir du pool `SQLx`.
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

impl PaymentStatusProvider for PgPaymentStatusProvider {
    fn is_purchase_order_paid(&self, id: PurchaseOrderId) -> BoxFuture<'_, Result<bool, AppError>> {
        Box::pin(async move {
            let Some(total_centimes) = sqlx::query_scalar!(
                "SELECT total_centimes FROM purchase_orders WHERE id = $1",
                id.as_uuid()
            )
            .fetch_optional(&self.pool)
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?
            else {
                return Ok(false);
            };

            let rows = sqlx::query!(
                r#"
                SELECT
                    amount_centimes,
                    status::TEXT AS "status!",
                    sub_status::TEXT AS "sub_status!"
                FROM supplier_payments
                WHERE purchase_order_id = $1
                "#,
                id.as_uuid()
            )
            .fetch_all(&self.pool)
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;

            let items = rows
                .into_iter()
                .map(|r| parse_ledger_item(r.amount_centimes, &r.status, &r.sub_status))
                .collect::<Result<Vec<_>, _>>()?;

            let summary = PurchaseOrderPaymentSummary::compute(total_centimes, &items)
                .map_err(|err| AppError::Internal(err.to_string()))?;
            Ok(summary.is_fully_settled_for_po)
        })
    }
}

/// Vérification autoritaire **à l'intérieur de la transaction `/settle`** sous verrous `ADR-0004`
/// (`purchase_orders` déjà verrouillé `FOR NO KEY UPDATE`, puis `supplier_payments ORDER BY id ASC`).
///
/// Garantit l'absence totale de course entre `/settle`, les webhooks et `/dispute` (Amendement 8).
pub async fn verify_po_settled_payments_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    purchase_order_id: PurchaseOrderId,
    order_total_centimes: i64,
) -> Result<(), AppError> {
    let rows = sqlx::query!(
        r#"
        SELECT
            amount_centimes,
            status::TEXT AS "status!",
            sub_status::TEXT AS "sub_status!"
        FROM supplier_payments
        WHERE purchase_order_id = $1
        ORDER BY id ASC
        FOR NO KEY UPDATE
        "#,
        purchase_order_id.as_uuid()
    )
    .fetch_all(&mut **tx)
    .await
    .map_err(|err| {
        AppError::Internal(format!(
            "verrouillage supplier_payments pour /settle: {err}"
        ))
    })?;

    let items = rows
        .into_iter()
        .map(|r| parse_ledger_item(r.amount_centimes, &r.status, &r.sub_status))
        .collect::<Result<Vec<_>, _>>()?;

    let summary = PurchaseOrderPaymentSummary::compute(order_total_centimes, &items)
        .map_err(|err| AppError::Internal(err.to_string()))?;

    ensure_po_ready_for_settlement(&summary).map_err(|err| AppError::Conflict(err.to_string()))
}

// =============================================================================
// Repository de lecture (`SupplierPaymentRepository`)
// =============================================================================

/// Dépôt PostgreSQL en lecture des règlements fournisseurs et de leur historique.
#[derive(Clone)]
pub struct PgSupplierPaymentRepository {
    pool: PgPool,
}

impl PgSupplierPaymentRepository {
    /// Crée le dépôt à partir du pool `SQLx`.
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

struct PaymentJoinRow {
    id: Uuid,
    purchase_order_id: Uuid,
    supplier_id: Uuid,
    amount_centimes: i64,
    status: String,
    sub_status: String,
    recipient_phone: String,
    wave_reference: Option<String>,
    wave_checkout_url: Option<String>,
    idempotency_key: Uuid,
    dispute_reason: Option<String>,
    failure_reason: Option<String>,
    resolution_reason: Option<String>,
    version: i64,
    gateway_attempt_locked_until: Option<DateTime<Utc>>,
    initiated_by: Uuid,
    initiated_at: DateTime<Utc>,
    settled_at: Option<DateTime<Utc>>,
    updated_at: DateTime<Utc>,
    order_number: String,
    order_status: String,
    order_total_centimes: i64,
    warehouse_id: Uuid,
    supplier_name: String,
    supplier_wave_phone_changed_at: Option<DateTime<Utc>>,
}

impl TryFrom<PaymentJoinRow> for SupplierPaymentRecord {
    type Error = AppError;

    fn try_from(r: PaymentJoinRow) -> Result<Self, Self::Error> {
        let status = PaymentStatus::from_str(&r.status)
            .map_err(|e| AppError::Internal(format!("payment.status corrompu: {e}")))?;
        let sub_status = PaymentSubStatus::from_str(&r.sub_status)
            .map_err(|e| AppError::Internal(format!("payment.sub_status corrompu: {e}")))?;
        let state = PaymentState::from_parts(status, sub_status)
            .map_err(|e| AppError::Internal(format!("état paiement corrompu: {e}")))?;
        let amount = PaymentAmount::from_centimes(r.amount_centimes)
            .map_err(|e| AppError::Internal(format!("montant paiement corrompu: {e}")))?;
        let wave_reference = r
            .wave_reference
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(PaymentReference::parse)
            .transpose()
            .map_err(|e| AppError::Internal(format!("wave_reference corrompue: {e}")))?;
        let order_status = PurchaseOrderStatus::from_str(&r.order_status)
            .map_err(|e| AppError::Internal(format!("order_status corrompu: {e}")))?;

        Ok(Self {
            payment: SupplierPayment {
                id: PaymentId::from_uuid(r.id),
                purchase_order_id: PurchaseOrderId::from_uuid(r.purchase_order_id),
                supplier_id: SupplierId::from_uuid(r.supplier_id),
                amount,
                state,
                recipient_phone: r.recipient_phone,
                wave_reference,
                wave_checkout_url: r.wave_checkout_url,
                idempotency_key: PaymentIdempotencyKey::from_uuid(r.idempotency_key),
                dispute_reason: r.dispute_reason,
                failure_reason: r.failure_reason,
                resolution_reason: r.resolution_reason,
                version: r.version,
                gateway_attempt_locked_until: r.gateway_attempt_locked_until,
                initiated_by: UserId::from_uuid(r.initiated_by),
                initiated_at: r.initiated_at,
                settled_at: r.settled_at,
                updated_at: r.updated_at,
            },
            order_number: r.order_number,
            order_status,
            order_total_centimes: r.order_total_centimes,
            warehouse_id: WarehouseId::from_uuid(r.warehouse_id),
            supplier_name: r.supplier_name,
            supplier_wave_phone_changed_at: r.supplier_wave_phone_changed_at,
        })
    }
}

impl SupplierPaymentRepository for PgSupplierPaymentRepository {
    fn find_by_id(
        &self,
        id: PaymentId,
    ) -> BoxFuture<'_, Result<Option<SupplierPaymentRecord>, AppError>> {
        Box::pin(async move {
            let row = sqlx::query_as!(
                PaymentJoinRow,
                r#"
                SELECT
                    sp.id,
                    sp.purchase_order_id,
                    sp.supplier_id,
                    sp.amount_centimes,
                    sp.status::TEXT AS "status!",
                    sp.sub_status::TEXT AS "sub_status!",
                    sp.recipient_phone,
                    sp.wave_reference,
                    sp.wave_checkout_url,
                    sp.idempotency_key,
                    sp.dispute_reason,
                    sp.failure_reason,
                    sp.resolution_reason,
                    sp.version,
                    sp.gateway_attempt_locked_until,
                    sp.initiated_by,
                    sp.initiated_at,
                    sp.settled_at,
                    sp.updated_at,
                    po.order_number,
                    po.status::TEXT AS "order_status!",
                    po.total_centimes AS order_total_centimes,
                    po.warehouse_id,
                    s.name AS supplier_name,
                    s.wave_phone_changed_at AS supplier_wave_phone_changed_at
                FROM supplier_payments sp
                JOIN purchase_orders po ON po.id = sp.purchase_order_id
                JOIN suppliers s ON s.id = sp.supplier_id
                WHERE sp.id = $1
                "#,
                id.as_uuid()
            )
            .fetch_optional(&self.pool)
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;

            row.map(SupplierPaymentRecord::try_from).transpose()
        })
    }

    fn find_by_gateway_lookup(
        &self,
        client_reference: Option<PaymentId>,
        wave_reference: Option<&str>,
    ) -> BoxFuture<'_, Result<Option<SupplierPaymentRecord>, AppError>> {
        let wave_ref = wave_reference.map(ToOwned::to_owned);
        Box::pin(async move {
            if let Some(pid) = client_reference
                && let Some(found) = self.find_by_id(pid).await?
            {
                return Ok(Some(found));
            }
            let Some(ref wref) = wave_ref else {
                return Ok(None);
            };
            let row = sqlx::query_as!(
                PaymentJoinRow,
                r#"
                SELECT
                    sp.id,
                    sp.purchase_order_id,
                    sp.supplier_id,
                    sp.amount_centimes,
                    sp.status::TEXT AS "status!",
                    sp.sub_status::TEXT AS "sub_status!",
                    sp.recipient_phone,
                    sp.wave_reference,
                    sp.wave_checkout_url,
                    sp.idempotency_key,
                    sp.dispute_reason,
                    sp.failure_reason,
                    sp.resolution_reason,
                    sp.version,
                    sp.gateway_attempt_locked_until,
                    sp.initiated_by,
                    sp.initiated_at,
                    sp.settled_at,
                    sp.updated_at,
                    po.order_number,
                    po.status::TEXT AS "order_status!",
                    po.total_centimes AS order_total_centimes,
                    po.warehouse_id,
                    s.name AS supplier_name,
                    s.wave_phone_changed_at AS supplier_wave_phone_changed_at
                FROM supplier_payments sp
                JOIN purchase_orders po ON po.id = sp.purchase_order_id
                JOIN suppliers s ON s.id = sp.supplier_id
                WHERE sp.wave_reference = $1
                "#,
                wref
            )
            .fetch_optional(&self.pool)
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;

            row.map(SupplierPaymentRecord::try_from).transpose()
        })
    }

    fn list_for_purchase_order(
        &self,
        purchase_order_id: PurchaseOrderId,
    ) -> BoxFuture<'_, Result<Option<PurchaseOrderPaymentsSnapshot>, AppError>> {
        Box::pin(async move {
            let Some(po) = sqlx::query!(
                r#"
                SELECT
                    id,
                    order_number,
                    status::TEXT AS "status!",
                    total_centimes,
                    warehouse_id
                FROM purchase_orders
                WHERE id = $1
                "#,
                purchase_order_id.as_uuid()
            )
            .fetch_optional(&self.pool)
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?
            else {
                return Ok(None);
            };

            let order_status = PurchaseOrderStatus::from_str(&po.status)
                .map_err(|e| AppError::Internal(format!("order_status corrompu: {e}")))?;

            let rows = sqlx::query_as!(
                PaymentJoinRow,
                r#"
                SELECT
                    sp.id,
                    sp.purchase_order_id,
                    sp.supplier_id,
                    sp.amount_centimes,
                    sp.status::TEXT AS "status!",
                    sp.sub_status::TEXT AS "sub_status!",
                    sp.recipient_phone,
                    sp.wave_reference,
                    sp.wave_checkout_url,
                    sp.idempotency_key,
                    sp.dispute_reason,
                    sp.failure_reason,
                    sp.resolution_reason,
                    sp.version,
                    sp.gateway_attempt_locked_until,
                    sp.initiated_by,
                    sp.initiated_at,
                    sp.settled_at,
                    sp.updated_at,
                    po.order_number,
                    po.status::TEXT AS "order_status!",
                    po.total_centimes AS order_total_centimes,
                    po.warehouse_id,
                    s.name AS supplier_name,
                    s.wave_phone_changed_at AS supplier_wave_phone_changed_at
                FROM supplier_payments sp
                JOIN purchase_orders po ON po.id = sp.purchase_order_id
                JOIN suppliers s ON s.id = sp.supplier_id
                WHERE sp.purchase_order_id = $1
                ORDER BY sp.initiated_at DESC, sp.id DESC
                "#,
                purchase_order_id.as_uuid()
            )
            .fetch_all(&self.pool)
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;

            let payments = rows
                .into_iter()
                .map(SupplierPaymentRecord::try_from)
                .collect::<Result<Vec<_>, _>>()?;

            Ok(Some(PurchaseOrderPaymentsSnapshot {
                purchase_order_id: PurchaseOrderId::from_uuid(po.id),
                order_number: po.order_number,
                order_status,
                order_total_centimes: po.total_centimes,
                warehouse_id: WarehouseId::from_uuid(po.warehouse_id),
                payments,
            }))
        })
    }

    fn list_history(
        &self,
        payment_id: PaymentId,
    ) -> BoxFuture<'_, Result<Vec<PaymentStatusHistoryEntry>, AppError>> {
        Box::pin(async move {
            let rows = sqlx::query!(
                r#"
                SELECT
                    id,
                    payment_id,
                    from_status::TEXT AS from_status,
                    to_status::TEXT AS "to_status!",
                    from_sub_status::TEXT AS from_sub_status,
                    to_sub_status::TEXT AS "to_sub_status!",
                    changed_by,
                    reason,
                    metadata,
                    changed_at
                FROM payment_status_history
                WHERE payment_id = $1
                ORDER BY changed_at ASC, id ASC
                "#,
                payment_id.as_uuid()
            )
            .fetch_all(&self.pool)
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;

            rows.into_iter()
                .map(|r| {
                    let from_status = r
                        .from_status
                        .as_deref()
                        .map(PaymentStatus::from_str)
                        .transpose()
                        .map_err(|e| AppError::Internal(e.to_string()))?;
                    let to_status = PaymentStatus::from_str(&r.to_status)
                        .map_err(|e| AppError::Internal(e.to_string()))?;
                    let from_sub_status = r
                        .from_sub_status
                        .as_deref()
                        .map(PaymentSubStatus::from_str)
                        .transpose()
                        .map_err(|e| AppError::Internal(e.to_string()))?;
                    let to_sub_status = PaymentSubStatus::from_str(&r.to_sub_status)
                        .map_err(|e| AppError::Internal(e.to_string()))?;
                    Ok(PaymentStatusHistoryEntry {
                        id: r.id,
                        payment_id: PaymentId::from_uuid(r.payment_id),
                        from_status,
                        to_status,
                        from_sub_status,
                        to_sub_status,
                        changed_by: r.changed_by.map(UserId::from_uuid),
                        reason: r.reason,
                        metadata: r.metadata,
                        changed_at: r.changed_at,
                    })
                })
                .collect()
        })
    }

    fn list_stale_initiated(
        &self,
        initiated_before: DateTime<Utc>,
        now: DateTime<Utc>,
        limit: usize,
    ) -> BoxFuture<'_, Result<Vec<SupplierPaymentRecord>, AppError>> {
        Box::pin(async move {
            let limit_i64 = i64::try_from(limit.max(1)).unwrap_or(50);
            let rows = sqlx::query_as!(
                PaymentJoinRow,
                r#"
                SELECT
                    sp.id,
                    sp.purchase_order_id,
                    sp.supplier_id,
                    sp.amount_centimes,
                    sp.status::TEXT AS "status!",
                    sp.sub_status::TEXT AS "sub_status!",
                    sp.recipient_phone,
                    sp.wave_reference,
                    sp.wave_checkout_url,
                    sp.idempotency_key,
                    sp.dispute_reason,
                    sp.failure_reason,
                    sp.resolution_reason,
                    sp.version,
                    sp.gateway_attempt_locked_until,
                    sp.initiated_by,
                    sp.initiated_at,
                    sp.settled_at,
                    sp.updated_at,
                    po.order_number,
                    po.status::TEXT AS "order_status!",
                    po.total_centimes AS order_total_centimes,
                    po.warehouse_id,
                    s.name AS supplier_name,
                    s.wave_phone_changed_at AS supplier_wave_phone_changed_at
                FROM supplier_payments sp
                JOIN purchase_orders po ON po.id = sp.purchase_order_id
                JOIN suppliers s ON s.id = sp.supplier_id
                WHERE sp.status = 'pending'::payment_status
                  AND sp.sub_status = 'initiated'::payment_sub_status
                  AND sp.initiated_at <= $1
                  AND (
                      sp.gateway_attempt_locked_until IS NULL
                      OR sp.gateway_attempt_locked_until <= $2
                  )
                ORDER BY sp.initiated_at ASC, sp.id ASC
                LIMIT $3
                "#,
                initiated_before,
                now,
                limit_i64
            )
            .fetch_all(&self.pool)
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;

            rows.into_iter()
                .map(SupplierPaymentRecord::try_from)
                .collect()
        })
    }
}

// =============================================================================
// UnitOfWork transactionnelle (`SupplierPaymentUnitOfWork`) — Ordre ADR-0004
// =============================================================================

/// Unité de travail PostgreSQL du module Paiements fournisseurs.
#[derive(Clone)]
pub struct PgSupplierPaymentUnitOfWork {
    pool: PgPool,
}

impl PgSupplierPaymentUnitOfWork {
    /// Crée l'unité de travail à partir du pool `SQLx`.
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

impl SupplierPaymentUnitOfWork for PgSupplierPaymentUnitOfWork {
    #[allow(clippy::too_many_lines)]
    fn reserve_payment(
        &self,
        cmd: ReservePaymentCommand,
    ) -> BoxFuture<'_, Result<ReservePaymentOutcome, AppError>> {
        Box::pin(async move {
            let mut tx = begin_tx(&self.pool).await?;

            // ADR-0004 (1) : verrouille le bon de commande parent en premier
            let po = lock_po_for_payment(&mut tx, cmd.purchase_order_id).await?;
            let po_status = PurchaseOrderStatus::from_str(&po.status)
                .map_err(|e| AppError::Internal(format!("order_status corrompu: {e}")))?;

            // Charge le fournisseur (numéro Mobile Money exclusivement issu de suppliers.wave_phone)
            let supplier = load_supplier_for_payment(&mut tx, po.supplier_id).await?;
            if !supplier.is_active || supplier.deleted_at.is_some() {
                return Err(AppError::Conflict(
                    DomainError::InactiveSupplier(SupplierId::from_uuid(supplier.id)).to_string(),
                ));
            }
            let parsed_phone = supplier
                .wave_phone
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(PhoneNumber::parse)
                .transpose()
                .map_err(|e| AppError::Validation {
                    field: "wave_phone",
                    message: e.to_string(),
                })?;
            let wave_phone = WavePhoneNumber::from_supplier_wave_phone(parsed_phone.as_ref())
                .map_err(|e| AppError::Validation {
                    field: "wave_phone",
                    message: e.to_string(),
                })?;

            // ADR-0004 (2) : verrouille tous les règlements du BC par ordre déterministe d'ID
            let existing_rows = lock_po_payments_in_tx(&mut tx, cmd.purchase_order_id).await?;

            // Vérification d'idempotence scopée (purchase_order_id, idempotency_key) — Amendement 11
            if let Some(found) = existing_rows
                .iter()
                .find(|r| r.idempotency_key == cmd.idempotency_key.as_uuid())
            {
                if found.amount_centimes != cmd.amount.centimes() {
                    return Err(AppError::Conflict(
                        "clé d'idempotence déjà utilisée sur ce bon de commande avec un montant différent"
                            .to_owned(),
                    ));
                }
                let found_sub = PaymentSubStatus::from_str(&found.sub_status)
                    .map_err(|e| AppError::Internal(e.to_string()))?;

                if found.wave_reference.is_some() || found_sub != PaymentSubStatus::Initiated {
                    let record =
                        load_payment_record_in_tx(&mut tx, PaymentId::from_uuid(found.id)).await?;
                    commit_tx(tx).await?;
                    return Ok(ReservePaymentOutcome::ReplayExisting { record });
                }

                // Amendement 7 : retry concurrent alors que le premier appel Wave est encore en vol -> 409
                if found
                    .gateway_attempt_locked_until
                    .is_some_and(|until| until > cmd.now)
                {
                    return Err(AppError::Conflict(
                        "une tentative d'initiation avec cette Idempotency-Key est déjà en cours auprès de la passerelle Wave"
                            .to_owned(),
                    ));
                }

                // Bail expiré ou libéré après timeout : reprend la même réservation sans créer de doublon !
                sqlx::query!(
                    r#"
                    UPDATE supplier_payments
                    SET gateway_attempt_locked_until = $2,
                        version = version + 1
                    WHERE id = $1
                    "#,
                    found.id,
                    cmd.lease_until
                )
                .execute(&mut *tx)
                .await
                .map_err(|err| AppError::Internal(err.to_string()))?;

                let record =
                    load_payment_record_in_tx(&mut tx, PaymentId::from_uuid(found.id)).await?;
                let recent_flag = is_recent_wave_phone_change(
                    supplier.wave_phone_changed_at,
                    record.payment.initiated_at,
                );
                commit_tx(tx).await?;
                return Ok(ReservePaymentOutcome::ReservedForGateway {
                    record,
                    recent_phone_change_flagged: recent_flag,
                });
            }

            // Vérifications métier pures (BC `received`, pas de litige ouvert, somme <= total TTC)
            let ledger = existing_rows
                .iter()
                .map(|r| parse_ledger_item(r.amount_centimes, &r.status, &r.sub_status))
                .collect::<Result<Vec<_>, _>>()?;
            let summary = PurchaseOrderPaymentSummary::compute(po.total_centimes, &ledger)
                .map_err(|e| AppError::Internal(e.to_string()))?;
            ensure_can_initiate_payment(po_status, &summary, cmd.amount)
                .map_err(|e| AppError::Conflict(e.to_string()))?;

            let payment_id = PaymentId::new();
            let recent_phone_change_flagged =
                is_recent_wave_phone_change(supplier.wave_phone_changed_at, cmd.now);

            sqlx::query!(
                r#"
                INSERT INTO supplier_payments (
                    id, purchase_order_id, supplier_id, amount_centimes,
                    status, sub_status, recipient_phone, idempotency_key,
                    version, gateway_attempt_locked_until, initiated_by, initiated_at, updated_at
                )
                VALUES (
                    $1, $2, $3, $4,
                    'pending'::payment_status, 'initiated'::payment_sub_status, $5, $6,
                    1, $7, $8, $9, $9
                )
                "#,
                payment_id.as_uuid(),
                cmd.purchase_order_id.as_uuid(),
                supplier.id,
                cmd.amount.centimes(),
                wave_phone.as_str(),
                cmd.idempotency_key.as_uuid(),
                cmd.lease_until,
                cmd.actor_id.as_uuid(),
                cmd.now
            )
            .execute(&mut *tx)
            .await
            .map_err(|err| AppError::Internal(format!("insertion supplier_payments: {err}")))?;

            insert_payment_history_in_tx(
                &mut tx,
                payment_id,
                None,
                PaymentStatus::Pending,
                None,
                PaymentSubStatus::Initiated,
                Some(cmd.actor_id),
                Some("Initiation règlement fournisseur Wave"),
                Some(&json!({
                    "recipient_phone": wave_phone.as_str(),
                    "simulated": cmd.simulated,
                    "recent_phone_change_flagged": recent_phone_change_flagged,
                })),
                cmd.now,
            )
            .await?;

            // Amendement 4 : alerte sécurité Admin si wave_phone modifié il y a moins de 24 h
            if recent_phone_change_flagged {
                let sec_evt = DomainEvent::SupplierPaymentSecurityAlert {
                    payment_id: Some(payment_id),
                    purchase_order_id: Some(cmd.purchase_order_id),
                    alert_code: "recent_wave_phone_change".to_owned(),
                    summary: format!(
                        "Paiement {} de {} FCFA initié sur {} moins de 24 h après modification du numéro Wave du fournisseur {} ({})",
                        payment_id,
                        cmd.amount.fcfa(),
                        po.order_number,
                        supplier.name,
                        wave_phone.as_str()
                    ),
                    occurred_at: cmd.now,
                };
                insert_domain_event_in_tx(&mut tx, &sec_evt).await?;
            }

            let audit = cmd.request_ctx.build_audit_event(
                Some(cmd.actor_id),
                AuditAction::PaymentInitiated,
                AuditResourceType::SupplierPayment,
                Some(payment_id.as_uuid()),
                None,
                Some(json!({
                    "purchase_order_id": cmd.purchase_order_id.as_uuid(),
                    "order_number": po.order_number,
                    "supplier_id": supplier.id,
                    "amount_centimes": cmd.amount.centimes(),
                    "recipient_phone": wave_phone.as_str(),
                    "status": "pending",
                    "sub_status": "initiated",
                    "idempotency_key": cmd.idempotency_key.as_uuid(),
                    "simulated": cmd.simulated,
                    "recent_phone_change_flagged": recent_phone_change_flagged,
                })),
                cmd.now,
            );
            insert_audit_event_in_tx(&mut tx, &audit).await?;

            let record = load_payment_record_in_tx(&mut tx, payment_id).await?;
            commit_tx(tx).await?;
            Ok(ReservePaymentOutcome::ReservedForGateway {
                record,
                recent_phone_change_flagged,
            })
        })
    }

    #[allow(clippy::too_many_lines)]
    fn finalize_gateway_initiation(
        &self,
        cmd: FinalizeGatewayInitiationCommand,
    ) -> BoxFuture<'_, Result<SupplierPaymentRecord, AppError>> {
        Box::pin(async move {
            let mut tx = begin_tx(&self.pool).await?;
            let po = lock_po_for_payment(&mut tx, cmd.purchase_order_id).await?;
            let cur =
                lock_single_payment_in_tx(&mut tx, cmd.purchase_order_id, cmd.payment_id).await?;
            let current_state = cur.state()?;

            // Amendement 14 : un webhook précoce a déjà fait évoluer le paiement pendant Phase 2 ->
            // NE JAMAIS écraser `paid`/`failed`/`dispute` ! Rattacher uniquement la référence si absente.
            if current_state.sub_status() != PaymentSubStatus::Initiated {
                sqlx::query!(
                    r#"
                    UPDATE supplier_payments
                    SET wave_reference = COALESCE(wave_reference, $2),
                        wave_checkout_url = COALESCE(wave_checkout_url, $3),
                        gateway_attempt_locked_until = NULL,
                        version = version + 1
                    WHERE id = $1
                    "#,
                    cmd.payment_id.as_uuid(),
                    cmd.response.wave_reference.as_str(),
                    cmd.response.checkout_url.as_deref()
                )
                .execute(&mut *tx)
                .await
                .map_err(|err| AppError::Internal(err.to_string()))?;

                let record = load_payment_record_in_tx(&mut tx, cmd.payment_id).await?;
                commit_tx(tx).await?;
                return Ok(record);
            }

            let supplier = load_supplier_for_payment(&mut tx, po.supplier_id).await?;

            match cmd.response.status {
                GatewayPaymentStatus::Processing | GatewayPaymentStatus::NotFound => {
                    sqlx::query!(
                        r#"
                        UPDATE supplier_payments
                        SET wave_reference = COALESCE(wave_reference, $2),
                            wave_checkout_url = COALESCE(wave_checkout_url, $3),
                            gateway_attempt_locked_until = NULL,
                            version = version + 1
                        WHERE id = $1
                        "#,
                        cmd.payment_id.as_uuid(),
                        cmd.response.wave_reference.as_str(),
                        cmd.response.checkout_url.as_deref()
                    )
                    .execute(&mut *tx)
                    .await
                    .map_err(|err| AppError::Internal(err.to_string()))?;
                }
                GatewayPaymentStatus::Succeeded => {
                    let next = current_state
                        .confirm()
                        .map_err(|e| AppError::Conflict(e.to_string()))?;
                    sqlx::query!(
                        r#"
                        UPDATE supplier_payments
                        SET status = $2::TEXT::payment_status,
                            sub_status = $3::TEXT::payment_sub_status,
                            wave_reference = COALESCE(wave_reference, $4),
                            wave_checkout_url = COALESCE(wave_checkout_url, $5),
                            settled_at = COALESCE(settled_at, $6),
                            gateway_attempt_locked_until = NULL,
                            version = version + 1
                        WHERE id = $1
                        "#,
                        cmd.payment_id.as_uuid(),
                        next.status().as_str(),
                        next.sub_status().as_str(),
                        cmd.response.wave_reference.as_str(),
                        cmd.response.checkout_url.as_deref(),
                        cmd.now
                    )
                    .execute(&mut *tx)
                    .await
                    .map_err(|err| AppError::Internal(err.to_string()))?;

                    insert_payment_history_in_tx(
                        &mut tx,
                        cmd.payment_id,
                        Some(current_state.status()),
                        next.status(),
                        Some(current_state.sub_status()),
                        next.sub_status(),
                        Some(cmd.actor_id),
                        Some("Confirmation synchrone passerelle Wave"),
                        Some(&json!({
                            "wave_reference": cmd.response.wave_reference.as_str(),
                            "simulated": cmd.simulated,
                        })),
                        cmd.now,
                    )
                    .await?;

                    insert_domain_event_in_tx(
                        &mut tx,
                        &DomainEvent::SupplierPaymentConfirmed {
                            payment_id: cmd.payment_id,
                            purchase_order_id: cmd.purchase_order_id,
                            order_number: po.order_number.clone(),
                            supplier_name: supplier.name.clone(),
                            amount_centimes: cur.amount_centimes,
                            wave_reference: Some(cmd.response.wave_reference.as_str().to_owned()),
                            simulated: cmd.simulated,
                            occurred_at: cmd.now,
                        },
                    )
                    .await?;

                    let audit = cmd.request_ctx.build_audit_event(
                        Some(cmd.actor_id),
                        AuditAction::PaymentConfirmed,
                        AuditResourceType::SupplierPayment,
                        Some(cmd.payment_id.as_uuid()),
                        Some(json!({ "status": "pending", "sub_status": "initiated" })),
                        Some(json!({
                            "status": "paid",
                            "sub_status": "succeeded",
                            "wave_reference": cmd.response.wave_reference.as_str(),
                            "simulated": cmd.simulated,
                        })),
                        cmd.now,
                    );
                    insert_audit_event_in_tx(&mut tx, &audit).await?;
                }
                GatewayPaymentStatus::Failed { reason } => {
                    apply_failure_transition_in_tx(
                        &mut tx,
                        &po,
                        &supplier.name,
                        &cur,
                        current_state,
                        Some(cmd.response.wave_reference.as_str()),
                        &reason,
                        Some(cmd.actor_id),
                        cmd.simulated,
                        cmd.now,
                        &cmd.request_ctx,
                    )
                    .await?;
                }
            }

            let record = load_payment_record_in_tx(&mut tx, cmd.payment_id).await?;
            commit_tx(tx).await?;
            Ok(record)
        })
    }

    fn fail_gateway_initiation(
        &self,
        cmd: FailGatewayInitiationCommand,
    ) -> BoxFuture<'_, Result<SupplierPaymentRecord, AppError>> {
        Box::pin(async move {
            let mut tx = begin_tx(&self.pool).await?;
            let po = lock_po_for_payment(&mut tx, cmd.purchase_order_id).await?;
            let cur =
                lock_single_payment_in_tx(&mut tx, cmd.purchase_order_id, cmd.payment_id).await?;
            let current_state = cur.state()?;

            if current_state.sub_status() == PaymentSubStatus::Initiated {
                let supplier = load_supplier_for_payment(&mut tx, po.supplier_id).await?;
                apply_failure_transition_in_tx(
                    &mut tx,
                    &po,
                    &supplier.name,
                    &cur,
                    current_state,
                    None,
                    &cmd.reason,
                    Some(cmd.actor_id),
                    cmd.simulated,
                    cmd.now,
                    &cmd.request_ctx,
                )
                .await?;
            }

            let record = load_payment_record_in_tx(&mut tx, cmd.payment_id).await?;
            commit_tx(tx).await?;
            Ok(record)
        })
    }

    fn release_gateway_attempt_lease(
        &self,
        purchase_order_id: PurchaseOrderId,
        payment_id: PaymentId,
        _now: DateTime<Utc>,
    ) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            let mut tx = begin_tx(&self.pool).await?;
            let _po = lock_po_for_payment(&mut tx, purchase_order_id).await?;
            let _cur = lock_single_payment_in_tx(&mut tx, purchase_order_id, payment_id).await?;
            sqlx::query!(
                r#"
                UPDATE supplier_payments
                SET gateway_attempt_locked_until = NULL
                WHERE id = $1
                "#,
                payment_id.as_uuid()
            )
            .execute(&mut *tx)
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;
            commit_tx(tx).await
        })
    }

    fn apply_wave_webhook(
        &self,
        cmd: ApplyWaveWebhookCommand,
    ) -> BoxFuture<'_, Result<ApplyWaveWebhookOutcome, AppError>> {
        Box::pin(async move {
            let mut tx = begin_tx(&self.pool).await?;

            // ADR-0004 (1 -> 2) : purchase_orders AVANT supplier_payments
            let po = lock_po_for_payment(&mut tx, cmd.purchase_order_id).await?;
            let cur =
                lock_single_payment_in_tx(&mut tx, cmd.purchase_order_id, cmd.payment_id).await?;

            // 1. Déduplication par event_id
            let already_seen = sqlx::query_scalar!(
                "SELECT EXISTS (SELECT 1 FROM wave_webhook_events WHERE event_id = $1) AS \"exists!\"",
                &cmd.event.event_id
            )
            .fetch_one(&mut *tx)
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;

            if already_seen {
                let audit = cmd.request_ctx.build_audit_event(
                    None,
                    AuditAction::PaymentWebhookReceived,
                    AuditResourceType::Webhook,
                    Some(cmd.payment_id.as_uuid()),
                    None,
                    Some(json!({
                        "event_id": cmd.event.event_id,
                        "event_type": cmd.event.event_type,
                        "payload_sha256": cmd.event.payload_sha256,
                        "resolution": "duplicate_event_id",
                    })),
                    cmd.now,
                );
                insert_audit_event_in_tx(&mut tx, &audit).await?;
                commit_tx(tx).await?;
                return Ok(ApplyWaveWebhookOutcome::DuplicateIgnored);
            }

            // 2. Vérification de cohérence montant / devise / wave_reference (Amendement 5)
            if let Some(mismatch_reason) = detect_webhook_mismatch(&cur, &cmd.event) {
                let sec_evt = DomainEvent::SupplierPaymentSecurityAlert {
                    payment_id: Some(cmd.payment_id),
                    purchase_order_id: Some(cmd.purchase_order_id),
                    alert_code: "webhook_mismatch".to_owned(),
                    summary: format!(
                        "Incohérence webhook Wave sur {} (BC {}) : {}",
                        cmd.payment_id, po.order_number, mismatch_reason
                    ),
                    occurred_at: cmd.now,
                };
                insert_domain_event_in_tx(&mut tx, &sec_evt).await?;

                let audit = cmd.request_ctx.build_audit_event(
                    None,
                    AuditAction::PaymentSecurityAnomaly,
                    AuditResourceType::SupplierPayment,
                    Some(cmd.payment_id.as_uuid()),
                    Some(json!({
                        "amount_centimes": cur.amount_centimes,
                        "wave_reference": cur.wave_reference,
                        "status": cur.status,
                        "sub_status": cur.sub_status,
                    })),
                    Some(json!({
                        "event_id": cmd.event.event_id,
                        "payload_sha256": cmd.event.payload_sha256,
                        "incoming_amount_centimes": cmd.event.amount_centimes,
                        "incoming_currency": cmd.event.currency,
                        "incoming_wave_reference": cmd.event.wave_reference,
                        "reason": mismatch_reason,
                    })),
                    cmd.now,
                );
                insert_audit_event_in_tx(&mut tx, &audit).await?;
                // COMMIT obligatoire pour persister l'alerte sécurité et l'audit sans modifier le paiement !
                commit_tx(tx).await?;
                return Ok(ApplyWaveWebhookOutcome::SecurityMismatchRejected);
            }

            // 3. Enregistrement idempotent de l'événement dans wave_webhook_events
            let inserted = sqlx::query_scalar!(
                r#"
                INSERT INTO wave_webhook_events (
                    event_id, payment_id, event_type, payload_sha256, signature_timestamp, processed_at
                )
                VALUES ($1, $2, $3, $4, $5, $6)
                ON CONFLICT (event_id) DO NOTHING
                RETURNING event_id
                "#,
                &cmd.event.event_id,
                cmd.payment_id.as_uuid(),
                &cmd.event.event_type,
                &cmd.event.payload_sha256,
                cmd.event.signature_timestamp,
                cmd.now
            )
            .fetch_optional(&mut *tx)
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;

            if inserted.is_none() {
                commit_tx(tx).await?;
                return Ok(ApplyWaveWebhookOutcome::DuplicateIgnored);
            }

            let outcome = apply_verified_webhook_transition_in_tx(&mut tx, &po, &cur, &cmd).await?;
            commit_tx(tx).await?;
            Ok(outcome)
        })
    }

    fn record_standalone_audit(&self, event: AuditEvent) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            let mut tx = begin_tx(&self.pool).await?;
            insert_audit_event_in_tx(&mut tx, &event).await?;
            commit_tx(tx).await
        })
    }

    fn open_dispute(
        &self,
        cmd: OpenPaymentDisputeCommand,
    ) -> BoxFuture<'_, Result<SupplierPaymentRecord, AppError>> {
        Box::pin(async move {
            let mut tx = begin_tx(&self.pool).await?;
            let po = lock_po_for_payment(&mut tx, cmd.purchase_order_id).await?;
            let po_status = PurchaseOrderStatus::from_str(&po.status)
                .map_err(|e| AppError::Internal(e.to_string()))?;
            let cur =
                lock_single_payment_in_tx(&mut tx, cmd.purchase_order_id, cmd.payment_id).await?;
            let current_state = cur.state()?;

            // Amendement 9 : refuse 409 si BC déjà `settled` ou transition illégale
            let next = current_state
                .open_dispute(po_status)
                .map_err(|e| AppError::Conflict(e.to_string()))?;

            sqlx::query!(
                r#"
                UPDATE supplier_payments
                SET status = $2::TEXT::payment_status,
                    sub_status = $3::TEXT::payment_sub_status,
                    dispute_reason = $4,
                    gateway_attempt_locked_until = NULL,
                    version = version + 1
                WHERE id = $1
                "#,
                cmd.payment_id.as_uuid(),
                next.status().as_str(),
                next.sub_status().as_str(),
                cmd.reason.as_str()
            )
            .execute(&mut *tx)
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;

            insert_payment_history_in_tx(
                &mut tx,
                cmd.payment_id,
                Some(current_state.status()),
                next.status(),
                Some(current_state.sub_status()),
                next.sub_status(),
                Some(cmd.actor_id),
                Some(cmd.reason.as_str()),
                None,
                cmd.now,
            )
            .await?;

            let supplier = load_supplier_for_payment(&mut tx, po.supplier_id).await?;
            insert_domain_event_in_tx(
                &mut tx,
                &DomainEvent::SupplierPaymentDisputed {
                    payment_id: cmd.payment_id,
                    purchase_order_id: cmd.purchase_order_id,
                    order_number: po.order_number.clone(),
                    supplier_name: supplier.name,
                    amount_centimes: cur.amount_centimes,
                    reason: cmd.reason.as_str().to_owned(),
                    occurred_at: cmd.now,
                },
            )
            .await?;

            let audit = cmd.request_ctx.build_audit_event(
                Some(cmd.actor_id),
                AuditAction::PaymentDisputed,
                AuditResourceType::SupplierPayment,
                Some(cmd.payment_id.as_uuid()),
                Some(json!({
                    "status": current_state.status().as_str(),
                    "sub_status": current_state.sub_status().as_str(),
                })),
                Some(json!({
                    "status": next.status().as_str(),
                    "sub_status": next.sub_status().as_str(),
                    "dispute_reason": cmd.reason.as_str(),
                })),
                cmd.now,
            );
            insert_audit_event_in_tx(&mut tx, &audit).await?;

            let record = load_payment_record_in_tx(&mut tx, cmd.payment_id).await?;
            commit_tx(tx).await?;
            Ok(record)
        })
    }

    fn resolve_dispute(
        &self,
        cmd: ResolvePaymentDisputeCommand,
    ) -> BoxFuture<'_, Result<SupplierPaymentRecord, AppError>> {
        Box::pin(async move {
            let mut tx = begin_tx(&self.pool).await?;
            let po = lock_po_for_payment(&mut tx, cmd.purchase_order_id).await?;
            let cur =
                lock_single_payment_in_tx(&mut tx, cmd.purchase_order_id, cmd.payment_id).await?;
            let current_state = cur.state()?;

            let next = current_state
                .resolve_dispute(cmd.outcome)
                .map_err(|e| AppError::Conflict(e.to_string()))?;

            let settled_at_opt = match cmd.outcome {
                DisputeResolutionOutcome::PaySupplier => Some(cmd.now),
                DisputeResolutionOutcome::RefundCancel => None,
            };

            sqlx::query!(
                r#"
                UPDATE supplier_payments
                SET status = $2::TEXT::payment_status,
                    sub_status = $3::TEXT::payment_sub_status,
                    resolution_reason = $4,
                    settled_at = CASE
                        WHEN $5::TIMESTAMPTZ IS NOT NULL THEN COALESCE(settled_at, $5)
                        ELSE NULL
                    END,
                    version = version + 1
                WHERE id = $1
                "#,
                cmd.payment_id.as_uuid(),
                next.status().as_str(),
                next.sub_status().as_str(),
                cmd.reason.as_str(),
                settled_at_opt
            )
            .execute(&mut *tx)
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;

            insert_payment_history_in_tx(
                &mut tx,
                cmd.payment_id,
                Some(current_state.status()),
                next.status(),
                Some(current_state.sub_status()),
                next.sub_status(),
                Some(cmd.actor_id),
                Some(cmd.reason.as_str()),
                Some(&json!({ "outcome": cmd.outcome.as_str() })),
                cmd.now,
            )
            .await?;

            if cmd.outcome == DisputeResolutionOutcome::PaySupplier {
                let supplier = load_supplier_for_payment(&mut tx, po.supplier_id).await?;
                insert_domain_event_in_tx(
                    &mut tx,
                    &DomainEvent::SupplierPaymentConfirmed {
                        payment_id: cmd.payment_id,
                        purchase_order_id: cmd.purchase_order_id,
                        order_number: po.order_number.clone(),
                        supplier_name: supplier.name,
                        amount_centimes: cur.amount_centimes,
                        wave_reference: cur.wave_reference.clone(),
                        simulated: cmd.simulated,
                        occurred_at: cmd.now,
                    },
                )
                .await?;
            }

            let audit = cmd.request_ctx.build_audit_event(
                Some(cmd.actor_id),
                AuditAction::PaymentDisputeResolved,
                AuditResourceType::SupplierPayment,
                Some(cmd.payment_id.as_uuid()),
                Some(json!({
                    "status": current_state.status().as_str(),
                    "sub_status": current_state.sub_status().as_str(),
                })),
                Some(json!({
                    "status": next.status().as_str(),
                    "sub_status": next.sub_status().as_str(),
                    "outcome": cmd.outcome.as_str(),
                    "resolution_reason": cmd.reason.as_str(),
                })),
                cmd.now,
            );
            insert_audit_event_in_tx(&mut tx, &audit).await?;

            let record = load_payment_record_in_tx(&mut tx, cmd.payment_id).await?;
            commit_tx(tx).await?;
            Ok(record)
        })
    }

    #[allow(clippy::too_many_lines)]
    fn apply_reconciliation(
        &self,
        cmd: ApplyReconciliationCommand,
    ) -> BoxFuture<'_, Result<ApplyReconciliationOutcome, AppError>> {
        Box::pin(async move {
            let mut tx = begin_tx(&self.pool).await?;
            let po = lock_po_for_payment(&mut tx, cmd.purchase_order_id).await?;
            let cur =
                lock_single_payment_in_tx(&mut tx, cmd.purchase_order_id, cmd.payment_id).await?;
            let current_state = cur.state()?;

            if current_state.sub_status() != PaymentSubStatus::Initiated {
                let record = load_payment_record_in_tx(&mut tx, cmd.payment_id).await?;
                commit_tx(tx).await?;
                return Ok(ApplyReconciliationOutcome {
                    record,
                    changed: false,
                });
            }

            let supplier = load_supplier_for_payment(&mut tx, po.supplier_id).await?;
            let incoming_ref = cmd
                .report
                .wave_reference
                .as_ref()
                .map(PaymentReference::as_str);
            let mut changed = false;

            match cmd.report.status {
                GatewayPaymentStatus::Succeeded => {
                    let next = current_state
                        .confirm()
                        .map_err(|e| AppError::Conflict(e.to_string()))?;
                    sqlx::query!(
                        r#"
                        UPDATE supplier_payments
                        SET status = $2::TEXT::payment_status,
                            sub_status = $3::TEXT::payment_sub_status,
                            wave_reference = COALESCE(wave_reference, $4),
                            settled_at = COALESCE(settled_at, $5),
                            gateway_attempt_locked_until = NULL,
                            version = version + 1
                        WHERE id = $1
                        "#,
                        cmd.payment_id.as_uuid(),
                        next.status().as_str(),
                        next.sub_status().as_str(),
                        incoming_ref,
                        cmd.now
                    )
                    .execute(&mut *tx)
                    .await
                    .map_err(|err| AppError::Internal(err.to_string()))?;

                    insert_payment_history_in_tx(
                        &mut tx,
                        cmd.payment_id,
                        Some(current_state.status()),
                        next.status(),
                        Some(current_state.sub_status()),
                        next.sub_status(),
                        cmd.actor_id,
                        Some("Confirmation par réconciliation passerelle Wave"),
                        Some(
                            &json!({ "wave_reference": incoming_ref, "simulated": cmd.simulated }),
                        ),
                        cmd.now,
                    )
                    .await?;

                    insert_domain_event_in_tx(
                        &mut tx,
                        &DomainEvent::SupplierPaymentConfirmed {
                            payment_id: cmd.payment_id,
                            purchase_order_id: cmd.purchase_order_id,
                            order_number: po.order_number.clone(),
                            supplier_name: supplier.name,
                            amount_centimes: cur.amount_centimes,
                            wave_reference: incoming_ref
                                .map(ToOwned::to_owned)
                                .or_else(|| cur.wave_reference.clone()),
                            simulated: cmd.simulated,
                            occurred_at: cmd.now,
                        },
                    )
                    .await?;

                    let audit = cmd.request_ctx.build_audit_event(
                        cmd.actor_id,
                        AuditAction::PaymentReconciled,
                        AuditResourceType::SupplierPayment,
                        Some(cmd.payment_id.as_uuid()),
                        Some(json!({ "status": "pending", "sub_status": "initiated" })),
                        Some(json!({
                            "status": "paid",
                            "sub_status": "succeeded",
                            "wave_reference": incoming_ref.or(cur.wave_reference.as_deref()),
                            "simulated": cmd.simulated,
                        })),
                        cmd.now,
                    );
                    insert_audit_event_in_tx(&mut tx, &audit).await?;
                    changed = true;
                }
                GatewayPaymentStatus::Failed { reason } => {
                    let next = current_state
                        .fail()
                        .map_err(|e| AppError::Conflict(e.to_string()))?;
                    sqlx::query!(
                        r#"
                        UPDATE supplier_payments
                        SET status = $2::TEXT::payment_status,
                            sub_status = $3::TEXT::payment_sub_status,
                            wave_reference = COALESCE(wave_reference, $4),
                            failure_reason = $5,
                            gateway_attempt_locked_until = NULL,
                            version = version + 1
                        WHERE id = $1
                        "#,
                        cmd.payment_id.as_uuid(),
                        next.status().as_str(),
                        next.sub_status().as_str(),
                        incoming_ref,
                        &reason
                    )
                    .execute(&mut *tx)
                    .await
                    .map_err(|err| AppError::Internal(err.to_string()))?;

                    insert_payment_history_in_tx(
                        &mut tx,
                        cmd.payment_id,
                        Some(current_state.status()),
                        next.status(),
                        Some(current_state.sub_status()),
                        next.sub_status(),
                        cmd.actor_id,
                        Some(&reason),
                        Some(&json!({ "source": "reconciliation", "simulated": cmd.simulated })),
                        cmd.now,
                    )
                    .await?;

                    insert_domain_event_in_tx(
                        &mut tx,
                        &DomainEvent::SupplierPaymentFailed {
                            payment_id: cmd.payment_id,
                            purchase_order_id: cmd.purchase_order_id,
                            order_number: po.order_number.clone(),
                            supplier_name: supplier.name,
                            amount_centimes: cur.amount_centimes,
                            reason: reason.clone(),
                            simulated: cmd.simulated,
                            occurred_at: cmd.now,
                        },
                    )
                    .await?;

                    let audit = cmd.request_ctx.build_audit_event(
                        cmd.actor_id,
                        AuditAction::PaymentReconciled,
                        AuditResourceType::SupplierPayment,
                        Some(cmd.payment_id.as_uuid()),
                        Some(json!({ "status": "pending", "sub_status": "initiated" })),
                        Some(json!({
                            "status": "pending",
                            "sub_status": "failed",
                            "failure_reason": reason,
                            "simulated": cmd.simulated,
                        })),
                        cmd.now,
                    );
                    insert_audit_event_in_tx(&mut tx, &audit).await?;
                    changed = true;
                }
                GatewayPaymentStatus::Processing => {
                    // Orphelin découvert côté Wave encore en cours : rattache la wave_reference !
                    if cur.wave_reference.is_none()
                        && let Some(discovered_ref) = incoming_ref
                    {
                        sqlx::query!(
                            r#"
                            UPDATE supplier_payments
                            SET wave_reference = $2,
                                gateway_attempt_locked_until = NULL,
                                version = version + 1
                            WHERE id = $1
                            "#,
                            cmd.payment_id.as_uuid(),
                            discovered_ref
                        )
                        .execute(&mut *tx)
                        .await
                        .map_err(|err| AppError::Internal(err.to_string()))?;

                        let audit = cmd.request_ctx.build_audit_event(
                            cmd.actor_id,
                            AuditAction::PaymentReconciled,
                            AuditResourceType::SupplierPayment,
                            Some(cmd.payment_id.as_uuid()),
                            Some(json!({ "wave_reference": Value::Null })),
                            Some(json!({
                                "wave_reference": discovered_ref,
                                "status": "pending",
                                "sub_status": "initiated",
                            })),
                            cmd.now,
                        );
                        insert_audit_event_in_tx(&mut tx, &audit).await?;
                        changed = true;
                    }
                }
                GatewayPaymentStatus::NotFound => {}
            }

            let record = load_payment_record_in_tx(&mut tx, cmd.payment_id).await?;
            commit_tx(tx).await?;
            Ok(ApplyReconciliationOutcome { record, changed })
        })
    }
}

// =============================================================================
// Helpers internes SQLx (verrous ADR-0004, webhook, outbox, historique)
// =============================================================================

struct LockedPoRow {
    id: Uuid,
    order_number: String,
    supplier_id: Uuid,
    status: String,
    total_centimes: i64,
}

struct SupplierPaymentInfoRow {
    id: Uuid,
    name: String,
    wave_phone: Option<String>,
    wave_phone_changed_at: Option<DateTime<Utc>>,
    is_active: bool,
    deleted_at: Option<DateTime<Utc>>,
}

struct LockedPaymentRow {
    id: Uuid,
    amount_centimes: i64,
    status: String,
    sub_status: String,
    wave_reference: Option<String>,
    idempotency_key: Uuid,
    gateway_attempt_locked_until: Option<DateTime<Utc>>,
}

impl LockedPaymentRow {
    fn state(&self) -> Result<PaymentState, AppError> {
        let status =
            PaymentStatus::from_str(&self.status).map_err(|e| AppError::Internal(e.to_string()))?;
        let sub_status = PaymentSubStatus::from_str(&self.sub_status)
            .map_err(|e| AppError::Internal(e.to_string()))?;
        PaymentState::from_parts(status, sub_status).map_err(|e| AppError::Internal(e.to_string()))
    }
}

async fn begin_tx(pool: &PgPool) -> Result<Transaction<'_, Postgres>, AppError> {
    pool.begin()
        .await
        .map_err(|err| AppError::Internal(format!("début transaction SQL: {err}")))
}

async fn commit_tx(tx: Transaction<'_, Postgres>) -> Result<(), AppError> {
    tx.commit()
        .await
        .map_err(|err| AppError::Internal(format!("commit transaction SQL: {err}")))
}

async fn lock_po_for_payment(
    tx: &mut Transaction<'_, Postgres>,
    purchase_order_id: PurchaseOrderId,
) -> Result<LockedPoRow, AppError> {
    sqlx::query_as!(
        LockedPoRow,
        r#"
        SELECT
            id,
            order_number,
            supplier_id,
            status::TEXT AS "status!",
            total_centimes
        FROM purchase_orders
        WHERE id = $1
        FOR NO KEY UPDATE
        "#,
        purchase_order_id.as_uuid()
    )
    .fetch_optional(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(err.to_string()))?
    .ok_or(AppError::NotFound {
        resource: "purchase_order",
    })
}

async fn load_supplier_for_payment(
    tx: &mut Transaction<'_, Postgres>,
    supplier_id: Uuid,
) -> Result<SupplierPaymentInfoRow, AppError> {
    sqlx::query_as!(
        SupplierPaymentInfoRow,
        r#"
        SELECT id, name, wave_phone, wave_phone_changed_at, is_active, deleted_at
        FROM suppliers
        WHERE id = $1
        "#,
        supplier_id
    )
    .fetch_optional(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(err.to_string()))?
    .ok_or(AppError::NotFound {
        resource: "supplier",
    })
}

async fn lock_po_payments_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    purchase_order_id: PurchaseOrderId,
) -> Result<Vec<LockedPaymentRow>, AppError> {
    sqlx::query_as!(
        LockedPaymentRow,
        r#"
        SELECT
            id,
            amount_centimes,
            status::TEXT AS "status!",
            sub_status::TEXT AS "sub_status!",
            wave_reference,
            idempotency_key,
            gateway_attempt_locked_until
        FROM supplier_payments
        WHERE purchase_order_id = $1
        ORDER BY id ASC
        FOR NO KEY UPDATE
        "#,
        purchase_order_id.as_uuid()
    )
    .fetch_all(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(err.to_string()))
}

async fn lock_single_payment_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    purchase_order_id: PurchaseOrderId,
    payment_id: PaymentId,
) -> Result<LockedPaymentRow, AppError> {
    sqlx::query_as!(
        LockedPaymentRow,
        r#"
        SELECT
            id,
            amount_centimes,
            status::TEXT AS "status!",
            sub_status::TEXT AS "sub_status!",
            wave_reference,
            idempotency_key,
            gateway_attempt_locked_until
        FROM supplier_payments
        WHERE id = $1 AND purchase_order_id = $2
        FOR NO KEY UPDATE
        "#,
        payment_id.as_uuid(),
        purchase_order_id.as_uuid()
    )
    .fetch_optional(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(err.to_string()))?
    .ok_or(AppError::NotFound {
        resource: "supplier_payment",
    })
}

async fn load_payment_record_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    payment_id: PaymentId,
) -> Result<SupplierPaymentRecord, AppError> {
    let row = sqlx::query_as!(
        PaymentJoinRow,
        r#"
        SELECT
            sp.id,
            sp.purchase_order_id,
            sp.supplier_id,
            sp.amount_centimes,
            sp.status::TEXT AS "status!",
            sp.sub_status::TEXT AS "sub_status!",
            sp.recipient_phone,
            sp.wave_reference,
            sp.wave_checkout_url,
            sp.idempotency_key,
            sp.dispute_reason,
            sp.failure_reason,
            sp.resolution_reason,
            sp.version,
            sp.gateway_attempt_locked_until,
            sp.initiated_by,
            sp.initiated_at,
            sp.settled_at,
            sp.updated_at,
            po.order_number,
            po.status::TEXT AS "order_status!",
            po.total_centimes AS order_total_centimes,
            po.warehouse_id,
            s.name AS supplier_name,
            s.wave_phone_changed_at AS supplier_wave_phone_changed_at
        FROM supplier_payments sp
        JOIN purchase_orders po ON po.id = sp.purchase_order_id
        JOIN suppliers s ON s.id = sp.supplier_id
        WHERE sp.id = $1
        "#,
        payment_id.as_uuid()
    )
    .fetch_one(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(err.to_string()))?;

    SupplierPaymentRecord::try_from(row)
}

fn detect_webhook_mismatch(
    cur: &LockedPaymentRow,
    event: &sunustock_application::VerifiedWaveWebhookEvent,
) -> Option<String> {
    if let Some(ref currency) = event.currency
        && currency != "XOF"
    {
        return Some(format!("devise inattendue '{currency}' (attendu XOF)"));
    }
    if let Some(incoming_amount) = event.amount_centimes
        && incoming_amount != cur.amount_centimes
    {
        return Some(format!(
            "montant incohérent : webhook={incoming_amount} centimes != enregistré={} centimes",
            cur.amount_centimes
        ));
    }
    if let (Some(existing_ref), Some(incoming_ref)) = (
        cur.wave_reference.as_deref(),
        event.wave_reference.as_deref(),
    ) && existing_ref != incoming_ref
    {
        return Some(format!(
            "référence Wave incohérente : webhook='{incoming_ref}' != enregistrée='{existing_ref}'"
        ));
    }
    None
}

#[allow(clippy::too_many_lines)]
async fn apply_verified_webhook_transition_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    po: &LockedPoRow,
    cur: &LockedPaymentRow,
    cmd: &ApplyWaveWebhookCommand,
) -> Result<ApplyWaveWebhookOutcome, AppError> {
    let current_state = cur.state()?;
    let incoming_ref = cmd.event.wave_reference.as_deref();
    let supplier = load_supplier_for_payment(tx, po.supplier_id).await?;

    match &cmd.event.gateway_status {
        GatewayPaymentStatus::Processing | GatewayPaymentStatus::NotFound => {
            if cur.wave_reference.is_none()
                && let Some(wref) = incoming_ref
            {
                sqlx::query!(
                    "UPDATE supplier_payments SET wave_reference = $2, version = version + 1 WHERE id = $1",
                    cmd.payment_id.as_uuid(),
                    wref
                )
                .execute(&mut **tx)
                .await
                .map_err(|err| AppError::Internal(err.to_string()))?;
            }
            let audit = cmd.request_ctx.build_audit_event(
                None,
                AuditAction::PaymentWebhookReceived,
                AuditResourceType::Webhook,
                Some(cmd.payment_id.as_uuid()),
                None,
                Some(json!({
                    "event_id": cmd.event.event_id,
                    "event_type": cmd.event.event_type,
                    "resolution": "processing_ack",
                })),
                cmd.now,
            );
            insert_audit_event_in_tx(tx, &audit).await?;
            Ok(ApplyWaveWebhookOutcome::Processed)
        }
        GatewayPaymentStatus::Succeeded => {
            // Amendement 14 : double webhook avec event_id DIFFÉRENT sur paiement déjà `paid` -> idempotent 200
            if current_state.status() == PaymentStatus::Paid {
                let audit = cmd.request_ctx.build_audit_event(
                    None,
                    AuditAction::PaymentWebhookReceived,
                    AuditResourceType::Webhook,
                    Some(cmd.payment_id.as_uuid()),
                    None,
                    Some(json!({
                        "event_id": cmd.event.event_id,
                        "event_type": cmd.event.event_type,
                        "resolution": "already_paid_idempotent",
                    })),
                    cmd.now,
                );
                insert_audit_event_in_tx(tx, &audit).await?;
                return Ok(ApplyWaveWebhookOutcome::AlreadySettled);
            }

            if current_state.sub_status() == PaymentSubStatus::Initiated {
                let next = current_state
                    .confirm()
                    .map_err(|e| AppError::Conflict(e.to_string()))?;
                sqlx::query!(
                    r#"
                    UPDATE supplier_payments
                    SET status = $2::TEXT::payment_status,
                        sub_status = $3::TEXT::payment_sub_status,
                        wave_reference = COALESCE(wave_reference, $4),
                        settled_at = COALESCE(settled_at, $5),
                        gateway_attempt_locked_until = NULL,
                        version = version + 1
                    WHERE id = $1
                    "#,
                    cmd.payment_id.as_uuid(),
                    next.status().as_str(),
                    next.sub_status().as_str(),
                    incoming_ref,
                    cmd.now
                )
                .execute(&mut **tx)
                .await
                .map_err(|err| AppError::Internal(err.to_string()))?;

                insert_payment_history_in_tx(
                    tx,
                    cmd.payment_id,
                    Some(current_state.status()),
                    next.status(),
                    Some(current_state.sub_status()),
                    next.sub_status(),
                    None,
                    Some("Confirmation webhook Wave signé"),
                    Some(&json!({
                        "event_id": cmd.event.event_id,
                        "wave_reference": incoming_ref.or(cur.wave_reference.as_deref()),
                        "simulated": cmd.simulated,
                    })),
                    cmd.now,
                )
                .await?;

                insert_domain_event_in_tx(
                    tx,
                    &DomainEvent::SupplierPaymentConfirmed {
                        payment_id: cmd.payment_id,
                        purchase_order_id: cmd.purchase_order_id,
                        order_number: po.order_number.clone(),
                        supplier_name: supplier.name,
                        amount_centimes: cur.amount_centimes,
                        wave_reference: incoming_ref
                            .map(ToOwned::to_owned)
                            .or_else(|| cur.wave_reference.clone()),
                        simulated: cmd.simulated,
                        occurred_at: cmd.now,
                    },
                )
                .await?;

                let audit = cmd.request_ctx.build_audit_event(
                    None,
                    AuditAction::PaymentConfirmed,
                    AuditResourceType::SupplierPayment,
                    Some(cmd.payment_id.as_uuid()),
                    Some(json!({ "status": "pending", "sub_status": "initiated" })),
                    Some(json!({
                        "status": "paid",
                        "sub_status": "succeeded",
                        "event_id": cmd.event.event_id,
                        "wave_reference": incoming_ref.or(cur.wave_reference.as_deref()),
                        "simulated": cmd.simulated,
                    })),
                    cmd.now,
                );
                insert_audit_event_in_tx(tx, &audit).await?;
                return Ok(ApplyWaveWebhookOutcome::Processed);
            }

            // Conflit d'état tardif (ex. webhook succeeded sur paiement en litige ou failed)
            log_webhook_state_conflict_in_tx(tx, po, current_state, cmd).await?;
            Ok(ApplyWaveWebhookOutcome::StateConflictLogged)
        }
        GatewayPaymentStatus::Failed { reason } => {
            if current_state.sub_status() == PaymentSubStatus::Failed {
                let audit = cmd.request_ctx.build_audit_event(
                    None,
                    AuditAction::PaymentWebhookReceived,
                    AuditResourceType::Webhook,
                    Some(cmd.payment_id.as_uuid()),
                    None,
                    Some(json!({
                        "event_id": cmd.event.event_id,
                        "event_type": cmd.event.event_type,
                        "resolution": "already_failed_idempotent",
                    })),
                    cmd.now,
                );
                insert_audit_event_in_tx(tx, &audit).await?;
                return Ok(ApplyWaveWebhookOutcome::AlreadySettled);
            }

            if current_state.sub_status() == PaymentSubStatus::Initiated {
                apply_failure_transition_in_tx(
                    tx,
                    po,
                    &supplier.name,
                    cur,
                    current_state,
                    incoming_ref,
                    reason,
                    None,
                    cmd.simulated,
                    cmd.now,
                    &cmd.request_ctx,
                )
                .await?;
                return Ok(ApplyWaveWebhookOutcome::Processed);
            }

            log_webhook_state_conflict_in_tx(tx, po, current_state, cmd).await?;
            Ok(ApplyWaveWebhookOutcome::StateConflictLogged)
        }
    }
}

async fn log_webhook_state_conflict_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    po: &LockedPoRow,
    current_state: PaymentState,
    cmd: &ApplyWaveWebhookCommand,
) -> Result<(), AppError> {
    insert_domain_event_in_tx(
        tx,
        &DomainEvent::SupplierPaymentSecurityAlert {
            payment_id: Some(cmd.payment_id),
            purchase_order_id: Some(cmd.purchase_order_id),
            alert_code: "webhook_state_conflict".to_owned(),
            summary: format!(
                "Webhook Wave '{}' reçu sur paiement {} (BC {}) déjà dans l'état {}/{}",
                cmd.event.event_type,
                cmd.payment_id,
                po.order_number,
                current_state.status().as_str(),
                current_state.sub_status().as_str(),
            ),
            occurred_at: cmd.now,
        },
    )
    .await?;

    let audit = AuditEvent::new(sunustock_domain::NewAuditEvent {
        actor_id: None,
        actor_ip: cmd.request_ctx.actor_ip.clone(),
        user_agent: cmd.request_ctx.user_agent.clone(),
        correlation_id: cmd.request_ctx.correlation_id.clone(),
        action: AuditAction::PaymentSecurityAnomaly,
        resource_type: AuditResourceType::SupplierPayment,
        resource_id: Some(cmd.payment_id.as_uuid()),
        outcome: Some(AuditOutcome::Failure),
        before_state: Some(json!({
            "status": current_state.status().as_str(),
            "sub_status": current_state.sub_status().as_str(),
        })),
        after_state: Some(json!({
            "event_id": cmd.event.event_id,
            "event_type": cmd.event.event_type,
            "resolution": "state_conflict_logged",
        })),
        occurred_at: cmd.now,
    });
    insert_audit_event_in_tx(tx, &audit).await
}

#[allow(clippy::too_many_arguments)]
async fn apply_failure_transition_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    po: &LockedPoRow,
    supplier_name: &str,
    cur: &LockedPaymentRow,
    current_state: PaymentState,
    incoming_ref: Option<&str>,
    reason: &str,
    actor_id: Option<UserId>,
    simulated: bool,
    now: DateTime<Utc>,
    ctx: &sunustock_application::RequestContext,
) -> Result<(), AppError> {
    let next = current_state
        .fail()
        .map_err(|e| AppError::Conflict(e.to_string()))?;

    sqlx::query!(
        r#"
        UPDATE supplier_payments
        SET status = $2::TEXT::payment_status,
            sub_status = $3::TEXT::payment_sub_status,
            wave_reference = COALESCE(wave_reference, $4),
            failure_reason = $5,
            gateway_attempt_locked_until = NULL,
            version = version + 1
        WHERE id = $1
        "#,
        cur.id,
        next.status().as_str(),
        next.sub_status().as_str(),
        incoming_ref,
        reason
    )
    .execute(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(err.to_string()))?;

    let payment_id = PaymentId::from_uuid(cur.id);
    insert_payment_history_in_tx(
        tx,
        payment_id,
        Some(current_state.status()),
        next.status(),
        Some(current_state.sub_status()),
        next.sub_status(),
        actor_id,
        Some(reason),
        Some(&json!({ "simulated": simulated })),
        now,
    )
    .await?;

    insert_domain_event_in_tx(
        tx,
        &DomainEvent::SupplierPaymentFailed {
            payment_id,
            purchase_order_id: PurchaseOrderId::from_uuid(po.id),
            order_number: po.order_number.clone(),
            supplier_name: supplier_name.to_owned(),
            amount_centimes: cur.amount_centimes,
            reason: reason.to_owned(),
            simulated,
            occurred_at: now,
        },
    )
    .await?;

    let audit = ctx.build_audit_event(
        actor_id,
        AuditAction::PaymentFailed,
        AuditResourceType::SupplierPayment,
        Some(cur.id),
        Some(json!({ "status": "pending", "sub_status": "initiated" })),
        Some(json!({
            "status": "pending",
            "sub_status": "failed",
            "failure_reason": reason,
            "simulated": simulated,
        })),
        now,
    );
    insert_audit_event_in_tx(tx, &audit).await
}

#[allow(clippy::too_many_arguments)]
async fn insert_payment_history_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    payment_id: PaymentId,
    from_status: Option<PaymentStatus>,
    to_status: PaymentStatus,
    from_sub_status: Option<PaymentSubStatus>,
    to_sub_status: PaymentSubStatus,
    changed_by: Option<UserId>,
    reason: Option<&str>,
    metadata: Option<&Value>,
    changed_at: DateTime<Utc>,
) -> Result<(), AppError> {
    sqlx::query!(
        r#"
        INSERT INTO payment_status_history (
            id, payment_id, from_status, to_status,
            from_sub_status, to_sub_status, changed_by, reason, metadata, changed_at
        )
        VALUES (
            $1, $2, $3::TEXT::payment_status, $4::TEXT::payment_status,
            $5::TEXT::payment_sub_status, $6::TEXT::payment_sub_status, $7, $8, $9, $10
        )
        "#,
        Uuid::now_v7(),
        payment_id.as_uuid(),
        from_status.map(PaymentStatus::as_str),
        to_status.as_str(),
        from_sub_status.map(PaymentSubStatus::as_str),
        to_sub_status.as_str(),
        changed_by.map(UserId::as_uuid),
        reason,
        metadata,
        changed_at
    )
    .execute(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(format!("écriture payment_status_history: {err}")))?;
    Ok(())
}

async fn insert_domain_event_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    evt: &DomainEvent,
) -> Result<(), AppError> {
    let payload = serde_json::to_value(evt)
        .map_err(|err| AppError::Internal(format!("sérialisation DomainEvent: {err}")))?;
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
    Ok(())
}

fn parse_ledger_item(
    amount_centimes: i64,
    status_str: &str,
    sub_status_str: &str,
) -> Result<PaymentLedgerItem, AppError> {
    let status = PaymentStatus::from_str(status_str)
        .map_err(|e| AppError::Internal(format!("status paiement corrompu: {e}")))?;
    let sub_status = PaymentSubStatus::from_str(sub_status_str)
        .map_err(|e| AppError::Internal(format!("sub_status paiement corrompu: {e}")))?;
    Ok(PaymentLedgerItem {
        amount_centimes,
        status,
        sub_status,
    })
}

/// Clé unique du verrou consultatif PostgreSQL sérialisant la réconciliation worker multi-instances.
pub const PAYMENT_RECONCILE_ADVISORY_LOCK_KEY: i64 = 0x5355_4E55_5041_5952;

/// Exécuteur worker de réconciliation des règlements Wave sous verrou consultatif PostgreSQL
/// (session-level `pg_try_advisory_lock` : zéro transaction SQL ouverte pendant les appels HTTP).
#[derive(Clone)]
pub struct PgPaymentReconciler {
    pool: PgPool,
    service: SupplierPaymentService,
}

impl PgPaymentReconciler {
    /// Construit l'exécuteur de réconciliation à partir du pool `SQLx` et du service applicatif.
    #[must_use]
    pub fn new(pool: PgPool, service: SupplierPaymentService) -> Self {
        Self { pool, service }
    }

    /// Exécute un cycle de réconciliation si aucun autre worker ne détient déjà le verrou.
    ///
    /// Retourne `Ok(None)` si le verrou consultatif est déjà pris par une autre instance.
    pub async fn run_cycle(
        &self,
        min_age_seconds: i64,
        batch_limit: usize,
    ) -> Result<Option<PaymentReconcileSweepSummary>, AppError> {
        let mut conn = self.pool.acquire().await.map_err(|err| {
            AppError::Internal(format!("acquisition connexion réconciliation: {err}"))
        })?;

        let acquired = sqlx::query_scalar!(
            r#"SELECT pg_try_advisory_lock($1) AS "locked!""#,
            PAYMENT_RECONCILE_ADVISORY_LOCK_KEY
        )
        .fetch_one(&mut *conn)
        .await
        .map_err(|err| AppError::Internal(format!("pg_try_advisory_lock réconciliation: {err}")))?;

        if !acquired {
            return Ok(None);
        }

        let result = self
            .service
            .reconcile_stale_pending_payments(min_age_seconds, batch_limit)
            .await;

        let _ = sqlx::query_scalar!(
            "SELECT pg_advisory_unlock($1)",
            PAYMENT_RECONCILE_ADVISORY_LOCK_KEY
        )
        .fetch_one(&mut *conn)
        .await;

        result.map(Some)
    }
}
