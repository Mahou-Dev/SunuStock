//! Handlers HTTP Axum pour le sous-domaine **Stock, Multi-dépôts, Ventes comptoir,
//! Transferts inter-dépôts & Inventaires physiques** (`/api/v1/stock/*`, `/api/v1/transfers/*`, `/api/v1/inventories/*`).

use crate::AppState;
use crate::error::ApiError;
use crate::extractors::{
    ClientContext, PermSaleCreate, PermStockLossAndAdjustment, PermStockMovementsRead,
    PermStockRead, PermStockTransfer, RequirePermission, extract_idempotency_key,
};
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use sunustock_application::{ListStockLevelsParams, ListStockMovementsParams, ListTransfersParams};
use sunustock_domain::{InventorySessionId, TransferId};
use sunustock_shared::{
    CancelInventoryRequest, CancelTransferRequest, CreateInventorySessionRequest,
    CreateSaleRequest, CreateTransferRequest, InventorySessionDto, ProblemDetails,
    ReceiveTransferRequest, RecordInventoryCountsRequest, RecordStockAdjustmentRequest,
    RecordStockOutputRequest, SaleDto, StockLevelListResponse, StockMovementListResponse,
    StockMutationResponse, TransferDto, TransferListResponse, ValidateInventoryRequest,
};
use utoipa::IntoParams;
use uuid::Uuid;

/// Paramètres de requête de `GET /api/v1/stock/levels`.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct StockLevelsQueryParams {
    /// Filtre par produit spécifique.
    pub product_id: Option<Uuid>,
    /// Filtre par dépôt (pour un Vendeur, doit appartenir à ses dépôts affectés sous peine de `403`).
    pub warehouse_id: Option<Uuid>,
    /// Filtre par famille ou sous-famille (inclut automatiquement les sous-catégories).
    pub category_id: Option<Uuid>,
    /// Filtre par statut canonique de stock (`ok`, `low`, `out_of_stock`).
    #[param(example = "low")]
    pub status: Option<String>,
}

/// Paramètres de requête de `GET /api/v1/stock/movements`.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct StockMovementsQueryParams {
    /// Filtre par type de mouvement (`reception`, `sale`, `breakage`, `theft`, `adjustment`, `transfer_in`, `transfer_out`, `customer_return`).
    #[param(example = "sale")]
    pub movement_type: Option<String>,
    /// Filtre par produit.
    pub product_id: Option<Uuid>,
    /// Filtre par dépôt.
    pub warehouse_id: Option<Uuid>,
    /// Filtre par utilisateur acteur.
    pub user_id: Option<Uuid>,
    /// Borne inférieure UTC sur `occurred_at` (ISO 8601).
    pub from: Option<DateTime<Utc>>,
    /// Borne supérieure UTC sur `occurred_at` (ISO 8601).
    pub to: Option<DateTime<Utc>>,
    /// Taille de page (`1..=100`, défaut `25`).
    #[param(example = 25)]
    pub limit: Option<u32>,
    /// Curseur keyset opaque issu de `next_cursor`.
    pub cursor: Option<String>,
}

/// Paramètres de requête de `GET /api/v1/transfers`.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct TransfersQueryParams {
    /// Filtre par statut (`in_transit`, `received`, `cancelled`).
    #[param(example = "in_transit")]
    pub status: Option<String>,
    /// Filtre par dépôt (source ou destination).
    pub warehouse_id: Option<Uuid>,
}

// =============================================================================
// 1. Ventes comptoir, Casse/Vol, Ajustements & Consultation Stock (`/api/v1/stock`)
// =============================================================================

