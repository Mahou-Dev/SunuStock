//! Moteur PostgreSQL transactionnel d'évaluation des alertes (`PgAlertEvaluationEngine`) :
//!
//! 1. **Consommateur de `domain_events_outbox`** : traite chaque événement dans une unique
//!    transaction ACID (`FOR UPDATE SKIP LOCKED` → ordre de verrouillage `ADR-0004` →
//!    `INSERT ... ON CONFLICT DO NOTHING` / escalade atomique `low_stock ↔ out_of_stock` /
//!    résolution auto → mise en file `notification_outbox` → `audit_log` en dernier →
//!    `UPDATE domain_events_outbox SET published_at = $now`).
//! 2. **Balayage global planifié (`07:00 Africa/Dakar`)** : exécuté sous verrou consultatif
//!    transactionnel `pg_try_advisory_xact_lock` (compatible PgBouncer/Neon transaction pooling —
//!    Amendement 6) pour qu'une seule instance exécute le balayage si plusieurs workers tournent.

use crate::alerts::repos::resolve_recipients_on_conn;
use crate::audit_repos::insert_audit_event_in_tx;
use chrono::{DateTime, Utc};
use serde_json::json;
use sqlx::{PgPool, Postgres, Transaction};
use std::str::FromStr;
use std::sync::Arc;
use sunustock_application::{AlertEvaluationEngine, AppError, OutboxProcessSummary, SweepSummary};
use sunustock_domain::{
    AlertChannel, AlertRuleId, AlertType, AuditAction, AuditEvent, AuditOutcome, AuditResourceType,
    BatchId, BoxFuture, DEFAULT_NOTIFICATION_MAX_ATTEMPTS, DedupKey, DomainEvent, ExpiryThreshold,
    NewAuditEvent, ProductId, Quantity, Role, UserId, WarehouseId, classify_batch_expiry,
    dakar_date, evaluate_stock_alert, format_expiry_alert_message, format_stock_alert_message,
};
use uuid::Uuid;

/// Hook asynchrone optionnel exécuté au milieu du balayage quotidien (après acquisition de
/// `pg_try_advisory_xact_lock`, avant `COMMIT`) pour prouver de façon déterministe qu'une
/// seconde instance concurrente n'exécute pas le balayage.
pub type SweepHoldHook = Arc<dyn Fn() -> BoxFuture<'static, ()> + Send + Sync>;

/// Moteur PostgreSQL d'évaluation d'alertes (outbox P8 + balayage quotidien).
#[derive(Clone)]
pub struct PgAlertEvaluationEngine {
    pool: PgPool,
    sweep_hold_hook: Option<SweepHoldHook>,
}

impl PgAlertEvaluationEngine {
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self {
            pool,
            sweep_hold_hook: None,
        }
    }

    #[must_use]
    pub fn with_sweep_hold_hook(mut self, hook: SweepHoldHook) -> Self {
        self.sweep_hold_hook = Some(hook);
        self
    }
}

struct EffectiveStockRule {
    rule_id: Option<AlertRuleId>,
    threshold_millis: i64,
    channels: Vec<AlertChannel>,
    recipient_roles: Vec<Role>,
    recipient_user_ids: Vec<UserId>,
}

struct EffectiveExpiryRule {
    rule_id: Option<AlertRuleId>,
    threshold: ExpiryThreshold,
    channels: Vec<AlertChannel>,
    recipient_roles: Vec<Role>,
    recipient_user_ids: Vec<UserId>,
}

#[derive(Default, Clone, Copy)]
struct EvalDelta {
    alerts_opened: usize,
    alerts_resolved: usize,
    notifications_enqueued: usize,
}

impl EvalDelta {
    const fn merge(&mut self, other: Self) {
        self.alerts_opened += other.alerts_opened;
        self.alerts_resolved += other.alerts_resolved;
        self.notifications_enqueued += other.notifications_enqueued;
    }
}

impl AlertEvaluationEngine for PgAlertEvaluationEngine {
    fn process_outbox_batch(
        &self,
        now: DateTime<Utc>,
        batch_size: i64,
    ) -> BoxFuture<'_, Result<OutboxProcessSummary, AppError>> {
        Box::pin(async move {
            let max_events = batch_size.clamp(1, 200);
            let mut summary = OutboxProcessSummary::default();

            for _ in 0..max_events {
                let Some(delta) = process_single_outbox_event(&self.pool, now).await? else {
                    break;
                };
                summary.events_processed += 1;
                summary.alerts_opened += delta.alerts_opened;
                summary.alerts_resolved += delta.alerts_resolved;
                summary.notifications_enqueued += delta.notifications_enqueued;
            }

            Ok(summary)
        })
    }

    fn run_global_sweep(
        &self,
        now: DateTime<Utc>,
    ) -> BoxFuture<'_, Result<SweepSummary, AppError>> {
        let hold_hook = self.sweep_hold_hook.clone();
        Box::pin(async move {
            let mut tx = self
                .pool
                .begin()
                .await
                .map_err(|err| AppError::Internal(format!("begin sweep tx: {err}")))?;

            sqlx::query("SET LOCAL lock_timeout = '5s'")
                .execute(&mut *tx)
                .await
                .map_err(|err| AppError::Internal(format!("set lock_timeout: {err}")))?;

            // Amendement 6 : verrou consultatif transactionnel (`pg_try_advisory_xact_lock`),
            // compatible PgBouncer/Neon en mode transaction et libéré automatiquement au COMMIT/ROLLBACK.
            let acquired: bool = sqlx::query_scalar!(
                r#"SELECT pg_try_advisory_xact_lock(hashtextextended('sunustock.worker.daily_sweep', 0)) AS "ok!""#
            )
            .fetch_one(&mut *tx)
            .await
            .map_err(|err| AppError::Internal(format!("pg_try_advisory_xact_lock sweep: {err}")))?;

            if !acquired {
                tx.rollback().await.ok();
                return Ok(SweepSummary {
                    lock_acquired: false,
                    ..SweepSummary::default()
                });
            }

            if let Some(hook) = hold_hook {
                hook().await;
            }

            let mut audit_events = Vec::new();
            let mut summary = SweepSummary {
                lock_acquired: true,
                ..SweepSummary::default()
            };

            sweep_stock_pairs_in_tx(&mut tx, now, &mut audit_events, &mut summary).await?;
            sweep_batch_pairs_in_tx(&mut tx, now, &mut audit_events, &mut summary).await?;

            // ADR-0004 (7) : audit_log toujours en dernier juste avant COMMIT
            for evt in &audit_events {
                insert_audit_event_in_tx(&mut tx, evt).await?;
            }

            tx.commit()
                .await
                .map_err(|err| AppError::Internal(format!("commit sweep tx: {err}")))?;
            Ok(summary)
        })
    }
}

