//! Transactions ACID pour les transferts inter-dépôts (`in_transit -> received | cancelled`)
//! et les sessions d'inventaire physique (`open -> counting -> validated | cancelled`).

use super::mutations::{deduct_stock_for_line_in_tx, resolve_positive_adjustment_batch_in_tx};
use super::reads::{load_inventory_detail_in_tx, load_transfer_detail_in_tx};
use super::{
    NewMovementParams, StockMidTxHook, begin_stock_tx, collect_threshold_and_expiry_events_in_tx,
    credit_stock_level_in_tx, decrement_stock_level_in_tx, ensure_product_accepts_movement,
    ensure_quantity_respects_fractional, insert_movement_in_tx, insert_outbox_events_in_tx,
    insert_stock_audit_in_tx, lock_products_in_tx, lock_stock_levels_in_tx, map_stock_domain_error,
    next_document_number_in_tx, verify_active_warehouse_in_tx,
};
use crate::audit_repos::AuditWriteFaultHook;
use serde_json::json;
use sqlx::{PgPool, Postgres, Transaction};
use std::collections::{BTreeMap, HashMap};
use std::str::FromStr;
use sunustock_application::{
    AppError, CancelInventoryCommand, CancelTransferCommand, CreateTransferCommand,
    OpenInventoryCommand, ReceiveTransferCommand, RecordInventoryCountsCommand,
    ValidateInventoryCommand,
};
use sunustock_domain::{
    AuditAction, AuditResourceType, BatchId, BatchNumber, DomainError, DomainEvent,
    InventorySessionStatus, Money, MovementType, Quantity, SignedQuantity, TransferId,
    TransferStatus, WarehouseId, compute_inventory_line_variance,
};
use sunustock_shared::{InventorySessionDto, TransferDto};
use uuid::Uuid;

// =============================================================================
// 1. Transferts inter-dépôts (`POST /transfers`, `/receive`, `/cancel`)
// =============================================================================

