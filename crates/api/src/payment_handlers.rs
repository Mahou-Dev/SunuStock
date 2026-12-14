//! Handlers HTTP (`Axum`) du module **Paiements fournisseurs Wave** (`EP-06` — P13).
//!
//! Routes exposées :
//! - `POST /api/v1/purchase-orders/{id}/payments` (Admin, `Idempotency-Key` UUID obligatoire)
//! - `GET  /api/v1/purchase-orders/{id}/payments` (Admin ; `StockManager` cloisonné fail-closed ; `Seller` -> `403`)
//! - `GET  /api/v1/payments/{id}` (Admin ; `StockManager` cloisonné fail-closed ; `Seller` -> `403`)
//! - `GET  /api/v1/payments/{id}/history` (Admin ; `StockManager` cloisonné fail-closed ; `Seller` -> `403`)
//! - `POST /api/v1/payments/{id}/dispute` (Admin seul, interdit si BC `settled` -> `409`)
//! - `POST /api/v1/payments/{id}/resolve-dispute` (Admin seul)
//! - `POST /api/v1/payments/{id}/reconcile` (Admin seul)
//! - `POST /api/v1/webhooks/wave` (signature HMAC-SHA256 `Wave-Signature`, plafond 64 Kio, rate-limit dédié)

use crate::AppState;
use crate::error::ApiError;
use crate::extractors::{
    ApiJson, ApiPath, ClientContext, PermSupplierPaymentManage, PermSupplierPaymentRead,
    RequirePermission, extract_idempotency_key,
};
use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::extract::rejection::BytesRejection;
use axum::http::{HeaderMap, StatusCode};
use sunustock_domain::{PaymentId, PurchaseOrderId};
use sunustock_shared::{
    DisputePaymentRequest, InitiatePaymentRequest, PaymentHistoryResponse,
    PaymentReconcileResultDto, ProblemDetails, PurchaseOrderPaymentsResponse,
    ResolveDisputeRequest, SupplierPaymentDto, WaveWebhookAckResponse, WaveWebhookPayloadDto,
};
use uuid::Uuid;

/// Taille maximale autorisée pour une charge utile webhook Wave (`64 Kio` — Amendement 5).
pub const MAX_WAVE_WEBHOOK_BODY_BYTES: usize = 64 * 1024;