async fn sweep_stock_pairs_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    now: DateTime<Utc>,
    audit_events: &mut Vec<AuditEvent>,
    summary: &mut SweepSummary,
) -> Result<(), AppError> {
    let stock_pairs = sqlx::query!(
        r#"
        SELECT DISTINCT pair.product_id AS "product_id!", pair.warehouse_id AS "warehouse_id!"
        FROM (
            SELECT sl.product_id, sl.warehouse_id
            FROM stock_levels sl
            INNER JOIN products p ON p.id = sl.product_id
            WHERE p.is_archived = FALSE
            UNION
            SELECT a.product_id, a.warehouse_id
            FROM alerts a
            WHERE a.status IN ('open'::alert_status, 'acknowledged'::alert_status)
              AND a.alert_type IN ('low_stock'::alert_type_kind, 'out_of_stock'::alert_type_kind)
        ) pair
        ORDER BY pair.product_id ASC, pair.warehouse_id ASC
        "#
    )
    .fetch_all(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(format!("sweep stock pairs: {err}")))?;

    for pair in &stock_pairs {
        let delta = evaluate_stock_pair_in_tx(
            tx,
            ProductId::from_uuid(pair.product_id),
            WarehouseId::from_uuid(pair.warehouse_id),
            now,
            audit_events,
        )
        .await?;
        summary.stock_pairs_evaluated += 1;
        summary.alerts_opened += delta.alerts_opened;
        summary.alerts_resolved += delta.alerts_resolved;
        summary.notifications_enqueued += delta.notifications_enqueued;
    }
    Ok(())
}

async fn sweep_batch_pairs_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    now: DateTime<Utc>,
    audit_events: &mut Vec<AuditEvent>,
    summary: &mut SweepSummary,
) -> Result<(), AppError> {
    let batch_pairs = sqlx::query!(
        r#"
        SELECT DISTINCT
            bp.product_id AS "product_id!",
            bp.warehouse_id AS "warehouse_id!",
            bp.batch_id AS "batch_id!"
        FROM (
            SELECT sl.product_id, sl.warehouse_id, sl.batch_id
            FROM stock_levels sl
            INNER JOIN product_batches pb ON pb.id = sl.batch_id
            INNER JOIN products p ON p.id = sl.product_id
            WHERE sl.batch_id IS NOT NULL
              AND pb.expiry_date IS NOT NULL
              AND p.is_archived = FALSE
              AND sl.quantity > 0
            UNION
            SELECT a.product_id, a.warehouse_id, a.batch_id
            FROM alerts a
            WHERE a.batch_id IS NOT NULL
              AND a.status IN ('open'::alert_status, 'acknowledged'::alert_status)
              AND a.alert_type IN (
                  'expiry_j30'::alert_type_kind,
                  'expiry_j7'::alert_type_kind,
                  'expired'::alert_type_kind
              )
        ) bp
        ORDER BY bp.product_id ASC, bp.warehouse_id ASC, bp.batch_id ASC
        "#
    )
    .fetch_all(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(format!("sweep batch pairs: {err}")))?;

    for bp in &batch_pairs {
        let delta = evaluate_batch_in_tx(
            tx,
            ProductId::from_uuid(bp.product_id),
            WarehouseId::from_uuid(bp.warehouse_id),
            BatchId::from_uuid(bp.batch_id),
            now,
            audit_events,
        )
        .await?;
        summary.batches_evaluated += 1;
        summary.alerts_opened += delta.alerts_opened;
        summary.alerts_resolved += delta.alerts_resolved;
        summary.notifications_enqueued += delta.notifications_enqueued;
    }
    Ok(())
}

/// Traite atomiquement un événement de `domain_events_outbox` dans une unique transaction.
async fn process_single_outbox_event(
    pool: &PgPool,
    now: DateTime<Utc>,
) -> Result<Option<EvalDelta>, AppError> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|err| AppError::Internal(format!("begin outbox tx: {err}")))?;

    sqlx::query("SET LOCAL lock_timeout = '5s'")
        .execute(&mut *tx)
        .await
        .map_err(|err| AppError::Internal(format!("set lock_timeout: {err}")))?;

    let Some(row) = sqlx::query!(
        r#"
        SELECT id, event_type, payload
        FROM domain_events_outbox
        WHERE published_at IS NULL
        ORDER BY created_at ASC, id ASC
        LIMIT 1
        FOR UPDATE SKIP LOCKED
        "#
    )
    .fetch_optional(&mut *tx)
    .await
    .map_err(|err| AppError::Internal(format!("claim domain_events_outbox: {err}")))?
    else {
        tx.rollback().await.ok();
        return Ok(None);
    };

    let mut audit_events = Vec::new();
    let (delta, parse_error) = match serde_json::from_value::<DomainEvent>(row.payload) {
        Ok(event) => (
            dispatch_outbox_event_in_tx(&mut tx, &event, now, &mut audit_events).await?,
            None,
        ),
        Err(err) => {
            tracing::warn!(
                event_id = %row.id,
                event_type = %row.event_type,
                error = %err,
                "Événement domain_events_outbox non reconnu — marqué traité avec erreur"
            );
            (EvalDelta::default(), Some(err.to_string()))
        }
    };

    // Marque l'événement consommé DANS LA MÊME TRANSACTION que la création/résolution d'alerte
    sqlx::query!(
        r#"
        UPDATE domain_events_outbox
        SET published_at = $2, attempts = attempts + 1, last_error = $3
        WHERE id = $1
        "#,
        row.id,
        now,
        parse_error
    )
    .execute(&mut *tx)
    .await
    .map_err(|err| AppError::Internal(format!("mark published domain_events_outbox: {err}")))?;

    // ADR-0004 (7) : écriture `audit_log` toujours en dernier juste avant COMMIT
    for evt in &audit_events {
        insert_audit_event_in_tx(&mut tx, evt).await?;
    }

    tx.commit()
        .await
        .map_err(|err| AppError::Internal(format!("commit outbox event tx: {err}")))?;

    Ok(Some(delta))
}