#[allow(clippy::too_many_lines)]
pub(super) async fn execute_create_transfer(
    pool: &PgPool,
    cmd: CreateTransferCommand,
    mid_tx_hook: Option<&StockMidTxHook>,
    audit_fault_hook: Option<&AuditWriteFaultHook>,
) -> Result<TransferDto, AppError> {
    let mut tx = begin_stock_tx(pool).await?;

    let src_wh = verify_active_warehouse_in_tx(&mut tx, cmd.source_warehouse_id).await?;
    let dst_wh = verify_active_warehouse_in_tx(&mut tx, cmd.destination_warehouse_id).await?;

    // Tri canonique des lignes par (product_id ASC, batch_id ASC) — ADR-0004
    let mut sorted_lines = cmd.lines.clone();
    sorted_lines.sort_by_key(|l| (l.product_id.as_uuid(), l.batch_id.map(BatchId::as_uuid)));
    let product_ids: Vec<Uuid> = sorted_lines
        .iter()
        .map(|l| l.product_id.as_uuid())
        .collect();

    // Verrouille produits puis stock_levels des DEUX dépôts triés (évite tout deadlock A<->B)
    let products_by_id = lock_products_in_tx(&mut tx, &product_ids).await?;
    let locked_stock =
        lock_stock_levels_in_tx(&mut tx, &product_ids, &[src_wh.id, dst_wh.id]).await?;

    let transfer_id = TransferId::new();
    let reference = next_document_number_in_tx(&mut tx, "transfer", "TRF", cmd.now).await?;
    sqlx::query!(
        r#"
        INSERT INTO transfers (
            id, reference, source_warehouse_id, destination_warehouse_id,
            status, version, requested_by, notes, shipped_at, created_at
        )
        VALUES (
            $1, $2, $3, $4, 'in_transit'::transfer_status, 1, $5, $6, $7, $7
        )
        "#,
        transfer_id.as_uuid(),
        reference,
        src_wh.id,
        dst_wh.id,
        cmd.actor_id.as_uuid(),
        cmd.notes.as_deref(),
        cmd.now
    )
    .execute(&mut *tx)
    .await
    .map_err(|err| AppError::Internal(format!("création transfert: {err}")))?;

    let today = cmd.now.date_naive();
    let mut events: Vec<DomainEvent> = Vec::new();
    // Agrège par (product_id, batch_id) pour respecter UNIQUE NULLS NOT DISTINCT sur transfer_lines
    let mut line_totals: BTreeMap<(Uuid, Option<Uuid>), i64> = BTreeMap::new();

    for (idx, line) in sorted_lines.iter().enumerate() {
        let product = products_by_id
            .get(&line.product_id.as_uuid())
            .ok_or(AppError::NotFound {
                resource: "product",
            })?;
        ensure_product_accepts_movement(product)?;
        ensure_quantity_respects_fractional(product, line.quantity)?;

        // Transfert : lots périmés exclus (include_expired = false)
        let movements = deduct_stock_for_line_in_tx(
            &mut tx,
            product,
            &src_wh,
            &locked_stock,
            line.batch_id,
            line.quantity,
            MovementType::TransferOut,
            None,
            cmd.notes.as_deref(),
            "transfer",
            Some(transfer_id.as_uuid()),
            cmd.actor_id,
            cmd.now,
            today,
            false,
            &mut events,
        )
        .await?;

        for mvt in movements {
            let entry = line_totals.entry((product.id, mvt.batch_id)).or_insert(0);
            *entry += mvt.signed_quantity_millis.abs();
        }

        let _ = collect_threshold_and_expiry_events_in_tx(
            &mut tx,
            product,
            src_wh.id,
            today,
            cmd.now,
            &mut events,
        )
        .await?;

        // Injection de panne en milieu de transaction pour test d'atomicité
        if idx == 0
            && let Some(hook) = mid_tx_hook
        {
            hook()?;
        }
    }

    for ((pid, bid), qty_millis) in &line_totals {
        sqlx::query!(
            r#"
            INSERT INTO transfer_lines (id, transfer_id, product_id, batch_id, quantity)
            VALUES ($1, $2, $3, $4, ($5::BIGINT::NUMERIC / 1000)::NUMERIC(14, 3))
            "#,
            Uuid::now_v7(),
            transfer_id.as_uuid(),
            pid,
            *bid,
            qty_millis
        )
        .execute(&mut *tx)
        .await
        .map_err(|err| AppError::Internal(format!("insertion transfer_lines: {err}")))?;
    }

    insert_outbox_events_in_tx(&mut tx, &events).await?;
    let audit = cmd.request_ctx.build_audit_event(
        Some(cmd.actor_id),
        AuditAction::TransferCreated,
        AuditResourceType::Transfer,
        Some(transfer_id.as_uuid()),
        None,
        Some(json!({
            "reference": reference,
            "source_warehouse_id": src_wh.id,
            "destination_warehouse_id": dst_wh.id,
            "status": "in_transit",
            "line_count": line_totals.len(),
        })),
        cmd.now,
    );
    insert_stock_audit_in_tx(&mut tx, audit_fault_hook, &audit).await?;

    let detail = load_transfer_detail_in_tx(&mut tx, transfer_id.as_uuid())
        .await?
        .ok_or_else(|| AppError::Internal("transfert créé introuvable".to_owned()))?;

    tx.commit()
        .await
        .map_err(|err| AppError::Internal(format!("commit création transfert: {err}")))?;
    Ok(detail)
}

