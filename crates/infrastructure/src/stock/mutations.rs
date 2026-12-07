//! Transactions ACID de ventes comptoir (`POST /stock/sales`), sorties casse/vol
//! (`POST /stock/outputs`) et ajustements manuels (`POST /stock/adjustments`).

use super::{
    ActiveWarehouse, LockedProduct, LockedStockRow, NewMovementParams, audit_payload_summary,
    begin_stock_tx, build_domain_lots, check_idempotency_in_tx,
    collect_threshold_and_expiry_events_in_tx, credit_stock_level_in_tx,
    decrement_stock_level_in_tx, deterministic_sale_idempotency_uuid,
    ensure_product_accepts_movement, ensure_quantity_respects_fractional, insert_movement_in_tx,
    insert_outbox_events_in_tx, insert_stock_audit_in_tx, lock_products_in_tx,
    lock_stock_levels_in_tx, map_stock_domain_error, next_document_number_in_tx,
    save_idempotency_in_tx, sha256_hex, upsert_perishable_batch_in_tx,
    verify_active_warehouse_in_tx,
};
use crate::audit_repos::AuditWriteFaultHook;
use chrono::{DateTime, NaiveDate, Utc};
use serde_json::json;
use sqlx::{PgPool, Postgres, Transaction};
use std::collections::HashMap;
use sunustock_application::{
    AppError, CreateSaleCommand, RecordAdjustmentCommand, RecordOutputCommand, SaleLineCommand,
};
use sunustock_domain::{
    AuditAction, AuditResourceType, BatchId, BatchNumber, ComputedSaleLine, DomainError,
    DomainEvent, Money, MovementType, OutputKind, ProductId, Quantity, SaleId, SignedQuantity,
    UserId, VatRate, allocate_fefo, compute_sale_line, compute_sale_totals,
};
use sunustock_shared::{
    BatchAllocationDto, SaleDto, SaleLineDto, StockMovementDto, StockMutationResponse,
};
use uuid::Uuid;

const SCOPE_SALE: &str = "stock:sale";
const SCOPE_OUTPUT: &str = "stock:output";

// =============================================================================
// 1. Vente comptoir (`POST /api/v1/stock/sales`)
// =============================================================================