async fn dispatch_outbox_event_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    event: &DomainEvent,
    now: DateTime<Utc>,
    audit_events: &mut Vec<AuditEvent>,
) -> Result<EvalDelta, AppError> {
    let mut delta = EvalDelta::default();
    match event {
        DomainEvent::StockChanged {
            product_id,
            warehouse_id,
            batch_id,
            ..
        } => {
            delta.merge(
                evaluate_stock_pair_in_tx(tx, *product_id, *warehouse_id, now, audit_events)
                    .await?,
            );
            if let Some(bid) = batch_id {
                delta.merge(
                    evaluate_batch_in_tx(tx, *product_id, *warehouse_id, *bid, now, audit_events)
                        .await?,
                );
            }
        }
        DomainEvent::StockBelowThreshold {
            product_id,
            warehouse_id,
            ..
        } => {
            delta.merge(
                evaluate_stock_pair_in_tx(tx, *product_id, *warehouse_id, now, audit_events)
                    .await?,
            );
        }
        DomainEvent::LotNearExpiry {
            product_id,
            warehouse_id,
            batch_id,
            ..
        } => {
            delta.merge(
                evaluate_batch_in_tx(tx, *product_id, *warehouse_id, *batch_id, now, audit_events)
                    .await?,
            );
        }
        DomainEvent::SupplierPaymentConfirmed { .. }
        | DomainEvent::SupplierPaymentFailed { .. }
        | DomainEvent::SupplierPaymentDisputed { .. }
        | DomainEvent::SupplierPaymentSecurityAlert { .. } => {
            delta.notifications_enqueued +=
                dispatch_payment_outbox_event_in_tx(tx, event, now).await?;
        }
    }
    Ok(delta)
}

fn payment_email_payload(
    severity: &str,
    title: &str,
    order_number: &str,
    supplier_name: &str,
    amount_fcfa: Option<i64>,
    simulated: bool,
    message: &str,
) -> serde_json::Value {
    json!({
        "kind": "supplier_payment",
        "severity": severity,
        "title": title,
        "order_number": order_number,
        "supplier_name": supplier_name,
        "amount_fcfa": amount_fcfa,
        "simulated": simulated,
        "message": message,
    })
}

#[allow(clippy::too_many_lines)]
fn build_payment_outbox_email(
    event: &DomainEvent,
    now: DateTime<Utc>,
) -> Option<(String, serde_json::Value)> {
    let (key, sev, title, po, sup, fcfa, sim, msg) = match event {
        DomainEvent::SupplierPaymentConfirmed {
            payment_id,
            order_number,
            supplier_name,
            amount_centimes,
            wave_reference,
            simulated,
            ..
        } => {
            let amt = amount_centimes / 100;
            let r = wave_reference.as_deref().unwrap_or("-");
            (
                format!("payment:confirmed:{payment_id}"),
                "info",
                "Règlement fournisseur confirmé (payé)".to_owned(),
                order_number.as_str(),
                supplier_name.as_str(),
                Some(amt),
                *simulated,
                format!(
                    "Le règlement {payment_id} de {amt} FCFA pour {supplier_name} ({order_number}) est confirmé (référence Wave : {r})."
                ),
            )
        }
        DomainEvent::SupplierPaymentFailed {
            payment_id,
            order_number,
            supplier_name,
            amount_centimes,
            reason,
            simulated,
            ..
        } => {
            let amt = amount_centimes / 100;
            (
                format!("payment:failed:{payment_id}"),
                "warning",
                "Échec d'un règlement fournisseur Wave".to_owned(),
                order_number.as_str(),
                supplier_name.as_str(),
                Some(amt),
                *simulated,
                format!(
                    "Le règlement {payment_id} de {amt} FCFA pour {supplier_name} ({order_number}) a échoué : {reason}."
                ),
            )
        }
        DomainEvent::SupplierPaymentDisputed {
            payment_id,
            order_number,
            supplier_name,
            amount_centimes,
            reason,
            ..
        } => {
            let amt = amount_centimes / 100;
            (
                format!("payment:disputed:{payment_id}:{}", now.timestamp_millis()),
                "warning",
                "Litige ouvert sur un règlement fournisseur".to_owned(),
                order_number.as_str(),
                supplier_name.as_str(),
                Some(amt),
                true,
                format!(
                    "Un litige a été ouvert sur le règlement {payment_id} ({amt} FCFA, {supplier_name}, {order_number}) : {reason}."
                ),
            )
        }
        DomainEvent::SupplierPaymentSecurityAlert {
            payment_id,
            alert_code,
            summary,
            occurred_at,
            ..
        } => {
            let suffix = payment_id.map_or_else(
                || occurred_at.timestamp_millis().to_string(),
                |id| id.to_string(),
            );
            (
                format!(
                    "payment:security:{alert_code}:{suffix}:{}",
                    occurred_at.timestamp_millis()
                ),
                "critical",
                format!("Alerte sécurité règlement Wave ({alert_code})"),
                "-",
                "-",
                None,
                true,
                summary.clone(),
            )
        }
        _ => return None,
    };
    Some((
        key,
        payment_email_payload(sev, &title, po, sup, fcfa, sim, &msg),
    ))
}