#[allow(clippy::too_many_lines)]
pub(super) async fn execute_receive_transfer(
    pool: &PgPool,
    cmd: ReceiveTransferCommand,
    mid_tx_hook: Option<&StockMidTxHook>,
    audit_fault_hook: Option<&AuditWriteFaultHook>,
) -> Result<TransferDto, AppError> {
    let mut tx = begin_stock_tx(pool).await?;

    let header = lock_transfer_header_in_tx(&mut tx, cmd.transfer_id.as_uuid()).await?;
    let current = TransferStatus::from_str(&header.status)
        .map_err(|err| AppError::Internal(err.to_string()))?;
    current
        .ensure_transition(TransferStatus::Received)
        .map_err(|err| map_stock_domain_error(&err))?;

    let dst_wh = verify_active_warehouse_in_tx(
        &mut tx,
        WarehouseId::from_uuid(header.destination_warehouse_id),
    )
    .await?;

    let lines = load_transfer_lines_for_tx(&mut tx, header.id).await?;
    let product_ids: Vec<Uuid> = lines.iter().map(|l| l.product_id).collect();
    let products_by_id = lock_products_in_tx(&mut tx, &product_ids).await?;
    let _locked = lock_stock_levels_in_tx(
        &mut tx,
        &product_ids,
        &[header.source_warehouse_id, header.destination_warehouse_id],
    )
    .await?;

    let today = cmd.now.date_naive();
    let mut events = Vec::new();
    for (idx, line) in lines.iter().enumerate() {
        let product = products_by_id
            .get(&line.product_id)
            .ok_or(AppError::NotFound {
                resource: "product",
            })?;
        let (_, balance_after) = credit_stock_level_in_tx(
            &mut tx,
            product.id,
            dst_wh.id,
            line.batch_id,
            line.quantity_millis,
        )
        .await?;
        let qty = Quantity::from_positive_millis(line.quantity_millis)
            .map_err(|err| AppError::Internal(err.to_string()))?;
        let signed = SignedQuantity::inflow(MovementType::TransferIn, qty)
            .map_err(|err| AppError::Internal(err.to_string()))?;

        let (_, evt) = insert_movement_in_tx(
            &mut tx,
            NewMovementParams {
                movement_type: MovementType::TransferIn,
                signed_qty: signed,
                balance_after_millis: balance_after,
                unit_cost_centimes: line
                    .batch_unit_cost_centimes
                    .unwrap_or(product.avg_purchase_price_centimes),
                unit_price_centimes: None,
                product,
                warehouse: &dst_wh,
                batch_id: line.batch_id,
                batch_number: line.batch_number.clone(),
                expiry_date: line.expiry_date,
                reason: cmd.notes.as_deref(),
                reference_type: "transfer",
                reference_id: Some(header.id),
                actor_id: cmd.actor_id,
                occurred_at: cmd.now,
            },
        )
        .await?;
        events.push(evt);

        let _ = collect_threshold_and_expiry_events_in_tx(
            &mut tx,
            product,
            dst_wh.id,
            today,
            cmd.now,
            &mut events,
        )
        .await?;

        if idx == 0
            && let Some(hook) = mid_tx_hook
        {
            hook()?;
        }
    }

    sqlx::query!(
        r#"
        UPDATE transfers
        SET status = 'received'::transfer_status,
            received_by = $2,
            received_at = $3,
            notes = COALESCE($4, notes),
            version = version + 1
        WHERE id = $1
        "#,
        header.id,
        cmd.actor_id.as_uuid(),
        cmd.now,
        cmd.notes.as_deref()
    )
    .execute(&mut *tx)
    .await
    .map_err(|err| AppError::Internal(format!("mise à jour transfert reçu: {err}")))?;

    insert_outbox_events_in_tx(&mut tx, &events).await?;
    let audit = cmd.request_ctx.build_audit_event(
        Some(cmd.actor_id),
        AuditAction::TransferReceived,
        AuditResourceType::Transfer,
        Some(header.id),
        Some(json!({ "status": current.as_str(), "version": header.version })),
        Some(json!({
            "status": "received",
            "version": header.version + 1,
            "destination_warehouse_id": dst_wh.id,
        })),
        cmd.now,
    );
    insert_stock_audit_in_tx(&mut tx, audit_fault_hook, &audit).await?;

    let detail = load_transfer_detail_in_tx(&mut tx, header.id)
        .await?
        .ok_or_else(|| AppError::Internal("transfert reçu introuvable".to_owned()))?;
    tx.commit()
        .await
        .map_err(|err| AppError::Internal(format!("commit réception transfert: {err}")))?;
    Ok(detail)
}

