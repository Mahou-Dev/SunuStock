//! Handlers HTTP Axum pour le sous-domaine **Approvisionnement** (`/api/v1/suppliers/*`, `/api/v1/purchase-orders/*`).

use crate::AppState;
use crate::error::ApiError;
use crate::extractors::{
    ClientContext, PermPurchaseOrderRead, PermPurchaseOrderReceive, PermPurchaseOrderWrite,
    PermSupplierPaymentManage, PermSupplierRead, PermSupplierWrite, RequirePermission,
};
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use sunustock_application::{ListPurchaseOrdersParams, ListSuppliersParams};
use sunustock_domain::{PurchaseOrderId, SupplierId};
use sunustock_shared::{
    CancelPurchaseOrderRequest, CreatePurchaseOrderRequest, CreateSupplierRequest, ProblemDetails,
    PurchaseOrderDto, PurchaseOrderHistoryResponse, PurchaseOrderListResponse,
    ReceivePurchaseOrderRequest, SettlePurchaseOrderRequest, SupplierDeletionResponse, SupplierDto,
    SupplierListResponse, UpdatePurchaseOrderRequest, UpdateSupplierRequest,
    ValidatePurchaseOrderRequest,
};
use utoipa::IntoParams;
use uuid::Uuid;

/// Paramètres de requête de `GET /api/v1/suppliers`.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SuppliersQueryParams {
    /// Recherche tolérante aux fautes sur la raison sociale (`pg_trgm`) ou le code fournisseur.
    #[param(example = "sococim")]
    pub q: Option<String>,
    /// Inclure les fournisseurs archivés / désactivés (défaut `false`).
    #[serde(default)]
    pub include_inactive: bool,
    /// Taille de page (`1..=100`, défaut `20`).
    #[param(example = 20)]
    pub limit: Option<u32>,
    /// Curseur keyset opaque issu de `next_cursor`.
    pub cursor: Option<String>,
}

/// Paramètres de requête de `GET /api/v1/purchase-orders`.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PurchaseOrdersQueryParams {
    /// Filtre par statut (`draft`, `validated`, `partially_received`, `received`, `settled`, `cancelled`).
    #[param(example = "validated")]
    pub status: Option<String>,
    /// Filtre par fournisseur.
    pub supplier_id: Option<Uuid>,
    /// Borne inférieure UTC sur `created_at` (ISO 8601).
    pub from: Option<DateTime<Utc>>,
    /// Borne supérieure UTC sur `created_at` (ISO 8601).
    pub to: Option<DateTime<Utc>>,
    /// Taille de page (`1..=100`, défaut `20`).
    #[param(example = 20)]
    pub limit: Option<u32>,
    /// Curseur keyset opaque issu de `next_cursor`.
    pub cursor: Option<String>,
}

// =============================================================================
// Fournisseurs (`/api/v1/suppliers`)
// =============================================================================

/// Liste paginée (keyset) des fournisseurs (`GET /api/v1/suppliers`).
#[utoipa::path(
    get,
    path = "/api/v1/suppliers",
    tag = "suppliers",
    security(("bearer_auth" = [])),
    params(SuppliersQueryParams),
    responses(
        (status = 200, description = "Liste paginée des fournisseurs", body = SupplierListResponse),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails),
        (status = 422, description = "Paramètres invalides", body = ProblemDetails)
    )
)]
pub async fn list_suppliers_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermSupplierRead>,
    Query(query): Query<SuppliersQueryParams>,
) -> Result<Json<SupplierListResponse>, ApiError> {
    let params = ListSuppliersParams {
        query: query.q,
        include_inactive: query.include_inactive,
        limit: query.limit,
        cursor: query.cursor,
    };
    let page = state.purchasing().list_suppliers(&actor, &params).await?;
    Ok(Json(page))
}

/// Crée un fournisseur (`POST /api/v1/suppliers`).
#[utoipa::path(
    post,
    path = "/api/v1/suppliers",
    tag = "suppliers",
    security(("bearer_auth" = [])),
    request_body = CreateSupplierRequest,
    responses(
        (status = 201, description = "Fournisseur créé", body = SupplierDto),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails),
        (status = 409, description = "Code fournisseur déjà existant", body = ProblemDetails),
        (status = 422, description = "Validation échouée", body = ProblemDetails)
    )
)]
pub async fn create_supplier_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermSupplierWrite>,
    ClientContext(ctx): ClientContext,
    Json(payload): Json<CreateSupplierRequest>,
) -> Result<(StatusCode, Json<SupplierDto>), ApiError> {
    let created = state
        .purchasing()
        .create_supplier(&actor, &payload, &ctx)
        .await?;
    Ok((StatusCode::CREATED, Json(created)))
}