async fn dispatch_payment_outbox_event_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    event: &DomainEvent,
    now: DateTime<Utc>,
) -> Result<usize, AppError> {
    let Some((event_key, payload)) = build_payment_outbox_email(event, now) else {
        return Ok(0);
    };
    enqueue_admin_payment_emails_in_tx(tx, &event_key, &payload, now).await
}

async fn enqueue_admin_payment_emails_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    event_key: &str,
    payload: &serde_json::Value,
    now: DateTime<Utc>,
) -> Result<usize, AppError> {
    let admin_emails = sqlx::query_scalar!(
        r#"
        SELECT email::TEXT AS "email!"
        FROM users
        WHERE role = 'admin'::user_role
          AND is_active = TRUE
        ORDER BY id ASC
        "#
    )
    .fetch_all(&mut **tx)
    .await
    .map_err(|err| {
        AppError::Internal(format!("lecture admins pour notification paiement: {err}"))
    })?;

    let mut enqueued = 0usize;
    for email in admin_emails {
        let idem_key = format!("{event_key}:{email}");
        let inserted = sqlx::query_scalar!(
            r#"
            INSERT INTO notification_outbox (
                id, alert_id, channel, recipient, payload, status,
                attempts, max_attempts, next_retry_at, idempotency_key,
                digest_alert_ids, created_at, updated_at
            )
            VALUES (
                $1, NULL, 'email'::notification_channel, $2, $3, 'pending'::outbox_status,
                0, $4, $5, $6, '{}'::UUID[], $5, $5
            )
            ON CONFLICT (idempotency_key) WHERE idempotency_key IS NOT NULL
            DO NOTHING
            RETURNING id
            "#,
            Uuid::now_v7(),
            email,
            payload,
            sunustock_domain::DEFAULT_NOTIFICATION_MAX_ATTEMPTS,
            now,
            idem_key
        )
        .fetch_optional(&mut **tx)
        .await
        .map_err(|err| AppError::Internal(format!("enqueue notification paiement admin: {err}")))?;

        if inserted.is_some() {
            enqueued += 1;
        }
    }
    Ok(enqueued)
}

