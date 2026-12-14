//! Contrats DTO du sous-domaine **Catalogue** (catégories, produits, pagination keyset, photos).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Représentation publique d'une catégorie (Famille ou Sous-famille, `RG-04`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CategoryDto {
    /// Identifiant UUID de la catégorie.
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8200-000000000001")
    )]
    pub id: Uuid,
    /// Code unique normalisé en majuscules.
    #[cfg_attr(feature = "openapi", schema(example = "CAT-CIM"))]
    pub code: String,
    /// Libellé de la catégorie.
    #[cfg_attr(feature = "openapi", schema(example = "Ciments & Mortiers"))]
    pub name: String,
    /// Identifiant de la Famille parente (`null` pour une Famille racine).
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8200-000000000010")
    )]
    pub parent_id: Option<Uuid>,
    /// Date de création UTC.
    #[cfg_attr(feature = "openapi", schema(example = "2026-09-01T08:00:00Z"))]
    pub created_at: DateTime<Utc>,
    /// Date de dernière modification UTC.
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-01T09:15:00Z"))]
    pub updated_at: DateTime<Utc>,
}

/// Nœud racine (Famille) de l'arbre des catégories avec ses Sous-familles (`GET /api/v1/categories`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CategoryTreeNodeDto {
    /// Identifiant UUID de la Famille.
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8200-000000000010")
    )]
    pub id: Uuid,
    /// Code unique normalisé.
    #[cfg_attr(feature = "openapi", schema(example = "FAM-GROS"))]
    pub code: String,
    /// Libellé de la Famille.
    #[cfg_attr(feature = "openapi", schema(example = "Gros Œuvre & Maçonnerie"))]
    pub name: String,
    /// Toujours `null` pour une Famille racine.
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub parent_id: Option<Uuid>,
    /// Sous-familles rattachées (profondeur 2 maximale, triées par nom).
    pub children: Vec<CategoryDto>,
    /// Date de création UTC.
    #[cfg_attr(feature = "openapi", schema(example = "2026-09-01T08:00:00Z"))]
    pub created_at: DateTime<Utc>,
    /// Date de dernière modification UTC.
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-01T09:15:00Z"))]
    pub updated_at: DateTime<Utc>,
}

/// Réponse de l'arbre complet des catégories (`GET /api/v1/categories`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CategoryTreeResponse {
    /// Liste des Familles racines contenant chacune leurs Sous-familles.
    pub items: Vec<CategoryTreeNodeDto>,
}

/// Requête de création d'une catégorie (`POST /api/v1/categories`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CreateCategoryRequest {
    /// Code unique (`2..=32` caractères alphanumériques, `-` ou `_`).
    #[cfg_attr(feature = "openapi", schema(example = "CAT-PLOMB"))]
    pub code: String,
    /// Libellé (`2..=120` caractères).
    #[cfg_attr(feature = "openapi", schema(example = "Plomberie & Raccords PVC"))]
    pub name: String,
    /// Identifiant de la Famille parente (optionnel ; si fourni, la parente ne peut pas elle-même avoir de parent).
    #[serde(default)]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8200-000000000010")
    )]
    pub parent_id: Option<Uuid>,
}

/// Requête de modification partielle d'une catégorie (`PATCH /api/v1/categories/{id}`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct UpdateCategoryRequest {
    /// Nouveau code unique (optionnel).
    #[cfg_attr(feature = "openapi", schema(example = "CAT-PLOMB-2"))]
    #[serde(default)]
    pub code: Option<String>,
    /// Nouveau libellé (optionnel).
    #[cfg_attr(feature = "openapi", schema(example = "Plomberie & Sanitaire"))]
    #[serde(default)]
    pub name: Option<String>,
    /// Nouvelle Famille parente (optionnel).
    #[serde(default)]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8200-000000000010")
    )]
    pub parent_id: Option<Uuid>,
    /// Si `true`, détache la catégorie de son parent pour la promouvoir en Famille racine.
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = false))]
    pub clear_parent: bool,
}

/// Résultat explicite de `DELETE /api/v1/categories/{id}` (suppression physique vs archivage).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CategoryDeletionResponse {
    /// Identifiant de la catégorie traitée.
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8200-000000000001")
    )]
    pub id: Uuid,
    /// Action effectivement appliquée : `"deleted"` (aucun historique) ou `"archived"` (produits/sous-catégories historiques rattachés).
    #[cfg_attr(feature = "openapi", schema(example = "archived"))]
    pub mode: String,
    /// Horodatage UTC d'archivage lorsque `mode == "archived"` (`null` si supprimée physiquement).
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-14T10:00:00Z"))]
    pub deleted_at: Option<DateTime<Utc>>,
}