/// Retourne le détail d'un fournisseur (`GET /api/v1/suppliers/{id}`).
#[utoipa::path(
    get,
    path = "/api/v1/suppliers/{id}",
    tag = "suppliers",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID du fournisseur")),
    responses(
        (status = 200, description = "Détail du fournisseur", body = SupplierDto),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails),
        (status = 404, description = "Fournisseur introuvable", body = ProblemDetails)
    )
)]
pub async fn get_supplier_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermSupplierRead>,
    Path(id): Path<Uuid>,
) -> Result<Json<SupplierDto>, ApiError> {
    let supplier = state
        .purchasing()
        .get_supplier(&actor, SupplierId::from_uuid(id))
        .await?;
    Ok(Json(supplier))
}

/// Met à jour un fournisseur (`PATCH /api/v1/suppliers/{id}`).
#[utoipa::path(
    patch,
    path = "/api/v1/suppliers/{id}",
    tag = "suppliers",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID du fournisseur")),
    request_body = UpdateSupplierRequest,
    responses(
        (status = 200, description = "Fournisseur mis à jour", body = SupplierDto),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails),
        (status = 404, description = "Fournisseur introuvable", body = ProblemDetails),
        (status = 409, description = "Code fournisseur déjà utilisé", body = ProblemDetails),
        (status = 422, description = "Validation échouée", body = ProblemDetails)
    )
)]
pub async fn update_supplier_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermSupplierWrite>,
    ClientContext(ctx): ClientContext,
    Path(id): Path<Uuid>,
    Json(payload): Json<UpdateSupplierRequest>,
) -> Result<Json<SupplierDto>, ApiError> {
    let updated = state
        .purchasing()
        .update_supplier(&actor, SupplierId::from_uuid(id), &payload, &ctx)
        .await?;
    Ok(Json(updated))
}

/// Supprime ou archive un fournisseur selon l'existence d'historique (`DELETE /api/v1/suppliers/{id}`, `RG-25`).
#[utoipa::path(
    delete,
    path = "/api/v1/suppliers/{id}",
    tag = "suppliers",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID du fournisseur")),
    responses(
        (status = 200, description = "Fournisseur supprimé physiquement ou archivé", body = SupplierDeletionResponse),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails),
        (status = 404, description = "Fournisseur introuvable", body = ProblemDetails)
    )
)]
pub async fn delete_supplier_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermSupplierWrite>,
    ClientContext(ctx): ClientContext,
    Path(id): Path<Uuid>,
) -> Result<Json<SupplierDeletionResponse>, ApiError> {
    let result = state
        .purchasing()
        .delete_supplier(&actor, SupplierId::from_uuid(id), &ctx)
        .await?;
    Ok(Json(result))
}

// =============================================================================
// Bons de commande (`/api/v1/purchase-orders`)
// =============================================================================

/// Liste paginée (keyset) des bons de commande (`GET /api/v1/purchase-orders`).
#[utoipa::path(
    get,
    path = "/api/v1/purchase-orders",
    tag = "purchase-orders",
    security(("bearer_auth" = [])),
    params(PurchaseOrdersQueryParams),
    responses(
        (status = 200, description = "Liste paginée des bons de commande", body = PurchaseOrderListResponse),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails),
        (status = 422, description = "Filtres ou curseur invalides", body = ProblemDetails)
    )
)]
pub async fn list_purchase_orders_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermPurchaseOrderRead>,
    Query(query): Query<PurchaseOrdersQueryParams>,
) -> Result<Json<PurchaseOrderListResponse>, ApiError> {
    let params = ListPurchaseOrdersParams {
        status: query.status,
        supplier_id: query.supplier_id,
        from: query.from,
        to: query.to,
        limit: query.limit,
        cursor: query.cursor,
    };
    let page = state
        .purchasing()
        .list_purchase_orders(&actor, &params)
        .await?;
    Ok(Json(page))
}