/// Évalue le niveau de stock d'un couple `(product_id, warehouse_id)` dans la transaction en cours.
///
/// Suit l'ordre de verrouillage `ADR-0004` : `products (FOR KEY SHARE)` → lecture `stock_levels`
/// → mise à jour `alerts` (`INSERT ... ON CONFLICT DO NOTHING` + résolution/escalade) →
/// `notification_outbox` → collecte des événements `audit_log` écrits juste avant `COMMIT`.
#[allow(clippy::too_many_lines)]
async fn evaluate_stock_pair_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    product_id: ProductId,
    warehouse_id: WarehouseId,
    now: DateTime<Utc>,
    audit_events: &mut Vec<AuditEvent>,
) -> Result<EvalDelta, AppError> {
    let mut delta = EvalDelta::default();
    let today_dakar = dakar_date(now);

    // ADR-0004 (4) : lecture verrouillée FOR KEY SHARE sur le produit
    let Some(prod) = sqlx::query!(
        r#"
        SELECT
            id,
            sku,
            name,
            category_id,
            (min_stock_threshold * 1000)::BIGINT AS "min_threshold_millis!",
            is_archived
        FROM products
        WHERE id = $1
        FOR KEY SHARE
        "#,
        product_id.as_uuid()
    )
    .fetch_optional(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(format!("lecture product pour alerte: {err}")))?
    else {
        return Ok(delta);
    };

    let Some(wh) = sqlx::query!(
        r#"SELECT id, code, name FROM warehouses WHERE id = $1"#,
        warehouse_id.as_uuid()
    )
    .fetch_optional(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(format!("lecture warehouse pour alerte: {err}")))?
    else {
        return Ok(delta);
    };

    // Produit archivé -> résout les éventuelles alertes stock encore ouvertes
    if prod.is_archived {
        let resolved = resolve_stock_alerts_in_tx(
            tx,
            product_id,
            warehouse_id,
            &[AlertType::LowStock, AlertType::OutOfStock],
            now,
            "product_archived",
            audit_events,
        )
        .await?;
        delta.alerts_resolved += resolved;
        return Ok(delta);
    }

    // Quantité disponible selon la définition unique P6 (`catalog_repos.rs`) / P8 (`stock/mod.rs`) / RG-18
    // (somme des lots non expirés à la date civile Africa/Dakar).
    let available_millis: i64 = sqlx::query_scalar!(
        r#"
        SELECT COALESCE(SUM(sl.quantity * 1000), 0)::BIGINT AS "avail!"
        FROM stock_levels sl
        LEFT JOIN product_batches pb ON pb.id = sl.batch_id
        WHERE sl.product_id = $1
          AND sl.warehouse_id = $2
          AND (pb.expiry_date IS NULL OR pb.expiry_date >= $3)
        "#,
        product_id.as_uuid(),
        warehouse_id.as_uuid(),
        today_dakar
    )
    .fetch_one(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(format!("calcul stock disponible alerte: {err}")))?;

    let rule = resolve_effective_stock_rule_in_tx(
        tx,
        product_id,
        prod.category_id,
        warehouse_id,
        prod.min_threshold_millis,
    )
    .await?;

    let avail_qty = Quantity::from_millis(available_millis.max(0))
        .map_err(|e| AppError::Internal(e.to_string()))?;
    let thresh_qty = Quantity::from_millis(rule.threshold_millis.max(0))
        .map_err(|e| AppError::Internal(e.to_string()))?;

    match evaluate_stock_alert(avail_qty, thresh_qty) {
        Some((alert_type, severity)) => {
            // Amendement 4 (`AL5`) : escalade atomique `low_stock ↔ out_of_stock` dans la MÊME
            // transaction : résout l'ancienne alerte avant de créer la nouvelle (une seule notification).
            let opposite = if alert_type == AlertType::OutOfStock {
                AlertType::LowStock
            } else {
                AlertType::OutOfStock
            };
            delta.alerts_resolved += resolve_stock_alerts_in_tx(
                tx,
                product_id,
                warehouse_id,
                &[opposite],
                now,
                "escalated_or_deescalated",
                audit_events,
            )
            .await?;

            let dedup = DedupKey::for_stock(alert_type, product_id, warehouse_id);
            let message = format_stock_alert_message(
                alert_type,
                &prod.sku,
                &prod.name,
                &wh.name,
                available_millis,
                rule.threshold_millis,
            );

            // Déduplication stricte en base : INSERT ... ON CONFLICT DO NOTHING (jamais SELECT puis INSERT)
            let inserted_id = sqlx::query_scalar!(
                r#"
                INSERT INTO alerts (
                    id, alert_rule_id, alert_type, severity, status,
                    product_id, warehouse_id, batch_id, deduplication_key,
                    message, created_at, updated_at
                )
                VALUES (
                    $1, $2, $3::TEXT::alert_type_kind, $4::TEXT::alert_severity, 'open'::alert_status,
                    $5, $6, NULL, $7, $8, $9, $9
                )
                ON CONFLICT (deduplication_key)
                    WHERE status IN ('open'::alert_status, 'acknowledged'::alert_status)
                DO NOTHING
                RETURNING id
                "#,
                Uuid::now_v7(),
                rule.rule_id.map(AlertRuleId::as_uuid),
                alert_type.as_str(),
                severity.as_str(),
                product_id.as_uuid(),
                warehouse_id.as_uuid(),
                dedup.as_str(),
                message,
                now
            )
            .fetch_optional(&mut **tx)
            .await
            .map_err(|err| AppError::Internal(format!("insertion alerte stock: {err}")))?;

            if let Some(alert_id) = inserted_id {
                delta.alerts_opened += 1;
                let payload = json!({
                    "alert_type": alert_type.as_str(),
                    "severity": severity.as_str(),
                    "product_id": product_id.as_uuid(),
                    "product_sku": prod.sku,
                    "product_name": prod.name,
                    "warehouse_id": warehouse_id.as_uuid(),
                    "warehouse_code": wh.code,
                    "warehouse_name": wh.name,
                    "available_quantity_millis": available_millis,
                    "min_threshold_millis": rule.threshold_millis,
                    "message": message,
                });
                delta.notifications_enqueued += enqueue_notifications_in_tx(
                    tx,
                    alert_id,
                    warehouse_id,
                    &rule.channels,
                    &rule.recipient_roles,
                    &rule.recipient_user_ids,
                    &payload,
                    now,
                )
                .await?;

                // Amendement 10 : audit système (actor_id = None) sur création automatique d'alerte
                audit_events.push(AuditEvent::new(NewAuditEvent {
                    actor_id: None,
                    actor_ip: None,
                    user_agent: Some("sunustock-worker".to_owned()),
                    correlation_id: None,
                    action: AuditAction::AlertOpenedAuto,
                    resource_type: AuditResourceType::Alert,
                    resource_id: Some(alert_id),
                    outcome: Some(AuditOutcome::Success),
                    before_state: None,
                    after_state: Some(json!({
                        "alert_type": alert_type.as_str(),
                        "severity": severity.as_str(),
                        "product_id": product_id.as_uuid(),
                        "warehouse_id": warehouse_id.as_uuid(),
                        "available_quantity_millis": available_millis,
                        "min_threshold_millis": rule.threshold_millis,
                    })),
                    occurred_at: now,
                }));
            }
        }
        None => {
            // Stock remonté au-dessus du seuil (ou seuil == 0) -> résolution automatique !
            delta.alerts_resolved += resolve_stock_alerts_in_tx(
                tx,
                product_id,
                warehouse_id,
                &[AlertType::LowStock, AlertType::OutOfStock],
                now,
                "stock_above_threshold",
                audit_events,
            )
            .await?;
        }
    }

    Ok(delta)
}

