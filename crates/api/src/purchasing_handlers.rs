//! Handlers HTTP Axum pour le sous-domaine **Approvisionnement** (`/api/v1/suppliers/*`, `/api/v1/purchase-orders/*`).

use crate::AppState;
use crate::error::ApiError;
use crate::extractors::{
    ApiJson, ApiPath, ApiQuery, ClientContext, PermPurchaseOrderRead, PermPurchaseOrderReceive,
    PermPurchaseOrderWrite, PermSupplierPaymentManage, PermSupplierRead, PermSupplierWrite,
    RequirePermission,
};
use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use sunustock_application::{ListPurchaseOrdersParams, ListSuppliersParams};
use sunustock_domain::{PurchaseOrderId, SupplierId};
use sunustock_shared::{
    CancelPurchaseOrderRequest, CreatePurchaseOrderRequest, CreateSupplierRequest, ProblemDetails,
    PurchaseOrderDto, PurchaseOrderHistoryResponse, PurchaseOrderListResponse,
    PurchaseOrdersQueryParams, ReceivePurchaseOrderRequest, SettlePurchaseOrderRequest,
    SupplierDeletionResponse, SupplierDto, SupplierListResponse, SuppliersQueryParams,
    UpdatePurchaseOrderRequest, UpdateSupplierRequest, ValidatePurchaseOrderRequest,
};
use uuid::Uuid;

// =============================================================================
// Fournisseurs (`/api/v1/suppliers`)
// =============================================================================