/// Enregistre une vente comptoir avec allocation FEFO et idempotence (`POST /api/v1/stock/sales`).
#[utoipa::path(
    post,
    path = "/api/v1/stock/sales",
    tag = "stock",
    security(("bearer_auth" = [])),
    params(
        ("Idempotency-Key" = Option<String>, Header, description = "Clé d'idempotence optionnelle (1..=128 car. ASCII) évitant tout double décrément sur retry ou sync offline PWA")
    ),
    request_body = CreateSaleRequest,
    responses(
        (status = 201, description = "Vente enregistrée et stock décrémenté (FEFO)", body = SaleDto),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Dépôt non affecté au Vendeur ou remise > 10 %", body = ProblemDetails),
        (status = 404, description = "Produit ou dépôt introuvable", body = ProblemDetails),
        (status = 409, description = "Stock valide insuffisant, produit archivé ou conflit Idempotency-Key", body = ProblemDetails),
        (status = 422, description = "Erreur de validation", body = ProblemDetails)
    )
)]
pub async fn create_sale_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermSaleCreate>,
    ClientContext(ctx): ClientContext,
    headers: HeaderMap,
    Json(payload): Json<CreateSaleRequest>,
) -> Result<(StatusCode, Json<SaleDto>), ApiError> {
    let idem_key = extract_idempotency_key(&headers);
    let sale = state
        .stock()
        .create_sale(&actor, &payload, idem_key.as_deref(), &ctx)
        .await?;
    Ok((StatusCode::CREATED, Json(sale)))
}

/// Enregistre une sortie exceptionnelle pour casse ou vol (`POST /api/v1/stock/outputs`).
#[utoipa::path(
    post,
    path = "/api/v1/stock/outputs",
    tag = "stock",
    security(("bearer_auth" = [])),
    params(
        ("Idempotency-Key" = Option<String>, Header, description = "Clé d'idempotence optionnelle (1..=128 car. ASCII)")
    ),
    request_body = RecordStockOutputRequest,
    responses(
        (status = 201, description = "Sortie casse/vol enregistrée", body = StockMutationResponse),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails),
        (status = 404, description = "Produit ou dépôt introuvable", body = ProblemDetails),
        (status = 409, description = "Stock insuffisant, produit archivé ou conflit Idempotency-Key", body = ProblemDetails),
        (status = 422, description = "Motif/commentaire manquant ou données invalides", body = ProblemDetails)
    )
)]
pub async fn record_stock_output_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermStockLossAndAdjustment>,
    ClientContext(ctx): ClientContext,
    headers: HeaderMap,
    Json(payload): Json<RecordStockOutputRequest>,
) -> Result<(StatusCode, Json<StockMutationResponse>), ApiError> {
    let idem_key = extract_idempotency_key(&headers);
    let res = state
        .stock()
        .record_output(&actor, &payload, idem_key.as_deref(), &ctx)
        .await?;
    Ok((StatusCode::CREATED, Json(res)))
}

/// Enregistre un ajustement manuel positif ou négatif (`POST /api/v1/stock/adjustments`).
#[utoipa::path(
    post,
    path = "/api/v1/stock/adjustments",
    tag = "stock",
    security(("bearer_auth" = [])),
    request_body = RecordStockAdjustmentRequest,
    responses(
        (status = 201, description = "Ajustement enregistré", body = StockMutationResponse),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails),
        (status = 404, description = "Produit, dépôt ou lot introuvable", body = ProblemDetails),
        (status = 409, description = "Stock insuffisant ou produit archivé", body = ProblemDetails),
        (status = 422, description = "Delta nul, motif trop court ou lot manquant", body = ProblemDetails)
    )
)]
pub async fn record_stock_adjustment_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermStockLossAndAdjustment>,
    ClientContext(ctx): ClientContext,
    Json(payload): Json<RecordStockAdjustmentRequest>,
) -> Result<(StatusCode, Json<StockMutationResponse>), ApiError> {
    let res = state
        .stock()
        .record_adjustment(&actor, &payload, &ctx)
        .await?;
    Ok((StatusCode::CREATED, Json(res)))
}

