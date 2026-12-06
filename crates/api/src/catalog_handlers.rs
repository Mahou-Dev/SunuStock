//! Handlers HTTP Axum pour le sous-domaine **Catalogue** (`/api/v1/categories/*`, `/api/v1/products/*`).

use crate::AppState;
use crate::error::ApiError;
use crate::extractors::{
    ClientContext, PermCatalogArchive, PermCatalogRead, PermCatalogWrite, RequirePermission,
};
use axum::Json;
use axum::extract::multipart::Multipart;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use sunustock_application::{AppError, ListProductsParams};
use sunustock_domain::{CategoryId, ProductId};
use sunustock_infrastructure::MAX_PHOTO_UPLOAD_BYTES;
use sunustock_shared::{
    CategoryDeletionResponse, CategoryDto, CategoryTreeResponse, CreateCategoryRequest,
    CreateProductRequest, ProblemDetails, ProductDto, ProductListResponse, ProductPhotoResponse,
    UpdateCategoryRequest, UpdateProductRequest,
};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

/// Paramètres de requête de `GET /api/v1/products`.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ProductsQueryParams {
    /// Recherche plein texte tolérante aux fautes/accents (nom, SKU ou code-barres EAN-13 exact).
    #[param(example = "cimant")]
    pub q: Option<String>,
    /// Filtrer par catégorie (inclut automatiquement ses sous-catégories si c'est une Famille).
    pub category_id: Option<Uuid>,
    /// Filtrer et agréger le stock sur un dépôt donné (`403` si hors dépôts affectés pour un Vendeur).
    pub warehouse_id: Option<Uuid>,
    /// Filtrer par statut de stock (`ok`, `low`, `out_of_stock`).
    #[param(example = "low")]
    pub stock_status: Option<String>,
    /// Filtrer les produits périssables (`true` ou `false`).
    pub is_perishable: Option<bool>,
    /// Filtre d'archivage : `false` (actifs uniquement, défaut), `true` (archivés) ou `all`.
    #[param(example = "false")]
    pub archived: Option<String>,
    /// Champ de tri : `name` (défaut), `price` ou `created_at`.
    #[param(example = "name")]
    pub sort: Option<String>,
    /// Direction de tri : `asc` (défaut) ou `desc`.
    #[param(example = "asc")]
    pub order: Option<String>,
    /// Taille de page (`1..=100`, défaut `20`).
    #[param(example = 20)]
    pub limit: Option<u32>,
    /// Curseur keyset opaque issu de `next_cursor` de la page précédente.
    pub cursor: Option<String>,
}

/// Paramètre de requête optionnel `warehouse_id` pour le détail / scan EAN-13.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct WarehouseFilterQuery {
    /// Dépôt ciblé pour le calcul du stock disponible (`403` si hors dépôts affectés pour un Vendeur).
    pub warehouse_id: Option<Uuid>,
}

/// Formulaire multipart documenté dans `OpenAPI` pour `PUT /api/v1/products/{id}/photo`.
#[derive(Debug, ToSchema)]
pub struct PhotoUploadForm {
    /// Image produit (`JPEG`, `PNG` ou `WebP`, taille max `2 Mo`, dimensions max `4096×4096`).
    #[schema(value_type = String, format = Binary)]
    pub file: Vec<u8>,
}

// =============================================================================
// Catégories (`/api/v1/categories`)
// =============================================================================

