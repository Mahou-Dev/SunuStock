//! Handlers HTTP Axum pour le sous-domaine **Catalogue** (`/api/v1/categories/*`, `/api/v1/products/*`).

use crate::AppState;
use crate::error::ApiError;
use crate::extractors::{
    ApiJson, ApiMultipart, ApiPath, ApiQuery, AuthUser, ClientContext, PermCatalogArchive,
    PermCatalogRead, PermCatalogWrite, RequirePermission,
};
use axum::Json;
use axum::extract::State;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use sunustock_application::{AppError, ListProductsParams};
use sunustock_domain::{CategoryId, ProductId};
use sunustock_infrastructure::MAX_PHOTO_UPLOAD_BYTES;
use sunustock_shared::{
    CategoryDeletionResponse, CategoryDto, CategoryTreeResponse, CreateCategoryRequest,
    CreateProductRequest, PhotoUploadForm, ProblemDetails, ProductDto, ProductListResponse,
    ProductPhotoResponse, ProductsQueryParams, UpdateCategoryRequest, UpdateProductRequest,
    WarehouseFilterQuery, WarehouseListResponse,
};
use uuid::Uuid;

// =============================================================================
// Catégories (`/api/v1/categories`)
// =============================================================================

/// Retourne l'arbre complet des catégories actives Familles → Sous-familles (`GET /api/v1/categories`).
#[utoipa::path(
    get,
    path = "/api/v1/categories",
    tag = "Catalogue",
    summary = "Arbre des catégories du catalogue",
    description = "Retourne la hiérarchie complète des familles et sous-familles actives (profondeur max 2 niveaux). Exige `catalog.read`.",
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "Arbre complet des catégories actives", body = CategoryTreeResponse),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn list_categories_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermCatalogRead>,
) -> Result<Json<CategoryTreeResponse>, ApiError> {
    let tree = state.catalog().list_categories_tree(&actor).await?;
    Ok(Json(tree))
}