/// Représentation publique d'un produit du catalogue.
///
/// Sécurité (`docs/permissions-matrix.md` / `K3`) : `avg_purchase_price_centimes` est
/// **systématiquement omis** (`None`) pour le rôle `seller` sur tous les endpoints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ProductDto {
    /// Identifiant UUID du produit.
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8400-000000000001")
    )]
    pub id: Uuid,
    /// Référence interne SKU unique.
    #[cfg_attr(feature = "openapi", schema(example = "SUNU-01-001"))]
    pub sku: String,
    /// Code-barres EAN-13 validé (optionnel).
    #[cfg_attr(feature = "openapi", schema(example = "4006381333931"))]
    pub barcode: Option<String>,
    /// Désignation du produit.
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Ciment Portland CEM II 32.5R 50kg")
    )]
    pub name: String,
    /// Description détaillée optionnelle.
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Sac de ciment 50kg pour maçonnerie générale")
    )]
    pub description: Option<String>,
    /// Identifiant de la catégorie de rattachement.
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8200-000000000001")
    )]
    pub category_id: Uuid,
    /// Libellé de la catégorie de rattachement.
    #[cfg_attr(feature = "openapi", schema(example = "Ciments & Mortiers"))]
    pub category_name: String,
    /// Unité de mesure de base (`unit`, `kg`, `g`, `m`, `l`, `box`, `pack`, `bag`).
    #[cfg_attr(feature = "openapi", schema(example = "bag"))]
    pub unit: String,
    /// Autorise les quantités fractionnaires à la vente/mouvement.
    #[cfg_attr(feature = "openapi", schema(example = false))]
    pub allow_fractional: bool,
    /// Libellé du conditionnement fournisseur (optionnel, ex. `Palette 40 sacs`).
    #[cfg_attr(feature = "openapi", schema(example = "Palette 40 sacs"))]
    pub purchase_pack_label: Option<String>,
    /// Facteur de conversion du conditionnement en millièmes d'unité de base (optionnel).
    #[cfg_attr(feature = "openapi", schema(example = 40000))]
    pub purchase_pack_factor_millis: Option<i64>,
    /// Coût unitaire moyen pondéré (CUMP) en centimes de FCFA — **masqué pour le rôle `seller`**.
    #[cfg_attr(feature = "openapi", schema(example = 410_000))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avg_purchase_price_centimes: Option<i64>,
    /// Prix de vente TTC en centimes de FCFA (1 FCFA = 100 centimes).
    #[cfg_attr(feature = "openapi", schema(example = 465_000))]
    pub sale_price_centimes: i64,
    /// Taux de TVA en points de base (`0` = 0 %, `1800` = 18 %).
    #[cfg_attr(feature = "openapi", schema(example = 1800))]
    pub vat_rate_bps: i16,
    /// Seuil minimum d'alerte de stock en millièmes d'unité de base.
    #[cfg_attr(feature = "openapi", schema(example = 10000))]
    pub min_stock_threshold_millis: i64,
    /// Stock disponible (lots non expirés) dans le périmètre dépôt courant, en millièmes.
    #[cfg_attr(feature = "openapi", schema(example = 45000))]
    pub stock_quantity_millis: i64,
    /// Statut de stock canonique (`ok`, `low`, `out_of_stock`).
    #[cfg_attr(feature = "openapi", schema(example = "ok"))]
    pub stock_status: String,
    /// Indique si le produit exige le suivi par lot + date de péremption (FEFO).
    #[cfg_attr(feature = "openapi", schema(example = false))]
    pub is_perishable: bool,
    /// URL d'accès authentifié à la photo (`/api/v1/products/{id}/photo`) si présente.
    #[cfg_attr(
        feature = "openapi",
        schema(example = "/api/v1/products/01930000-0000-7000-8400-000000000001/photo")
    )]
    pub photo_url: Option<String>,
    /// Indique si le produit est archivé (soft delete, aucun mouvement autorisé).
    #[cfg_attr(feature = "openapi", schema(example = false))]
    pub is_archived: bool,
    /// Date de création UTC.
    #[cfg_attr(feature = "openapi", schema(example = "2026-09-01T08:00:00Z"))]
    pub created_at: DateTime<Utc>,
    /// Date de dernière modification UTC.
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-10T14:20:00Z"))]
    pub updated_at: DateTime<Utc>,
    /// Date d'archivage UTC si archivé.
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub deleted_at: Option<DateTime<Utc>>,
}