#[allow(clippy::too_many_lines)]
pub(super) async fn execute_cancel_transfer(
    pool: &PgPool,
    cmd: CancelTransferCommand,
    audit_fault_hook: Option<&AuditWriteFaultHook>,
) -> Result<TransferDto, AppError> {
    let mut tx = begin_stock_tx(pool).await?;

    let header = lock_transfer_header_in_tx(&mut tx, cmd.transfer_id.as_uuid()).await?;
    let current = TransferStatus::from_str(&header.status)
        .map_err(|err| AppError::Internal(err.to_string()))?;
    current
        .ensure_transition(TransferStatus::Cancelled)
        .map_err(|err| map_stock_domain_error(&err))?;

    let src_wh =
        verify_active_warehouse_in_tx(&mut tx, WarehouseId::from_uuid(header.source_warehouse_id))
            .await?;

    let lines = load_transfer_lines_for_tx(&mut tx, header.id).await?;
    let product_ids: Vec<Uuid> = lines.iter().map(|l| l.product_id).collect();
    let products_by_id = lock_products_in_tx(&mut tx, &product_ids).await?;
    let _locked = lock_stock_levels_in_tx(
        &mut tx,
        &product_ids,
        &[header.source_warehouse_id, header.destination_warehouse_id],
    )
    .await?;

    let today = cmd.now.date_naive();
    let mut events = Vec::new();
    for line in &lines {
        let product = products_by_id
            .get(&line.product_id)
            .ok_or(AppError::NotFound {
                resource: "product",
            })?;
        let (_, balance_after) = credit_stock_level_in_tx(
            &mut tx,
            product.id,
            src_wh.id,
            line.batch_id,
            line.quantity_millis,
        )
        .await?;
        let qty = Quantity::from_positive_millis(line.quantity_millis)
            .map_err(|err| AppError::Internal(err.to_string()))?;
        let signed = SignedQuantity::inflow(MovementType::TransferIn, qty)
            .map_err(|err| AppError::Internal(err.to_string()))?;

        let (_, evt) = insert_movement_in_tx(
            &mut tx,
            NewMovementParams {
                movement_type: MovementType::TransferIn,
                signed_qty: signed,
                balance_after_millis: balance_after,
                unit_cost_centimes: line
                    .batch_unit_cost_centimes
                    .unwrap_or(product.avg_purchase_price_centimes),
                unit_price_centimes: None,
                product,
                warehouse: &src_wh,
                batch_id: line.batch_id,
                batch_number: line.batch_number.clone(),
                expiry_date: line.expiry_date,
                reason: Some(cmd.reason.as_str()),
                reference_type: "transfer_cancel",
                reference_id: Some(header.id),
                actor_id: cmd.actor_id,
                occurred_at: cmd.now,
            },
        )
        .await?;
        events.push(evt);

        let _ = collect_threshold_and_expiry_events_in_tx(
            &mut tx,
            product,
            src_wh.id,
            today,
            cmd.now,
            &mut events,
        )
        .await?;
    }

    sqlx::query!(
        r#"
        UPDATE transfers
        SET status = 'cancelled'::transfer_status,
            cancelled_by = $2,
            cancelled_at = $3,
            cancellation_reason = $4,
            version = version + 1
        WHERE id = $1
        "#,
        header.id,
        cmd.actor_id.as_uuid(),
        cmd.now,
        cmd.reason.as_str()
    )
    .execute(&mut *tx)
    .await
    .map_err(|err| AppError::Internal(format!("annulation transfert: {err}")))?;

    insert_outbox_events_in_tx(&mut tx, &events).await?;
    let audit = cmd.request_ctx.build_audit_event(
        Some(cmd.actor_id),
        AuditAction::TransferCancelled,
        AuditResourceType::Transfer,
        Some(header.id),
        Some(json!({ "status": current.as_str(), "version": header.version })),
        Some(json!({
            "status": "cancelled",
            "version": header.version + 1,
            "reason": cmd.reason.as_str(),
        })),
        cmd.now,
    );
    insert_stock_audit_in_tx(&mut tx, audit_fault_hook, &audit).await?;

    let detail = load_transfer_detail_in_tx(&mut tx, header.id)
        .await?
        .ok_or_else(|| AppError::Internal("transfert annulé introuvable".to_owned()))?;
    tx.commit()
        .await
        .map_err(|err| AppError::Internal(format!("commit annulation transfert: {err}")))?;
    Ok(detail)
}

struct LockedTransferHeader {
    id: Uuid,
    source_warehouse_id: Uuid,
    destination_warehouse_id: Uuid,
    status: String,
    version: i64,
}

async fn lock_transfer_header_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
) -> Result<LockedTransferHeader, AppError> {
    sqlx::query_as!(
        LockedTransferHeader,
        r#"
        SELECT
            id,
            source_warehouse_id,
            destination_warehouse_id,
            status::TEXT AS "status!",
            version
        FROM transfers
        WHERE id = $1
        FOR NO KEY UPDATE
        "#,
        id
    )
    .fetch_optional(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(format!("verrouillage transfert: {err}")))?
    .ok_or(AppError::NotFound {
        resource: "transfer",
    })
}

struct LockedTransferLine {
    product_id: Uuid,
    batch_id: Option<Uuid>,
    batch_number: Option<String>,
    expiry_date: Option<chrono::NaiveDate>,
    batch_unit_cost_centimes: Option<i64>,
    quantity_millis: i64,
}

async fn load_transfer_lines_for_tx(
    tx: &mut Transaction<'_, Postgres>,
    transfer_id: Uuid,
) -> Result<Vec<LockedTransferLine>, AppError> {
    sqlx::query_as!(
        LockedTransferLine,
        r#"
        SELECT
            tl.product_id,
            tl.batch_id,
            pb.batch_number AS "batch_number?",
            pb.expiry_date AS "expiry_date?",
            pb.unit_cost_centimes AS "batch_unit_cost_centimes?",
            (tl.quantity * 1000)::BIGINT AS "quantity_millis!"
        FROM transfer_lines tl
        LEFT JOIN product_batches pb ON pb.id = tl.batch_id
        WHERE tl.transfer_id = $1
        ORDER BY tl.product_id ASC, tl.batch_id ASC NULLS FIRST
        "#,
        transfer_id
    )
    .fetch_all(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(format!("lecture lignes transfert tx: {err}")))
}