/// Crée une catégorie (Famille ou Sous-famille) (`POST /api/v1/categories`).
#[utoipa::path(
    post,
    path = "/api/v1/categories",
    tag = "Catalogue",
    summary = "Création d'une catégorie",
    description = "Crée une catégorie racine ou une sous-famille (profondeur maximale 2). Exige `catalog.write` (`Admin`, `StockManager`).",
    security(("bearer_auth" = [])),
    request_body = CreateCategoryRequest,
    responses(
        (status = 201, description = "Catégorie créée", body = CategoryDto),
        (status = 400, description = "Syntaxe JSON mal formée", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé Admin / Gestionnaire", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 409, description = "Code catégorie déjà existant", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 413, description = "Corps de requête trop volumineux", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 415, description = "Content-Type application/json requis", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Validation échouée (profondeur > 2, parent invalide, etc.)", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn create_category_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermCatalogWrite>,
    ClientContext(ctx): ClientContext,
    ApiJson(payload): ApiJson<CreateCategoryRequest>,
) -> Result<(StatusCode, Json<CategoryDto>), ApiError> {
    let created = state
        .catalog()
        .create_category(&actor, &payload, &ctx)
        .await?;
    Ok((StatusCode::CREATED, Json(created)))
}

/// Retourne le détail d'une catégorie active (`GET /api/v1/categories/{id}`).
#[utoipa::path(
    get,
    path = "/api/v1/categories/{id}",
    tag = "Catalogue",
    summary = "Détail d'une catégorie",
    description = "Consulte une catégorie par son identifiant UUID. Exige `catalog.read`.",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID de la catégorie")),
    responses(
        (status = 200, description = "Catégorie trouvée", body = CategoryDto),
        (status = 400, description = "Identifiant UUID invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Catégorie introuvable", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn get_category_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermCatalogRead>,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<CategoryDto>, ApiError> {
    let cat = state
        .catalog()
        .get_category(&actor, CategoryId::from_uuid(id))
        .await?;
    Ok(Json(cat))
}

/// Modifie une catégorie existante (`PATCH /api/v1/categories/{id}`).
#[utoipa::path(
    patch,
    path = "/api/v1/categories/{id}",
    tag = "Catalogue",
    summary = "Mise à jour d'une catégorie",
    description = "Met à jour le libellé, le code ou le parent (profondeur max 2, sans cycle). Exige `catalog.write` (`Admin`, `StockManager`).",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID de la catégorie")),
    request_body = UpdateCategoryRequest,
    responses(
        (status = 200, description = "Catégorie mise à jour", body = CategoryDto),
        (status = 400, description = "UUID ou syntaxe JSON invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé Admin / Gestionnaire", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Catégorie introuvable", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 409, description = "Code catégorie déjà utilisé", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 413, description = "Corps de requête trop volumineux", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 415, description = "Content-Type application/json requis", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Cycle ou profondeur > 2 interdit", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn update_category_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermCatalogWrite>,
    ClientContext(ctx): ClientContext,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(payload): ApiJson<UpdateCategoryRequest>,
) -> Result<Json<CategoryDto>, ApiError> {
    let updated = state
        .catalog()
        .update_category(&actor, CategoryId::from_uuid(id), &payload, &ctx)
        .await?;
    Ok(Json(updated))
}

/// Supprime ou archive une catégorie (`DELETE /api/v1/categories/{id}`).
///
/// - Refusée (`409`) si elle contient des produits actifs ou des sous-catégories actives.
/// - Archivée (`mode = "archived"`, `deleted_at` renseigné) si des produits ou sous-catégories
///   historiques y ont été rattachés (`RG-25`).
/// - Supprimée physiquement (`mode = "deleted"`) si aucune référence n'existe.
#[utoipa::path(
    delete,
    path = "/api/v1/categories/{id}",
    tag = "Catalogue",
    summary = "Suppression ou archivage d'une catégorie",
    description = "Supprime ou archive une catégorie selon qu'elle ait un historique produit (`mode`). Refuse si des produits/sous-catégories actifs en dépendent. Exige `catalog.archive`.",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID de la catégorie")),
    responses(
        (status = 200, description = "Catégorie supprimée ou archivée (précisé dans le champ `mode`)", body = CategoryDeletionResponse),
        (status = 400, description = "Identifiant UUID invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé Admin / Gestionnaire", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Catégorie introuvable", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 409, description = "Catégorie contenant des produits actifs ou des sous-catégories actives", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn delete_category_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermCatalogArchive>,
    ClientContext(ctx): ClientContext,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<CategoryDeletionResponse>, ApiError> {
    let outcome = state
        .catalog()
        .delete_category(&actor, CategoryId::from_uuid(id), &ctx)
        .await?;
    Ok(Json(outcome))
}

// =============================================================================
// Produits (`/api/v1/products`)
// =============================================================================

/// Liste paginée (curseur keyset) et recherche floue `pg_trgm`/`unaccent` (`GET /api/v1/products`).
#[utoipa::path(
    get,
    path = "/api/v1/products",
    tag = "Catalogue",
    summary = "Catalogue produits filtré (pagination keyset)",
    description = "Recherche plein texte `pg_trgm`/`unaccent` avec pagination par curseur opaque. Le CUMP (`avg_purchase_price_centimes`) est omis pour `Seller` ; le filtre `warehouse_id` est cloisonné. Exige `catalog.read`.",
    security(("bearer_auth" = [])),
    params(ProductsQueryParams),
    responses(
        (status = 200, description = "Page de produits (CUMP omis pour le rôle Vendeur)", body = ProductListResponse),
        (status = 400, description = "Paramètres de requête invalides", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Dépôt demandé hors périmètre affecté au Vendeur (RG-23)", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Paramètres de pagination ou filtres invalides", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn list_products_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermCatalogRead>,
    ApiQuery(query): ApiQuery<ProductsQueryParams>,
) -> Result<Json<ProductListResponse>, ApiError> {
    let params = ListProductsParams {
        query: query.q,
        category_id: query.category_id,
        warehouse_id: query.warehouse_id,
        stock_status: query.stock_status,
        is_perishable: query.is_perishable,
        archived: query.archived,
        sort: query.sort,
        order: query.order,
        limit: query.limit,
        cursor: query.cursor,
    };
    let page = state.catalog().list_products(&actor, &params).await?;
    Ok(Json(page))
}

/// Crée un nouveau produit (`POST /api/v1/products`).
#[utoipa::path(
    post,
    path = "/api/v1/products",
    tag = "Catalogue",
    summary = "Création d'un produit",
    description = "Enregistre un nouveau produit (prix en centimes multiples de 100 pour FCFA entier, contrôle EAN-13, TVA 0/18 %). Exige `catalog.write` (`Admin`, `StockManager`).",
    security(("bearer_auth" = [])),
    request_body = CreateProductRequest,
    responses(
        (status = 201, description = "Produit créé", body = ProductDto),
        (status = 400, description = "Syntaxe JSON mal formée", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé Admin / Gestionnaire", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 409, description = "SKU ou code-barres EAN-13 actif en double", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 413, description = "Corps de requête trop volumineux", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 415, description = "Content-Type application/json requis", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Erreur de validation métier (EAN-13, prix, seuil, etc.)", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn create_product_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermCatalogWrite>,
    ClientContext(ctx): ClientContext,
    ApiJson(payload): ApiJson<CreateProductRequest>,
) -> Result<(StatusCode, Json<ProductDto>), ApiError> {
    let created = state
        .catalog()
        .create_product(&actor, &payload, &ctx)
        .await?;
    Ok((StatusCode::CREATED, Json(created)))
}

/// Retourne le détail d'un produit (`GET /api/v1/products/{id}`).
#[utoipa::path(
    get,
    path = "/api/v1/products/{id}",
    tag = "Catalogue",
    summary = "Fiche détaillée d'un produit",
    description = "Retourne un produit par UUID avec stock optionnel filtré par dépôt. Le CUMP est masqué pour `Seller`. Exige `catalog.read`.",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "Identifiant UUID du produit"),
        WarehouseFilterQuery
    ),
    responses(
        (status = 200, description = "Fiche produit (CUMP omis pour le rôle Vendeur)", body = ProductDto),
        (status = 400, description = "UUID ou paramètre `warehouse_id` invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Dépôt hors périmètre Vendeur", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Produit introuvable", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn get_product_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermCatalogRead>,
    ApiPath(id): ApiPath<Uuid>,
    ApiQuery(filter): ApiQuery<WarehouseFilterQuery>,
) -> Result<Json<ProductDto>, ApiError> {
    let prod = state
        .catalog()
        .get_product(&actor, ProductId::from_uuid(id), filter.warehouse_id)
        .await?;
    Ok(Json(prod))
}

/// Recherche instantanée par code-barres EAN-13 exact (`GET /api/v1/products/by-barcode/{code}`).
#[utoipa::path(
    get,
    path = "/api/v1/products/by-barcode/{code}",
    tag = "Catalogue",
    summary = "Recherche d'un produit par code-barres EAN-13",
    description = "Valide la clé de contrôle EAN-13 et retourne le produit actif associé (CUMP masqué pour `Seller`). Exige `catalog.read`.",
    security(("bearer_auth" = [])),
    params(
        ("code" = String, Path, description = "Code-barres EAN-13 (13 chiffres avec clé valide)", example = "4006381333931"),
        WarehouseFilterQuery
    ),
    responses(
        (status = 200, description = "Produit actif correspondant (CUMP omis pour le rôle Vendeur)", body = ProductDto),
        (status = 400, description = "Paramètre de requête invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Dépôt hors périmètre Vendeur", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Aucun produit actif trouvé pour ce code-barres", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Code-barres EAN-13 invalide", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn get_product_by_barcode_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermCatalogRead>,
    ApiPath(code): ApiPath<String>,
    ApiQuery(filter): ApiQuery<WarehouseFilterQuery>,
) -> Result<Json<ProductDto>, ApiError> {
    let prod = state
        .catalog()
        .get_product_by_barcode(&actor, &code, filter.warehouse_id)
        .await?;
    Ok(Json(prod))
}

/// Modifie un produit existant (`PATCH /api/v1/products/{id}`).
#[utoipa::path(
    patch,
    path = "/api/v1/products/{id}",
    tag = "Catalogue",
    summary = "Mise à jour d'un produit",
    description = "Met à jour la fiche produit avec contrôle de concurrence optimiste (`expected_version`) et trace dans `audit_log`. Exige `catalog.write`.",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID du produit")),
    request_body = UpdateProductRequest,
    responses(
        (status = 200, description = "Produit mis à jour", body = ProductDto),
        (status = 400, description = "UUID ou syntaxe JSON invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé Admin / Gestionnaire", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Produit introuvable", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 409, description = "SKU, EAN-13 actif en double ou conflit `expected_version`", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 413, description = "Corps de requête trop volumineux", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 415, description = "Content-Type application/json requis", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Validation échouée", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn update_product_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermCatalogWrite>,
    ClientContext(ctx): ClientContext,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(payload): ApiJson<UpdateProductRequest>,
) -> Result<Json<ProductDto>, ApiError> {
    let updated = state
        .catalog()
        .update_product(&actor, ProductId::from_uuid(id), &payload, &ctx)
        .await?;
    Ok(Json(updated))
}

/// Archive un produit (soft delete — `POST /api/v1/products/{id}/archive`).
#[utoipa::path(
    post,
    path = "/api/v1/products/{id}/archive",
    tag = "Catalogue",
    summary = "Archivage logique d'un produit",
    description = "Passe un produit actif à l'état archivé sans altérer l'historique comptable ou de stock. Exige `catalog.archive` (`Admin`, `StockManager`).",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID du produit")),
    responses(
        (status = 200, description = "Produit archivé", body = ProductDto),
        (status = 400, description = "Identifiant UUID invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé Admin / Gestionnaire", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Produit introuvable", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn archive_product_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermCatalogArchive>,
    ClientContext(ctx): ClientContext,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<ProductDto>, ApiError> {
    let archived = state
        .catalog()
        .archive_product(&actor, ProductId::from_uuid(id), &ctx)
        .await?;
    Ok(Json(archived))
}

/// Restaure un produit archivé (`POST /api/v1/products/{id}/restore`).
#[utoipa::path(
    post,
    path = "/api/v1/products/{id}/restore",
    tag = "Catalogue",
    summary = "Restauration d'un produit archivé",
    description = "Réactive un produit archivé si sa catégorie est active et son EAN-13 disponible. Exige `catalog.archive`.",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID du produit")),
    responses(
        (status = 200, description = "Produit restauré", body = ProductDto),
        (status = 400, description = "Identifiant UUID invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé Admin / Gestionnaire", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Produit introuvable", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 409, description = "Catégorie archivée ou EAN-13 repris par un autre produit actif", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn restore_product_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermCatalogArchive>,
    ClientContext(ctx): ClientContext,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<ProductDto>, ApiError> {
    let restored = state
        .catalog()
        .restore_product(&actor, ProductId::from_uuid(id), &ctx)
        .await?;
    Ok(Json(restored))
}

// =============================================================================
// Photos produit (`/api/v1/products/{id}/photo`)
// =============================================================================

/// Attache ou remplace la photo d'un produit en multipart (`PUT /api/v1/products/{id}/photo`).
///
/// Valide taille `<= 2 Mo`, signature binaire réelle (`JPEG`/`PNG`/`WebP`), limites anti-bombe
/// (`4096×4096`, `16 MP`, `64 Mo` RAM), redimensionne `<= 1024×1024` et supprime l'ancienne photo.
#[utoipa::path(
    put,
    path = "/api/v1/products/{id}/photo",
    tag = "Catalogue",
    summary = "Téléversement de la photo produit (multipart)",
    description = "Envoie et réencode l'image produit (`JPEG`/`PNG`/`WebP`, max 2 Mio, anti-bombe décompression). Exige `catalog.write` (`Admin`, `StockManager`).",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID du produit")),
    request_body(content = PhotoUploadForm, content_type = "multipart/form-data"),
    responses(
        (status = 200, description = "Photo enregistrée (ancienne photo supprimée le cas échéant)", body = ProductPhotoResponse),
        (status = 400, description = "Identifiant UUID ou formulaire multipart mal formé", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé Admin / Gestionnaire", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Produit introuvable", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 413, description = "Fichier dépassant 2 Mo", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 415, description = "Type multipart requis ou format binaire non supporté", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Multipart invalide ou image dépassant les limites de dimensions/mémoire", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn upload_product_photo_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermCatalogWrite>,
    ClientContext(ctx): ClientContext,
    ApiPath(id): ApiPath<Uuid>,
    ApiMultipart(mut multipart): ApiMultipart,
) -> Result<Json<ProductPhotoResponse>, ApiError> {
    let mut raw_bytes: Option<Vec<u8>> = None;

    while let Some(mut field) = multipart.next_field().await.map_err(|err| {
        ApiError::validation("photo", format!("formulaire multipart invalide: {err}"))
    })? {
        let is_photo_field = matches!(field.name(), Some("file" | "photo"));
        if is_photo_field || raw_bytes.is_none() {
            let mut buf = Vec::new();
            while let Some(chunk) = field.chunk().await.map_err(|err| {
                ApiError::validation("photo", format!("lecture du flux multipart échouée: {err}"))
            })? {
                if buf.len().saturating_add(chunk.len()) > MAX_PHOTO_UPLOAD_BYTES {
                    return Err(AppError::PayloadTooLarge(format!(
                        "la photo dépasse la taille maximale autorisée ({MAX_PHOTO_UPLOAD_BYTES} octets / 2 Mo)"
                    ))
                    .into());
                }
                buf.extend_from_slice(&chunk);
            }
            raw_bytes = Some(buf);
            if is_photo_field {
                break;
            }
        }
    }

    let bytes = raw_bytes.ok_or_else(|| {
        ApiError::validation(
            "photo",
            "champ fichier multipart manquant (attendu: `file` ou `photo`)",
        )
    })?;

    let saved = state
        .catalog()
        .upload_product_photo(&actor, ProductId::from_uuid(id), &bytes, &ctx)
        .await?;
    Ok(Json(saved))
}

/// Télécharge la photo d'un produit en binaire protégé par JWT (`GET /api/v1/products/{id}/photo`).
///
/// Amendement `K7` : l'endpoint reste protégé par authentification (`Bearer JWT`) et renvoie
/// `Cache-Control: private, max-age=300, must-revalidate` + `ETag` (revalidation immédiate au remplacement).
#[utoipa::path(
    get,
    path = "/api/v1/products/{id}/photo",
    tag = "Catalogue",
    summary = "Téléchargement de la photo produit",
    description = "Retourne le flux binaire de l'image stockée avec `ETag` fort, `Cache-Control` et `X-Content-Type-Options: nosniff`. Exige `catalog.read`.",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID du produit")),
    responses(
        (
            status = 200,
            description = "Flux binaire de l'image produit",
            content_type = "image/jpeg",
            headers(
                ("ETag" = String, description = "Empreinte SHA-256 du fichier média"),
                ("Cache-Control" = String, description = "Directive de cache client (`private, max-age=3600`)")
            )
        ),
        (status = 400, description = "Identifiant UUID invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Produit ou photo introuvable", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn get_product_photo_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermCatalogRead>,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Response, ApiError> {
    let downloaded = state
        .catalog()
        .get_product_photo(&actor, ProductId::from_uuid(id))
        .await?;

    let mut response = (StatusCode::OK, downloaded.file.bytes).into_response();
    if let Ok(ct) = HeaderValue::from_str(&downloaded.file.content_type) {
        response.headers_mut().insert(header::CONTENT_TYPE, ct);
    }
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=300, must-revalidate"),
    );
    if let Ok(etag) = HeaderValue::from_str(&downloaded.etag) {
        response.headers_mut().insert(header::ETAG, etag);
    }
    Ok(response)
}

/// Supprime la photo d'un produit (`DELETE /api/v1/products/{id}/photo`).
#[utoipa::path(
    delete,
    path = "/api/v1/products/{id}/photo",
    tag = "Catalogue",
    summary = "Suppression de la photo produit",
    description = "Supprime l'image associée au produit et sa référence en base. Exige `catalog.write` (`Admin`, `StockManager`).",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID du produit")),
    responses(
        (status = 204, description = "Photo supprimée"),
        (status = 400, description = "Identifiant UUID invalide", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Réservé Admin / Gestionnaire", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 404, description = "Produit introuvable", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn delete_product_photo_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermCatalogWrite>,
    ClientContext(ctx): ClientContext,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<StatusCode, ApiError> {
    state
        .catalog()
        .delete_product_photo(&actor, ProductId::from_uuid(id), &ctx)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

// =============================================================================
// Dépôts accessibles (`/api/v1/warehouses`)
// =============================================================================

/// Liste les dépôts actifs accessibles selon le rôle et `user_warehouses` (`GET /api/v1/warehouses`).
#[utoipa::path(
    get,
    path = "/api/v1/warehouses",
    tag = "Administration",
    summary = "Liste des dépôts accessibles",
    description = "Retourne les dépôts actifs accessibles à l'utilisateur : tous les dépôts actifs pour un Administrateur, ou uniquement les dépôts explicitement affectés dans `user_warehouses` (*fail-closed*, `RG-23`) pour un Gestionnaire de stock ou un Vendeur.",
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "Dépôts actifs accessibles à l'utilisateur connecté", body = WarehouseListResponse),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn list_warehouses_handler(
    State(state): State<AppState>,
    AuthUser(actor): AuthUser,
) -> Result<Json<WarehouseListResponse>, ApiError> {
    let list = state.catalog().list_accessible_warehouses(&actor).await?;
    Ok(Json(list))
}
