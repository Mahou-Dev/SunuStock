//! Ports (traits) hexagonaux et types de requêtes/pagination du sous-domaine **Catalogue**.

use crate::error::AppError;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::str::FromStr;
use sunustock_domain::{
    AuditEvent, Barcode, BoxFuture, Category, CategoryId, CategoryUsageCounts, Product, ProductId,
    Quantity, StockStatus, UserId, WarehouseId,
};
use uuid::Uuid;

/// Taille de page par défaut pour la liste des produits.
pub const DEFAULT_PRODUCTS_LIMIT: u32 = 20;

/// Plafond strict du paramètre `limit` pour la pagination keyset.
pub const MAX_PRODUCTS_LIMIT: u32 = 100;

/// Champ de tri supporté par `GET /api/v1/products`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProductSortField {
    #[default]
    Name,
    Price,
    CreatedAt,
}

impl ProductSortField {
    /// Représentation canonique.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Price => "price",
            Self::CreatedAt => "created_at",
        }
    }
}

impl FromStr for ProductSortField {
    type Err = AppError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "name" => Ok(Self::Name),
            "price" => Ok(Self::Price),
            "created_at" => Ok(Self::CreatedAt),
            other => Err(AppError::Validation {
                field: "sort",
                message: format!(
                    "champ de tri invalide '{other}' (attendu: name|price|created_at)"
                ),
            }),
        }
    }
}

/// Direction de tri pour la pagination keyset.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortOrder {
    #[default]
    Asc,
    Desc,
}

impl SortOrder {
    /// Représentation canonique.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Asc => "asc",
            Self::Desc => "desc",
        }
    }
}

impl FromStr for SortOrder {
    type Err = AppError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "asc" => Ok(Self::Asc),
            "desc" => Ok(Self::Desc),
            other => Err(AppError::Validation {
                field: "order",
                message: format!("ordre de tri invalide '{other}' (attendu: asc|desc)"),
            }),
        }
    }
}

/// Filtre d'archivage pour `GET /api/v1/products`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ArchivedFilter {
    /// Produits actifs uniquement (`is_archived = FALSE`, défaut).
    #[default]
    ActiveOnly,
    /// Produits archivés uniquement (`is_archived = TRUE`).
    ArchivedOnly,
    /// Tous les produits (actifs et archivés).
    All,
}

impl FromStr for ArchivedFilter {
    type Err = AppError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "false" | "active" => Ok(Self::ActiveOnly),
            "true" | "archived" => Ok(Self::ArchivedOnly),
            "all" => Ok(Self::All),
            other => Err(AppError::Validation {
                field: "archived",
                message: format!("filtre archived invalide '{other}' (attendu: false|true|all)"),
            }),
        }
    }
}

/// Périmètre dépôt utilisé pour agréger les quantités en stock (`RG-23`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StockScope {
    /// Tous les dépôts (Admin ou Gestionnaire sans filtre `warehouse_id`).
    AllWarehouses,
    /// Restreint explicitement à une liste de dépôts (`warehouse_id` filtré ou `user_warehouses` du Vendeur).
    Warehouses(Vec<WarehouseId>),
}

/// Curseur opaque encodé en base64url pour la pagination keyset stable (`(col, id)`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProductCursor {
    pub sort: ProductSortField,
    pub order: SortOrder,
    pub id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<DateTime<Utc>>,
}

impl ProductCursor {
    /// Construit le curseur de fin de page à partir du dernier produit retourné.
    #[must_use]
    pub fn from_product(sort: ProductSortField, order: SortOrder, product: &Product) -> Self {
        match sort {
            ProductSortField::Name => Self {
                sort,
                order,
                id: product.id.as_uuid(),
                name: Some(product.name.as_str().to_owned()),
                price: None,
                created_at: None,
            },
            ProductSortField::Price => Self {
                sort,
                order,
                id: product.id.as_uuid(),
                name: None,
                price: Some(product.sale_price.centimes()),
                created_at: None,
            },
            ProductSortField::CreatedAt => Self {
                sort,
                order,
                id: product.id.as_uuid(),
                name: None,
                price: None,
                created_at: Some(product.created_at),
            },
        }
    }