/// Évalue l'échéance d'un lot périssable `(product_id, warehouse_id, batch_id)` en fuseau `Africa/Dakar`.
#[allow(clippy::too_many_lines)]
async fn evaluate_batch_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    product_id: ProductId,
    warehouse_id: WarehouseId,
    batch_id: BatchId,
    now: DateTime<Utc>,
    audit_events: &mut Vec<AuditEvent>,
) -> Result<EvalDelta, AppError> {
    let mut delta = EvalDelta::default();

    let Some(info) = sqlx::query!(
        r#"
        SELECT
            p.sku AS "product_sku!",
            p.name AS "product_name!",
            p.category_id AS "category_id!",
            p.is_archived AS "is_archived!",
            w.code AS "warehouse_code!",
            w.name AS "warehouse_name!",
            pb.batch_number AS "batch_number!",
            pb.expiry_date AS "expiry_date?",
            COALESCE((sl.quantity * 1000)::BIGINT, 0) AS "qty_millis!"
        FROM product_batches pb
        INNER JOIN products p ON p.id = pb.product_id
        INNER JOIN warehouses w ON w.id = $2
        LEFT JOIN stock_levels sl
               ON sl.product_id = pb.product_id
              AND sl.warehouse_id = $2
              AND sl.batch_id = pb.id
        WHERE pb.id = $1 AND pb.product_id = $3
        "#,
        batch_id.as_uuid(),
        warehouse_id.as_uuid(),
        product_id.as_uuid()
    )
    .fetch_optional(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(format!("lecture lot pour alerte péremption: {err}")))?
    else {
        return Ok(delta);
    };

    let all_expiry_types = [
        AlertType::ExpiryJ30,
        AlertType::ExpiryJ7,
        AlertType::Expired,
    ];

    // Lot sorti du stock (qty == 0), sans date de péremption ou produit archivé -> résolution automatique
    let Some(expiry_date) = info.expiry_date else {
        delta.alerts_resolved += resolve_batch_alerts_in_tx(
            tx,
            product_id,
            warehouse_id,
            batch_id,
            &all_expiry_types,
            now,
            "no_expiry_date",
            audit_events,
        )
        .await?;
        return Ok(delta);
    };

    if info.is_archived || info.qty_millis <= 0 {
        delta.alerts_resolved += resolve_batch_alerts_in_tx(
            tx,
            product_id,
            warehouse_id,
            batch_id,
            &all_expiry_types,
            now,
            "batch_depleted_or_archived",
            audit_events,
        )
        .await?;
        return Ok(delta);
    }

    let rule =
        resolve_effective_expiry_rule_in_tx(tx, product_id, info.category_id, warehouse_id).await?;

    match classify_batch_expiry(expiry_date, now, rule.threshold) {
        Some(eval) => {
            // Escalade propre (J-30 -> J-7 -> expired) : résout les stades antérieurs actifs du même lot
            let others: Vec<AlertType> = all_expiry_types
                .into_iter()
                .filter(|t| *t != eval.alert_type)
                .collect();
            delta.alerts_resolved += resolve_batch_alerts_in_tx(
                tx,
                product_id,
                warehouse_id,
                batch_id,
                &others,
                now,
                "expiry_stage_changed",
                audit_events,
            )
            .await?;

            let dedup = DedupKey::for_batch(eval.alert_type, product_id, warehouse_id, batch_id);
            let message = format_expiry_alert_message(
                eval.alert_type,
                &info.product_sku,
                &info.product_name,
                &info.warehouse_name,
                &info.batch_number,
                expiry_date,
                eval.days_remaining,
            );

            let inserted_id = sqlx::query_scalar!(
                r#"
                INSERT INTO alerts (
                    id, alert_rule_id, alert_type, severity, status,
                    product_id, warehouse_id, batch_id, deduplication_key,
                    message, created_at, updated_at
                )
                VALUES (
                    $1, $2, $3::TEXT::alert_type_kind, $4::TEXT::alert_severity, 'open'::alert_status,
                    $5, $6, $7, $8, $9, $10, $10
                )
                ON CONFLICT (deduplication_key)
                    WHERE status IN ('open'::alert_status, 'acknowledged'::alert_status)
                DO NOTHING
                RETURNING id
                "#,
                Uuid::now_v7(),
                rule.rule_id.map(AlertRuleId::as_uuid),
                eval.alert_type.as_str(),
                eval.severity.as_str(),
                product_id.as_uuid(),
                warehouse_id.as_uuid(),
                batch_id.as_uuid(),
                dedup.as_str(),
                message,
                now
            )
            .fetch_optional(&mut **tx)
            .await
            .map_err(|err| AppError::Internal(format!("insertion alerte péremption: {err}")))?;

            if let Some(alert_id) = inserted_id {
                delta.alerts_opened += 1;
                let payload = json!({
                    "alert_type": eval.alert_type.as_str(),
                    "severity": eval.severity.as_str(),
                    "product_id": product_id.as_uuid(),
                    "product_sku": info.product_sku,
                    "product_name": info.product_name,
                    "warehouse_id": warehouse_id.as_uuid(),
                    "warehouse_code": info.warehouse_code,
                    "warehouse_name": info.warehouse_name,
                    "batch_id": batch_id.as_uuid(),
                    "batch_number": info.batch_number,
                    "expiry_date": expiry_date.to_string(),
                    "days_remaining": eval.days_remaining,
                    "message": message,
                });
                delta.notifications_enqueued += enqueue_notifications_in_tx(
                    tx,
                    alert_id,
                    warehouse_id,
                    &rule.channels,
                    &rule.recipient_roles,
                    &rule.recipient_user_ids,
                    &payload,
                    now,
                )
                .await?;

                audit_events.push(AuditEvent::new(NewAuditEvent {
                    actor_id: None,
                    actor_ip: None,
                    user_agent: Some("sunustock-worker".to_owned()),
                    correlation_id: None,
                    action: AuditAction::AlertOpenedAuto,
                    resource_type: AuditResourceType::Alert,
                    resource_id: Some(alert_id),
                    outcome: Some(AuditOutcome::Success),
                    before_state: None,
                    after_state: Some(json!({
                        "alert_type": eval.alert_type.as_str(),
                        "severity": eval.severity.as_str(),
                        "product_id": product_id.as_uuid(),
                        "warehouse_id": warehouse_id.as_uuid(),
                        "batch_id": batch_id.as_uuid(),
                        "expiry_date": expiry_date.to_string(),
                        "days_remaining": eval.days_remaining,
                    })),
                    occurred_at: now,
                }));
            }
        }
        None => {
            delta.alerts_resolved += resolve_batch_alerts_in_tx(
                tx,
                product_id,
                warehouse_id,
                batch_id,
                &all_expiry_types,
                now,
                "expiry_outside_window",
                audit_events,
            )
            .await?;
        }
    }

    Ok(delta)
}

