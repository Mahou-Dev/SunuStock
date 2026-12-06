//! Contrats DTO du sous-domaine **Catalogue** (catégories, produits, pagination keyset, photos).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Représentation publique d'une catégorie (Famille ou Sous-famille, `RG-04`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CategoryDto {
    /// Identifiant UUID de la catégorie.
    pub id: Uuid,
    /// Code unique normalisé en majuscules.
    #[cfg_attr(feature = "openapi", schema(example = "CAT-CIM"))]
    pub code: String,
    /// Libellé de la catégorie.
    #[cfg_attr(feature = "openapi", schema(example = "Ciments & Mortiers"))]
    pub name: String,
    /// Identifiant de la Famille parente (`null` pour une Famille racine).
    pub parent_id: Option<Uuid>,
    /// Date de création UTC.
    pub created_at: DateTime<Utc>,
    /// Date de dernière modification UTC.
    pub updated_at: DateTime<Utc>,
}

/// Nœud racine (Famille) de l'arbre des catégories avec ses Sous-familles (`GET /api/v1/categories`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CategoryTreeNodeDto {
    /// Identifiant UUID de la Famille.
    pub id: Uuid,
    /// Code unique normalisé.
    #[cfg_attr(feature = "openapi", schema(example = "FAM-GROS"))]
    pub code: String,
    /// Libellé de la Famille.
    #[cfg_attr(feature = "openapi", schema(example = "Gros Œuvre & Maçonnerie"))]
    pub name: String,
    /// Toujours `null` pour une Famille racine.
    pub parent_id: Option<Uuid>,
    /// Sous-familles rattachées (profondeur 2 maximale, triées par nom).
    pub children: Vec<CategoryDto>,
    /// Date de création UTC.
    pub created_at: DateTime<Utc>,
    /// Date de dernière modification UTC.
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
    pub parent_id: Option<Uuid>,
    /// Si `true`, détache la catégorie de son parent pour la promouvoir en Famille racine.
    #[serde(default)]
    pub clear_parent: bool,
}

/// Résultat explicite de `DELETE /api/v1/categories/{id}` (suppression physique vs archivage).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CategoryDeletionResponse {
    /// Identifiant de la catégorie traitée.
    pub id: Uuid,
    /// Action effectivement appliquée : `"deleted"` (aucun historique) ou `"archived"` (produits/sous-catégories historiques rattachés).
    #[cfg_attr(feature = "openapi", schema(example = "archived"))]
    pub mode: String,
    /// Horodatage UTC d'archivage lorsque `mode == "archived"` (`null` si supprimée physiquement).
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
    pub category_id: Uuid,
    /// Libellé de la catégorie de rattachement.
    #[cfg_attr(feature = "openapi", schema(example = "Ciments & Mortiers"))]
    pub category_name: String,
    /// Unité de mesure de base (`unit`, `kg`, `g`, `m`, `l`, `box`, `pack`, `bag`).
    #[cfg_attr(feature = "openapi", schema(example = "bag"))]
    pub unit: String,
    /// Autorise les quantités fractionnaires à la vente/mouvement.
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
    pub is_perishable: bool,
    /// URL d'accès authentifié à la photo (`/api/v1/products/{id}/photo`) si présente.
    #[cfg_attr(
        feature = "openapi",
        schema(example = "/api/v1/products/0193c8a1-0000-7000-8000-000000000001/photo")
    )]
    pub photo_url: Option<String>,
    /// Indique si le produit est archivé (soft delete, aucun mouvement autorisé).
    pub is_archived: bool,
    /// Date de création UTC.
    pub created_at: DateTime<Utc>,
    /// Date de dernière modification UTC.
    pub updated_at: DateTime<Utc>,
    /// Date d'archivage UTC si archivé.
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
    pub category_id: Uuid,
    /// Unité de mesure (`unit`, `kg`, `g`, `m`, `l`, `box`, `pack`, `bag`).
    #[cfg_attr(feature = "openapi", schema(example = "bag"))]
    pub unit: String,
    /// Autorise les quantités fractionnaires (défaut `false`).
    #[serde(default)]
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
    pub sku: Option<String>,
    /// Nouveau code-barres EAN-13 (optionnel).
    #[serde(default)]
    pub barcode: Option<String>,
    /// Si `true`, supprime le code-barres du produit.
    #[serde(default)]
    pub clear_barcode: bool,
    /// Nouveau nom (optionnel).
    #[serde(default)]
    pub name: Option<String>,
    /// Nouvelle description (optionnel).
    #[serde(default)]
    pub description: Option<String>,
    /// Si `true`, efface la description.
    #[serde(default)]
    pub clear_description: bool,
    /// Nouvelle catégorie active (optionnel).
    #[serde(default)]
    pub category_id: Option<Uuid>,
    /// Nouvelle unité de mesure (optionnel).
    #[serde(default)]
    pub unit: Option<String>,
    /// Autorise les quantités fractionnaires (optionnel).
    #[serde(default)]
    pub allow_fractional: Option<bool>,
    /// Nouveau libellé de conditionnement (optionnel).
    #[serde(default)]
    pub purchase_pack_label: Option<String>,
    /// Nouveau facteur de conditionnement en millièmes (optionnel).
    #[serde(default)]
    pub purchase_pack_factor_millis: Option<i64>,
    /// Si `true`, supprime le conditionnement fournisseur.
    #[serde(default)]
    pub clear_purchase_packaging: bool,
    /// Nouveau CUMP en centimes de FCFA (optionnel).
    #[serde(default)]
    pub avg_purchase_price_centimes: Option<i64>,
    /// Nouveau prix de vente TTC en centimes de FCFA (optionnel).
    #[serde(default)]
    pub sale_price_centimes: Option<i64>,
    /// Nouveau taux de TVA (`0` ou `1800`, optionnel).
    #[serde(default)]
    pub vat_rate_bps: Option<i16>,
    /// Nouveau seuil minimum en millièmes (optionnel).
    #[serde(default)]
    pub min_stock_threshold_millis: Option<i64>,
    /// Nouveau statut périssable (optionnel).
    #[serde(default)]
    pub is_perishable: Option<bool>,
}

/// Page de résultats de recherche produits par curseur keyset (`GET /api/v1/products`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ProductListResponse {
    /// Produits de la page courante.
    pub items: Vec<ProductDto>,
    /// Curseur opaque (base64url) à transmettre dans `cursor` pour la page suivante (`null` en fin de parcours).
    pub next_cursor: Option<String>,
    /// Indique s'il existe d'autres résultats après cette page.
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
    pub product_id: Uuid,
    /// URL protégée par authentification permettant de télécharger la photo en blob.
    #[cfg_attr(
        feature = "openapi",
        schema(example = "/api/v1/products/0193c8a1-0000-7000-8000-000000000001/photo")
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn product_dto_omits_avg_purchase_price_when_none() -> Result<(), serde_json::Error> {
        let now = Utc::now();
        let dto = ProductDto {
            id: Uuid::now_v7(),
            sku: "SUNU-01-001".to_owned(),
            barcode: Some("4006381333931".to_owned()),
            name: "Ciment Portland".to_owned(),
            description: None,
            category_id: Uuid::now_v7(),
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