    /// Encode ce curseur en chaîne base64url opaque sans padding.
    pub fn encode(&self) -> Result<String, AppError> {
        let json = serde_json::to_vec(self)
            .map_err(|err| AppError::Internal(format!("encodage curseur échoué: {err}")))?;
        Ok(URL_SAFE_NO_PAD.encode(json))
    }

    /// Décode et vérifie un curseur base64url vis-à-vis du tri courant.
    pub fn decode(
        raw: &str,
        expected_sort: ProductSortField,
        expected_order: SortOrder,
    ) -> Result<Self, AppError> {
        let bytes = URL_SAFE_NO_PAD
            .decode(raw.trim())
            .map_err(|_| AppError::Validation {
                field: "cursor",
                message: "curseur de pagination invalide (base64url attendu)".to_owned(),
            })?;
        let cursor: Self = serde_json::from_slice(&bytes).map_err(|_| AppError::Validation {
            field: "cursor",
            message: "curseur de pagination malformé".to_owned(),
        })?;

        if cursor.sort != expected_sort || cursor.order != expected_order {
            return Err(AppError::Validation {
                field: "cursor",
                message: "le curseur ne correspond pas aux paramètres sort/order courants"
                    .to_owned(),
            });
        }

        let key_present = match expected_sort {
            ProductSortField::Name => cursor.name.is_some(),
            ProductSortField::Price => cursor.price.is_some(),
            ProductSortField::CreatedAt => cursor.created_at.is_some(),
        };
        if !key_present {
            return Err(AppError::Validation {
                field: "cursor",
                message: "clé de tri absente dans le curseur".to_owned(),
            });
        }

        Ok(cursor)
    }
}

/// Requête validée passée au port `ProductRepository::list`.
#[derive(Debug, Clone)]
pub struct ProductListQuery {
    pub query: Option<String>,
    pub category_id: Option<CategoryId>,
    pub stock_scope: StockScope,
    pub stock_status: Option<StockStatus>,
    pub is_perishable: Option<bool>,
    pub archived: ArchivedFilter,
    pub sort: ProductSortField,
    pub order: SortOrder,
    pub limit: u32,
    pub cursor: Option<ProductCursor>,
}

/// Projection d'un produit avec le nom de sa catégorie et son stock agrégé dans le périmètre courant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProductWithStock {
    pub product: Product,
    pub category_name: String,
    pub stock_quantity: Quantity,
}

/// Page retournée par `ProductRepository::list`.
#[derive(Debug, Clone)]
pub struct ProductPage {
    pub items: Vec<ProductWithStock>,
    pub next_cursor: Option<String>,
    pub has_more: bool,
}

/// Résultat d'une validation/normalisation d'image photo prête au stockage.
#[derive(Debug, Clone)]
pub struct ProcessedPhoto {
    pub bytes: Vec<u8>,
    pub content_type: &'static str,
    pub extension: &'static str,
    pub width: u32,
    pub height: u32,
}

/// Fichier lu depuis le port `FileStorage`.
#[derive(Debug, Clone)]
pub struct LoadedFile {
    pub bytes: Vec<u8>,
    pub content_type: String,
}

/// Port de persistance des catégories (`categories`).
pub trait CategoryRepository: Send + Sync {
    /// Retourne une catégorie active (`deleted_at IS NULL`) par identifiant.
    fn find_by_id(&self, id: CategoryId) -> BoxFuture<'_, Result<Option<Category>, AppError>>;

    /// Retourne toutes les catégories actives (`deleted_at IS NULL`) triées par nom.
    fn list_active(&self) -> BoxFuture<'_, Result<Vec<Category>, AppError>>;