// =============================================================================
// 2. Sessions d'inventaire physique (`open -> counting -> validated | cancelled`)
// =============================================================================

pub(super) async fn execute_open_inventory(
    pool: &PgPool,
    cmd: OpenInventoryCommand,
    audit_fault_hook: Option<&AuditWriteFaultHook>,
) -> Result<InventorySessionDto, AppError> {
    let mut tx = begin_stock_tx(pool).await?;
    let wh = verify_active_warehouse_in_tx(&mut tx, cmd.warehouse_id).await?;
    let session_id = Uuid::now_v7();
    let reference = next_document_number_in_tx(&mut tx, "inventory", "INV", cmd.now).await?;

    let insert_res = sqlx::query!(
        r#"
        INSERT INTO inventory_sessions (
            id, reference, warehouse_id, status, notes, version, opened_by, opened_at, created_at
        )
        VALUES ($1, $2, $3, 'open'::inventory_session_status, $4, 1, $5, $6, $6)
        "#,
        session_id,
        reference,
        wh.id,
        cmd.notes.as_deref(),
        cmd.actor_id.as_uuid(),
        cmd.now
    )
    .execute(&mut *tx)
    .await;

    if let Err(err) = insert_res {
        if let sqlx::Error::Database(ref db_err) = err
            && db_err.code().as_deref() == Some("23505")
        {
            return Err(AppError::Conflict(format!(
                "une session d'inventaire est déjà active pour le dépôt {}",
                wh.code
            )));
        }
        return Err(AppError::Internal(format!(
            "ouverture session inventaire: {err}"
        )));
    }

    let audit = cmd.request_ctx.build_audit_event(
        Some(cmd.actor_id),
        AuditAction::InventoryOpened,
        AuditResourceType::InventorySession,
        Some(session_id),
        None,
        Some(json!({
            "reference": reference,
            "warehouse_id": wh.id,
            "status": "open",
        })),
        cmd.now,
    );
    insert_stock_audit_in_tx(&mut tx, audit_fault_hook, &audit).await?;

    let detail = load_inventory_detail_in_tx(&mut tx, session_id)
        .await?
        .ok_or_else(|| AppError::Internal("session inventaire ouverte introuvable".to_owned()))?;
    tx.commit()
        .await
        .map_err(|err| AppError::Internal(format!("commit ouverture inventaire: {err}")))?;
    Ok(detail)
}