#[allow(clippy::too_many_lines)]
pub(super) async fn execute_create_sale(
    pool: &PgPool,
    cmd: CreateSaleCommand,
    audit_fault_hook: Option<&AuditWriteFaultHook>,
) -> Result<SaleDto, AppError> {
    let mut tx = begin_stock_tx(pool).await?;
    let request_hash = sha256_hex(&cmd.canonical_request_payload);

    // ADR-0004 (1) : Idempotence sérialisée avant tout verrou stock
    if let Some(ref key) = cmd.idempotency_key
        && let Some(cached) =
            check_idempotency_in_tx::<SaleDto>(&mut tx, SCOPE_SALE, key, &request_hash, cmd.now)
                .await?
    {
        tx.commit()
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;
        return Ok(cached);
    }

    let warehouse = verify_active_warehouse_in_tx(&mut tx, cmd.warehouse_id).await?;

    // Tri canonique des lignes par product_id ASC (ADR-0004)
    let mut sorted_lines = cmd.lines.clone();
    sorted_lines.sort_by_key(|l| l.product_id.as_uuid());
    let product_ids: Vec<Uuid> = sorted_lines
        .iter()
        .map(|l| l.product_id.as_uuid())
        .collect();

    // ADR-0004 (3 & 4) : Verrou products -> stock_levels dans l'ordre canonique
    let products_by_id = lock_products_in_tx(&mut tx, &product_ids).await?;
    let locked_stock = lock_stock_levels_in_tx(&mut tx, &product_ids, &[warehouse.id]).await?;

    // Validation domaine + calcul des lignes de vente (prix lus exclusivement en base)
    let mut computed_lines: Vec<(&SaleLineCommand, &LockedProduct, ComputedSaleLine)> =
        Vec::with_capacity(sorted_lines.len());
    let mut below_cump_products: Vec<Uuid> = Vec::new();
    for line in &sorted_lines {
        let product = products_by_id
            .get(&line.product_id.as_uuid())
            .ok_or(AppError::NotFound {
                resource: "product",
            })?;
        ensure_product_accepts_movement(product)?;
        let unit_price = Money::from_centimes(product.sale_price_centimes)
            .map_err(|err| AppError::Internal(err.to_string()))?;
        let unit_cost = Money::from_centimes(product.avg_purchase_price_centimes)
            .map_err(|err| AppError::Internal(err.to_string()))?;
        let vat_rate = VatRate::from_bps(product.vat_rate_bps)
            .map_err(|err| AppError::Internal(err.to_string()))?;
        let computed = compute_sale_line(
            line.product_id,
            unit_price,
            unit_cost,
            line.quantity,
            vat_rate,
            line.discount,
            product.allow_fractional,
        )
        .map_err(|err| map_stock_domain_error(&err))?;

        if computed.below_cump {
            below_cump_products.push(product.id);
        }
        computed_lines.push((line, product, computed));
    }

    let totals_input: Vec<ComputedSaleLine> = computed_lines.iter().map(|(_, _, c)| *c).collect();
    let totals = compute_sale_totals(&totals_input).map_err(|err| map_stock_domain_error(&err))?;

    let sale_id = SaleId::new();
    let receipt_number = next_document_number_in_tx(&mut tx, "sale", "VNT", cmd.now).await?;
    let sale_idem_uuid = deterministic_sale_idempotency_uuid(cmd.idempotency_key.as_deref());
    let pm_str = cmd.payment_method.as_str();

    sqlx::query!(
        r#"
        INSERT INTO sales (
            id, receipt_number, warehouse_id, seller_id, payment_method, status,
            subtotal_centimes, discount_centimes, vat_centimes, total_centimes,
            idempotency_key, origin, sold_at, created_at
        )
        VALUES (
            $1, $2, $3, $4, $5::TEXT::payment_method, 'completed'::sale_status,
            $6, $7, $8, $9, $10, 'online'::sale_origin, $11, $11
        )
        "#,
        sale_id.as_uuid(),
        receipt_number,
        warehouse.id,
        cmd.actor_id.as_uuid(),
        pm_str,
        totals.subtotal_centimes.centimes(),
        totals.discount_centimes.centimes(),
        totals.vat_centimes.centimes(),
        totals.total_centimes.centimes(),
        sale_idem_uuid,
        cmd.now
    )
    .execute(&mut *tx)
    .await
    .map_err(|err| AppError::Internal(format!("insertion vente: {err}")))?;

    let today = cmd.now.date_naive();
    let mut line_dtos = Vec::with_capacity(computed_lines.len());
    let mut events: Vec<DomainEvent> = Vec::new();

    for (line_cmd, product, computed) in computed_lines {
        let allocations = deduct_stock_for_line_in_tx(
            &mut tx,
            product,
            &warehouse,
            &locked_stock,
            None,
            line_cmd.quantity,
            MovementType::Sale,
            Some(computed.net_unit_price_centimes.centimes()),
            None,
            "sale",
            Some(sale_id.as_uuid()),
            cmd.actor_id,
            cmd.now,
            today,
            false, // Vente : lots périmés STRICTEMENT exclus (RG-09)
            &mut events,
        )
        .await?;

        let sale_line_id = Uuid::now_v7();
        sqlx::query!(
            r#"
            INSERT INTO sale_lines (
                id, sale_id, product_id, quantity, unit_price_centimes, unit_cost_centimes,
                vat_rate_bps, discount_bps, line_total_centimes
            )
            VALUES (
                $1, $2, $3, ($4::BIGINT::NUMERIC / 1000)::NUMERIC(14, 3), $5, $6, $7, $8, $9
            )
            "#,
            sale_line_id,
            sale_id.as_uuid(),
            product.id,
            line_cmd.quantity.millis(),
            product.sale_price_centimes,
            product.avg_purchase_price_centimes,
            product.vat_rate_bps,
            line_cmd.discount.bps(),
            computed.net_ttc_centimes.centimes()
        )
        .execute(&mut *tx)
        .await
        .map_err(|err| AppError::Internal(format!("insertion sale_lines: {err}")))?;

        let _ = collect_threshold_and_expiry_events_in_tx(
            &mut tx,
            product,
            warehouse.id,
            today,
            cmd.now,
            &mut events,
        )
        .await?;

        line_dtos.push(SaleLineDto {
            id: sale_line_id,
            product_id: product.id,
            product_sku: product.sku.clone(),
            product_name: product.name.clone(),
            quantity_millis: line_cmd.quantity.millis(),
            unit_price_centimes: product.sale_price_centimes,
            vat_rate_bps: product.vat_rate_bps,
            discount_bps: line_cmd.discount.bps(),
            line_total_centimes: computed.net_ttc_centimes.centimes(),
            below_cump_warning: cmd.include_cost_warnings.then_some(computed.below_cump),
            allocations: allocations
                .into_iter()
                .map(|m| BatchAllocationDto {
                    batch_id: m.batch_id,
                    batch_number: m.batch_number,
                    expiry_date: m.expiry_date,
                    quantity_millis: m.signed_quantity_millis.abs(),
                    movement_id: m.id,
                })
                .collect(),
        });
    }

    let dto = SaleDto {
        id: sale_id.as_uuid(),
        receipt_number,
        warehouse_id: warehouse.id,
        seller_id: cmd.actor_id.as_uuid(),
        payment_method: pm_str.to_owned(),
        status: "completed".to_owned(),
        subtotal_centimes: totals.subtotal_centimes.centimes(),
        discount_centimes: totals.discount_centimes.centimes(),
        vat_centimes: totals.vat_centimes.centimes(),
        total_centimes: totals.total_centimes.centimes(),
        sold_at: cmd.now,
        lines: line_dtos,
    };

    // ADR-0004 (5 & 6) : Idempotence + Transactional Outbox + Audit avant COMMIT
    if let Some(ref key) = cmd.idempotency_key {
        save_idempotency_in_tx(
            &mut tx,
            SCOPE_SALE,
            key,
            cmd.actor_id,
            &request_hash,
            201,
            &dto,
            cmd.now,
        )
        .await?;
    }

    insert_outbox_events_in_tx(&mut tx, &events).await?;

    // Audit systématique de TOUTE vente comptoir dans la même transaction ACID (`RG-24`)
    let sale_audit = cmd.request_ctx.build_audit_event(
        Some(cmd.actor_id),
        AuditAction::SaleCreated,
        AuditResourceType::Sale,
        Some(sale_id.as_uuid()),
        None,
        Some(json!({
            "receipt_number": dto.receipt_number,
            "warehouse_id": warehouse.id,
            "payment_method": dto.payment_method,
            "subtotal_centimes": dto.subtotal_centimes,
            "discount_centimes": dto.discount_centimes,
            "vat_centimes": dto.vat_centimes,
            "total_centimes": dto.total_centimes,
            "line_count": dto.lines.len(),
            "has_below_cump_discount": !below_cump_products.is_empty(),
        })),
        cmd.now,
    );
    insert_stock_audit_in_tx(&mut tx, audit_fault_hook, &sale_audit).await?;

    if !below_cump_products.is_empty() {
        let cump_audit = cmd.request_ctx.build_audit_event(
            Some(cmd.actor_id),
            AuditAction::SaleBelowCumpDiscount,
            AuditResourceType::Sale,
            Some(sale_id.as_uuid()),
            None,
            Some(json!({
                "receipt_number": dto.receipt_number,
                "warehouse_id": warehouse.id,
                "below_cump_products": below_cump_products,
                "total_centimes": dto.total_centimes,
            })),
            cmd.now,
        );
        insert_stock_audit_in_tx(&mut tx, audit_fault_hook, &cump_audit).await?;
    }

    tx.commit()
        .await
        .map_err(|err| AppError::Internal(format!("commit vente: {err}")))?;

    Ok(dto)
}