    /// Crée une nouvelle catégorie et audite dans la même transaction (`Conflict` si code dupliqué).
    fn create(
        &self,
        category: &Category,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<Category, AppError>>;

    /// Met à jour une catégorie existante et audite dans la même transaction (`Conflict` si code dupliqué).
    fn update(
        &self,
        category: &Category,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<Category, AppError>>;

    /// Compte les sous-catégories et produits (actifs et archivés) rattachés à cette catégorie.
    fn usage_counts(&self, id: CategoryId) -> BoxFuture<'_, Result<CategoryUsageCounts, AppError>>;

    /// Archive logiquement la catégorie et audite dans la même transaction (`deleted_at = deleted_at`).
    fn archive(
        &self,
        id: CategoryId,
        deleted_at: DateTime<Utc>,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<(), AppError>>;

    /// Supprime physiquement une catégorie sans référence historique et audite dans la même transaction.
    fn delete_physically(
        &self,
        id: CategoryId,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<(), AppError>>;
}

/// Port de persistance et recherche des produits (`products`).
pub trait ProductRepository: Send + Sync {
    /// Retourne un produit (actif ou archivé) avec son stock dans `stock_scope`.
    fn find_by_id(
        &self,
        id: ProductId,
        stock_scope: &StockScope,
    ) -> BoxFuture<'_, Result<Option<ProductWithStock>, AppError>>;

    /// Recherche un produit actif par code-barres EAN-13 exact avec son stock dans `stock_scope`.
    fn find_by_barcode(
        &self,
        barcode: &Barcode,
        stock_scope: &StockScope,
    ) -> BoxFuture<'_, Result<Option<ProductWithStock>, AppError>>;

    /// Liste paginée (keyset) avec recherche floue `pg_trgm`/`unaccent` et filtres combinés.
    fn list(&self, query: &ProductListQuery) -> BoxFuture<'_, Result<ProductPage, AppError>>;

    /// Crée un nouveau produit et audite dans la même transaction (`Conflict` si SKU ou EAN-13 actif dupliqué).
    fn create(
        &self,
        product: &Product,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<ProductWithStock, AppError>>;

    /// Met à jour un produit existant et audite dans la même transaction (`Conflict` si SKU ou EAN-13 actif dupliqué).
    fn update(
        &self,
        product: &Product,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<ProductWithStock, AppError>>;

    /// Archive ou restaure un produit et audite dans la même transaction (`Conflict` à la restauration si EAN-13 repris).
    fn set_archived(
        &self,
        id: ProductId,
        is_archived: bool,
        deleted_at: Option<DateTime<Utc>>,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<ProductWithStock, AppError>>;

    /// Met à jour la clé interne `photo_url` d'un produit et audite dans la même transaction.
    fn update_photo_key(
        &self,
        id: ProductId,
        photo_key: Option<&str>,
        audit: &AuditEvent,
    ) -> BoxFuture<'_, Result<ProductWithStock, AppError>>;
}

/// Résumé applicatif d'un dépôt actif accessible à l'utilisateur.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WarehouseSummary {
    pub id: WarehouseId,
    pub code: String,
    pub name: String,
    pub warehouse_type: String,
    pub address: Option<String>,
    pub is_active: bool,
}

/// Port d'interrogation des affectations dépôts par utilisateur (`user_warehouses`, `RG-23`).
pub trait WarehouseAccessRepository: Send + Sync {
    /// Retourne la liste des dépôts actifs affectés à l'utilisateur.
    fn list_assigned_warehouses(
        &self,
        user_id: UserId,
    ) -> BoxFuture<'_, Result<Vec<WarehouseId>, AppError>>;

    /// Retourne tous les dépôts actifs non archivés triés par code.
    fn list_active_warehouses(&self) -> BoxFuture<'_, Result<Vec<WarehouseSummary>, AppError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// Retourne les fiches des dépôts actifs affectés à l'utilisateur (`user_warehouses`).
    fn list_assigned_warehouse_summaries(
        &self,
        _user_id: UserId,
    ) -> BoxFuture<'_, Result<Vec<WarehouseSummary>, AppError>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

/// Port de stockage objet / fichiers médias (disque local en dev, S3-compatible plus tard).
pub trait FileStorage: Send + Sync {
    /// Enregistre les octets sous une clé serveur (jamais de chemin client).
    fn store(
        &self,
        key: &str,
        bytes: &[u8],
        content_type: &str,
    ) -> BoxFuture<'_, Result<(), AppError>>;

    /// Lit le contenu d'un fichier stocké par sa clé interne.
    fn read(&self, key: &str) -> BoxFuture<'_, Result<Option<LoadedFile>, AppError>>;

    /// Supprime un fichier existant (idempotent si déjà absent).
    fn delete(&self, key: &str) -> BoxFuture<'_, Result<(), AppError>>;

    /// Construit l'URL applicative protégée d'exposition de la photo d'un produit.
    fn url(&self, product_id: ProductId) -> String;
}

/// Port de validation binaire, protection anti-bombe mémoire et redimensionnement des photos.
pub trait PhotoProcessor: Send + Sync {
    /// Valide les octets bruts (taille, magic bytes, limites dimensions/RAM) et ré-encode l'image.
    fn process(&self, raw_bytes: &[u8]) -> Result<ProcessedPhoto, AppError>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use sunustock_domain::{Money, ProductName, Sku, UnitOfMeasure, VatRate};

    fn sample_product() -> Result<Product, Box<dyn std::error::Error>> {
        let now = Utc
            .with_ymd_and_hms(2026, 12, 3, 12, 0, 0)
            .single()
            .unwrap_or_else(Utc::now);
        Ok(Product {
            id: ProductId::new(),
            sku: Sku::parse("SUNU-01-001")?,
            barcode: None,
            name: ProductName::parse("Ciment Portland")?,
            description: None,
            category_id: CategoryId::new(),
            unit: UnitOfMeasure::Bag,
            allow_fractional: false,
            purchase_packaging: None,
            avg_purchase_price: Money::from_fcfa(4_000)?,
            sale_price: Money::from_fcfa(4_650)?,
            vat_rate: VatRate::Standard,
            min_stock_threshold: Quantity::from_units(10)?,
            is_perishable: false,
            photo_key: None,
            is_archived: false,
            created_at: now,
            updated_at: now,
            deleted_at: None,
        })
    }

    #[test]
    fn parses_sort_order_archived_and_roundtrips_keyset_cursors()
    -> Result<(), Box<dyn std::error::Error>> {
        for (raw, expected) in [
            ("name", ProductSortField::Name),
            ("price", ProductSortField::Price),
            ("created_at", ProductSortField::CreatedAt),
        ] {
            let parsed = ProductSortField::from_str(raw)?;
            assert_eq!(parsed, expected);
            assert_eq!(parsed.as_str(), raw);
        }
        assert!(ProductSortField::from_str("invalid").is_err());

        assert_eq!(SortOrder::from_str("asc")?.as_str(), "asc");
        assert_eq!(SortOrder::from_str("DESC")?.as_str(), "desc");
        assert!(SortOrder::from_str("sideways").is_err());

        assert_eq!(
            ArchivedFilter::from_str("false")?,
            ArchivedFilter::ActiveOnly
        );
        assert_eq!(
            ArchivedFilter::from_str("true")?,
            ArchivedFilter::ArchivedOnly
        );
        assert_eq!(ArchivedFilter::from_str("all")?, ArchivedFilter::All);
        assert!(ArchivedFilter::from_str("maybe").is_err());

        let prod = sample_product()?;
        for sort in [
            ProductSortField::Name,
            ProductSortField::Price,
            ProductSortField::CreatedAt,
        ] {
            let cur = ProductCursor::from_product(sort, SortOrder::Desc, &prod);
            let encoded = cur.encode()?;
            let decoded = ProductCursor::decode(&encoded, sort, SortOrder::Desc)?;
            assert_eq!(decoded, cur);

            // Désaccord sort/order -> 422
            assert!(ProductCursor::decode(&encoded, sort, SortOrder::Asc).is_err());
        }

        // Curseur corrompu ou clé manquante -> 422
        assert!(
            ProductCursor::decode("!!!not-base64!!!", ProductSortField::Name, SortOrder::Asc)
                .is_err()
        );
        let bad_json = URL_SAFE_NO_PAD.encode(b"{invalid");
        assert!(ProductCursor::decode(&bad_json, ProductSortField::Name, SortOrder::Asc).is_err());
        let missing_key = ProductCursor {
            sort: ProductSortField::Price,
            order: SortOrder::Asc,
            id: Uuid::now_v7(),
            name: None,
            price: None,
            created_at: None,
        }
        .encode()?;
        assert!(
            ProductCursor::decode(&missing_key, ProductSortField::Price, SortOrder::Asc).is_err()
        );
        Ok(())
    }
}