/// Requête de création d'un produit (`POST /api/v1/products`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CreateProductRequest {
    /// Référence SKU unique (`2..=64` car. alphanumériques, `-` ou `_`).
    #[cfg_attr(feature = "openapi", schema(example = "PRD-CIM-50KG"))]
    pub sku: String,
    /// Code-barres EAN-13 valide optionnel.
    #[cfg_attr(feature = "openapi", schema(example = "4006381333931"))]
    #[serde(default)]
    pub barcode: Option<String>,
    /// Nom du produit (`2..=200` car.).
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Ciment Portland CEM II 32.5R 50kg")
    )]
    pub name: String,
    /// Description optionnelle.
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Sac 50kg destiné aux chantiers de Ziguinchor")
    )]
    #[serde(default)]
    pub description: Option<String>,
    /// Identifiant de la catégorie active.
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8200-000000000001")
    )]
    pub category_id: Uuid,
    /// Unité de mesure (`unit`, `kg`, `g`, `m`, `l`, `box`, `pack`, `bag`).
    #[cfg_attr(feature = "openapi", schema(example = "bag"))]
    pub unit: String,
    /// Autorise les quantités fractionnaires (défaut `false`).
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = false))]
    pub allow_fractional: bool,
    /// Libellé du conditionnement d'achat (optionnel, requis si `purchase_pack_factor_millis` est fourni).
    #[cfg_attr(feature = "openapi", schema(example = "Palette 40 sacs"))]
    #[serde(default)]
    pub purchase_pack_label: Option<String>,
    /// Facteur de conversion du conditionnement en millièmes (> 0, requis si `purchase_pack_label` est fourni).
    #[cfg_attr(feature = "openapi", schema(example = 40000))]
    #[serde(default)]
    pub purchase_pack_factor_millis: Option<i64>,
    /// CUMP initial en centimes de FCFA (>= 0, défaut `0`).
    #[cfg_attr(feature = "openapi", schema(example = 410_000))]
    #[serde(default)]
    pub avg_purchase_price_centimes: i64,
    /// Prix de vente TTC en centimes de FCFA (>= 0).
    #[cfg_attr(feature = "openapi", schema(example = 465_000))]
    pub sale_price_centimes: i64,
    /// Taux de TVA en points de base (`0` ou `1800`, défaut `1800`).
    #[cfg_attr(feature = "openapi", schema(example = 1800))]
    #[serde(default = "default_vat_rate_bps")]
    pub vat_rate_bps: i16,
    /// Seuil minimum d'alerte de stock en millièmes (>= 0, défaut `0`).
    #[cfg_attr(feature = "openapi", schema(example = 10000))]
    #[serde(default)]
    pub min_stock_threshold_millis: i64,
    /// Indique si le produit est périssable (défaut `false`).
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = false))]
    pub is_perishable: bool,
}

const fn default_vat_rate_bps() -> i16 {
    1800
}

/// Requête de modification partielle d'un produit (`PATCH /api/v1/products/{id}`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct UpdateProductRequest {
    /// Nouveau SKU (optionnel).
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = "PRD-CIM-50KG-R"))]
    pub sku: Option<String>,
    /// Nouveau code-barres EAN-13 (optionnel).
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = "4006381333931"))]
    pub barcode: Option<String>,
    /// Si `true`, supprime le code-barres du produit.
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = false))]
    pub clear_barcode: bool,
    /// Nouveau nom (optionnel).
    #[serde(default)]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Ciment Portland CEM II 42.5R 50kg")
    )]
    pub name: Option<String>,
    /// Nouvelle description (optionnelle).
    #[serde(default)]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Ciment haute résistance pour ouvrages structuraux")
    )]
    pub description: Option<String>,
    /// Si `true`, efface la description.
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = false))]
    pub clear_description: bool,
    /// Nouvelle catégorie active (optionnel).
    #[serde(default)]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8200-000000000001")
    )]
    pub category_id: Option<Uuid>,
    /// Nouvelle unité de mesure (optionnel).
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = "bag"))]
    pub unit: Option<String>,
    /// Autorise les quantités fractionnaires (optionnel).
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = false))]
    pub allow_fractional: Option<bool>,
    /// Nouveau libellé de conditionnement (optionnel).
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = "Palette 40 sacs"))]
    pub purchase_pack_label: Option<String>,
    /// Nouveau facteur de conditionnement en millièmes (optionnel).
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = 40000))]
    pub purchase_pack_factor_millis: Option<i64>,
    /// Si `true`, supprime le conditionnement fournisseur.
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = false))]
    pub clear_purchase_packaging: bool,
    /// Nouveau CUMP en centimes de FCFA (optionnel).
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = 415_000))]
    pub avg_purchase_price_centimes: Option<i64>,
    /// Nouveau prix de vente TTC en centimes de FCFA (optionnel).
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = 480_000))]
    pub sale_price_centimes: Option<i64>,
    /// Nouveau taux de TVA (`0` ou `1800`, optionnel).
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = 1800))]
    pub vat_rate_bps: Option<i16>,
    /// Nouveau seuil minimum en millièmes (optionnel).
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = 15000))]
    pub min_stock_threshold_millis: Option<i64>,
    /// Nouveau statut périssable (optionnel).
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = false))]
    pub is_perishable: Option<bool>,
}