/// Liste paginée (keyset) des fournisseurs (`GET /api/v1/suppliers`).
#[utoipa::path(
    get,
    path = "/api/v1/suppliers",
    tag = "Approvisionnement",
    summary = "Liste paginée des fournisseurs",
    description = "Recherche plein texte `pg_trgm` des fournisseurs avec pagination curseur. Exige `supplier.read` (`Admin`, `StockManager`).",
    security(("bearer_auth" = [])),
    params(SuppliersQueryParams),
    responses(
        (status = 200, description = "Liste paginée des fournisseurs", body = SupplierListResponse),
        (status = 400, description = "Paramètres de requête invalides", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Paramètres invalides", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn list_suppliers_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermSupplierRead>,
    ApiQuery(query): ApiQuery<SuppliersQueryParams>,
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
    tag = "Approvisionnement",
    summary = "Création d'un fournisseur",
    description = "Crée une fiche fournisseur (code, délai moyen, téléphone Mobile Money `+221` E.164 optionnel). Exige `supplier.write`.",
    security(("bearer_auth" = [])),
    request_body = CreateSupplierRequest,
    responses(
        (status = 201, description = "Fournisseur créé", body = SupplierDto),
        (status = 400, description = "Syntaxe JSON mal formée", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 409, description = "Code fournisseur déjà existant", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 413, description = "Corps de requête trop volumineux", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 415, description = "Content-Type application/json requis", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Validation échouée", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn create_supplier_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermSupplierWrite>,
    ClientContext(ctx): ClientContext,
    ApiJson(payload): ApiJson<CreateSupplierRequest>,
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
    tag = "Approvisionnement",
    summary = "Fiche détaillée d'un fournisseur",
    description = "Consulte un fournisseur par UUID. Exige `supplier.read` (`Admin`, `StockManager`).",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID du fournisseur")),
    responses(
        (status = 200, description = "Détail du fournisseur", body = SupplierDto),
        (status = 400, description = "Identifiant UUID invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Fournisseur introuvable", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn get_supplier_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermSupplierRead>,
    ApiPath(id): ApiPath<Uuid>,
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
    tag = "Approvisionnement",
    summary = "Mise à jour d'un fournisseur",
    description = "Met à jour la fiche fournisseur ; tout changement de numéro Mobile Money `wave_phone` est audité (`RG-21`). Exige `supplier.write`.",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID du fournisseur")),
    request_body = UpdateSupplierRequest,
    responses(
        (status = 200, description = "Fournisseur mis à jour", body = SupplierDto),
        (status = 400, description = "UUID ou syntaxe JSON invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Fournisseur introuvable", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 409, description = "Code fournisseur déjà utilisé", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 413, description = "Corps de requête trop volumineux", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 415, description = "Content-Type application/json requis", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Validation échouée", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn update_supplier_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermSupplierWrite>,
    ClientContext(ctx): ClientContext,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(payload): ApiJson<UpdateSupplierRequest>,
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
    tag = "Approvisionnement",
    summary = "Suppression ou archivage d'un fournisseur",
    description = "Supprime physiquement un fournisseur sans commandes ou l'archive s'il possède un historique. Exige `supplier.write`.",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID du fournisseur")),
    responses(
        (status = 200, description = "Fournisseur supprimé physiquement ou archivé", body = SupplierDeletionResponse),
        (status = 400, description = "Identifiant UUID invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Fournisseur introuvable", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn delete_supplier_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermSupplierWrite>,
    ClientContext(ctx): ClientContext,
    ApiPath(id): ApiPath<Uuid>,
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
    tag = "Approvisionnement",
    summary = "Liste paginée des bons de commande",
    description = "Liste les bons de commande avec filtres et pagination curseur, cloisonnée fail-closed pour `StockManager`. Exige `purchase_order.read`.",
    security(("bearer_auth" = [])),
    params(PurchaseOrdersQueryParams),
    responses(
        (status = 200, description = "Liste paginée des bons de commande", body = PurchaseOrderListResponse),
        (status = 400, description = "Paramètres de requête invalides", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Filtres ou curseur invalides", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn list_purchase_orders_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermPurchaseOrderRead>,
    ApiQuery(query): ApiQuery<PurchaseOrdersQueryParams>,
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
    tag = "Approvisionnement",
    summary = "Création d'un bon de commande brouillon",
    description = "Crée un bon au statut `draft` (`BC-AAAA-NNNN` généré sans trou à la validation ou numérotation) avec lignes HT/TVA/TTC. Exige `purchase_order.write`.",
    security(("bearer_auth" = [])),
    request_body = CreatePurchaseOrderRequest,
    responses(
        (status = 201, description = "Bon de commande brouillon créé", body = PurchaseOrderDto),
        (status = 400, description = "Syntaxe JSON mal formée", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 409, description = "Fournisseur/dépôt inactif ou produit archivé", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 413, description = "Corps de requête trop volumineux", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 415, description = "Content-Type application/json requis", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Validation des lignes échouée", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn create_purchase_order_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermPurchaseOrderWrite>,
    ClientContext(ctx): ClientContext,
    ApiJson(payload): ApiJson<CreatePurchaseOrderRequest>,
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
    tag = "Approvisionnement",
    summary = "Détail complet d'un bon de commande",
    description = "Retourne le bon de commande, ses lignes, réceptions et version courante (`version`). Cloisonné pour `StockManager`. Exige `purchase_order.read`.",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID du bon de commande")),
    responses(
        (status = 200, description = "Détail complet du bon de commande", body = PurchaseOrderDto),
        (status = 400, description = "Identifiant UUID invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Bon de commande introuvable", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn get_purchase_order_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermPurchaseOrderRead>,
    ApiPath(id): ApiPath<Uuid>,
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
    tag = "Approvisionnement",
    summary = "Modification d'un bon de commande brouillon",
    description = "Modifie un bon encore en statut `draft` avec contrôle optimiste `expected_version`. Exige `purchase_order.write`.",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID du bon de commande")),
    request_body = UpdatePurchaseOrderRequest,
    responses(
        (status = 200, description = "Brouillon mis à jour", body = PurchaseOrderDto),
        (status = 400, description = "UUID ou syntaxe JSON invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Bon de commande introuvable", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 409, description = "Bon verrouillé (non draft), conflit de version ou produit archivé", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 413, description = "Corps de requête trop volumineux", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 415, description = "Content-Type application/json requis", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Validation échouée", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn update_purchase_order_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermPurchaseOrderWrite>,
    ClientContext(ctx): ClientContext,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(payload): ApiJson<UpdatePurchaseOrderRequest>,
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
    tag = "Approvisionnement",
    summary = "Validation d'un bon de commande (`draft` → `validated`)",
    description = "Verrouille les lignes et attribue le statut `validated` avec `expected_version`. Exige `purchase_order.write`.",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID du bon de commande")),
    request_body = ValidatePurchaseOrderRequest,
    responses(
        (status = 200, description = "Bon de commande validé et verrouillé", body = PurchaseOrderDto),
        (status = 400, description = "UUID ou syntaxe JSON invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Bon de commande introuvable", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 409, description = "Transition illégale ou conflit de version", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 413, description = "Corps de requête trop volumineux", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 415, description = "Content-Type application/json requis", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Bon sans ligne ou paramètres invalides", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn validate_purchase_order_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermPurchaseOrderWrite>,
    ClientContext(ctx): ClientContext,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(payload): ApiJson<ValidatePurchaseOrderRequest>,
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
    tag = "Approvisionnement",
    summary = "Annulation d'un bon de commande",
    description = "Annule un bon `draft` ou `validated` sans réception avec motif obligatoire (>= 5 car.) et `expected_version`. Exige `purchase_order.write`.",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID du bon de commande")),
    request_body = CancelPurchaseOrderRequest,
    responses(
        (status = 200, description = "Bon de commande annulé", body = PurchaseOrderDto),
        (status = 400, description = "UUID ou syntaxe JSON invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Bon de commande introuvable", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 409, description = "Annulation interdite (réception déjà effectuée, état terminal ou conflit de version)", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 413, description = "Corps de requête trop volumineux", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 415, description = "Content-Type application/json requis", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Motif < 5 caractères", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn cancel_purchase_order_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermPurchaseOrderWrite>,
    ClientContext(ctx): ClientContext,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(payload): ApiJson<CancelPurchaseOrderRequest>,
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
    tag = "Approvisionnement",
    summary = "Réception partielle ou totale de marchandise",
    description = "Crée le bon de réception, incrémente stock et lots (`FEFO`), recalcule le CUMP et émet les événements d'outbox dans une transaction unique (`expected_version`). Exige `purchase_order.receive` (`close_remainder` réservé `Admin`).",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID du bon de commande")),
    request_body = ReceivePurchaseOrderRequest,
    responses(
        (status = 200, description = "Réception enregistrée atomiquement (stock, lots, mouvements, CUMP)", body = PurchaseOrderDto),
        (status = 400, description = "UUID ou syntaxe JSON invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Droits insuffisants (ou close_remainder demandé par un non-Admin)", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Bon de commande introuvable", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 409, description = "Transition illégale, sur-réception, conflit de version ou lot incompatible", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 413, description = "Corps de requête trop volumineux", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 415, description = "Content-Type application/json requis", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Lot/date de péremption invalide ou motif de clôture insuffisant", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn receive_purchase_order_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermPurchaseOrderReceive>,
    ClientContext(ctx): ClientContext,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(payload): ApiJson<ReceivePurchaseOrderRequest>,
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
    tag = "Approvisionnement",
    summary = "Solde comptable du bon de commande (`received` → `settled`)",
    description = "Vérifie dans la même transaction sous verrous ADR-0004 que la somme des règlements `paid` couvre le TTC sans paiement `pending` ni litige ouvert (`expected_version`). Exige `supplier_payment.manage` (`Admin`).",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID du bon de commande")),
    request_body = SettlePurchaseOrderRequest,
    responses(
        (status = 200, description = "Bon de commande soldé", body = PurchaseOrderDto),
        (status = 400, description = "UUID ou syntaxe JSON invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé à l'Administrateur (séparation des tâches paiements)", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Bon de commande introuvable", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 409, description = "Transition illégale, conflit de version ou paiement non confirmé 'paid'", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 413, description = "Corps de requête trop volumineux", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 415, description = "Content-Type application/json requis", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Données JSON invalides", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn settle_purchase_order_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermSupplierPaymentManage>,
    ClientContext(ctx): ClientContext,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(payload): ApiJson<SettlePurchaseOrderRequest>,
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
    tag = "Approvisionnement",
    summary = "Historique d'états d'un bon de commande",
    description = "Retourne la chronologie complète des transitions (`draft`, `validated`, `received`, `settled`, `cancelled`). Exige `purchase_order.read`.",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID du bon de commande")),
    responses(
        (status = 200, description = "Historique des transitions d'état du bon de commande", body = PurchaseOrderHistoryResponse),
        (status = 400, description = "Identifiant UUID invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Bon de commande introuvable", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn get_purchase_order_history_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermPurchaseOrderRead>,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<PurchaseOrderHistoryResponse>, ApiError> {
    let history = state
        .purchasing()
        .get_purchase_order_history(&actor, PurchaseOrderId::from_uuid(id))
        .await?;
    Ok(Json(history))
}
