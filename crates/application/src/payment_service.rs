//! Service applicatif du sous-domaine **Paiements fournisseurs Wave** (`EP-06` — P13).
//!
//! Orchestre les cas d'usage métier en respectant strictement :
//! - l'architecture hexagonale (aucune dépendance SQL/HTTP directe) ;
//! - l'initiation en 2 phases (zéro verrou SQL pendant l'appel réseau vers Wave — ADR-0004) ;
//! - le bail anti-course sur les retries concurrents (`gateway_attempt_locked_until` — Amendement 7) ;
//! - la vérification HMAC-SHA256 avant tout accès base ou parsing JSON (Amendement 5) ;
//! - le cloisonnement fail-closed `StockManager` sur `user_warehouses` (Amendement 12).

use chrono::Duration;
use serde_json::json;
use std::str::FromStr;
use std::sync::Arc;
use sunustock_domain::{
    AuditAction, AuditResourceType, DisputeReason, DisputeResolutionOutcome, PaymentAmount,
    PaymentId, PaymentIdempotencyKey, PaymentLedgerItem, PaymentStatusHistoryEntry,
    PaymentSubStatus, Permission, PurchaseOrderId, PurchaseOrderPaymentSummary, Role, WarehouseId,
    WavePhoneNumber, is_recent_wave_phone_change,
};
use sunustock_shared::{
    DisputePaymentRequest, InitiatePaymentRequest, PaymentHistoryResponse,
    PaymentReconcileResultDto, PaymentStatusHistoryEntryDto, PurchaseOrderPaymentsResponse,
    ResolveDisputeRequest, SupplierPaymentDto, WaveWebhookAckResponse,
};

use crate::auth_service::{AuthenticatedPrincipal, RequestContext};
use crate::error::AppError;
use crate::payment_ports::{
    ApplyReconciliationCommand, ApplyWaveWebhookCommand, ApplyWaveWebhookOutcome,
    DEFAULT_GATEWAY_ATTEMPT_LEASE_SECS, FailGatewayInitiationCommand,
    FinalizeGatewayInitiationCommand, GatewayInitiateRequest, GatewayPaymentStatus,
    OpenPaymentDisputeCommand, PaymentGateway, PaymentGatewayError, PaymentReconcileSweepSummary,
    ReservePaymentCommand, ReservePaymentOutcome, ResolvePaymentDisputeCommand,
    SupplierPaymentRecord, SupplierPaymentRepository, SupplierPaymentUnitOfWork,
    WebhookVerificationError,
};
use crate::ports::{Clock, WarehouseAccessRepository};

/// Résultat d'une initiation de règlement distinguant création initiale (`201`) et rejeu idempotent (`200`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InitiatePaymentResult {
    /// Représentation DTO complète du règlement.
    pub payment: SupplierPaymentDto,
    /// `true` si la réponse provient d'un rejeu idempotent sur une `Idempotency-Key` déjà traitée.
    pub replayed: bool,
}

/// Convertit un [`SupplierPaymentRecord`] enrichi en [`SupplierPaymentDto`].
#[must_use]
pub fn to_payment_dto(record: &SupplierPaymentRecord, simulated: bool) -> SupplierPaymentDto {
    let p = &record.payment;
    let recent_phone_change_flagged =
        is_recent_wave_phone_change(record.supplier_wave_phone_changed_at, p.initiated_at);
    SupplierPaymentDto {
        id: p.id.as_uuid(),
        purchase_order_id: p.purchase_order_id.as_uuid(),
        order_number: record.order_number.clone(),
        supplier_id: p.supplier_id.as_uuid(),
        supplier_name: record.supplier_name.clone(),
        amount_centimes: p.amount.centimes(),
        amount_fcfa: p.amount.fcfa(),
        status: p.state.status().as_str().to_owned(),
        status_label_fr: p.state.status().label_fr().to_owned(),
        sub_status: p.state.sub_status().as_str().to_owned(),
        sub_status_label_fr: p.state.sub_status().label_fr().to_owned(),
        recipient_phone: p.recipient_phone.clone(),
        wave_reference: p.wave_reference.as_ref().map(|r| r.as_str().to_owned()),
        wave_checkout_url: p.wave_checkout_url.clone(),
        idempotency_key: p.idempotency_key.as_uuid(),
        dispute_reason: p.dispute_reason.clone(),
        failure_reason: p.failure_reason.clone(),
        resolution_reason: p.resolution_reason.clone(),
        simulated,
        recent_phone_change_flagged,
        version: p.version,
        initiated_by: p.initiated_by.as_uuid(),
        initiated_at: p.initiated_at,
        settled_at: p.settled_at,
        updated_at: p.updated_at,
    }
}

/// Convertit une entrée d'historique domaine en DTO public.
#[must_use]
pub fn to_payment_history_entry_dto(
    entry: &PaymentStatusHistoryEntry,
) -> PaymentStatusHistoryEntryDto {
    PaymentStatusHistoryEntryDto {
        id: entry.id,
        payment_id: entry.payment_id.as_uuid(),
        from_status: entry.from_status.map(|s| s.as_str().to_owned()),
        to_status: entry.to_status.as_str().to_owned(),
        from_sub_status: entry.from_sub_status.map(|s| s.as_str().to_owned()),
        to_sub_status: entry.to_sub_status.as_str().to_owned(),
        changed_by: entry.changed_by.map(sunustock_domain::UserId::as_uuid),
        reason: entry.reason.clone(),
        metadata: entry.metadata.clone(),
        changed_at: entry.changed_at,
    }
}

/// Service applicatif du module Paiements fournisseurs Wave (`EP-06`).
#[derive(Clone)]
pub struct SupplierPaymentService {
    payments: Arc<dyn SupplierPaymentRepository>,
    uow: Arc<dyn SupplierPaymentUnitOfWork>,
    gateway: Arc<dyn PaymentGateway>,
    warehouse_access: Arc<dyn WarehouseAccessRepository>,
    clock: Arc<dyn Clock>,
    attempt_lease_seconds: i64,
}