// =============================================================================
// 2. Sortie casse / vol (`POST /api/v1/stock/outputs`)
// =============================================================================

#[allow(clippy::too_many_lines)]
pub(super) async fn execute_record_output(
    pool: &PgPool,
    cmd: RecordOutputCommand,
    audit_fault_hook: Option<&AuditWriteFaultHook>,
) -> Result<StockMutationResponse, AppError> {
    let mut tx = begin_stock_tx(pool).await?;
    let request_hash = sha256_hex(&cmd.canonical_request_payload);

    if let Some(ref key) = cmd.idempotency_key
        && let Some(cached) = check_idempotency_in_tx::<StockMutationResponse>(
            &mut tx,
            SCOPE_OUTPUT,
            key,
            &request_hash,
            cmd.now,
        )
        .await?
    {
        tx.commit()
            .await
            .map_err(|err| AppError::Internal(err.to_string()))?;
        return Ok(cached);
    }

    let warehouse = verify_active_warehouse_in_tx(&mut tx, cmd.warehouse_id).await?;
    let products = lock_products_in_tx(&mut tx, &[cmd.product_id.as_uuid()]).await?;
    let product = products
        .get(&cmd.product_id.as_uuid())
        .ok_or(AppError::NotFound {
            resource: "product",
        })?;
    ensure_product_accepts_movement(product)?;
    ensure_quantity_respects_fractional(product, cmd.quantity)?;

    let locked_stock = lock_stock_levels_in_tx(&mut tx, &[product.id], &[warehouse.id]).await?;
    let balance_before_millis: i64 = locked_stock.iter().map(|r| r.quantity_millis).sum();
    let today = cmd.now.date_naive();
    let mvt_type = cmd.output_kind.to_movement_type();
    let mut events = Vec::new();

    // Casse / vol : autorise la destruction de lots périmés (include_expired = true, RG-09 / US-STK-03)
    let movements = deduct_stock_for_line_in_tx(
        &mut tx,
        product,
        &warehouse,
        &locked_stock,
        cmd.batch_id,
        cmd.quantity,
        mvt_type,
        None,
        Some(cmd.formatted_reason.as_str()),
        "manual_output",
        None,
        cmd.actor_id,
        cmd.now,
        today,
        true,
        &mut events,
    )
    .await?;

    let (wh_balance, stock_status) = collect_threshold_and_expiry_events_in_tx(
        &mut tx,
        product,
        warehouse.id,
        today,
        cmd.now,
        &mut events,
    )
    .await?;

    let response = StockMutationResponse {
        product_id: product.id,
        warehouse_id: warehouse.id,
        movement_type: mvt_type.as_str().to_owned(),
        total_signed_quantity_millis: -cmd.quantity.millis(),
        warehouse_balance_after_millis: wh_balance,
        stock_status: stock_status.as_str().to_owned(),
        movements,
    };

    if let Some(ref key) = cmd.idempotency_key {
        save_idempotency_in_tx(
            &mut tx,
            SCOPE_OUTPUT,
            key,
            cmd.actor_id,
            &request_hash,
            201,
            &response,
            cmd.now,
        )
        .await?;
    }

    insert_outbox_events_in_tx(&mut tx, &events).await?;
    let output_action = match cmd.output_kind {
        OutputKind::Breakage => AuditAction::StockOutputBreakage,
        OutputKind::Theft => AuditAction::StockOutputTheft,
    };
    let output_audit = cmd.request_ctx.build_audit_event(
        Some(cmd.actor_id),
        output_action,
        AuditResourceType::StockLevel,
        Some(product.id),
        Some(json!({
            "product_id": product.id,
            "warehouse_id": warehouse.id,
            "warehouse_balance_millis": balance_before_millis,
        })),
        Some(json!({
            "product_id": product.id,
            "warehouse_id": warehouse.id,
            "output_type": mvt_type.as_str(),
            "signed_quantity_millis": -cmd.quantity.millis(),
            "warehouse_balance_millis": wh_balance,
            "reason": cmd.reason_category,
            "comment": cmd.comment,
        })),
        cmd.now,
    );
    insert_stock_audit_in_tx(&mut tx, audit_fault_hook, &output_audit).await?;

    tx.commit()
        .await
        .map_err(|err| AppError::Internal(format!("commit sortie stock: {err}")))?;
    Ok(response)
}