/// Consulte les niveaux de stock filtrables par dépôt, produit, catégorie et statut (`GET /api/v1/stock/levels`).
#[utoipa::path(
    get,
    path = "/api/v1/stock/levels",
    tag = "stock",
    security(("bearer_auth" = [])),
    params(StockLevelsQueryParams),
    responses(
        (status = 200, description = "Niveaux de stock (CUMP masqué pour le Vendeur)", body = StockLevelListResponse),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Dépôt non affecté au Vendeur", body = ProblemDetails),
        (status = 422, description = "Statut de stock invalide", body = ProblemDetails)
    )
)]
pub async fn list_stock_levels_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermStockRead>,
    Query(query): Query<StockLevelsQueryParams>,
) -> Result<Json<StockLevelListResponse>, ApiError> {
    let res = state
        .stock()
        .list_levels(
            &actor,
            ListStockLevelsParams {
                product_id: query.product_id,
                warehouse_id: query.warehouse_id,
                category_id: query.category_id,
                status: query.status,
            },
        )
        .await?;
    Ok(Json(res))
}

/// Consulte le grand livre immuable des mouvements paginé par curseur (`GET /api/v1/stock/movements`).
#[utoipa::path(
    get,
    path = "/api/v1/stock/movements",
    tag = "stock",
    security(("bearer_auth" = [])),
    params(StockMovementsQueryParams),
    responses(
        (status = 200, description = "Historique paginé des mouvements", body = StockMovementListResponse),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails),
        (status = 422, description = "Paramètres ou curseur invalides", body = ProblemDetails)
    )
)]
pub async fn list_stock_movements_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermStockMovementsRead>,
    Query(query): Query<StockMovementsQueryParams>,
) -> Result<Json<StockMovementListResponse>, ApiError> {
    let res = state
        .stock()
        .list_movements(
            &actor,
            ListStockMovementsParams {
                movement_type: query.movement_type,
                product_id: query.product_id,
                warehouse_id: query.warehouse_id,
                user_id: query.user_id,
                from: query.from,
                to: query.to,
                limit: query.limit,
                cursor: query.cursor,
            },
        )
        .await?;
    Ok(Json(res))
}

// =============================================================================
// 2. Transferts inter-dépôts (`/api/v1/transfers`)
// =============================================================================

/// Liste les transferts inter-dépôts (`GET /api/v1/transfers`).
#[utoipa::path(
    get,
    path = "/api/v1/transfers",
    tag = "transfers",
    security(("bearer_auth" = [])),
    params(TransfersQueryParams),
    responses(
        (status = 200, description = "Liste des transferts", body = TransferListResponse),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails),
        (status = 422, description = "Filtre statut invalide", body = ProblemDetails)
    )
)]
pub async fn list_transfers_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermStockTransfer>,
    Query(query): Query<TransfersQueryParams>,
) -> Result<Json<TransferListResponse>, ApiError> {
    let res = state
        .stock()
        .list_transfers(
            &actor,
            ListTransfersParams {
                status: query.status,
                warehouse_id: query.warehouse_id,
            },
        )
        .await?;
    Ok(Json(res))
}

/// Crée un transfert inter-dépôts en transit (`POST /api/v1/transfers`).
#[utoipa::path(
    post,
    path = "/api/v1/transfers",
    tag = "transfers",
    security(("bearer_auth" = [])),
    request_body = CreateTransferRequest,
    responses(
        (status = 201, description = "Transfert créé au statut in_transit (stock débité de la source)", body = TransferDto),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails),
        (status = 404, description = "Dépôt ou produit introuvable", body = ProblemDetails),
        (status = 409, description = "Stock source insuffisant ou produit archivé", body = ProblemDetails),
        (status = 422, description = "Dépôts identiques ou lignes invalides", body = ProblemDetails)
    )
)]
pub async fn create_transfer_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermStockTransfer>,
    ClientContext(ctx): ClientContext,
    Json(payload): Json<CreateTransferRequest>,
) -> Result<(StatusCode, Json<TransferDto>), ApiError> {
    let dto = state
        .stock()
        .create_transfer(&actor, &payload, &ctx)
        .await?;
    Ok((StatusCode::CREATED, Json(dto)))
}

