//! Handlers HTTP Axum pour le sous-domaine **Stock, Multi-dépôts, Ventes comptoir,
//! Transferts inter-dépôts & Inventaires physiques** (`/api/v1/stock/*`, `/api/v1/transfers/*`, `/api/v1/inventories/*`).

use crate::AppState;
use crate::error::ApiError;
use crate::extractors::{
    ApiJson, ApiPath, ApiQuery, ClientContext, OptionalApiJson, PermSaleCreate,
    PermStockLossAndAdjustment, PermStockMovementsRead, PermStockRead, PermStockTransfer,
    RequirePermission, extract_idempotency_key,
};
use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use sunustock_application::{ListStockLevelsParams, ListStockMovementsParams, ListTransfersParams};
use sunustock_domain::{InventorySessionId, TransferId};
use sunustock_shared::{
    CancelInventoryRequest, CancelTransferRequest, CreateInventorySessionRequest,
    CreateSaleRequest, CreateTransferRequest, InventorySessionDto, ProblemDetails,
    ReceiveTransferRequest, RecordInventoryCountsRequest, RecordStockAdjustmentRequest,
    RecordStockOutputRequest, SaleDto, StockLevelListResponse, StockLevelsQueryParams,
    StockMovementListResponse, StockMovementsQueryParams, StockMutationResponse, TransferDto,
    TransferListResponse, TransfersQueryParams, ValidateInventoryRequest,
};
use uuid::Uuid;

// =============================================================================
// 1. Ventes comptoir, Casse/Vol, Ajustements & Consultation Stock (`/api/v1/stock`)
// =============================================================================