#[allow(clippy::too_many_lines)]
pub(super) async fn execute_record_inventory_counts(
    pool: &PgPool,
    cmd: RecordInventoryCountsCommand,
    audit_fault_hook: Option<&AuditWriteFaultHook>,
) -> Result<InventorySessionDto, AppError> {
    let mut tx = begin_stock_tx(pool).await?;
    let header = lock_inventory_header_in_tx(&mut tx, cmd.session_id.as_uuid()).await?;
    let current = InventorySessionStatus::from_str(&header.status)
        .map_err(|err| AppError::Internal(err.to_string()))?;
    current
        .ensure_transition(InventorySessionStatus::Counting)
        .map_err(|err| map_stock_domain_error(&err))?;

    let product_ids: Vec<Uuid> = cmd.lines.iter().map(|l| l.product_id.as_uuid()).collect();
    let products_by_id = lock_products_in_tx(&mut tx, &product_ids).await?;
    let locked_stock =
        lock_stock_levels_in_tx(&mut tx, &product_ids, &[header.warehouse_id]).await?;
    let stock_map: HashMap<(Uuid, Option<Uuid>), i64> = locked_stock
        .iter()
        .map(|r| ((r.product_id, r.batch_id), r.quantity_millis))
        .collect();

    for line in &cmd.lines {
        let product = products_by_id
            .get(&line.product_id.as_uuid())
            .ok_or(AppError::NotFound {
                resource: "product",
            })?;
        ensure_product_accepts_movement(product)?;
        ensure_quantity_respects_fractional(product, line.counted_quantity)?;

        let (resolved_batch_id, _, _) = resolve_positive_adjustment_batch_in_tx(
            &mut tx,
            product,
            line.batch_id,
            line.batch_number.as_ref().map(BatchNumber::as_str),
            line.expiry_date,
            line.counted_quantity.millis().max(1_000),
            cmd.now,
        )
        .await?;

        let theoretical_millis = stock_map
            .get(&(product.id, resolved_batch_id))
            .copied()
            .unwrap_or(0);
        let theoretical_qty = Quantity::from_millis(theoretical_millis)
            .map_err(|err| AppError::Internal(err.to_string()))?;
        let unit_cost = Money::from_centimes(product.avg_purchase_price_centimes)
            .map_err(|err| AppError::Internal(err.to_string()))?;
        let variance =
            compute_inventory_line_variance(theoretical_qty, line.counted_quantity, unit_cost)
                .map_err(|err| map_stock_domain_error(&err))?;

        sqlx::query!(
            r#"
            INSERT INTO inventory_count_lines (
                id, session_id, product_id, batch_id,
                theoretical_quantity, counted_quantity, variance_quantity,
                unit_cost_centimes, variance_value_centimes, reason, counted_by, counted_at
            )
            VALUES (
                $1, $2, $3, $4,
                ($5::BIGINT::NUMERIC / 1000)::NUMERIC(14, 3),
                ($6::BIGINT::NUMERIC / 1000)::NUMERIC(14, 3),
                ($7::BIGINT::NUMERIC / 1000)::NUMERIC(14, 3),
                $8, $9, $10, $11, $12
            )
            ON CONFLICT (session_id, product_id, batch_id)
            DO UPDATE SET
                theoretical_quantity = EXCLUDED.theoretical_quantity,
                counted_quantity = EXCLUDED.counted_quantity,
                variance_quantity = EXCLUDED.variance_quantity,
                unit_cost_centimes = EXCLUDED.unit_cost_centimes,
                variance_value_centimes = EXCLUDED.variance_value_centimes,
                reason = EXCLUDED.reason,
                counted_by = EXCLUDED.counted_by,
                counted_at = EXCLUDED.counted_at
            "#,
            Uuid::now_v7(),
            header.id,
            product.id,
            resolved_batch_id,
            theoretical_millis,
            line.counted_quantity.millis(),
            variance.variance_millis,
            unit_cost.centimes(),
            variance.variance_value_centimes,
            line.reason.as_deref(),
            cmd.actor_id.as_uuid(),
            cmd.now
        )
        .execute(&mut *tx)
        .await
        .map_err(|err| AppError::Internal(format!("upsert ligne comptage: {err}")))?;
    }

    sqlx::query!(
        r#"
        UPDATE inventory_sessions
        SET status = 'counting'::inventory_session_status,
            version = version + 1
        WHERE id = $1
        "#,
        header.id
    )
    .execute(&mut *tx)
    .await
    .map_err(|err| AppError::Internal(format!("passage en counting: {err}")))?;

    let detail = load_inventory_detail_in_tx(&mut tx, header.id)
        .await?
        .ok_or_else(|| AppError::Internal("session comptage introuvable".to_owned()))?;

    let counts_audit = cmd.request_ctx.build_audit_event(
        Some(cmd.actor_id),
        AuditAction::InventoryCountsRecorded,
        AuditResourceType::InventorySession,
        Some(header.id),
        Some(json!({ "status": current.as_str(), "version": header.version })),
        Some(json!({
            "status": "counting",
            "version": header.version + 1,
            "lines_recorded": cmd.lines.len(),
            "total_variance_value_centimes": detail.total_variance_value_centimes,
        })),
        cmd.now,
    );
    insert_stock_audit_in_tx(&mut tx, audit_fault_hook, &counts_audit).await?;

    tx.commit()
        .await
        .map_err(|err| AppError::Internal(format!("commit comptages inventaire: {err}")))?;
    Ok(detail)
}