/// Réceptionne un transfert en transit dans le dépôt destination (`POST /api/v1/transfers/{id}/receive`).
#[utoipa::path(
    post,
    path = "/api/v1/transfers/{id}/receive",
    tag = "transfers",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID du transfert")),
    request_body = ReceiveTransferRequest,
    responses(
        (status = 200, description = "Transfert réceptionné (stock crédité en destination, lot conservé)", body = TransferDto),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails),
        (status = 404, description = "Transfert introuvable", body = ProblemDetails),
        (status = 409, description = "Transition illégale (transfert déjà reçu ou annulé)", body = ProblemDetails)
    )
)]
pub async fn receive_transfer_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermStockTransfer>,
    ClientContext(ctx): ClientContext,
    Path(id): Path<Uuid>,
    payload: Option<Json<ReceiveTransferRequest>>,
) -> Result<Json<TransferDto>, ApiError> {
    let body = payload.map_or_default(|Json(v)| v);
    let dto = state
        .stock()
        .receive_transfer(&actor, TransferId::from_uuid(id), &body, &ctx)
        .await?;
    Ok(Json(dto))
}

/// Annule un transfert en transit et recrédite le dépôt source (`POST /api/v1/transfers/{id}/cancel`).
#[utoipa::path(
    post,
    path = "/api/v1/transfers/{id}/cancel",
    tag = "transfers",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID du transfert")),
    request_body = CancelTransferRequest,
    responses(
        (status = 200, description = "Transfert annulé et marchandise réintégrée au dépôt source", body = TransferDto),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails),
        (status = 404, description = "Transfert introuvable", body = ProblemDetails),
        (status = 409, description = "Transition illégale (transfert déjà reçu ou annulé)", body = ProblemDetails),
        (status = 422, description = "Motif d'annulation trop court (< 5 car.)", body = ProblemDetails)
    )
)]
pub async fn cancel_transfer_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermStockTransfer>,
    ClientContext(ctx): ClientContext,
    Path(id): Path<Uuid>,
    Json(payload): Json<CancelTransferRequest>,
) -> Result<Json<TransferDto>, ApiError> {
    let dto = state
        .stock()
        .cancel_transfer(&actor, TransferId::from_uuid(id), &payload, &ctx)
        .await?;
    Ok(Json(dto))
}

// =============================================================================
// 3. Inventaires physiques (`/api/v1/inventories`)
// =============================================================================

/// Ouvre une session d'inventaire physique pour un dépôt (`POST /api/v1/inventories`).
#[utoipa::path(
    post,
    path = "/api/v1/inventories",
    tag = "inventories",
    security(("bearer_auth" = [])),
    request_body = CreateInventorySessionRequest,
    responses(
        (status = 201, description = "Session d'inventaire ouverte", body = InventorySessionDto),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails),
        (status = 404, description = "Dépôt introuvable", body = ProblemDetails),
        (status = 409, description = "Une session d'inventaire est déjà active sur ce dépôt", body = ProblemDetails)
    )
)]
pub async fn create_inventory_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermStockLossAndAdjustment>,
    ClientContext(ctx): ClientContext,
    Json(payload): Json<CreateInventorySessionRequest>,
) -> Result<(StatusCode, Json<InventorySessionDto>), ApiError> {
    let dto = state.stock().open_inventory(&actor, &payload, &ctx).await?;
    Ok((StatusCode::CREATED, Json(dto)))
}