/// Crée un bon de commande au statut `draft` avec numérotation sans trou `BC-AAAA-NNNN` (`POST /api/v1/purchase-orders`).
#[utoipa::path(
    post,
    path = "/api/v1/purchase-orders",
    tag = "purchase-orders",
    security(("bearer_auth" = [])),
    request_body = CreatePurchaseOrderRequest,
    responses(
        (status = 201, description = "Bon de commande brouillon créé", body = PurchaseOrderDto),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails),
        (status = 409, description = "Fournisseur/dépôt inactif ou produit archivé", body = ProblemDetails),
        (status = 422, description = "Validation des lignes échouée", body = ProblemDetails)
    )
)]
pub async fn create_purchase_order_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermPurchaseOrderWrite>,
    ClientContext(ctx): ClientContext,
    Json(payload): Json<CreatePurchaseOrderRequest>,
) -> Result<(StatusCode, Json<PurchaseOrderDto>), ApiError> {
    let created = state
        .purchasing()
        .create_purchase_order(&actor, &payload, &ctx)
        .await?;
    Ok((StatusCode::CREATED, Json(created)))
}

/// Retourne le détail complet (prêt PDF P12) d'un bon de commande (`GET /api/v1/purchase-orders/{id}`).
#[utoipa::path(
    get,
    path = "/api/v1/purchase-orders/{id}",
    tag = "purchase-orders",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID du bon de commande")),
    responses(
        (status = 200, description = "Détail complet du bon de commande", body = PurchaseOrderDto),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails),
        (status = 404, description = "Bon de commande introuvable", body = ProblemDetails)
    )
)]
pub async fn get_purchase_order_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermPurchaseOrderRead>,
    Path(id): Path<Uuid>,
) -> Result<Json<PurchaseOrderDto>, ApiError> {
    let detail = state
        .purchasing()
        .get_purchase_order(&actor, PurchaseOrderId::from_uuid(id))
        .await?;
    Ok(Json(detail))
}

/// Modifie un bon de commande au statut `draft` uniquement (`PATCH /api/v1/purchase-orders/{id}`).
#[utoipa::path(
    patch,
    path = "/api/v1/purchase-orders/{id}",
    tag = "purchase-orders",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID du bon de commande")),
    request_body = UpdatePurchaseOrderRequest,
    responses(
        (status = 200, description = "Brouillon mis à jour", body = PurchaseOrderDto),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails),
        (status = 404, description = "Bon de commande introuvable", body = ProblemDetails),
        (status = 409, description = "Bon verrouillé (non draft), conflit de version ou produit archivé", body = ProblemDetails),
        (status = 422, description = "Validation échouée", body = ProblemDetails)
    )
)]
pub async fn update_purchase_order_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermPurchaseOrderWrite>,
    ClientContext(ctx): ClientContext,
    Path(id): Path<Uuid>,
    Json(payload): Json<UpdatePurchaseOrderRequest>,
) -> Result<Json<PurchaseOrderDto>, ApiError> {
    let updated = state
        .purchasing()
        .update_purchase_order(&actor, PurchaseOrderId::from_uuid(id), &payload, &ctx)
        .await?;
    Ok(Json(updated))
}

/// Valide un bon de commande (`draft -> validated`) (`POST /api/v1/purchase-orders/{id}/validate`).
#[utoipa::path(
    post,
    path = "/api/v1/purchase-orders/{id}/validate",
    tag = "purchase-orders",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID du bon de commande")),
    request_body = ValidatePurchaseOrderRequest,
    responses(
        (status = 200, description = "Bon de commande validé et verrouillé", body = PurchaseOrderDto),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails),
        (status = 404, description = "Bon de commande introuvable", body = ProblemDetails),
        (status = 409, description = "Transition illégale ou conflit de version", body = ProblemDetails),
        (status = 422, description = "Bon sans ligne ou paramètres invalides", body = ProblemDetails)
    )
)]
pub async fn validate_purchase_order_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermPurchaseOrderWrite>,
    ClientContext(ctx): ClientContext,
    Path(id): Path<Uuid>,
    Json(payload): Json<ValidatePurchaseOrderRequest>,
) -> Result<Json<PurchaseOrderDto>, ApiError> {
    let validated = state
        .purchasing()
        .validate_purchase_order(&actor, PurchaseOrderId::from_uuid(id), &payload, &ctx)
        .await?;
    Ok(Json(validated))
}