impl SupplierPaymentService {
    /// Construit le service avec ses ports hexagonaux injectés.
    #[must_use]
    pub fn new(
        payments: Arc<dyn SupplierPaymentRepository>,
        uow: Arc<dyn SupplierPaymentUnitOfWork>,
        gateway: Arc<dyn PaymentGateway>,
        warehouse_access: Arc<dyn WarehouseAccessRepository>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            payments,
            uow,
            gateway,
            warehouse_access,
            clock,
            attempt_lease_seconds: DEFAULT_GATEWAY_ATTEMPT_LEASE_SECS,
        }
    }

    /// Personnalise la durée du bail d'appel passerelle (`gateway_attempt_locked_until`).
    #[must_use]
    pub const fn with_attempt_lease_seconds(mut self, seconds: i64) -> Self {
        self.attempt_lease_seconds = if seconds < 1 { 1 } else { seconds };
        self
    }

    /// Indique si la passerelle active opère en mode simulé (`mock` ou `sandbox`).
    #[must_use]
    pub fn is_simulated(&self) -> bool {
        self.gateway.is_simulated()
    }

    // =========================================================================
    // Lecture (Admin complet ; StockManager fail-closed user_warehouses ; Seller 403)
    // =========================================================================

    /// Liste les règlements d'un bon de commande avec leur synthèse financière.
    pub async fn list_for_purchase_order(
        &self,
        principal: &AuthenticatedPrincipal,
        purchase_order_id: PurchaseOrderId,
    ) -> Result<PurchaseOrderPaymentsResponse, AppError> {
        ensure_permission(principal, Permission::SupplierPaymentRead)?;
        let allowed_warehouses = self.load_stock_manager_warehouses(principal).await?;

        let snapshot = self
            .payments
            .list_for_purchase_order(purchase_order_id)
            .await?
            .ok_or(AppError::NotFound {
                resource: "purchase_order",
            })?;

        ensure_warehouse_scope(allowed_warehouses.as_deref(), snapshot.warehouse_id)?;

        let ledger: Vec<PaymentLedgerItem> = snapshot
            .payments
            .iter()
            .map(|r| r.payment.to_ledger_item())
            .collect();
        let summary = PurchaseOrderPaymentSummary::compute(snapshot.order_total_centimes, &ledger)
            .map_err(|e| AppError::Internal(format!("bilan paiements corrompu: {e}")))?;

        let simulated = self.gateway.is_simulated();
        let items = snapshot
            .payments
            .iter()
            .map(|r| to_payment_dto(r, simulated))
            .collect();

        Ok(PurchaseOrderPaymentsResponse {
            purchase_order_id: snapshot.purchase_order_id.as_uuid(),
            order_number: snapshot.order_number,
            order_status: snapshot.order_status.as_str().to_owned(),
            order_total_centimes: summary.order_total_centimes,
            paid_centimes: summary.paid_centimes,
            pending_centimes: summary.pending_centimes,
            open_dispute_centimes: summary.open_dispute_centimes,
            remaining_due_centimes: summary.remaining_due_centimes,
            remaining_initiatable_centimes: summary.remaining_initiatable_centimes,
            is_fully_settled_for_po: summary.is_fully_settled_for_po,
            simulated,
            items,
        })
    }

    /// Retourne le détail complet d'un règlement fournisseur.
    pub async fn get_payment(
        &self,
        principal: &AuthenticatedPrincipal,
        payment_id: PaymentId,
    ) -> Result<SupplierPaymentDto, AppError> {
        ensure_permission(principal, Permission::SupplierPaymentRead)?;
        let allowed_warehouses = self.load_stock_manager_warehouses(principal).await?;

        let record = self
            .payments
            .find_by_id(payment_id)
            .await?
            .ok_or(AppError::NotFound {
                resource: "supplier_payment",
            })?;

        ensure_warehouse_scope(allowed_warehouses.as_deref(), record.warehouse_id)?;

        Ok(to_payment_dto(&record, self.gateway.is_simulated()))
    }

    /// Retourne l'historique chronologique complet des transitions d'un règlement.
    pub async fn get_history(
        &self,
        principal: &AuthenticatedPrincipal,
        payment_id: PaymentId,
    ) -> Result<PaymentHistoryResponse, AppError> {
        ensure_permission(principal, Permission::SupplierPaymentRead)?;
        let allowed_warehouses = self.load_stock_manager_warehouses(principal).await?;

        let record = self
            .payments
            .find_by_id(payment_id)
            .await?
            .ok_or(AppError::NotFound {
                resource: "supplier_payment",
            })?;

        ensure_warehouse_scope(allowed_warehouses.as_deref(), record.warehouse_id)?;

        let entries = self.payments.list_history(payment_id).await?;
        Ok(PaymentHistoryResponse {
            payment_id: payment_id.as_uuid(),
            items: entries.iter().map(to_payment_history_entry_dto).collect(),
        })
    }

    // =========================================================================
    // Initiation en 2 phases (Admin seul, Idempotency-Key obligatoire, zéro verrou sur HTTP)
    // =========================================================================

    /// Initie un règlement fournisseur Wave (partiel ou total) sur un bon de commande `received`.
    pub async fn initiate_payment(
        &self,
        principal: &AuthenticatedPrincipal,
        purchase_order_id: PurchaseOrderId,
        req: &InitiatePaymentRequest,
        idempotency_key_raw: Option<&str>,
        ctx: &RequestContext,
    ) -> Result<InitiatePaymentResult, AppError> {
        ensure_permission(principal, Permission::SupplierPaymentManage)?;

        let raw_key = idempotency_key_raw.ok_or_else(|| AppError::Validation {
            field: "Idempotency-Key",
            message:
                "l'en-tête HTTP Idempotency-Key (UUID) est obligatoire pour initier un règlement"
                    .to_owned(),
        })?;
        let idempotency_key =
            PaymentIdempotencyKey::parse(raw_key).map_err(|err| AppError::Validation {
                field: "Idempotency-Key",
                message: err.to_string(),
            })?;
        let amount = PaymentAmount::from_centimes(req.amount_centimes).map_err(|err| {
            AppError::Validation {
                field: "amount_centimes",
                message: err.to_string(),
            }
        })?;

        let now = self.clock.now();
        let lease_until = now + Duration::seconds(self.attempt_lease_seconds);
        let simulated = self.gateway.is_simulated();

        // Phase 1 : réservation transactionnelle courte (verrous ADR-0004 libérés au COMMIT)
        let reserve_outcome = self
            .uow
            .reserve_payment(ReservePaymentCommand {
                purchase_order_id,
                amount,
                idempotency_key,
                actor_id: principal.user_id,
                now,
                lease_until,
                simulated,
                request_ctx: ctx.clone(),
            })
            .await?;

        let record = match reserve_outcome {
            ReservePaymentOutcome::ReplayExisting { record } => {
                return Ok(InitiatePaymentResult {
                    payment: to_payment_dto(&record, simulated),
                    replayed: true,
                });
            }
            ReservePaymentOutcome::ReservedForGateway { record, .. } => record,
        };

        let recipient_phone = WavePhoneNumber::parse(&record.payment.recipient_phone)
            .map_err(|err| AppError::Internal(format!("recipient_phone corrompu: {err}")))?;

        let gw_req = GatewayInitiateRequest {
            payment_id: record.payment.id,
            idempotency_key,
            amount: record.payment.amount,
            recipient_phone,
            recipient_name: record.supplier_name.clone(),
            payment_reason: format!("Règlement BC {} — SunuStock", record.order_number),
        };

        // Phase 2 : appel réseau Wave strictement HORS transaction SQL (zéro verrou détenu)
        let gw_result = self.gateway.initiate(&gw_req).await;

        // Phase 3 : finalisation transactionnelle courte
        self.complete_gateway_initiation(
            principal.user_id,
            purchase_order_id,
            record.payment.id,
            gw_result,
            simulated,
            ctx,
        )
        .await
    }

    async fn complete_gateway_initiation(
        &self,
        actor_id: sunustock_domain::UserId,
        purchase_order_id: PurchaseOrderId,
        payment_id: PaymentId,
        gw_result: Result<crate::payment_ports::GatewayInitiateResponse, PaymentGatewayError>,
        simulated: bool,
        ctx: &RequestContext,
    ) -> Result<InitiatePaymentResult, AppError> {
        let phase3_now = self.clock.now();
        match gw_result {
            Ok(response) => {
                let finalized = self
                    .uow
                    .finalize_gateway_initiation(FinalizeGatewayInitiationCommand {
                        purchase_order_id,
                        payment_id,
                        response,
                        actor_id,
                        now: phase3_now,
                        simulated,
                        request_ctx: ctx.clone(),
                    })
                    .await?;
                Ok(InitiatePaymentResult {
                    payment: to_payment_dto(&finalized, simulated),
                    replayed: false,
                })
            }
            Err(PaymentGatewayError::Rejected { code, message }) => {
                let reason = format!("Rejet passerelle ({code}) : {message}");
                let _failed = self
                    .uow
                    .fail_gateway_initiation(FailGatewayInitiationCommand {
                        purchase_order_id,
                        payment_id,
                        reason: reason.clone(),
                        actor_id,
                        now: phase3_now,
                        simulated,
                        request_ctx: ctx.clone(),
                    })
                    .await?;
                Err(AppError::Validation {
                    field: "payment",
                    message: reason,
                })
            }
            Err(PaymentGatewayError::Timeout(detail)) => {
                let _ = self
                    .uow
                    .release_gateway_attempt_lease(purchase_order_id, payment_id, phase3_now)
                    .await;
                tracing::warn!(
                    payment_id = %payment_id,
                    detail = %detail,
                    "Timeout passerelle Wave lors de l'initiation ; bail libéré pour retry idempotent"
                );
                Err(AppError::GatewayTimeout(
                    "La passerelle Wave n'a pas répondu dans le délai imparti. Réessayez avec la même Idempotency-Key."
                        .to_owned(),
                ))
            }
            Err(
                PaymentGatewayError::Unavailable(detail)
                | PaymentGatewayError::InvalidResponse(detail),
            ) => {
                let _ = self
                    .uow
                    .release_gateway_attempt_lease(purchase_order_id, payment_id, phase3_now)
                    .await;
                tracing::warn!(
                    payment_id = %payment_id,
                    detail = %detail,
                    "Passerelle Wave indisponible lors de l'initiation ; bail libéré pour retry idempotent"
                );
                Err(AppError::BadGateway(
                    "La passerelle Wave est temporairement indisponible. Réessayez avec la même Idempotency-Key."
                        .to_owned(),
                ))
            }
        }
    }

    // =========================================================================
    // Webhook Wave signé HMAC-SHA256 (Amendements 5, 6, 14)
    // =========================================================================

    /// Traite un webhook entrant `POST /api/v1/webhooks/wave`.
    ///
    /// Ordre impératif :
    /// 1. Vérification cryptographique `Wave-Signature` + anti-rejeu temporel AVANT tout accès DB ou JSON.
    /// 2. Lecture sans verrou du paiement cible.
    /// 3. Transaction verrouillant `purchase_orders` → `supplier_payments` (ADR-0004).
    pub async fn handle_wave_webhook(
        &self,
        signature_header: Option<&str>,
        raw_body: &[u8],
        ctx: &RequestContext,
    ) -> Result<WaveWebhookAckResponse, AppError> {
        let now = self.clock.now();

        // 1. Cryptographie + anti-rejeu AVANT DB et AVANT JSON
        let verified = self
            .gateway
            .verify_webhook(signature_header, raw_body, now)
            .map_err(|err| match err {
                WebhookVerificationError::MissingSignature
                | WebhookVerificationError::InvalidSignature
                | WebhookVerificationError::TimestampOutOfTolerance { .. } => {
                    AppError::Unauthorized("Signature webhook Wave invalide ou expirée.".to_owned())
                }
                WebhookVerificationError::MalformedPayload(_) => {
                    AppError::BadRequest("Charge utile JSON du webhook Wave invalide.".to_owned())
                }
            })?;

        let event_id = verified.event_id.clone();

        // 2. Lecture SANS verrou (Amendement 6) pour identifier (purchase_order_id, payment_id)
        let maybe_record = self
            .payments
            .find_by_gateway_lookup(
                verified.client_reference,
                verified.wave_reference.as_deref(),
            )
            .await?;

        let Some(record) = maybe_record else {
            // Paiement inconnu -> 200 OK + trace d'audit sans aucun secret (Amendement 5)
            let audit = ctx.build_audit_event(
                None,
                AuditAction::PaymentWebhookReceived,
                AuditResourceType::Webhook,
                None,
                None,
                Some(json!({
                    "event_id": verified.event_id,
                    "event_type": verified.event_type,
                    "payload_sha256": verified.payload_sha256,
                    "client_reference": verified.client_reference.map(PaymentId::as_uuid),
                    "wave_reference": verified.wave_reference,
                    "resolution": "unknown_payment",
                    "simulated": self.gateway.is_simulated(),
                })),
                now,
            );
            self.uow.record_standalone_audit(audit).await?;
            return Ok(WaveWebhookAckResponse {
                received: true,
                outcome: "unknown_payment_logged".to_owned(),
                event_id,
            });
        };

        // 3. Application transactionnelle sous verrous ADR-0004 (purchase_orders -> supplier_payments)
        let outcome = self
            .uow
            .apply_wave_webhook(ApplyWaveWebhookCommand {
                purchase_order_id: record.payment.purchase_order_id,
                payment_id: record.payment.id,
                event: verified,
                now,
                simulated: self.gateway.is_simulated(),
                request_ctx: ctx.clone(),
            })
            .await?;

        match outcome {
            ApplyWaveWebhookOutcome::Processed => Ok(WaveWebhookAckResponse {
                received: true,
                outcome: "processed".to_owned(),
                event_id,
            }),
            ApplyWaveWebhookOutcome::DuplicateIgnored => Ok(WaveWebhookAckResponse {
                received: true,
                outcome: "duplicate_ignored".to_owned(),
                event_id,
            }),
            ApplyWaveWebhookOutcome::AlreadySettled => Ok(WaveWebhookAckResponse {
                received: true,
                outcome: "already_settled".to_owned(),
                event_id,
            }),
            ApplyWaveWebhookOutcome::StateConflictLogged => Ok(WaveWebhookAckResponse {
                received: true,
                outcome: "state_conflict_logged".to_owned(),
                event_id,
            }),
            ApplyWaveWebhookOutcome::SecurityMismatchRejected => Err(AppError::Validation {
                field: "webhook",
                message: "Incohérence détectée entre le webhook Wave et le règlement enregistré."
                    .to_owned(),
            }),
        }
    }

    // =========================================================================
    // Litiges et régularisation (Admin seul, interdit après BC `settled`)
    // =========================================================================

    /// Ouvre un litige sur un règlement (`pending/initiated` ou `paid/*`, interdit si BC `settled`).
    pub async fn open_dispute(
        &self,
        principal: &AuthenticatedPrincipal,
        payment_id: PaymentId,
        req: &DisputePaymentRequest,
        ctx: &RequestContext,
    ) -> Result<SupplierPaymentDto, AppError> {
        ensure_permission(principal, Permission::SupplierPaymentManage)?;
        let reason = DisputeReason::parse(&req.reason).map_err(|err| AppError::Validation {
            field: "reason",
            message: err.to_string(),
        })?;

        let existing = self
            .payments
            .find_by_id(payment_id)
            .await?
            .ok_or(AppError::NotFound {
                resource: "supplier_payment",
            })?;

        let updated = self
            .uow
            .open_dispute(OpenPaymentDisputeCommand {
                purchase_order_id: existing.payment.purchase_order_id,
                payment_id,
                reason,
                actor_id: principal.user_id,
                now: self.clock.now(),
                request_ctx: ctx.clone(),
            })
            .await?;

        Ok(to_payment_dto(&updated, self.gateway.is_simulated()))
    }

    /// Arbitre un litige ouvert (`pay_supplier` ou `refund_cancel`).
    pub async fn resolve_dispute(
        &self,
        principal: &AuthenticatedPrincipal,
        payment_id: PaymentId,
        req: &ResolveDisputeRequest,
        ctx: &RequestContext,
    ) -> Result<SupplierPaymentDto, AppError> {
        ensure_permission(principal, Permission::SupplierPaymentManage)?;
        let outcome = DisputeResolutionOutcome::from_str(&req.outcome).map_err(|err| {
            AppError::Validation {
                field: "outcome",
                message: err.to_string(),
            }
        })?;
        let reason = DisputeReason::parse(&req.reason).map_err(|err| AppError::Validation {
            field: "reason",
            message: err.to_string(),
        })?;

        let existing = self
            .payments
            .find_by_id(payment_id)
            .await?
            .ok_or(AppError::NotFound {
                resource: "supplier_payment",
            })?;

        let updated = self
            .uow
            .resolve_dispute(ResolvePaymentDisputeCommand {
                purchase_order_id: existing.payment.purchase_order_id,
                payment_id,
                outcome,
                reason,
                actor_id: principal.user_id,
                now: self.clock.now(),
                simulated: self.gateway.is_simulated(),
                request_ctx: ctx.clone(),
            })
            .await?;

        Ok(to_payment_dto(&updated, self.gateway.is_simulated()))
    }

    // =========================================================================
    // Réconciliation manuelle (Admin) et périodique (Worker, y compris orphelins)
    // =========================================================================

    /// Réconcilie manuellement un règlement `pending/initiated` auprès de la passerelle Wave.
    pub async fn reconcile_payment(
        &self,
        principal: &AuthenticatedPrincipal,
        payment_id: PaymentId,
        ctx: &RequestContext,
    ) -> Result<PaymentReconcileResultDto, AppError> {
        ensure_permission(principal, Permission::SupplierPaymentManage)?;

        let existing = self
            .payments
            .find_by_id(payment_id)
            .await?
            .ok_or(AppError::NotFound {
                resource: "supplier_payment",
            })?;

        let simulated = self.gateway.is_simulated();
        if existing.payment.state.sub_status() != PaymentSubStatus::Initiated {
            return Ok(PaymentReconcileResultDto {
                payment: to_payment_dto(&existing, simulated),
                changed: false,
                gateway_status: "skipped".to_owned(),
                simulated,
            });
        }

        // Appel passerelle hors transaction (supporte wave_reference = None via client_reference)
        let report = self
            .gateway
            .get_status(existing.payment.wave_reference.as_ref(), payment_id)
            .await
            .map_err(|err| match err {
                PaymentGatewayError::Timeout(_) => AppError::GatewayTimeout(
                    "Délai dépassé lors de la réconciliation auprès de Wave.".to_owned(),
                ),
                PaymentGatewayError::Unavailable(_)
                | PaymentGatewayError::InvalidResponse(_)
                | PaymentGatewayError::Rejected { .. } => AppError::BadGateway(
                    "Impossible d'interroger la passerelle Wave pour la réconciliation.".to_owned(),
                ),
            })?;

        let gw_status_str = report.status.as_str().to_owned();
        let outcome = self
            .uow
            .apply_reconciliation(ApplyReconciliationCommand {
                purchase_order_id: existing.payment.purchase_order_id,
                payment_id,
                report,
                actor_id: Some(principal.user_id),
                now: self.clock.now(),
                simulated,
                request_ctx: ctx.clone(),
            })
            .await?;

        Ok(PaymentReconcileResultDto {
            payment: to_payment_dto(&outcome.record, simulated),
            changed: outcome.changed,
            gateway_status: gw_status_str,
            simulated,
        })
    }

    /// Balaye et réconcilie les paiements `pending/initiated` anciens (y compris orphelins
    /// `wave_reference IS NULL`, Amendement 7) — appelé périodiquement par `sunustock-worker`.
    pub async fn reconcile_stale_pending_payments(
        &self,
        min_age_seconds: i64,
        batch_limit: usize,
    ) -> Result<PaymentReconcileSweepSummary, AppError> {
        let now = self.clock.now();
        let cutoff = now - Duration::seconds(min_age_seconds.max(0));
        let stale = self
            .payments
            .list_stale_initiated(cutoff, now, batch_limit.max(1))
            .await?;

        let mut summary = PaymentReconcileSweepSummary::default();
        let simulated = self.gateway.is_simulated();
        let worker_ctx = RequestContext {
            actor_ip: None,
            user_agent: Some("sunustock-worker/payment-reconciler".to_owned()),
            correlation_id: None,
        };

        for record in stale {
            summary.inspected += 1;
            let had_ref = record.payment.wave_reference.is_some();
            let report = match self
                .gateway
                .get_status(record.payment.wave_reference.as_ref(), record.payment.id)
                .await
            {
                Ok(rep) => rep,
                Err(err) => {
                    tracing::warn!(
                        payment_id = %record.payment.id,
                        error = %err,
                        "Échec d'interrogation Wave durant la réconciliation worker"
                    );
                    summary.errors += 1;
                    continue;
                }
            };

            let gw_status = report.status.clone();
            match self
                .uow
                .apply_reconciliation(ApplyReconciliationCommand {
                    purchase_order_id: record.payment.purchase_order_id,
                    payment_id: record.payment.id,
                    report,
                    actor_id: None,
                    now: self.clock.now(),
                    simulated,
                    request_ctx: worker_ctx.clone(),
                })
                .await
            {
                Ok(outcome) => {
                    if outcome.changed {
                        match gw_status {
                            GatewayPaymentStatus::Succeeded => summary.confirmed += 1,
                            GatewayPaymentStatus::Failed { .. } => summary.failed += 1,
                            GatewayPaymentStatus::Processing if !had_ref => {
                                summary.reference_attached += 1;
                            }
                            GatewayPaymentStatus::Processing | GatewayPaymentStatus::NotFound => {
                                summary.still_pending += 1;
                            }
                        }
                    } else {
                        summary.still_pending += 1;
                    }
                }
                Err(err) => {
                    tracing::warn!(
                        payment_id = %record.payment.id,
                        error = %err,
                        "Échec d'application de réconciliation en base"
                    );
                    summary.errors += 1;
                }
            }
        }

        Ok(summary)
    }

    // =========================================================================
    // Garde-fous RBAC & cloisonnement fail-closed `StockManager` (Amendement 12)
    // =========================================================================

    async fn load_stock_manager_warehouses(
        &self,
        principal: &AuthenticatedPrincipal,
    ) -> Result<Option<Vec<WarehouseId>>, AppError> {
        if principal.role == Role::Admin {
            return Ok(None);
        }
        let assigned = self
            .warehouse_access
            .list_assigned_warehouses(principal.user_id)
            .await?;
        if assigned.is_empty() {
            return Err(AppError::Forbidden);
        }
        Ok(Some(assigned))
    }
}