#[allow(clippy::too_many_lines)]
pub(super) async fn execute_validate_inventory(
    pool: &PgPool,
    cmd: ValidateInventoryCommand,
    mid_tx_hook: Option<&StockMidTxHook>,
    audit_fault_hook: Option<&AuditWriteFaultHook>,
) -> Result<InventorySessionDto, AppError> {
    let mut tx = begin_stock_tx(pool).await?;
    let header = lock_inventory_header_in_tx(&mut tx, cmd.session_id.as_uuid()).await?;
    let current = InventorySessionStatus::from_str(&header.status)
        .map_err(|err| AppError::Internal(err.to_string()))?;
    current
        .ensure_transition(InventorySessionStatus::Validated)
        .map_err(|err| map_stock_domain_error(&err))?;

    let wh =
        verify_active_warehouse_in_tx(&mut tx, WarehouseId::from_uuid(header.warehouse_id)).await?;

    let count_lines = sqlx::query!(
        r#"
        SELECT
            l.id,
            l.product_id,
            l.batch_id,
            pb.batch_number AS "batch_number?",
            pb.expiry_date AS "expiry_date?",
            (l.counted_quantity * 1000)::BIGINT AS "counted_millis!",
            l.reason
        FROM inventory_count_lines l
        LEFT JOIN product_batches pb ON pb.id = l.batch_id
        WHERE l.session_id = $1
        ORDER BY l.product_id ASC, l.batch_id ASC NULLS FIRST
        FOR UPDATE OF l
        "#,
        header.id
    )
    .fetch_all(&mut *tx)
    .await
    .map_err(|err| AppError::Internal(format!("verrouillage lignes inventaire: {err}")))?;

    if count_lines.is_empty() {
        return Err(AppError::Conflict(
            DomainError::EmptyInventorySession.to_string(),
        ));
    }

    let product_ids: Vec<Uuid> = count_lines.iter().map(|l| l.product_id).collect();
    let products_by_id = lock_products_in_tx(&mut tx, &product_ids).await?;
    let locked_stock = lock_stock_levels_in_tx(&mut tx, &product_ids, &[wh.id]).await?;
    let stock_by_key: HashMap<(Uuid, Option<Uuid>), (Uuid, i64)> = locked_stock
        .iter()
        .map(|r| ((r.product_id, r.batch_id), (r.id, r.quantity_millis)))
        .collect();

    let today = cmd.now.date_naive();
    let mut events = Vec::new();
    let mut adjustments_generated: usize = 0;

    for (idx, line) in count_lines.iter().enumerate() {
        let product = products_by_id
            .get(&line.product_id)
            .ok_or(AppError::NotFound {
                resource: "product",
            })?;
        ensure_product_accepts_movement(product)?;

        let existing_stock = stock_by_key.get(&(product.id, line.batch_id)).copied();
        let current_theoretical_millis = existing_stock.map_or(0, |(_, qty)| qty);
        let theoretical_qty = Quantity::from_millis(current_theoretical_millis)
            .map_err(|err| AppError::Internal(err.to_string()))?;
        let counted_qty = Quantity::from_millis(line.counted_millis)
            .map_err(|err| AppError::Internal(err.to_string()))?;
        let unit_cost = Money::from_centimes(product.avg_purchase_price_centimes)
            .map_err(|err| AppError::Internal(err.to_string()))?;
        let variance = compute_inventory_line_variance(theoretical_qty, counted_qty, unit_cost)
            .map_err(|err| map_stock_domain_error(&err))?;

        // Met à jour la ligne d'inventaire avec le solde théorique verrouillé au moment de la validation
        sqlx::query!(
            r#"
            UPDATE inventory_count_lines
            SET theoretical_quantity = ($2::BIGINT::NUMERIC / 1000)::NUMERIC(14, 3),
                variance_quantity = ($3::BIGINT::NUMERIC / 1000)::NUMERIC(14, 3),
                unit_cost_centimes = $4,
                variance_value_centimes = $5
            WHERE id = $1
            "#,
            line.id,
            current_theoretical_millis,
            variance.variance_millis,
            unit_cost.centimes(),
            variance.variance_value_centimes
        )
        .execute(&mut *tx)
        .await
        .map_err(|err| AppError::Internal(format!("actualisation variance inventaire: {err}")))?;

        if variance.variance_millis != 0 {
            let signed =
                SignedQuantity::for_movement(MovementType::Adjustment, variance.variance_millis)
                    .map_err(|err| map_stock_domain_error(&err))?;
            let balance_after = if variance.variance_millis > 0 {
                let (_, bal) = credit_stock_level_in_tx(
                    &mut tx,
                    product.id,
                    wh.id,
                    line.batch_id,
                    variance.variance_millis,
                )
                .await?;
                bal
            } else {
                let (sl_id, _) = existing_stock.ok_or_else(|| {
                    AppError::Internal("stock_level manquant pour écart négatif".to_owned())
                })?;
                decrement_stock_level_in_tx(&mut tx, sl_id, variance.variance_millis.abs()).await?
            };

            let reason_text = match line.reason.as_deref() {
                Some(r) if r.trim().len() >= 5 => format!("Inventaire {} : {r}", header.reference),
                _ => format!("Écart validé lors de l'inventaire {}", header.reference),
            };

            let (_, evt) = insert_movement_in_tx(
                &mut tx,
                NewMovementParams {
                    movement_type: MovementType::Adjustment,
                    signed_qty: signed,
                    balance_after_millis: balance_after,
                    unit_cost_centimes: unit_cost.centimes(),
                    unit_price_centimes: None,
                    product,
                    warehouse: &wh,
                    batch_id: line.batch_id,
                    batch_number: line.batch_number.clone(),
                    expiry_date: line.expiry_date,
                    reason: Some(&reason_text),
                    reference_type: "inventory",
                    reference_id: Some(header.id),
                    actor_id: cmd.actor_id,
                    occurred_at: cmd.now,
                },
            )
            .await?;
            events.push(evt);
            adjustments_generated += 1;

            let _ = collect_threshold_and_expiry_events_in_tx(
                &mut tx,
                product,
                wh.id,
                today,
                cmd.now,
                &mut events,
            )
            .await?;

            if idx == 0
                && let Some(hook) = mid_tx_hook
            {
                hook()?;
            }
        }
    }

    sqlx::query!(
        r#"
        UPDATE inventory_sessions
        SET status = 'validated'::inventory_session_status,
            validated_by = $2,
            validated_at = $3,
            notes = COALESCE($4, notes),
            version = version + 1
        WHERE id = $1
        "#,
        header.id,
        cmd.actor_id.as_uuid(),
        cmd.now,
        cmd.notes.as_deref()
    )
    .execute(&mut *tx)
    .await
    .map_err(|err| AppError::Internal(format!("validation session inventaire: {err}")))?;

    let detail = load_inventory_detail_in_tx(&mut tx, header.id)
        .await?
        .ok_or_else(|| AppError::Internal("session validée introuvable".to_owned()))?;

    insert_outbox_events_in_tx(&mut tx, &events).await?;
    let audit = cmd.request_ctx.build_audit_event(
        Some(cmd.actor_id),
        AuditAction::InventoryValidated,
        AuditResourceType::InventorySession,
        Some(header.id),
        Some(json!({ "status": current.as_str(), "version": header.version })),
        Some(json!({
            "reference": detail.reference,
            "status": "validated",
            "adjustments_generated": adjustments_generated,
            "total_variance_value_centimes": detail.total_variance_value_centimes,
        })),
        cmd.now,
    );
    insert_stock_audit_in_tx(&mut tx, audit_fault_hook, &audit).await?;

    tx.commit()
        .await
        .map_err(|err| AppError::Internal(format!("commit validation inventaire: {err}")))?;
    Ok(detail)
}