/// Enregistre une vente comptoir avec allocation FEFO et idempotence (`POST /api/v1/stock/sales`).
#[utoipa::path(
    post,
    path = "/api/v1/stock/sales",
    tag = "Stock",
    summary = "Enregistrement d'une vente comptoir (FEFO)",
    description = "Décrémente le stock selon l'ordre FEFO (Date de péremption la plus proche d'abord, lots non expirés), calcule remises (<= 10 % pour `Seller`) et écrit dans `outbox_events`. Supporte `Idempotency-Key`. Exige `sale.create`.",
    security(("bearer_auth" = [])),
    params(
        ("Idempotency-Key" = Option<String>, Header, description = "Clé d'idempotence optionnelle (1..=128 car. ASCII) évitant tout double décrément sur retry ou sync offline PWA")
    ),
    request_body = CreateSaleRequest,
    responses(
        (status = 201, description = "Vente enregistrée et stock décrémenté (FEFO)", body = SaleDto),
        (status = 400, description = "Syntaxe JSON mal formée", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Dépôt non affecté au Vendeur ou remise > 10 %", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Produit ou dépôt introuvable", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 409, description = "Stock valide insuffisant, produit archivé ou conflit Idempotency-Key", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 413, description = "Corps de requête trop volumineux", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 415, description = "Content-Type application/json requis", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Erreur de validation", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn create_sale_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermSaleCreate>,
    ClientContext(ctx): ClientContext,
    headers: HeaderMap,
    ApiJson(payload): ApiJson<CreateSaleRequest>,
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
    tag = "Stock",
    summary = "Sortie de stock hors vente (casse, vol, avarie)",
    description = "Enregistre une sortie définitive avec motif obligatoire, allocation FEFO et événement d'outbox. Supporte `Idempotency-Key`. Exige `stock.loss_and_adjustment`.",
    security(("bearer_auth" = [])),
    params(
        ("Idempotency-Key" = Option<String>, Header, description = "Clé d'idempotence optionnelle (1..=128 car. ASCII)")
    ),
    request_body = RecordStockOutputRequest,
    responses(
        (status = 201, description = "Sortie casse/vol enregistrée", body = StockMutationResponse),
        (status = 400, description = "Syntaxe JSON mal formée", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Produit ou dépôt introuvable", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 409, description = "Stock insuffisant, produit archivé ou conflit Idempotency-Key", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 413, description = "Corps de requête trop volumineux", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 415, description = "Content-Type application/json requis", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Motif/commentaire manquant ou données invalides", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn record_stock_output_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermStockLossAndAdjustment>,
    ClientContext(ctx): ClientContext,
    headers: HeaderMap,
    ApiJson(payload): ApiJson<RecordStockOutputRequest>,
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
    tag = "Stock",
    summary = "Ajustement manuel de stock (+ / -)",
    description = "Applique une correction signée sur un produit/dépôt/lot avec motif obligatoire et trace `audit_log`. Exige `stock.loss_and_adjustment`.",
    security(("bearer_auth" = [])),
    request_body = RecordStockAdjustmentRequest,
    responses(
        (status = 201, description = "Ajustement enregistré", body = StockMutationResponse),
        (status = 400, description = "Syntaxe JSON mal formée", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Produit, dépôt ou lot introuvable", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 409, description = "Stock insuffisant ou produit archivé", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 413, description = "Corps de requête trop volumineux", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 415, description = "Content-Type application/json requis", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Delta nul, motif trop court ou lot manquant", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn record_stock_adjustment_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermStockLossAndAdjustment>,
    ClientContext(ctx): ClientContext,
    ApiJson(payload): ApiJson<RecordStockAdjustmentRequest>,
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
    tag = "Stock",
    summary = "Niveaux de stock par produit, dépôt et lot",
    description = "Retourne les niveaux courants, le statut unifié (`normal`, `low`, `out_of_stock`) et les lots. Le CUMP est omis pour `Seller` ; filtrage dépôt cloisonné. Exige `stock.read`.",
    security(("bearer_auth" = [])),
    params(StockLevelsQueryParams),
    responses(
        (status = 200, description = "Niveaux de stock (CUMP masqué pour le Vendeur)", body = StockLevelListResponse),
        (status = 400, description = "Paramètres de requête invalides", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Dépôt non affecté au Vendeur", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Statut de stock invalide", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn list_stock_levels_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermStockRead>,
    ApiQuery(query): ApiQuery<StockLevelsQueryParams>,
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
    tag = "Stock",
    summary = "Grand livre paginé des mouvements de stock",
    description = "Consulte l'historique immuable (append-only) des mouvements filtrés par dépôt, produit, type et période avec pagination curseur. Exige `stock.movements_read` (`Admin`, `StockManager`).",
    security(("bearer_auth" = [])),
    params(StockMovementsQueryParams),
    responses(
        (status = 200, description = "Historique paginé des mouvements", body = StockMovementListResponse),
        (status = 400, description = "Paramètres de requête invalides", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Paramètres ou curseur invalides", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn list_stock_movements_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermStockMovementsRead>,
    ApiQuery(query): ApiQuery<StockMovementsQueryParams>,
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
    tag = "Stock",
    summary = "Liste des transferts inter-dépôts",
    description = "Filtre les transferts (`in_transit`, `received`, `cancelled`) avec pagination curseur. Exige `stock.transfer`.",
    security(("bearer_auth" = [])),
    params(TransfersQueryParams),
    responses(
        (status = 200, description = "Liste des transferts", body = TransferListResponse),
        (status = 400, description = "Paramètres de requête invalides", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Filtre statut invalide", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn list_transfers_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermStockTransfer>,
    ApiQuery(query): ApiQuery<TransfersQueryParams>,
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
    tag = "Stock",
    summary = "Création d'un transfert inter-dépôts (`in_transit`)",
    description = "Débite le dépôt source selon l'ordre ADR-0004 avec allocation FEFO et place la marchandise en transit. Exige `stock.transfer`.",
    security(("bearer_auth" = [])),
    request_body = CreateTransferRequest,
    responses(
        (status = 201, description = "Transfert créé au statut in_transit (stock débité de la source)", body = TransferDto),
        (status = 400, description = "Syntaxe JSON mal formée", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Dépôt ou produit introuvable", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 409, description = "Stock source insuffisant ou produit archivé", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 413, description = "Corps de requête trop volumineux", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 415, description = "Content-Type application/json requis", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Dépôts identiques ou lignes invalides", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn create_transfer_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermStockTransfer>,
    ClientContext(ctx): ClientContext,
    ApiJson(payload): ApiJson<CreateTransferRequest>,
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
    tag = "Stock",
    summary = "Réception d'un transfert inter-dépôts",
    description = "Crédite le dépôt destination avec conservation des lots et numéros de péremption. Corps JSON optionnel. Exige `stock.transfer`.",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID du transfert")),
    request_body = ReceiveTransferRequest,
    responses(
        (status = 200, description = "Transfert réceptionné (stock crédité en destination, lot conservé)", body = TransferDto),
        (status = 400, description = "UUID ou syntaxe JSON invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Transfert introuvable", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 409, description = "Transition illégale (transfert déjà reçu ou annulé)", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 413, description = "Corps de requête trop volumineux", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 415, description = "Content-Type application/json requis si corps non vide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Données JSON invalides", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn receive_transfer_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermStockTransfer>,
    ClientContext(ctx): ClientContext,
    ApiPath(id): ApiPath<Uuid>,
    OptionalApiJson(payload): OptionalApiJson<ReceiveTransferRequest>,
) -> Result<Json<TransferDto>, ApiError> {
    let body = payload.unwrap_or_default();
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
    tag = "Stock",
    summary = "Annulation d'un transfert en transit",
    description = "Réintègre les lots au dépôt source avec motif obligatoire (>= 5 car.). Exige `stock.transfer`.",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID du transfert")),
    request_body = CancelTransferRequest,
    responses(
        (status = 200, description = "Transfert annulé et marchandise réintégrée au dépôt source", body = TransferDto),
        (status = 400, description = "UUID ou syntaxe JSON invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Transfert introuvable", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 409, description = "Transition illégale (transfert déjà reçu ou annulé)", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 413, description = "Corps de requête trop volumineux", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 415, description = "Content-Type application/json requis", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Motif d'annulation trop court (< 5 car.)", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn cancel_transfer_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermStockTransfer>,
    ClientContext(ctx): ClientContext,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(payload): ApiJson<CancelTransferRequest>,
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
    tag = "Stock",
    summary = "Ouverture d'une session d'inventaire physique",
    description = "Ouvre une session d'inventaire sur un dépôt (unicité d'une session active par dépôt). Exige `stock.loss_and_adjustment`.",
    security(("bearer_auth" = [])),
    request_body = CreateInventorySessionRequest,
    responses(
        (status = 201, description = "Session d'inventaire ouverte", body = InventorySessionDto),
        (status = 400, description = "Syntaxe JSON mal formée", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Dépôt introuvable", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 409, description = "Une session d'inventaire est déjà active sur ce dépôt", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 413, description = "Corps de requête trop volumineux", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 415, description = "Content-Type application/json requis", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Données JSON invalides", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn create_inventory_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermStockLossAndAdjustment>,
    ClientContext(ctx): ClientContext,
    ApiJson(payload): ApiJson<CreateInventorySessionRequest>,
) -> Result<(StatusCode, Json<InventorySessionDto>), ApiError> {
    let dto = state.stock().open_inventory(&actor, &payload, &ctx).await?;
    Ok((StatusCode::CREATED, Json(dto)))
}

/// Enregistre ou met à jour les comptages physiques (`PUT /api/v1/inventories/{id}/counts`).
#[utoipa::path(
    put,
    path = "/api/v1/inventories/{id}/counts",
    tag = "Stock",
    summary = "Saisie des comptages physiques d'inventaire",
    description = "Enregistre les quantités comptées et calcule les écarts valorisés au CUMP. Exige `stock.loss_and_adjustment`.",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID de la session d'inventaire")),
    request_body = RecordInventoryCountsRequest,
    responses(
        (status = 200, description = "Comptages enregistrés et écarts valorisés calculés", body = InventorySessionDto),
        (status = 400, description = "UUID ou syntaxe JSON invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Session ou produit introuvable", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 409, description = "Session déjà validée/annulée ou produit archivé", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 413, description = "Corps de requête trop volumineux", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 415, description = "Content-Type application/json requis", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Quantités négatives ou lot invalide", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn record_inventory_counts_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermStockLossAndAdjustment>,
    ClientContext(ctx): ClientContext,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(payload): ApiJson<RecordInventoryCountsRequest>,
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
    tag = "Stock",
    summary = "Validation atomique d'une session d'inventaire",
    description = "Génère tous les mouvements d'ajustement de stock dans une transaction unique, met à jour les niveaux et écrit `audit_log`. Corps JSON optionnel. Exige `stock.loss_and_adjustment`.",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID de la session d'inventaire")),
    request_body = ValidateInventoryRequest,
    responses(
        (status = 200, description = "Inventaire validé et mouvements d'ajustement créés dans une transaction unique", body = InventorySessionDto),
        (status = 400, description = "UUID ou syntaxe JSON invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Session introuvable", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 409, description = "Session vide ou transition illégale", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 413, description = "Corps de requête trop volumineux", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 415, description = "Content-Type application/json requis si corps non vide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Données JSON invalides", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn validate_inventory_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermStockLossAndAdjustment>,
    ClientContext(ctx): ClientContext,
    ApiPath(id): ApiPath<Uuid>,
    OptionalApiJson(payload): OptionalApiJson<ValidateInventoryRequest>,
) -> Result<Json<InventorySessionDto>, ApiError> {
    let body = payload.unwrap_or_default();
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
    tag = "Stock",
    summary = "Annulation d'une session d'inventaire",
    description = "Annule une session encore ouverte sans modifier le stock (motif obligatoire >= 5 car.). Exige `stock.loss_and_adjustment`.",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID de la session d'inventaire")),
    request_body = CancelInventoryRequest,
    responses(
        (status = 200, description = "Session d'inventaire annulée", body = InventorySessionDto),
        (status = 400, description = "UUID ou syntaxe JSON invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Session introuvable", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 409, description = "Session déjà validée ou annulée", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 413, description = "Corps de requête trop volumineux", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 415, description = "Content-Type application/json requis", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Motif d'annulation trop court", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn cancel_inventory_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermStockLossAndAdjustment>,
    ClientContext(ctx): ClientContext,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(payload): ApiJson<CancelInventoryRequest>,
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
    tag = "Stock",
    summary = "Détail d'une session d'inventaire",
    description = "Retourne la session d'inventaire, les lignes comptées et la valorisation des écarts au CUMP. Exige `stock.loss_and_adjustment`.",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID de la session d'inventaire")),
    responses(
        (status = 200, description = "Détail de la session d'inventaire et écarts valorisés", body = InventorySessionDto),
        (status = 400, description = "Identifiant UUID invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé Admin / Gestionnaire de stock", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Session introuvable", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn get_inventory_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermStockLossAndAdjustment>,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<InventorySessionDto>, ApiError> {
    let dto = state
        .stock()
        .get_inventory(&actor, InventorySessionId::from_uuid(id))
        .await?;
    Ok(Json(dto))
}