/// Enregistre ou met à jour les comptages physiques (`PUT /api/v1/inventories/{id}/counts`).
#[utoipa::path(
    put,
    path = "/api/v1/inventories/{id}/counts",
    tag = "inventories",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID de la session d'inventaire")),
    request_body = RecordInventoryCountsRequest,
    responses(
        (status = 200, description = "Comptages enregistrés et écarts valorisés calculés", body = InventorySessionDto),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails),
        (status = 404, description = "Session ou produit introuvable", body = ProblemDetails),
        (status = 409, description = "Session déjà validée/annulée ou produit archivé", body = ProblemDetails),
        (status = 422, description = "Quantités négatives ou lot invalide", body = ProblemDetails)
    )
)]
pub async fn record_inventory_counts_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermStockLossAndAdjustment>,
    ClientContext(ctx): ClientContext,
    Path(id): Path<Uuid>,
    Json(payload): Json<RecordInventoryCountsRequest>,
) -> Result<Json<InventorySessionDto>, ApiError> {
    let dto = state
        .stock()
        .record_inventory_counts(&actor, InventorySessionId::from_uuid(id), &payload, &ctx)
        .await?;
    Ok(Json(dto))
}

/// Valide une session d'inventaire et génère atomiquement tous les mouvements d'ajustement (`POST /api/v1/inventories/{id}/validate`).
#[utoipa::path(
    post,
    path = "/api/v1/inventories/{id}/validate",
    tag = "inventories",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID de la session d'inventaire")),
    request_body = ValidateInventoryRequest,
    responses(
        (status = 200, description = "Inventaire validé et mouvements d'ajustement créés dans une transaction unique", body = InventorySessionDto),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails),
        (status = 404, description = "Session introuvable", body = ProblemDetails),
        (status = 409, description = "Session vide ou transition illégale", body = ProblemDetails)
    )
)]
pub async fn validate_inventory_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermStockLossAndAdjustment>,
    ClientContext(ctx): ClientContext,
    Path(id): Path<Uuid>,
    payload: Option<Json<ValidateInventoryRequest>>,
) -> Result<Json<InventorySessionDto>, ApiError> {
    let body = payload.map_or_default(|Json(v)| v);
    let dto = state
        .stock()
        .validate_inventory(&actor, InventorySessionId::from_uuid(id), &body, &ctx)
        .await?;
    Ok(Json(dto))
}

/// Annule une session d'inventaire non validée (`POST /api/v1/inventories/{id}/cancel`).
#[utoipa::path(
    post,
    path = "/api/v1/inventories/{id}/cancel",
    tag = "inventories",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID de la session d'inventaire")),
    request_body = CancelInventoryRequest,
    responses(
        (status = 200, description = "Session d'inventaire annulée", body = InventorySessionDto),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails),
        (status = 404, description = "Session introuvable", body = ProblemDetails),
        (status = 409, description = "Session déjà validée ou annulée", body = ProblemDetails),
        (status = 422, description = "Motif d'annulation trop court", body = ProblemDetails)
    )
)]
pub async fn cancel_inventory_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermStockLossAndAdjustment>,
    ClientContext(ctx): ClientContext,
    Path(id): Path<Uuid>,
    Json(payload): Json<CancelInventoryRequest>,
) -> Result<Json<InventorySessionDto>, ApiError> {
    let dto = state
        .stock()
        .cancel_inventory(&actor, InventorySessionId::from_uuid(id), &payload, &ctx)
        .await?;
    Ok(Json(dto))
}

/// Consulte le détail d'une session d'inventaire et ses écarts valorisés au CUMP (`GET /api/v1/inventories/{id}`).
#[utoipa::path(
    get,
    path = "/api/v1/inventories/{id}",
    tag = "inventories",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID de la session d'inventaire")),
    responses(
        (status = 200, description = "Détail de la session d'inventaire et écarts valorisés", body = InventorySessionDto),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails),
        (status = 404, description = "Session introuvable", body = ProblemDetails)
    )
)]
pub async fn get_inventory_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermStockLossAndAdjustment>,
    Path(id): Path<Uuid>,
) -> Result<Json<InventorySessionDto>, ApiError> {
    let dto = state
        .stock()
        .get_inventory(&actor, InventorySessionId::from_uuid(id))
        .await?;
    Ok(Json(dto))
}