// =============================================================================
// 3. Ajustement manuel (`POST /api/v1/stock/adjustments`)
// =============================================================================

#[allow(clippy::too_many_lines)]
pub(super) async fn execute_record_adjustment(
    pool: &PgPool,
    cmd: RecordAdjustmentCommand,
    audit_fault_hook: Option<&AuditWriteFaultHook>,
) -> Result<StockMutationResponse, AppError> {
    let mut tx = begin_stock_tx(pool).await?;
    let warehouse = verify_active_warehouse_in_tx(&mut tx, cmd.warehouse_id).await?;
    let products = lock_products_in_tx(&mut tx, &[cmd.product_id.as_uuid()]).await?;
    let product = products
        .get(&cmd.product_id.as_uuid())
        .ok_or(AppError::NotFound {
            resource: "product",
        })?;
    ensure_product_accepts_movement(product)?;
    let abs_qty = cmd
        .delta
        .abs_quantity()
        .map_err(|err| map_stock_domain_error(&err))?;
    ensure_quantity_respects_fractional(product, abs_qty)?;

    let locked_stock = lock_stock_levels_in_tx(&mut tx, &[product.id], &[warehouse.id]).await?;
    let balance_before_millis: i64 = locked_stock.iter().map(|r| r.quantity_millis).sum();
    let today = cmd.now.date_naive();
    let mut events = Vec::new();

    let movements = if cmd.delta.is_outflow() {
        deduct_stock_for_line_in_tx(
            &mut tx,
            product,
            &warehouse,
            &locked_stock,
            cmd.batch_id,
            abs_qty,
            MovementType::Adjustment,
            None,
            Some(cmd.reason.as_str()),
            "manual_adjustment",
            None,
            cmd.actor_id,
            cmd.now,
            today,
            true,
            &mut events,
        )
        .await?
    } else {
        let (batch_id, batch_number, expiry_date) = resolve_positive_adjustment_batch_in_tx(
            &mut tx,
            product,
            cmd.batch_id,
            cmd.batch_number.as_ref().map(BatchNumber::as_str),
            cmd.expiry_date,
            abs_qty.millis(),
            cmd.now,
        )
        .await?;
        let (_, balance_after) = credit_stock_level_in_tx(
            &mut tx,
            product.id,
            warehouse.id,
            batch_id,
            abs_qty.millis(),
        )
        .await?;
        let (mvt_dto, evt) = insert_movement_in_tx(
            &mut tx,
            NewMovementParams {
                movement_type: MovementType::Adjustment,
                signed_qty: cmd.delta,
                balance_after_millis: balance_after,
                unit_cost_centimes: product.avg_purchase_price_centimes,
                unit_price_centimes: None,
                product,
                warehouse: &warehouse,
                batch_id,
                batch_number,
                expiry_date,
                reason: Some(cmd.reason.as_str()),
                reference_type: "manual_adjustment",
                reference_id: None,
                actor_id: cmd.actor_id,
                occurred_at: cmd.now,
            },
        )
        .await?;
        events.push(evt);
        vec![mvt_dto]
    };

    let (wh_balance, stock_status) = collect_threshold_and_expiry_events_in_tx(
        &mut tx,
        product,
        warehouse.id,
        today,
        cmd.now,
        &mut events,
    )
    .await?;

    insert_outbox_events_in_tx(&mut tx, &events).await?;
    let adj_audit = cmd.request_ctx.build_audit_event(
        Some(cmd.actor_id),
        AuditAction::StockAdjustment,
        AuditResourceType::StockLevel,
        Some(product.id),
        Some(json!({
            "product_id": product.id,
            "warehouse_id": warehouse.id,
            "balance_after_millis": balance_before_millis,
        })),
        Some(audit_payload_summary(
            product.id,
            warehouse.id,
            cmd.delta.signed_millis(),
            wh_balance,
            cmd.reason.as_str(),
        )),
        cmd.now,
    );
    insert_stock_audit_in_tx(&mut tx, audit_fault_hook, &adj_audit).await?;

    tx.commit()
        .await
        .map_err(|err| AppError::Internal(format!("commit ajustement stock: {err}")))?;

    Ok(StockMutationResponse {
        product_id: product.id,
        warehouse_id: warehouse.id,
        movement_type: MovementType::Adjustment.as_str().to_owned(),
        total_signed_quantity_millis: cmd.delta.signed_millis(),
        warehouse_balance_after_millis: wh_balance,
        stock_status: stock_status.as_str().to_owned(),
        movements,
    })
}