/// Retourne l'arbre complet des catégories actives Familles → Sous-familles (`GET /api/v1/categories`).
#[utoipa::path(
    get,
    path = "/api/v1/categories",
    tag = "categories",
    security(("bearer_auth" = [])),
    responses(
        (status = 200, description = "Arbre complet des catégories actives", body = CategoryTreeResponse),
        (status = 401, description = "Non authentifié", body = ProblemDetails)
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
    tag = "categories",
    security(("bearer_auth" = [])),
    request_body = CreateCategoryRequest,
    responses(
        (status = 201, description = "Catégorie créée", body = CategoryDto),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé Admin / Gestionnaire", body = ProblemDetails),
        (status = 409, description = "Code catégorie déjà existant", body = ProblemDetails),
        (status = 422, description = "Validation échouée (profondeur > 2, parent invalide, etc.)", body = ProblemDetails)
    )
)]
pub async fn create_category_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermCatalogWrite>,
    ClientContext(ctx): ClientContext,
    Json(payload): Json<CreateCategoryRequest>,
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
    tag = "categories",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID de la catégorie")),
    responses(
        (status = 200, description = "Catégorie trouvée", body = CategoryDto),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 404, description = "Catégorie introuvable", body = ProblemDetails)
    )
)]
pub async fn get_category_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermCatalogRead>,
    Path(id): Path<Uuid>,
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
    tag = "categories",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID de la catégorie")),
    request_body = UpdateCategoryRequest,
    responses(
        (status = 200, description = "Catégorie mise à jour", body = CategoryDto),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé Admin / Gestionnaire", body = ProblemDetails),
        (status = 404, description = "Catégorie introuvable", body = ProblemDetails),
        (status = 409, description = "Code catégorie déjà utilisé", body = ProblemDetails),
        (status = 422, description = "Cycle ou profondeur > 2 interdit", body = ProblemDetails)
    )
)]
pub async fn update_category_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermCatalogWrite>,
    ClientContext(ctx): ClientContext,
    Path(id): Path<Uuid>,
    Json(payload): Json<UpdateCategoryRequest>,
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
    tag = "categories",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID de la catégorie")),
    responses(
        (status = 200, description = "Catégorie supprimée ou archivée (précisé dans le champ `mode`)", body = CategoryDeletionResponse),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé Admin / Gestionnaire", body = ProblemDetails),
        (status = 404, description = "Catégorie introuvable", body = ProblemDetails),
        (status = 409, description = "Catégorie contenant des produits actifs ou des sous-catégories actives", body = ProblemDetails)
    )
)]
pub async fn delete_category_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermCatalogArchive>,
    ClientContext(ctx): ClientContext,
    Path(id): Path<Uuid>,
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
    tag = "products",
    security(("bearer_auth" = [])),
    params(ProductsQueryParams),
    responses(
        (status = 200, description = "Page de produits (CUMP omis pour le rôle Vendeur)", body = ProductListResponse),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Dépôt demandé hors périmètre affecté au Vendeur (RG-23)", body = ProblemDetails),
        (status = 422, description = "Paramètres de pagination ou filtres invalides", body = ProblemDetails)
    )
)]
pub async fn list_products_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermCatalogRead>,
    Query(query): Query<ProductsQueryParams>,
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
    tag = "products",
    security(("bearer_auth" = [])),
    request_body = CreateProductRequest,
    responses(
        (status = 201, description = "Produit créé", body = ProductDto),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé Admin / Gestionnaire", body = ProblemDetails),
        (status = 409, description = "SKU ou code-barres EAN-13 actif en double", body = ProblemDetails),
        (status = 422, description = "Erreur de validation métier (EAN-13, prix, seuil, etc.)", body = ProblemDetails)
    )
)]
pub async fn create_product_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermCatalogWrite>,
    ClientContext(ctx): ClientContext,
    Json(payload): Json<CreateProductRequest>,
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
    tag = "products",
    security(("bearer_auth" = [])),
    params(
        ("id" = Uuid, Path, description = "Identifiant UUID du produit"),
        WarehouseFilterQuery
    ),
    responses(
        (status = 200, description = "Fiche produit (CUMP omis pour le rôle Vendeur)", body = ProductDto),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Dépôt hors périmètre Vendeur", body = ProblemDetails),
        (status = 404, description = "Produit introuvable", body = ProblemDetails)
    )
)]
pub async fn get_product_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermCatalogRead>,
    Path(id): Path<Uuid>,
    Query(filter): Query<WarehouseFilterQuery>,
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
    tag = "products",
    security(("bearer_auth" = [])),
    params(
        ("code" = String, Path, description = "Code-barres EAN-13 (13 chiffres avec clé valide)", example = "4006381333931"),
        WarehouseFilterQuery
    ),
    responses(
        (status = 200, description = "Produit actif correspondant (CUMP omis pour le rôle Vendeur)", body = ProductDto),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Dépôt hors périmètre Vendeur", body = ProblemDetails),
        (status = 404, description = "Aucun produit actif trouvé pour ce code-barres", body = ProblemDetails),
        (status = 422, description = "Code-barres EAN-13 invalide", body = ProblemDetails)
    )
)]
pub async fn get_product_by_barcode_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermCatalogRead>,
    Path(code): Path<String>,
    Query(filter): Query<WarehouseFilterQuery>,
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
    tag = "products",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID du produit")),
    request_body = UpdateProductRequest,
    responses(
        (status = 200, description = "Produit mis à jour", body = ProductDto),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé Admin / Gestionnaire", body = ProblemDetails),
        (status = 404, description = "Produit introuvable", body = ProblemDetails),
        (status = 409, description = "SKU ou EAN-13 actif en double", body = ProblemDetails),
        (status = 422, description = "Validation échouée", body = ProblemDetails)
    )
)]
pub async fn update_product_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermCatalogWrite>,
    ClientContext(ctx): ClientContext,
    Path(id): Path<Uuid>,
    Json(payload): Json<UpdateProductRequest>,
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
    tag = "products",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID du produit")),
    responses(
        (status = 200, description = "Produit archivé", body = ProductDto),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé Admin / Gestionnaire", body = ProblemDetails),
        (status = 404, description = "Produit introuvable", body = ProblemDetails)
    )
)]
pub async fn archive_product_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermCatalogArchive>,
    ClientContext(ctx): ClientContext,
    Path(id): Path<Uuid>,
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
    tag = "products",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID du produit")),
    responses(
        (status = 200, description = "Produit restauré", body = ProductDto),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé Admin / Gestionnaire", body = ProblemDetails),
        (status = 404, description = "Produit introuvable", body = ProblemDetails),
        (status = 409, description = "Catégorie archivée ou EAN-13 repris par un autre produit actif", body = ProblemDetails)
    )
)]
pub async fn restore_product_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermCatalogArchive>,
    ClientContext(ctx): ClientContext,
    Path(id): Path<Uuid>,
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
    tag = "products",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID du produit")),
    request_body(content = PhotoUploadForm, content_type = "multipart/form-data"),
    responses(
        (status = 200, description = "Photo enregistrée (ancienne photo supprimée le cas échéant)", body = ProductPhotoResponse),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé Admin / Gestionnaire", body = ProblemDetails),
        (status = 404, description = "Produit introuvable", body = ProblemDetails),
        (status = 413, description = "Fichier dépassant 2 Mo", body = ProblemDetails),
        (status = 415, description = "Format binaire non supporté (faux JPEG, exécutable, etc.)", body = ProblemDetails),
        (status = 422, description = "Multipart invalide ou image dépassant les limites de dimensions/mémoire", body = ProblemDetails)
    )
)]
pub async fn upload_product_photo_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermCatalogWrite>,
    ClientContext(ctx): ClientContext,
    Path(id): Path<Uuid>,
    mut multipart: Multipart,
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
    tag = "products",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID du produit")),
    responses(
        (status = 200, description = "Flux binaire de l'image produit", content_type = "image/jpeg"),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 404, description = "Produit ou photo introuvable", body = ProblemDetails)
    )
)]
pub async fn get_product_photo_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermCatalogRead>,
    Path(id): Path<Uuid>,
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
    tag = "products",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID du produit")),
    responses(
        (status = 204, description = "Photo supprimée"),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Réservé Admin / Gestionnaire", body = ProblemDetails),
        (status = 404, description = "Produit introuvable", body = ProblemDetails)
    )
)]
pub async fn delete_product_photo_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermCatalogWrite>,
    ClientContext(ctx): ClientContext,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    state
        .catalog()
        .delete_product_photo(&actor, ProductId::from_uuid(id), &ctx)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