fn ensure_permission(
    principal: &AuthenticatedPrincipal,
    permission: Permission,
) -> Result<(), AppError> {
    if principal.role.has_permission(permission) {
        Ok(())
    } else {
        Err(AppError::Forbidden)
    }
}

fn ensure_warehouse_scope(
    allowed_warehouses: Option<&[WarehouseId]>,
    target_warehouse_id: WarehouseId,
) -> Result<(), AppError> {
    if let Some(allowed) = allowed_warehouses
        && !allowed.contains(&target_warehouse_id)
    {
        return Err(AppError::Forbidden);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::payment_ports::{
        ApplyReconciliationOutcome, GatewayInitiateResponse, GatewayPaymentStatusReport,
        PurchaseOrderPaymentsSnapshot, VerifiedWaveWebhookEvent,
    };
    use chrono::{DateTime, TimeZone, Utc};
    use std::sync::Mutex;
    use sunustock_domain::{
        AuditEvent, BoxFuture, Email, PaymentReference, PaymentState, PaymentStatus,
        PurchaseOrderStatus, SupplierId, SupplierPayment, UserId,
    };
    use uuid::Uuid;

    struct FixedClock(DateTime<Utc>);
    impl Clock for FixedClock {
        fn now(&self) -> DateTime<Utc> {
            self.0
        }
    }

    struct StubWarehouseAccess {
        warehouses: Vec<WarehouseId>,
    }
    impl WarehouseAccessRepository for StubWarehouseAccess {
        fn list_assigned_warehouses(
            &self,
            _user_id: UserId,
        ) -> BoxFuture<'_, Result<Vec<WarehouseId>, AppError>> {
            let list = self.warehouses.clone();
            Box::pin(async move { Ok(list) })
        }
    }

    enum MockGwAction {
        OkProcessing,
        Timeout,
        Rejected,
    }

    struct StubGateway {
        action: MockGwAction,
        verify_result: Mutex<Option<Result<VerifiedWaveWebhookEvent, WebhookVerificationError>>>,
        status_report: GatewayPaymentStatusReport,
    }

    impl PaymentGateway for StubGateway {
        fn mode_name(&self) -> &'static str {
            "mock"
        }

        fn is_simulated(&self) -> bool {
            true
        }

        fn initiate(
            &self,
            req: &GatewayInitiateRequest,
        ) -> BoxFuture<'_, Result<GatewayInitiateResponse, PaymentGatewayError>> {
            let result = match self.action {
                MockGwAction::OkProcessing => {
                    PaymentReference::parse(&format!("wave_mock_{}", req.payment_id.as_uuid()))
                        .map(|wave_reference| GatewayInitiateResponse {
                            wave_reference,
                            checkout_url: None,
                            status: GatewayPaymentStatus::Processing,
                        })
                        .map_err(|e| PaymentGatewayError::InvalidResponse(e.to_string()))
                }
                MockGwAction::Timeout => Err(PaymentGatewayError::Timeout("timeout".to_owned())),
                MockGwAction::Rejected => Err(PaymentGatewayError::Rejected {
                    code: "invalid_recipient".to_owned(),
                    message: "numéro rejeté".to_owned(),
                }),
            };
            Box::pin(async move { result })
        }

        fn get_status(
            &self,
            _wave_reference: Option<&PaymentReference>,
            _client_reference: PaymentId,
        ) -> BoxFuture<'_, Result<GatewayPaymentStatusReport, PaymentGatewayError>> {
            let rep = self.status_report.clone();
            Box::pin(async move { Ok(rep) })
        }

        fn verify_webhook(
            &self,
            _signature_header: Option<&str>,
            _raw_body: &[u8],
            _now: DateTime<Utc>,
        ) -> Result<VerifiedWaveWebhookEvent, WebhookVerificationError> {
            let mut guard = self
                .verify_result
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard
                .take()
                .unwrap_or(Err(WebhookVerificationError::InvalidSignature))
        }
    }

    struct StubRepo {
        record: Option<SupplierPaymentRecord>,
    }

    impl SupplierPaymentRepository for StubRepo {
        fn find_by_id(
            &self,
            _id: PaymentId,
        ) -> BoxFuture<'_, Result<Option<SupplierPaymentRecord>, AppError>> {
            let rec = self.record.clone();
            Box::pin(async move { Ok(rec) })
        }

        fn find_by_gateway_lookup(
            &self,
            _client_reference: Option<PaymentId>,
            _wave_reference: Option<&str>,
        ) -> BoxFuture<'_, Result<Option<SupplierPaymentRecord>, AppError>> {
            let rec = self.record.clone();
            Box::pin(async move { Ok(rec) })
        }

        fn list_for_purchase_order(
            &self,
            purchase_order_id: PurchaseOrderId,
        ) -> BoxFuture<'_, Result<Option<PurchaseOrderPaymentsSnapshot>, AppError>> {
            let snap = self.record.clone().map(|r| PurchaseOrderPaymentsSnapshot {
                purchase_order_id,
                order_number: r.order_number.clone(),
                order_status: r.order_status,
                order_total_centimes: r.order_total_centimes,
                warehouse_id: r.warehouse_id,
                payments: vec![r],
            });
            Box::pin(async move { Ok(snap) })
        }

        fn list_history(
            &self,
            _payment_id: PaymentId,
        ) -> BoxFuture<'_, Result<Vec<PaymentStatusHistoryEntry>, AppError>> {
            Box::pin(async { Ok(Vec::new()) })
        }

        fn list_stale_initiated(
            &self,
            _initiated_before: DateTime<Utc>,
            _now: DateTime<Utc>,
            _limit: usize,
        ) -> BoxFuture<'_, Result<Vec<SupplierPaymentRecord>, AppError>> {
            let items = self.record.clone().into_iter().collect();
            Box::pin(async move { Ok(items) })
        }
    }

    struct StubUoW {
        record: SupplierPaymentRecord,
        replay: bool,
        lease_released: Mutex<bool>,
        failed_marked: Mutex<bool>,
        standalone_audits: Mutex<usize>,
        webhook_outcome: ApplyWaveWebhookOutcome,
    }

    impl SupplierPaymentUnitOfWork for StubUoW {
        fn reserve_payment(
            &self,
            _cmd: ReservePaymentCommand,
        ) -> BoxFuture<'_, Result<ReservePaymentOutcome, AppError>> {
            let rec = self.record.clone();
            let replay = self.replay;
            Box::pin(async move {
                if replay {
                    Ok(ReservePaymentOutcome::ReplayExisting { record: rec })
                } else {
                    Ok(ReservePaymentOutcome::ReservedForGateway {
                        record: rec,
                        recent_phone_change_flagged: false,
                    })
                }
            })
        }

        fn finalize_gateway_initiation(
            &self,
            cmd: FinalizeGatewayInitiationCommand,
        ) -> BoxFuture<'_, Result<SupplierPaymentRecord, AppError>> {
            let mut rec = self.record.clone();
            rec.payment.wave_reference = Some(cmd.response.wave_reference);
            Box::pin(async move { Ok(rec) })
        }

        fn fail_gateway_initiation(
            &self,
            cmd: FailGatewayInitiationCommand,
        ) -> BoxFuture<'_, Result<SupplierPaymentRecord, AppError>> {
            if let Ok(mut g) = self.failed_marked.lock() {
                *g = true;
            }
            let mut rec = self.record.clone();
            rec.payment.failure_reason = Some(cmd.reason);
            Box::pin(async move { Ok(rec) })
        }

        fn release_gateway_attempt_lease(
            &self,
            _purchase_order_id: PurchaseOrderId,
            _payment_id: PaymentId,
            _now: DateTime<Utc>,
        ) -> BoxFuture<'_, Result<(), AppError>> {
            if let Ok(mut g) = self.lease_released.lock() {
                *g = true;
            }
            Box::pin(async { Ok(()) })
        }

        fn apply_wave_webhook(
            &self,
            _cmd: ApplyWaveWebhookCommand,
        ) -> BoxFuture<'_, Result<ApplyWaveWebhookOutcome, AppError>> {
            let out = self.webhook_outcome.clone();
            Box::pin(async move { Ok(out) })
        }

        fn record_standalone_audit(
            &self,
            _event: AuditEvent,
        ) -> BoxFuture<'_, Result<(), AppError>> {
            if let Ok(mut g) = self.standalone_audits.lock() {
                *g += 1;
            }
            Box::pin(async { Ok(()) })
        }

        fn open_dispute(
            &self,
            _cmd: OpenPaymentDisputeCommand,
        ) -> BoxFuture<'_, Result<SupplierPaymentRecord, AppError>> {
            let rec = self.record.clone();
            Box::pin(async move { Ok(rec) })
        }

        fn resolve_dispute(
            &self,
            _cmd: ResolvePaymentDisputeCommand,
        ) -> BoxFuture<'_, Result<SupplierPaymentRecord, AppError>> {
            let rec = self.record.clone();
            Box::pin(async move { Ok(rec) })
        }

        fn apply_reconciliation(
            &self,
            _cmd: ApplyReconciliationCommand,
        ) -> BoxFuture<'_, Result<ApplyReconciliationOutcome, AppError>> {
            let rec = self.record.clone();
            Box::pin(async move {
                Ok(ApplyReconciliationOutcome {
                    record: rec,
                    changed: true,
                })
            })
        }
    }

    fn sample_record(wh_id: WarehouseId, now: DateTime<Utc>) -> SupplierPaymentRecord {
        SupplierPaymentRecord {
            payment: SupplierPayment {
                id: PaymentId::new(),
                purchase_order_id: PurchaseOrderId::new(),
                supplier_id: SupplierId::new(),
                amount: PaymentAmount::from_fcfa(100_000)
                    .unwrap_or_else(|_| unreachable!("montant constant valide")),
                state: PaymentState::new_initiated(),
                recipient_phone: "+221775101001".to_owned(),
                wave_reference: None,
                wave_checkout_url: None,
                idempotency_key: PaymentIdempotencyKey::new(),
                dispute_reason: None,
                failure_reason: None,
                resolution_reason: None,
                version: 1,
                gateway_attempt_locked_until: None,
                initiated_by: UserId::new(),
                initiated_at: now,
                settled_at: None,
                updated_at: now,
            },
            order_number: "BC-2026-0002".to_owned(),
            order_status: PurchaseOrderStatus::Received,
            order_total_centimes: 10_000_000,
            warehouse_id: wh_id,
            supplier_name: "SOCOCIM".to_owned(),
            supplier_wave_phone_changed_at: Some(now - Duration::hours(2)),
        }
    }

    fn principal(role: Role) -> AuthenticatedPrincipal {
        AuthenticatedPrincipal {
            user_id: UserId::new(),
            email: Email::parse("user@sunustock.sn")
                .unwrap_or_else(|_| unreachable!("email constant valide")),
            role,
        }
    }

    #[tokio::test]
    async fn rbac_enforces_stock_manager_fail_closed_and_forbids_seller()
    -> Result<(), Box<dyn std::error::Error>> {
        let now = Utc
            .with_ymd_and_hms(2026, 12, 8, 9, 0, 0)
            .single()
            .ok_or("ts")?;
        let wh1 = WarehouseId::from_uuid(Uuid::now_v7());
        let wh2 = WarehouseId::from_uuid(Uuid::now_v7());
        let rec = sample_record(wh1, now);

        let make_svc = |warehouses: Vec<WarehouseId>| {
            SupplierPaymentService::new(
                Arc::new(StubRepo {
                    record: Some(rec.clone()),
                }),
                Arc::new(StubUoW {
                    record: rec.clone(),
                    replay: false,
                    lease_released: Mutex::new(false),
                    failed_marked: Mutex::new(false),
                    standalone_audits: Mutex::new(0),
                    webhook_outcome: ApplyWaveWebhookOutcome::Processed,
                }),
                Arc::new(StubGateway {
                    action: MockGwAction::OkProcessing,
                    verify_result: Mutex::new(None),
                    status_report: GatewayPaymentStatusReport {
                        wave_reference: None,
                        status: GatewayPaymentStatus::Succeeded,
                        amount_centimes: Some(10_000_000),
                    },
                }),
                Arc::new(StubWarehouseAccess { warehouses }),
                Arc::new(FixedClock(now)),
            )
        };

        // Seller -> 403 partout
        let svc = make_svc(vec![wh1]);
        assert!(matches!(
            svc.get_payment(&principal(Role::Seller), rec.payment.id)
                .await,
            Err(AppError::Forbidden)
        ));
        assert!(matches!(
            svc.initiate_payment(
                &principal(Role::Seller),
                rec.payment.purchase_order_id,
                &InitiatePaymentRequest {
                    amount_centimes: 10_000_000
                },
                Some(&Uuid::now_v7().to_string()),
                &RequestContext::default(),
            )
            .await,
            Err(AppError::Forbidden)
        ));

        // StockManager sans dépôt affecté -> fail-closed 403
        let svc_empty = make_svc(vec![]);
        assert!(matches!(
            svc_empty
                .get_payment(&principal(Role::StockManager), rec.payment.id)
                .await,
            Err(AppError::Forbidden)
        ));

        // StockManager sur autre dépôt (wh2 != wh1) -> 403
        let svc_other = make_svc(vec![wh2]);
        assert!(matches!(
            svc_other
                .list_for_purchase_order(
                    &principal(Role::StockManager),
                    rec.payment.purchase_order_id
                )
                .await,
            Err(AppError::Forbidden)
        ));

        // StockManager sur dépôt affecté (wh1) -> lecture OK (simulated=true, recent_phone_change_flagged=true), mais mutation 403
        let dto = svc
            .get_payment(&principal(Role::StockManager), rec.payment.id)
            .await?;
        assert!(dto.simulated);
        assert!(dto.recent_phone_change_flagged);
        assert_eq!(dto.status_label_fr, "en_attente");
        assert!(matches!(
            svc.initiate_payment(
                &principal(Role::StockManager),
                rec.payment.purchase_order_id,
                &InitiatePaymentRequest {
                    amount_centimes: 10_000_000
                },
                Some(&Uuid::now_v7().to_string()),
                &RequestContext::default(),
            )
            .await,
            Err(AppError::Forbidden)
        ));
        Ok(())
    }

    #[tokio::test]
    async fn initiation_handles_timeout_lease_release_rejection_and_webhook_errors()
    -> Result<(), Box<dyn std::error::Error>> {
        let now = Utc
            .with_ymd_and_hms(2026, 12, 8, 9, 0, 0)
            .single()
            .ok_or("ts")?;
        let wh1 = WarehouseId::from_uuid(Uuid::now_v7());
        let rec = sample_record(wh1, now);
        let admin = principal(Role::Admin);
        let idem = Uuid::now_v7().to_string();

        // 1. Timeout -> 504 + bail libéré pour retry idempotent
        let uow_timeout = Arc::new(StubUoW {
            record: rec.clone(),
            replay: false,
            lease_released: Mutex::new(false),
            failed_marked: Mutex::new(false),
            standalone_audits: Mutex::new(0),
            webhook_outcome: ApplyWaveWebhookOutcome::Processed,
        });
        let svc_timeout = SupplierPaymentService::new(
            Arc::new(StubRepo {
                record: Some(rec.clone()),
            }),
            uow_timeout.clone(),
            Arc::new(StubGateway {
                action: MockGwAction::Timeout,
                verify_result: Mutex::new(Some(Err(
                    WebhookVerificationError::TimestampOutOfTolerance { delta_seconds: 900 },
                ))),
                status_report: GatewayPaymentStatusReport {
                    wave_reference: None,
                    status: GatewayPaymentStatus::Processing,
                    amount_centimes: None,
                },
            }),
            Arc::new(StubWarehouseAccess {
                warehouses: vec![wh1],
            }),
            Arc::new(FixedClock(now)),
        );
        assert!(matches!(
            svc_timeout
                .initiate_payment(
                    &admin,
                    rec.payment.purchase_order_id,
                    &InitiatePaymentRequest {
                        amount_centimes: 10_000_000
                    },
                    Some(&idem),
                    &RequestContext::default(),
                )
                .await,
            Err(AppError::GatewayTimeout(_))
        ));
        assert!(
            *uow_timeout
                .lease_released
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        );
        // Webhook expiré -> 401
        assert!(matches!(
            svc_timeout
                .handle_wave_webhook(Some("t=1,v1=bad"), b"{}", &RequestContext::default())
                .await,
            Err(AppError::Unauthorized(_))
        ));
        Ok(())
    }

    #[tokio::test]
    async fn initiation_handles_gateway_rejection_and_unknown_webhook()
    -> Result<(), Box<dyn std::error::Error>> {
        let now = Utc
            .with_ymd_and_hms(2026, 12, 8, 9, 0, 0)
            .single()
            .ok_or("ts")?;
        let wh1 = WarehouseId::from_uuid(Uuid::now_v7());
        let rec = sample_record(wh1, now);
        let admin = principal(Role::Admin);
        let idem = Uuid::now_v7().to_string();

        // Rejet 4xx -> marqué failed + 422
        let uow_rej = Arc::new(StubUoW {
            record: rec.clone(),
            replay: false,
            lease_released: Mutex::new(false),
            failed_marked: Mutex::new(false),
            standalone_audits: Mutex::new(0),
            webhook_outcome: ApplyWaveWebhookOutcome::SecurityMismatchRejected,
        });
        let svc_rej = SupplierPaymentService::new(
            Arc::new(StubRepo { record: None }),
            uow_rej.clone(),
            Arc::new(StubGateway {
                action: MockGwAction::Rejected,
                verify_result: Mutex::new(Some(Ok(VerifiedWaveWebhookEvent {
                    event_id: "evt_unknown".to_owned(),
                    event_type: "payout.succeeded".to_owned(),
                    payload_sha256: "a".repeat(64),
                    signature_timestamp: now.timestamp(),
                    client_reference: Some(PaymentId::new()),
                    wave_reference: None,
                    amount_centimes: Some(10_000_000),
                    currency: Some("XOF".to_owned()),
                    gateway_status: GatewayPaymentStatus::Succeeded,
                }))),
                status_report: GatewayPaymentStatusReport {
                    wave_reference: None,
                    status: GatewayPaymentStatus::NotFound,
                    amount_centimes: None,
                },
            }),
            Arc::new(StubWarehouseAccess {
                warehouses: vec![wh1],
            }),
            Arc::new(FixedClock(now)),
        );
        assert!(matches!(
            svc_rej
                .initiate_payment(
                    &admin,
                    rec.payment.purchase_order_id,
                    &InitiatePaymentRequest {
                        amount_centimes: 10_000_000
                    },
                    Some(&idem),
                    &RequestContext::default(),
                )
                .await,
            Err(AppError::Validation {
                field: "payment",
                ..
            })
        ));
        assert!(
            *uow_rej
                .failed_marked
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        );
        // Webhook sur paiement inconnu -> 200 OK + audit enregistré
        let ack = svc_rej
            .handle_wave_webhook(Some("t=1,v1=ok"), b"{}", &RequestContext::default())
            .await?;
        assert_eq!(ack.outcome, "unknown_payment_logged");
        assert_eq!(
            *uow_rej
                .standalone_audits
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
            1
        );
        Ok(())
    }

    #[tokio::test]
    async fn initiation_replay_malformed_webhook_and_worker_reconcile()
    -> Result<(), Box<dyn std::error::Error>> {
        let now = Utc
            .with_ymd_and_hms(2026, 12, 8, 9, 0, 0)
            .single()
            .ok_or("ts")?;
        let wh1 = WarehouseId::from_uuid(Uuid::now_v7());
        let rec = sample_record(wh1, now);
        let admin = principal(Role::Admin);
        let idem = Uuid::now_v7().to_string();

        // Rejeu idempotent -> replayed = true
        let svc_replay = SupplierPaymentService::new(
            Arc::new(StubRepo {
                record: Some(rec.clone()),
            }),
            Arc::new(StubUoW {
                record: rec.clone(),
                replay: true,
                lease_released: Mutex::new(false),
                failed_marked: Mutex::new(false),
                standalone_audits: Mutex::new(0),
                webhook_outcome: ApplyWaveWebhookOutcome::AlreadySettled,
            }),
            Arc::new(StubGateway {
                action: MockGwAction::OkProcessing,
                verify_result: Mutex::new(Some(Err(WebhookVerificationError::MalformedPayload(
                    "bad json".to_owned(),
                )))),
                status_report: GatewayPaymentStatusReport {
                    wave_reference: None,
                    status: GatewayPaymentStatus::Succeeded,
                    amount_centimes: Some(10_000_000),
                },
            }),
            Arc::new(StubWarehouseAccess {
                warehouses: vec![wh1],
            }),
            Arc::new(FixedClock(now)),
        );
        let replayed = svc_replay
            .initiate_payment(
                &admin,
                rec.payment.purchase_order_id,
                &InitiatePaymentRequest {
                    amount_centimes: 10_000_000,
                },
                Some(&idem),
                &RequestContext::default(),
            )
            .await?;
        assert!(replayed.replayed);
        assert!(replayed.payment.simulated);
        // Webhook JSON malformé après signature valide -> 400
        assert!(matches!(
            svc_replay
                .handle_wave_webhook(Some("t=1,v1=ok"), b"{bad", &RequestContext::default())
                .await,
            Err(AppError::BadRequest(_))
        ));

        // 4. Réconciliation worker
        let sweep = svc_replay.reconcile_stale_pending_payments(0, 10).await?;
        assert_eq!(sweep.inspected, 1);
        assert_eq!(sweep.confirmed, 1);
        assert_eq!(PaymentStatus::Paid.label_fr(), "payé");
        Ok(())
    }
}