/// Page de résultats de recherche produits par curseur keyset (`GET /api/v1/products`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ProductListResponse {
    /// Produits de la page courante.
    pub items: Vec<ProductDto>,
    /// Curseur opaque (base64url) à transmettre dans `cursor` pour la page suivante (`null` en fin de parcours).
    #[cfg_attr(feature = "openapi", schema(example = "ZXhhbXBsZV9jdXJzb3JfcGFnZV8y"))]
    pub next_cursor: Option<String>,
    /// Indique s'il existe d'autres résultats après cette page.
    #[cfg_attr(feature = "openapi", schema(example = true))]
    pub has_more: bool,
    /// Taille de page appliquée (plafonnée à `100`).
    #[cfg_attr(feature = "openapi", schema(example = 20))]
    pub limit: u32,
}

/// Réponse après téléversement ou remplacement de photo (`PUT /api/v1/products/{id}/photo`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ProductPhotoResponse {
    /// Identifiant du produit concerné.
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8400-000000000001")
    )]
    pub product_id: Uuid,
    /// URL protégée par authentification permettant de télécharger la photo en blob.
    #[cfg_attr(
        feature = "openapi",
        schema(example = "/api/v1/products/01930000-0000-7000-8400-000000000001/photo")
    )]
    pub photo_url: String,
    /// Type MIME réel de l'image ré-encodée (`image/jpeg`, `image/png` ou `image/webp`).
    #[cfg_attr(feature = "openapi", schema(example = "image/jpeg"))]
    pub content_type: String,
    /// Taille finale stockée en octets.
    #[cfg_attr(feature = "openapi", schema(example = 48_320))]
    pub size_bytes: u64,
    /// Largeur finale en pixels (`<= 1024`).
    #[cfg_attr(feature = "openapi", schema(example = 800))]
    pub width: u32,
    /// Hauteur finale en pixels (`<= 1024`).
    #[cfg_attr(feature = "openapi", schema(example = 600))]
    pub height: u32,
}

/// Paramètres de requête de `GET /api/v1/products`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::IntoParams))]
#[cfg_attr(feature = "openapi", into_params(parameter_in = Query))]
pub struct ProductsQueryParams {
    /// Recherche plein texte tolérante aux fautes/accents (nom, SKU ou code-barres EAN-13 exact).
    #[cfg_attr(feature = "openapi", param(example = "cimant"))]
    pub q: Option<String>,
    /// Filtrer par catégorie (inclut automatiquement ses sous-catégories si c'est une Famille).
    #[cfg_attr(
        feature = "openapi",
        param(example = "01930000-0000-7000-8200-000000000001")
    )]
    pub category_id: Option<Uuid>,
    /// Filtrer et agréger le stock sur un dépôt donné (`403` si hors dépôts affectés pour un Vendeur).
    #[cfg_attr(
        feature = "openapi",
        param(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub warehouse_id: Option<Uuid>,
    /// Filtrer par statut de stock (`ok`, `low`, `out_of_stock`).
    #[cfg_attr(feature = "openapi", param(example = "low"))]
    pub stock_status: Option<String>,
    /// Filtrer les produits périssables (`true` ou `false`).
    #[cfg_attr(feature = "openapi", param(example = false))]
    pub is_perishable: Option<bool>,
    /// Filtre d'archivage : `false` (actifs uniquement, défaut), `true` (archivés) ou `all`.
    #[cfg_attr(feature = "openapi", param(example = "false"))]
    pub archived: Option<String>,
    /// Champ de tri : `name` (défaut), `price` ou `created_at`.
    #[cfg_attr(feature = "openapi", param(example = "name"))]
    pub sort: Option<String>,
    /// Direction de tri : `asc` (défaut) ou `desc`.
    #[cfg_attr(feature = "openapi", param(example = "asc"))]
    pub order: Option<String>,
    /// Taille de page (`1..=100`, défaut `20`).
    #[cfg_attr(feature = "openapi", param(example = 20))]
    pub limit: Option<u32>,
    /// Curseur keyset opaque issu de `next_cursor` de la page précédente.
    #[cfg_attr(feature = "openapi", param(example = "ZXhhbXBsZV9jdXJzb3I"))]
    pub cursor: Option<String>,
}