// =============================================================================
// Déduction mutualisée (non-périssable / lot ciblé / FEFO automatique)
// =============================================================================

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(super) async fn deduct_stock_for_line_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    product: &LockedProduct,
    warehouse: &ActiveWarehouse,
    locked_stock: &[LockedStockRow],
    explicit_batch_id: Option<BatchId>,
    requested_qty: Quantity,
    movement_type: MovementType,
    unit_price_centimes: Option<i64>,
    reason: Option<&str>,
    reference_type: &str,
    reference_id: Option<Uuid>,
    actor_id: UserId,
    occurred_at: DateTime<Utc>,
    today: NaiveDate,
    include_expired: bool,
    events: &mut Vec<DomainEvent>,
) -> Result<Vec<StockMovementDto>, AppError> {
    let pid = ProductId::from_uuid(product.id);
    let row_by_batch: HashMap<Option<Uuid>, &LockedStockRow> = locked_stock
        .iter()
        .filter(|r| r.product_id == product.id && r.warehouse_id == warehouse.id)
        .map(|r| (r.batch_id, r))
        .collect();

    if !product.is_perishable {
        if explicit_batch_id.is_some() {
            return Err(AppError::Validation {
                field: "batch_id",
                message: "un produit non périssable ne possède pas de lot".to_owned(),
            });
        }
        let Some(row) = row_by_batch.get(&None).copied() else {
            return Err(AppError::Conflict(
                DomainError::InsufficientStock {
                    product_id: pid,
                    requested_millis: requested_qty.millis(),
                    available_millis: 0,
                    expired_millis: 0,
                }
                .to_string(),
            ));
        };
        if row.quantity_millis < requested_qty.millis() {
            return Err(AppError::Conflict(
                DomainError::InsufficientStock {
                    product_id: pid,
                    requested_millis: requested_qty.millis(),
                    available_millis: row.quantity_millis,
                    expired_millis: 0,
                }
                .to_string(),
            ));
        }

        let balance_after = decrement_stock_level_in_tx(tx, row.id, requested_qty.millis()).await?;
        let signed = SignedQuantity::outflow(movement_type, requested_qty)
            .map_err(|err| map_stock_domain_error(&err))?;
        let (dto, evt) = insert_movement_in_tx(
            tx,
            NewMovementParams {
                movement_type,
                signed_qty: signed,
                balance_after_millis: balance_after,
                unit_cost_centimes: product.avg_purchase_price_centimes,
                unit_price_centimes,
                product,
                warehouse,
                batch_id: None,
                batch_number: None,
                expiry_date: None,
                reason,
                reference_type,
                reference_id,
                actor_id,
                occurred_at,
            },
        )
        .await?;
        events.push(evt);
        return Ok(vec![dto]);
    }

    // Produit périssable : lot explicite OU allocation FEFO pure
    if let Some(target_batch) = explicit_batch_id {
        let Some(row) = row_by_batch.get(&Some(target_batch.as_uuid())).copied() else {
            return Err(AppError::Conflict(
                DomainError::InsufficientStock {
                    product_id: pid,
                    requested_millis: requested_qty.millis(),
                    available_millis: 0,
                    expired_millis: 0,
                }
                .to_string(),
            ));
        };
        let is_expired = row.expiry_date.is_some_and(|exp| exp < today);
        if is_expired && !include_expired {
            return Err(AppError::Conflict(
                DomainError::InsufficientStock {
                    product_id: pid,
                    requested_millis: requested_qty.millis(),
                    available_millis: 0,
                    expired_millis: row.quantity_millis,
                }
                .to_string(),
            ));
        }
        if row.quantity_millis < requested_qty.millis() {
            return Err(AppError::Conflict(
                DomainError::InsufficientStock {
                    product_id: pid,
                    requested_millis: requested_qty.millis(),
                    available_millis: row.quantity_millis,
                    expired_millis: if is_expired { row.quantity_millis } else { 0 },
                }
                .to_string(),
            ));
        }

        let balance_after = decrement_stock_level_in_tx(tx, row.id, requested_qty.millis()).await?;
        let signed = SignedQuantity::outflow(movement_type, requested_qty)
            .map_err(|err| map_stock_domain_error(&err))?;
        let (dto, evt) = insert_movement_in_tx(
            tx,
            NewMovementParams {
                movement_type,
                signed_qty: signed,
                balance_after_millis: balance_after,
                unit_cost_centimes: row
                    .batch_unit_cost_centimes
                    .unwrap_or(product.avg_purchase_price_centimes),
                unit_price_centimes,
                product,
                warehouse,
                batch_id: Some(target_batch.as_uuid()),
                batch_number: row.batch_number.clone(),
                expiry_date: row.expiry_date,
                reason,
                reference_type,
                reference_id,
                actor_id,
                occurred_at,
            },
        )
        .await?;
        events.push(evt);
        return Ok(vec![dto]);
    }

    let domain_lots = build_domain_lots(product, warehouse.id, locked_stock)?;
    let allocations = allocate_fefo(pid, &domain_lots, requested_qty, today, include_expired)
        .map_err(|err| map_stock_domain_error(&err))?;

    let mut out_movements = Vec::with_capacity(allocations.len());
    for alloc in allocations {
        let row = row_by_batch
            .get(&Some(alloc.batch_id.as_uuid()))
            .copied()
            .ok_or_else(|| {
                AppError::Internal("lot verrouillé introuvable après allocation FEFO".to_owned())
            })?;
        let balance_after =
            decrement_stock_level_in_tx(tx, row.id, alloc.quantity.millis()).await?;
        let signed = SignedQuantity::outflow(movement_type, alloc.quantity)
            .map_err(|err| map_stock_domain_error(&err))?;
        let (dto, evt) = insert_movement_in_tx(
            tx,
            NewMovementParams {
                movement_type,
                signed_qty: signed,
                balance_after_millis: balance_after,
                unit_cost_centimes: alloc.unit_cost.centimes(),
                unit_price_centimes,
                product,
                warehouse,
                batch_id: Some(alloc.batch_id.as_uuid()),
                batch_number: Some(alloc.batch_number.as_str().to_owned()),
                expiry_date: alloc.expiry_date,
                reason,
                reference_type,
                reference_id,
                actor_id,
                occurred_at,
            },
        )
        .await?;
        events.push(evt);
        out_movements.push(dto);
    }

    Ok(out_movements)
}