/// Annule un bon de commande (`draft` ou `validated` sans réception) (`POST /api/v1/purchase-orders/{id}/cancel`).
#[utoipa::path(
    post,
    path = "/api/v1/purchase-orders/{id}/cancel",
    tag = "purchase-orders",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID du bon de commande")),
    request_body = CancelPurchaseOrderRequest,
    responses(
        (status = 200, description = "Bon de commande annulé", body = PurchaseOrderDto),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails),
        (status = 404, description = "Bon de commande introuvable", body = ProblemDetails),
        (status = 409, description = "Annulation interdite (réception déjà effectuée, état terminal ou conflit de version)", body = ProblemDetails),
        (status = 422, description = "Motif < 5 caractères", body = ProblemDetails)
    )
)]
pub async fn cancel_purchase_order_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermPurchaseOrderWrite>,
    ClientContext(ctx): ClientContext,
    Path(id): Path<Uuid>,
    Json(payload): Json<CancelPurchaseOrderRequest>,
) -> Result<Json<PurchaseOrderDto>, ApiError> {
    let cancelled = state
        .purchasing()
        .cancel_purchase_order(&actor, PurchaseOrderId::from_uuid(id), &payload, &ctx)
        .await?;
    Ok(Json(cancelled))
}

/// Enregistre une réception marchandise atomique (partielle ou totale) (`POST /api/v1/purchase-orders/{id}/receive`).
///
/// L'option `close_remainder = true` est **strictement réservée à l'Administrateur** (`403` pour Gestionnaire)
/// et exige un motif `close_remainder_reason >= 5` caractères.
#[utoipa::path(
    post,
    path = "/api/v1/purchase-orders/{id}/receive",
    tag = "purchase-orders",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID du bon de commande")),
    request_body = ReceivePurchaseOrderRequest,
    responses(
        (status = 200, description = "Réception enregistrée atomiquement (stock, lots, mouvements, CUMP)", body = PurchaseOrderDto),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Droits insuffisants (ou close_remainder demandé par un non-Admin)", body = ProblemDetails),
        (status = 404, description = "Bon de commande introuvable", body = ProblemDetails),
        (status = 409, description = "Transition illégale, sur-réception, conflit de version ou lot incompatible", body = ProblemDetails),
        (status = 422, description = "Lot/date de péremption invalide ou motif de clôture insuffisant", body = ProblemDetails)
    )
)]
pub async fn receive_purchase_order_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermPurchaseOrderReceive>,
    ClientContext(ctx): ClientContext,
    Path(id): Path<Uuid>,
    Json(payload): Json<ReceivePurchaseOrderRequest>,
) -> Result<Json<PurchaseOrderDto>, ApiError> {
    let received = state
        .purchasing()
        .receive_purchase_order(&actor, PurchaseOrderId::from_uuid(id), &payload, &ctx)
        .await?;
    Ok(Json(received))
}

/// Solde un bon de commande (`received -> settled`) après confirmation d'un paiement fournisseur `paid` (`POST /api/v1/purchase-orders/{id}/settle`).
///
/// Réservé strictement à l'Administrateur (`Permission::SupplierPaymentManage`).
#[utoipa::path(
    post,
    path = "/api/v1/purchase-orders/{id}/settle",
    tag = "purchase-orders",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID du bon de commande")),
    request_body = SettlePurchaseOrderRequest,
    responses(
        (status = 200, description = "Bon de commande soldé", body = PurchaseOrderDto),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé à l'Administrateur (séparation des tâches paiements)", body = ProblemDetails),
        (status = 404, description = "Bon de commande introuvable", body = ProblemDetails),
        (status = 409, description = "Transition illégale, conflit de version ou paiement non confirmé 'paid'", body = ProblemDetails)
    )
)]
pub async fn settle_purchase_order_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermSupplierPaymentManage>,
    ClientContext(ctx): ClientContext,
    Path(id): Path<Uuid>,
    Json(payload): Json<SettlePurchaseOrderRequest>,
) -> Result<Json<PurchaseOrderDto>, ApiError> {
    let settled = state
        .purchasing()
        .settle_purchase_order(&actor, PurchaseOrderId::from_uuid(id), &payload, &ctx)
        .await?;
    Ok(Json(settled))
}

/// Retourne l'historique chronologique des transitions de statut d'un bon de commande (`GET /api/v1/purchase-orders/{id}/history`).
#[utoipa::path(
    get,
    path = "/api/v1/purchase-orders/{id}/history",
    tag = "purchase-orders",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID du bon de commande")),
    responses(
        (status = 200, description = "Historique des transitions d'état du bon de commande", body = PurchaseOrderHistoryResponse),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails),
        (status = 404, description = "Bon de commande introuvable", body = ProblemDetails)
    )
)]
pub async fn get_purchase_order_history_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermPurchaseOrderRead>,
    Path(id): Path<Uuid>,
) -> Result<Json<PurchaseOrderHistoryResponse>, ApiError> {
    let history = state
        .purchasing()
        .get_purchase_order_history(&actor, PurchaseOrderId::from_uuid(id))
        .await?;
    Ok(Json(history))
}