pub(super) async fn execute_cancel_inventory(
    pool: &PgPool,
    cmd: CancelInventoryCommand,
    audit_fault_hook: Option<&AuditWriteFaultHook>,
) -> Result<InventorySessionDto, AppError> {
    let mut tx = begin_stock_tx(pool).await?;
    let header = lock_inventory_header_in_tx(&mut tx, cmd.session_id.as_uuid()).await?;
    let current = InventorySessionStatus::from_str(&header.status)
        .map_err(|err| AppError::Internal(err.to_string()))?;
    current
        .ensure_transition(InventorySessionStatus::Cancelled)
        .map_err(|err| map_stock_domain_error(&err))?;

    sqlx::query!(
        r#"
        UPDATE inventory_sessions
        SET status = 'cancelled'::inventory_session_status,
            cancelled_by = $2,
            cancelled_at = $3,
            cancellation_reason = $4,
            version = version + 1
        WHERE id = $1
        "#,
        header.id,
        cmd.actor_id.as_uuid(),
        cmd.now,
        cmd.reason.as_str()
    )
    .execute(&mut *tx)
    .await
    .map_err(|err| AppError::Internal(format!("annulation session inventaire: {err}")))?;

    let audit = cmd.request_ctx.build_audit_event(
        Some(cmd.actor_id),
        AuditAction::InventoryCancelled,
        AuditResourceType::InventorySession,
        Some(header.id),
        Some(json!({ "status": current.as_str(), "version": header.version })),
        Some(json!({
            "status": "cancelled",
            "reason": cmd.reason.as_str(),
        })),
        cmd.now,
    );
    insert_stock_audit_in_tx(&mut tx, audit_fault_hook, &audit).await?;

    let detail = load_inventory_detail_in_tx(&mut tx, header.id)
        .await?
        .ok_or_else(|| AppError::Internal("session annulée introuvable".to_owned()))?;
    tx.commit()
        .await
        .map_err(|err| AppError::Internal(format!("commit annulation inventaire: {err}")))?;
    Ok(detail)
}

struct LockedInventoryHeader {
    id: Uuid,
    reference: String,
    warehouse_id: Uuid,
    status: String,
    version: i64,
}

async fn lock_inventory_header_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
) -> Result<LockedInventoryHeader, AppError> {
    sqlx::query_as!(
        LockedInventoryHeader,
        r#"
        SELECT
            id,
            reference,
            warehouse_id,
            status::TEXT AS "status!",
            version
        FROM inventory_sessions
        WHERE id = $1
        FOR NO KEY UPDATE
        "#,
        id
    )
    .fetch_optional(&mut **tx)
    .await
    .map_err(|err| AppError::Internal(format!("verrouillage inventaire: {err}")))?
    .ok_or(AppError::NotFound {
        resource: "inventory_session",
    })
}