pub(super) async fn resolve_positive_adjustment_batch_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    product: &LockedProduct,
    explicit_batch_id: Option<BatchId>,
    batch_number: Option<&str>,
    expiry_date: Option<NaiveDate>,
    qty_millis: i64,
    now: DateTime<Utc>,
) -> Result<(Option<Uuid>, Option<String>, Option<NaiveDate>), AppError> {
    if !product.is_perishable {
        if explicit_batch_id.is_some() || expiry_date.is_some() {
            return Err(AppError::Validation {
                field: "expiry_date",
                message: DomainError::UnexpectedExpiryForNonPerishable(ProductId::from_uuid(
                    product.id,
                ))
                .to_string(),
            });
        }
        return Ok((None, None, None));
    }

    if let Some(bid) = explicit_batch_id {
        let row = sqlx::query!(
            r#"
            SELECT id, batch_number, expiry_date
            FROM product_batches
            WHERE id = $1 AND product_id = $2
            "#,
            bid.as_uuid(),
            product.id
        )
        .fetch_optional(&mut **tx)
        .await
        .map_err(|err| AppError::Internal(format!("lecture lot existant: {err}")))?
        .ok_or(AppError::NotFound { resource: "batch" })?;
        return Ok((Some(row.id), Some(row.batch_number), row.expiry_date));
    }

    let bnum = batch_number.ok_or_else(|| AppError::Validation {
        field: "batch_number",
        message: DomainError::MissingBatchForPerishable(ProductId::from_uuid(product.id))
            .to_string(),
    })?;
    let exp = expiry_date.ok_or_else(|| AppError::Validation {
        field: "expiry_date",
        message: DomainError::MissingExpiryForPerishable(ProductId::from_uuid(product.id))
            .to_string(),
    })?;

    let bid = upsert_perishable_batch_in_tx(
        tx,
        product.id,
        bnum,
        exp,
        qty_millis,
        product.avg_purchase_price_centimes,
        now,
    )
    .await?;
    Ok((Some(bid), Some(bnum.to_owned()), Some(exp)))
}