async fn resolve_effective_stock_rule_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    product_id: ProductId,
    category_id: Uuid,
    warehouse_id: WarehouseId,
    product_default_threshold_millis: i64,
) -> Result<EffectiveStockRule, AppError> {
    let row = sqlx::query!(
        r#"
        SELECT
            r.id,
            (r.min_threshold * 1000)::BIGINT AS "min_threshold_millis?",
            r.channels::TEXT[] AS "channels!",
            r.recipient_roles::TEXT[] AS "recipient_roles!",
            r.recipient_user_ids AS "recipient_user_ids!"
        FROM alert_rules r
        WHERE r.rule_type = 'low_stock'::alert_rule_type
          AND r.is_active = TRUE
          AND (
              r.product_id = $1
              OR r.category_id = $2
              OR (r.product_id IS NULL AND r.category_id IS NULL)
          )
          AND (r.warehouse_id = $3 OR r.warehouse_id IS NULL)
        ORDER BY
            CASE
                WHEN r.product_id IS NOT NULL AND r.warehouse_id IS NOT NULL THEN 1
                WHEN r.product_id IS NOT NULL AND r.warehouse_id IS NULL THEN 2
                WHEN r.category_id IS NOT NULL AND r.warehouse_id IS NOT NULL THEN 3
                WHEN r.category_id IS NOT NULL AND r.warehouse_id IS NULL THEN 4
                WHEN r.warehouse_id IS NOT NULL THEN 5
                ELSE 6
            END ASC,
            r.created_at DESC
        LIMIT 1
        "#,
        product_id.as_uuid(),
        category_id,
        warehouse_id.as_uuid()
    )
    .fetch_optional(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(format!("résolution règle low_stock: {err}")))?;

    match row {
        Some(r) => Ok(EffectiveStockRule {
            rule_id: Some(AlertRuleId::from_uuid(r.id)),
            threshold_millis: r
                .min_threshold_millis
                .unwrap_or(product_default_threshold_millis),
            channels: parse_channel_vec(&r.channels)?,
            recipient_roles: parse_role_vec(&r.recipient_roles)?,
            recipient_user_ids: r
                .recipient_user_ids
                .into_iter()
                .map(UserId::from_uuid)
                .collect(),
        }),
        None => Ok(EffectiveStockRule {
            rule_id: None,
            threshold_millis: product_default_threshold_millis,
            channels: vec![AlertChannel::InApp, AlertChannel::Email],
            recipient_roles: vec![Role::Admin, Role::StockManager],
            recipient_user_ids: Vec::new(),
        }),
    }
}

async fn resolve_effective_expiry_rule_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    product_id: ProductId,
    category_id: Uuid,
    warehouse_id: WarehouseId,
) -> Result<EffectiveExpiryRule, AppError> {
    let row = sqlx::query!(
        r#"
        SELECT
            r.id,
            r.expiry_warning_days,
            r.expiry_critical_days,
            r.channels::TEXT[] AS "channels!",
            r.recipient_roles::TEXT[] AS "recipient_roles!",
            r.recipient_user_ids AS "recipient_user_ids!"
        FROM alert_rules r
        WHERE r.rule_type = 'expiry'::alert_rule_type
          AND r.is_active = TRUE
          AND (
              r.product_id = $1
              OR r.category_id = $2
              OR (r.product_id IS NULL AND r.category_id IS NULL)
          )
          AND (r.warehouse_id = $3 OR r.warehouse_id IS NULL)
        ORDER BY
            CASE
                WHEN r.product_id IS NOT NULL AND r.warehouse_id IS NOT NULL THEN 1
                WHEN r.product_id IS NOT NULL AND r.warehouse_id IS NULL THEN 2
                WHEN r.category_id IS NOT NULL AND r.warehouse_id IS NOT NULL THEN 3
                WHEN r.category_id IS NOT NULL AND r.warehouse_id IS NULL THEN 4
                WHEN r.warehouse_id IS NOT NULL THEN 5
                ELSE 6
            END ASC,
            r.created_at DESC
        LIMIT 1
        "#,
        product_id.as_uuid(),
        category_id,
        warehouse_id.as_uuid()
    )
    .fetch_optional(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(format!("résolution règle expiry: {err}")))?;

    match row {
        Some(r) => {
            let warn = r
                .expiry_warning_days
                .and_then(|v| u16::try_from(v).ok())
                .unwrap_or(ExpiryThreshold::DEFAULT.warning_days());
            let crit = r
                .expiry_critical_days
                .and_then(|v| u16::try_from(v).ok())
                .unwrap_or(ExpiryThreshold::DEFAULT.critical_days());
            let threshold = ExpiryThreshold::new(warn, crit).unwrap_or(ExpiryThreshold::DEFAULT);
            Ok(EffectiveExpiryRule {
                rule_id: Some(AlertRuleId::from_uuid(r.id)),
                threshold,
                channels: parse_channel_vec(&r.channels)?,
                recipient_roles: parse_role_vec(&r.recipient_roles)?,
                recipient_user_ids: r
                    .recipient_user_ids
                    .into_iter()
                    .map(UserId::from_uuid)
                    .collect(),
            })
        }
        None => Ok(EffectiveExpiryRule {
            rule_id: None,
            threshold: ExpiryThreshold::DEFAULT,
            channels: vec![AlertChannel::InApp, AlertChannel::Email],
            recipient_roles: vec![Role::Admin, Role::StockManager],
            recipient_user_ids: Vec::new(),
        }),
    }
}