/// Représentation publique d'un dépôt / point de vente (`GET /api/v1/warehouses`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct WarehouseDto {
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub id: Uuid,
    /// Code unique du dépôt (`DEP-...`).
    #[cfg_attr(feature = "openapi", schema(example = "DEP-CTR-01"))]
    pub code: String,
    /// Nom lisible du point de vente ou entrepôt.
    #[cfg_attr(feature = "openapi", schema(example = "Boutique Centre Ziguinchor"))]
    pub name: String,
    /// Type de site (`main_store` ou `warehouse`).
    #[cfg_attr(feature = "openapi", schema(example = "main_store"))]
    pub warehouse_type: String,
    /// Adresse physique optionnelle.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Avenue Émile Badiane, Ziguinchor")
    )]
    pub address: Option<String>,
    /// Statut actif du dépôt.
    #[cfg_attr(feature = "openapi", schema(example = true))]
    pub is_active: bool,
}

/// Liste des dépôts accessibles à l'utilisateur authentifié (`GET /api/v1/warehouses`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct WarehouseListResponse {
    pub items: Vec<WarehouseDto>,
    #[cfg_attr(feature = "openapi", schema(example = 2))]
    pub total: usize,
}

/// Paramètre de requête optionnel `warehouse_id` pour le détail / scan EAN-13.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::IntoParams))]
#[cfg_attr(feature = "openapi", into_params(parameter_in = Query))]
pub struct WarehouseFilterQuery {
    /// Dépôt ciblé pour le calcul du stock disponible (`403` si hors dépôts affectés pour un Vendeur).
    #[cfg_attr(
        feature = "openapi",
        param(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub warehouse_id: Option<Uuid>,
}

/// Formulaire multipart documenté dans `OpenAPI` pour `PUT /api/v1/products/{id}/photo`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PhotoUploadForm {
    /// Image produit (`JPEG`, `PNG` ou `WebP`, taille max `2 Mo`, dimensions max `4096×4096`).
    #[cfg_attr(feature = "openapi", schema(value_type = String, format = Binary))]
    pub file: Vec<u8>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn product_dto_omits_avg_purchase_price_when_none() -> Result<(), serde_json::Error> {
        let now = Utc::now();
        let prod_id =
            Uuid::parse_str("01930000-0000-7000-8400-000000000001").unwrap_or_else(|_| Uuid::nil());
        let cat_id =
            Uuid::parse_str("01930000-0000-7000-8200-000000000001").unwrap_or_else(|_| Uuid::nil());
        let dto = ProductDto {
            id: prod_id,
            sku: "SUNU-01-001".to_owned(),
            barcode: Some("4006381333931".to_owned()),
            name: "Ciment Portland".to_owned(),
            description: None,
            category_id: cat_id,
            category_name: "Ciments".to_owned(),
            unit: "bag".to_owned(),
            allow_fractional: false,
            purchase_pack_label: None,
            purchase_pack_factor_millis: None,
            avg_purchase_price_centimes: None,
            sale_price_centimes: 465_000,
            vat_rate_bps: 1800,
            min_stock_threshold_millis: 10_000,
            stock_quantity_millis: 25_000,
            stock_status: "ok".to_owned(),
            is_perishable: false,
            photo_url: None,
            is_archived: false,
            created_at: now,
            updated_at: now,
            deleted_at: None,
        };
        let raw = serde_json::to_string(&dto)?;
        assert!(
            !raw.contains("avg_purchase_price_centimes"),
            "Le CUMP doit être totalement omis du JSON lorsqu'il vaut None: {raw}"
        );
        Ok(())
    }
}