/// Initie un règlement fournisseur Wave (partiel ou total) sur un bon de commande `received`.
#[utoipa::path(
    post,
    path = "/api/v1/purchase-orders/{id}/payments",
    tag = "Paiements",
    summary = "Initiation d'un règlement fournisseur Wave",
    description = "Initie un décaissement fournisseur simulé (partiel ou total) sur un bon de commande `received`. \
                   En-tête `Idempotency-Key` UUID obligatoire ; numéro Mobile Money lu uniquement depuis la fiche fournisseur (`RG-21`). Exige `supplier_payment.manage` (`Admin`).",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "Identifiant UUID du bon de commande (statut `received` requis)"),
        ("Idempotency-Key" = String, Header, description = "Clé d'idempotence UUID obligatoire empêchant tout double décaissement (RG-21)")
    ),
    request_body = InitiatePaymentRequest,
    responses(
        (status = 201, description = "Règlement fournisseur initié auprès de la passerelle (simulated: true en mock/sandbox)", body = SupplierPaymentDto),
        (status = 200, description = "Rejeu idempotent d'un règlement déjà finalisé pour cette Idempotency-Key", body = SupplierPaymentDto),
        (status = 400, description = "UUID ou syntaxe JSON invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé strictement à l'Administrateur (SoD)", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Bon de commande introuvable", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 409, description = "BC non payable, litige ouvert, dépassement total, montant différent sur même Idempotency-Key ou initiation concurrente déjà en cours", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 413, description = "Corps de requête trop volumineux", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 415, description = "Content-Type application/json requis", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Montant invalide, Idempotency-Key manquante/invalide, wave_phone fournisseur absent/invalide ou rejet 4xx Wave", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 502, description = "Passerelle Wave indisponible (bail libéré pour réessai idempotent)", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 504, description = "Timeout passerelle Wave (bail libéré pour réessai idempotent)", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn initiate_payment_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermSupplierPaymentManage>,
    ClientContext(ctx): ClientContext,
    ApiPath(po_id): ApiPath<Uuid>,
    headers: HeaderMap,
    ApiJson(payload): ApiJson<InitiatePaymentRequest>,
) -> Result<(StatusCode, Json<SupplierPaymentDto>), ApiError> {
    let idem_key = extract_idempotency_key(&headers);
    let result = state
        .payments()?
        .initiate_payment(
            &actor,
            PurchaseOrderId::from_uuid(po_id),
            &payload,
            idem_key.as_deref(),
            &ctx,
        )
        .await?;
    let status = if result.replayed {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok((status, Json(result.payment)))
}

/// Liste les règlements d'un bon de commande et leur synthèse financière (`paid`, `pending`, reste dû).
#[utoipa::path(
    get,
    path = "/api/v1/purchase-orders/{id}/payments",
    tag = "Paiements",
    summary = "Liste des règlements d'un bon de commande",
    description = "Retourne la synthèse financière (`total_paid`, `pending`, reste dû) et les règlements liés au bon. Exige `supplier_payment.read` (`Admin` ; `StockManager` cloisonné fail-closed).",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "Identifiant UUID du bon de commande")
    ),
    responses(
        (status = 200, description = "Synthèse et liste des règlements du bon de commande", body = PurchaseOrderPaymentsResponse),
        (status = 400, description = "Identifiant UUID invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Vendeur interdit ou dépôt non affecté au Gestionnaire de stock (fail-closed)", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Bon de commande introuvable", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn list_purchase_order_payments_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermSupplierPaymentRead>,
    ApiPath(po_id): ApiPath<Uuid>,
) -> Result<Json<PurchaseOrderPaymentsResponse>, ApiError> {
    let response = state
        .payments()?
        .list_for_purchase_order(&actor, PurchaseOrderId::from_uuid(po_id))
        .await?;
    Ok(Json(response))
}

/// Retourne le détail complet d'un règlement fournisseur.
#[utoipa::path(
    get,
    path = "/api/v1/payments/{id}",
    tag = "Paiements",
    summary = "Détail d'un règlement fournisseur",
    description = "Retourne l'état métier (`pending`, `paid`, `dispute`), le sous-état technique et le marqueur `simulated`. Exige `supplier_payment.read`.",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "Identifiant UUID du règlement fournisseur")
    ),
    responses(
        (status = 200, description = "Détail du règlement fournisseur", body = SupplierPaymentDto),
        (status = 400, description = "Identifiant UUID invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Vendeur interdit ou dépôt non affecté au Gestionnaire de stock", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Règlement introuvable", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn get_payment_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermSupplierPaymentRead>,
    ApiPath(payment_id): ApiPath<Uuid>,
) -> Result<Json<SupplierPaymentDto>, ApiError> {
    let dto = state
        .payments()?
        .get_payment(&actor, PaymentId::from_uuid(payment_id))
        .await?;
    Ok(Json(dto))
}

/// Retourne l'historique chronologique complet des transitions d'un règlement (`payment_status_history`).
#[utoipa::path(
    get,
    path = "/api/v1/payments/{id}/history",
    tag = "Paiements",
    summary = "Historique d'états d'un règlement",
    description = "Retourne la chronologie immuable des transitions d'un règlement (`payment_status_history`). Exige `supplier_payment.read`.",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "Identifiant UUID du règlement fournisseur")
    ),
    responses(
        (status = 200, description = "Chronologie des transitions du règlement", body = PaymentHistoryResponse),
        (status = 400, description = "Identifiant UUID invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Vendeur interdit ou dépôt non affecté au Gestionnaire de stock", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Règlement introuvable", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn get_payment_history_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermSupplierPaymentRead>,
    ApiPath(payment_id): ApiPath<Uuid>,
) -> Result<Json<PaymentHistoryResponse>, ApiError> {
    let history = state
        .payments()?
        .get_history(&actor, PaymentId::from_uuid(payment_id))
        .await?;
    Ok(Json(history))
}

/// Ouvre un litige sur un règlement fournisseur (motif obligatoire, interdit si le BC est déjà `settled`).
#[utoipa::path(
    post,
    path = "/api/v1/payments/{id}/dispute",
    tag = "Paiements",
    summary = "Ouverture d'un litige sur règlement payé",
    description = "Fait passer un règlement `paid` vers `dispute` (interdit si le bon est déjà `settled`). Exige `supplier_payment.manage` (`Admin`).",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "Identifiant UUID du règlement fournisseur")
    ),
    request_body = DisputePaymentRequest,
    responses(
        (status = 200, description = "Litige ouvert (`status = dispute`, `sub_status = dispute_opened`)", body = SupplierPaymentDto),
        (status = 400, description = "UUID ou syntaxe JSON invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé strictement à l'Administrateur", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Règlement introuvable", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 409, description = "Transition illégale ou BC déjà soldé (`settled`)", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 413, description = "Corps de requête trop volumineux", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 415, description = "Content-Type application/json requis", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Motif manquant ou trop court (< 5 caractères)", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn open_dispute_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermSupplierPaymentManage>,
    ClientContext(ctx): ClientContext,
    ApiPath(payment_id): ApiPath<Uuid>,
    ApiJson(payload): ApiJson<DisputePaymentRequest>,
) -> Result<Json<SupplierPaymentDto>, ApiError> {
    let dto = state
        .payments()?
        .open_dispute(&actor, PaymentId::from_uuid(payment_id), &payload, &ctx)
        .await?;
    Ok(Json(dto))
}

/// Arbitre un litige ouvert (`pay_supplier` → `paid/resolved_supplier` ou `refund_cancel` → `dispute/refunded_cancelled`).
#[utoipa::path(
    post,
    path = "/api/v1/payments/{id}/resolve-dispute",
    tag = "Paiements",
    summary = "Arbitrage d'un litige de règlement",
    description = "Résout un litige en faveur du fournisseur (`paid`) ou de l'acheteur (`refunded_cancelled`), avec trace dans `audit_log`. Exige `supplier_payment.manage` (`Admin`).",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "Identifiant UUID du règlement en litige")
    ),
    request_body = ResolveDisputeRequest,
    responses(
        (status = 200, description = "Litige arbitré et enregistré dans l'historique et la piste d'audit", body = SupplierPaymentDto),
        (status = 400, description = "UUID ou syntaxe JSON invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé strictement à l'Administrateur", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Règlement introuvable", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 409, description = "Le règlement n'est pas dans l'état `dispute_opened`", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 413, description = "Corps de requête trop volumineux", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 415, description = "Content-Type application/json requis", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Issue invalide ou motif < 5 caractères", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn resolve_dispute_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermSupplierPaymentManage>,
    ClientContext(ctx): ClientContext,
    ApiPath(payment_id): ApiPath<Uuid>,
    ApiJson(payload): ApiJson<ResolveDisputeRequest>,
) -> Result<Json<SupplierPaymentDto>, ApiError> {
    let dto = state
        .payments()?
        .resolve_dispute(&actor, PaymentId::from_uuid(payment_id), &payload, &ctx)
        .await?;
    Ok(Json(dto))
}

/// Réconcilie manuellement un règlement `pending/initiated` (y compris orphelin sans `wave_reference`) auprès de Wave.
#[utoipa::path(
    post,
    path = "/api/v1/payments/{id}/reconcile",
    tag = "Paiements",
    summary = "Réconciliation manuelle auprès de la passerelle",
    description = "Interroge la passerelle Wave par référence ou `client_reference` et aligne l'état local. Exige `supplier_payment.manage` (`Admin`).",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "Identifiant UUID du règlement à réconcilier")
    ),
    responses(
        (status = 200, description = "Résultat de réconciliation passerelle", body = PaymentReconcileResultDto),
        (status = 400, description = "Identifiant UUID invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé strictement à l'Administrateur", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Règlement introuvable", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 502, description = "Passerelle Wave indisponible", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 504, description = "Timeout passerelle Wave", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn reconcile_payment_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermSupplierPaymentManage>,
    ClientContext(ctx): ClientContext,
    ApiPath(payment_id): ApiPath<Uuid>,
) -> Result<Json<PaymentReconcileResultDto>, ApiError> {
    let result = state
        .payments()?
        .reconcile_payment(&actor, PaymentId::from_uuid(payment_id), &ctx)
        .await?;
    Ok(Json(result))
}

/// Endpoint Webhook Wave authentifié par signature HMAC-SHA256 (`Wave-Signature`).
///
/// Sécurité (Amendements 5, 6, 14) :
/// - Vérification cryptographique `Wave-Signature: t=<unix>,v1=<hex>[,v1=<hex>...]` + tolérance
///   anti-rejeu **avant** tout accès base de données et **avant** tout parsing JSON ;
/// - Plafond strict de corps HTTP à `64 Kio` (`413 Payload Too Large`) ;
/// - Rate-limiter dédié par IP (`429 Too Many Requests`) ;
/// - Déduplication persistante (`wave_webhook_events`) et idempotence même avec un `event_id` différent ;
/// - Rejet `422` sans mutation d'état + audit + alerte Admin en cas d'incohérence montant/devise/référence.
#[utoipa::path(
    post,
    path = "/api/v1/webhooks/wave",
    tag = "Paiements",
    summary = "Réception du webhook signé Wave (HMAC-SHA256)",
    description = "Endpoint serveur-à-serveur authentifié uniquement par `Wave-Signature` (`HMAC-SHA256` temps constant + anti-rejeu temporel). \
                   Plafond 64 Kio et limitation de débit IP. Le schéma du corps reste marqué **format à valider sur la documentation officielle Wave**.",
    security(("wave_signature" = [])),
    params(
        ("Wave-Signature" = String, Header, description = "Signature HMAC-SHA256 Wave au format `t=<unix_ts>,v1=<hex_hmac>[,v1=<hex_hmac>...]` calculée sur `timestamp_ascii || raw_body_bytes` (format à valider)")
    ),
    request_body(
        content = WaveWebhookPayloadDto,
        content_type = "application/json",
        description = "Charge utile JSON brute envoyée par Wave (max 64 Kio ; format à valider sur la documentation officielle Wave)"
    ),
    responses(
        (status = 200, description = "Webhook authentifié reçu (traité, doublon ignoré, déjà confirmé ou paiement inconnu audité)", body = WaveWebhookAckResponse),
        (status = 400, description = "Signature valide mais corps JSON malformé", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Signature Wave-Signature absente, invalide ou horodatage expiré", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 413, description = "Charge utile supérieure à 64 Kio", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Incohérence de montant, devise ou référence Wave (aucune mutation, incident audité et alerté)", body = ProblemDetails, content_type = "application/problem+json"),
        (
            status = 429,
            description = "Limite de débit webhook dépassée",
            body = ProblemDetails,
            content_type = "application/problem+json",
            headers(("Retry-After" = u32, description = "Délai minimal avant nouvelle tentative (secondes)"))
        )
    )
)]
pub async fn wave_webhook_handler(
    State(state): State<AppState>,
    ClientContext(ctx): ClientContext,
    headers: HeaderMap,
    raw_body_res: Result<Bytes, BytesRejection>,
) -> Result<Json<WaveWebhookAckResponse>, ApiError> {
    let raw_body = raw_body_res.map_err(|err| {
        if err.status() == StatusCode::PAYLOAD_TOO_LARGE {
            ApiError::payload_too_large(format!(
                "La charge utile du webhook dépasse la limite autorisée ({MAX_WAVE_WEBHOOK_BODY_BYTES} octets)."
            ))
        } else {
            ApiError::bad_request(format!("Lecture du corps HTTP impossible : {err}"))
        }
    })?;

    if raw_body.len() > MAX_WAVE_WEBHOOK_BODY_BYTES {
        return Err(ApiError::payload_too_large(format!(
            "La charge utile du webhook dépasse la limite autorisée ({MAX_WAVE_WEBHOOK_BODY_BYTES} octets)."
        )));
    }

    let sig_header = headers.get("wave-signature").and_then(|v| v.to_str().ok());

    let ack = state
        .payments()?
        .handle_wave_webhook(sig_header, &raw_body, &ctx)
        .await?;
    Ok(Json(ack))
}