#[allow(clippy::too_many_arguments)]
async fn enqueue_notifications_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    alert_id: Uuid,
    warehouse_id: WarehouseId,
    channels: &[AlertChannel],
    recipient_roles: &[Role],
    recipient_user_ids: &[UserId],
    base_payload: &serde_json::Value,
    now: DateTime<Utc>,
) -> Result<usize, AppError> {
    let external_channels: Vec<AlertChannel> = channels
        .iter()
        .copied()
        .filter(|c| c.requires_external_dispatch())
        .collect();
    if external_channels.is_empty() {
        return Ok(0);
    }

    let recipients =
        resolve_recipients_on_conn(&mut *tx, warehouse_id, recipient_roles, recipient_user_ids)
            .await?;

    let mut enqueued = 0usize;
    for rec in &recipients {
        for &ch in &external_channels {
            let (dest, payload) = match ch {
                AlertChannel::Email => (rec.email.as_str().to_owned(), base_payload.clone()),
                AlertChannel::Sms => {
                    let Some(ref phone) = rec.phone else {
                        continue;
                    };
                    // Ajoute `fallback_email` dans le payload SMS afin que le dépassement de
                    // plafond journalier bascule automatiquement vers l'email du destinataire (Amendement 7).
                    let mut p = base_payload.clone();
                    if let Some(obj) = p.as_object_mut() {
                        obj.insert(
                            "fallback_email".to_owned(),
                            serde_json::Value::String(rec.email.as_str().to_owned()),
                        );
                    }
                    (phone.as_str().to_owned(), p)
                }
                AlertChannel::InApp => continue,
            };

            let idem_key = format!("alert:{alert_id}:{}:{dest}", ch.as_str());
            let inserted = sqlx::query_scalar!(
                r#"
                INSERT INTO notification_outbox (
                    id, alert_id, channel, recipient, payload, status,
                    attempts, max_attempts, next_retry_at, idempotency_key
                )
                VALUES (
                    $1, $2, $3::TEXT::notification_channel, $4, $5, 'pending'::outbox_status,
                    0, $6, $7, $8
                )
                ON CONFLICT (idempotency_key) WHERE idempotency_key IS NOT NULL DO NOTHING
                RETURNING id
                "#,
                Uuid::now_v7(),
                alert_id,
                ch.as_str(),
                dest,
                payload,
                DEFAULT_NOTIFICATION_MAX_ATTEMPTS,
                now,
                idem_key
            )
            .fetch_optional(&mut **tx)
            .await
            .map_err(|err| AppError::Internal(format!("enqueue notification_outbox: {err}")))?;

            if inserted.is_some() {
                enqueued += 1;
            }
        }
    }

    Ok(enqueued)
}

async fn resolve_stock_alerts_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    product_id: ProductId,
    warehouse_id: WarehouseId,
    types: &[AlertType],
    now: DateTime<Utc>,
    reason: &str,
    audit_events: &mut Vec<AuditEvent>,
) -> Result<usize, AppError> {
    let type_strs: Vec<String> = types.iter().map(|t| t.as_str().to_owned()).collect();
    let rows = sqlx::query!(
        r#"
        UPDATE alerts
        SET status = 'resolved'::alert_status,
            resolved_at = $4,
            updated_at = $4
        WHERE product_id = $1
          AND warehouse_id = $2
          AND alert_type::TEXT = ANY($3)
          AND status IN ('open'::alert_status, 'acknowledged'::alert_status)
        RETURNING id, alert_type::TEXT AS "alert_type!"
        "#,
        product_id.as_uuid(),
        warehouse_id.as_uuid(),
        &type_strs,
        now
    )
    .fetch_all(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(format!("résolution auto alertes stock: {err}")))?;

    for r in &rows {
        audit_events.push(AuditEvent::new(NewAuditEvent {
            actor_id: None,
            actor_ip: None,
            user_agent: Some("sunustock-worker".to_owned()),
            correlation_id: None,
            action: AuditAction::AlertResolvedAuto,
            resource_type: AuditResourceType::Alert,
            resource_id: Some(r.id),
            outcome: Some(AuditOutcome::Success),
            before_state: Some(json!({ "status": "active", "alert_type": r.alert_type })),
            after_state: Some(json!({ "status": "resolved", "reason": reason })),
            occurred_at: now,
        }));
    }

    Ok(rows.len())
}

#[allow(clippy::too_many_arguments)]
async fn resolve_batch_alerts_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    product_id: ProductId,
    warehouse_id: WarehouseId,
    batch_id: BatchId,
    types: &[AlertType],
    now: DateTime<Utc>,
    reason: &str,
    audit_events: &mut Vec<AuditEvent>,
) -> Result<usize, AppError> {
    let type_strs: Vec<String> = types.iter().map(|t| t.as_str().to_owned()).collect();
    let rows = sqlx::query!(
        r#"
        UPDATE alerts
        SET status = 'resolved'::alert_status,
            resolved_at = $5,
            updated_at = $5
        WHERE product_id = $1
          AND warehouse_id = $2
          AND batch_id = $3
          AND alert_type::TEXT = ANY($4)
          AND status IN ('open'::alert_status, 'acknowledged'::alert_status)
        RETURNING id, alert_type::TEXT AS "alert_type!"
        "#,
        product_id.as_uuid(),
        warehouse_id.as_uuid(),
        batch_id.as_uuid(),
        &type_strs,
        now
    )
    .fetch_all(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(format!("résolution auto alertes péremption: {err}")))?;

    for r in &rows {
        audit_events.push(AuditEvent::new(NewAuditEvent {
            actor_id: None,
            actor_ip: None,
            user_agent: Some("sunustock-worker".to_owned()),
            correlation_id: None,
            action: AuditAction::AlertResolvedAuto,
            resource_type: AuditResourceType::Alert,
            resource_id: Some(r.id),
            outcome: Some(AuditOutcome::Success),
            before_state: Some(json!({ "status": "active", "alert_type": r.alert_type })),
            after_state: Some(json!({ "status": "resolved", "reason": reason })),
            occurred_at: now,
        }));
    }

    Ok(rows.len())
}

fn parse_channel_vec(raw: &[String]) -> Result<Vec<AlertChannel>, AppError> {
    raw.iter()
        .map(|s| AlertChannel::from_str(s))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|err| AppError::Internal(err.to_string()))
}

fn parse_role_vec(raw: &[String]) -> Result<Vec<Role>, AppError> {
    raw.iter()
        .map(|s| Role::from_str(s))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|err| AppError::Internal(err.to_string()))
}
