//! Contrats DTO du sous-domaine **Stock, Ventes comptoir, Transferts & Inventaires**.
//!
//! Compatible `wasm32-unknown-unknown` et annoté `utoipa::ToSchema` (sous feature `openapi`).
//! Les champs financiers sensibles (`avg_purchase_price_centimes`, `stock_value_centimes`,
//! `unit_cost_centimes`) sont `Option<i64>` avec `skip_serializing_if = "Option::is_none"` afin
//! de garantir le masquage absolu du CUMP pour le rôle `Seller`.

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

// =============================================================================
// 1. Ventes comptoir (`POST /api/v1/stock/sales`)
// =============================================================================

/// Ligne d'une vente comptoir (le prix de vente est TOUJOURS lu en base — `RG-11`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SaleLineInput {
    /// Produit vendu.
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8400-000000000001")
    )]
    pub product_id: Uuid,
    /// Quantité vendue en millièmes d'unité (`2000` = 2 unités).
    #[cfg_attr(feature = "openapi", schema(example = 2000))]
    pub quantity_millis: i64,
    /// Remise optionnelle en points de base (`0..=10000`, plafonnée à `1000` = 10 % pour un Vendeur).
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(example = 500))]
    pub discount_bps: i16,
}

/// Requête de création d'une vente comptoir (`POST /api/v1/stock/sales`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CreateSaleRequest {
    /// Dépôt dans lequel la vente est réalisée (contrôlé par `user_warehouses` pour le Vendeur).
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub warehouse_id: Uuid,
    /// Moyen d'encaissement comptant (`cash`, `wave`, `orange_money`, `card`).
    #[cfg_attr(feature = "openapi", schema(example = "cash"))]
    pub payment_method: String,
    /// Lignes du panier de vente (>= 1 ligne).
    pub lines: Vec<SaleLineInput>,
}

/// Ventilation d'un lot alloué en FEFO lors d'une sortie / vente.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct BatchAllocationDto {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8600-000000000001")
    )]
    pub batch_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = "LOT-2026-CIM01"))]
    pub batch_number: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = "2027-06-30"))]
    pub expiry_date: Option<NaiveDate>,
    #[cfg_attr(feature = "openapi", schema(example = 2000))]
    pub quantity_millis: i64,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8750-000000000001")
    )]
    pub movement_id: Uuid,
}

/// Ligne détaillée d'un reçu de vente comptoir.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SaleLineDto {
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8710-000000000001")
    )]
    pub id: Uuid,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8400-000000000001")
    )]
    pub product_id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "SUNU-01-001"))]
    pub product_sku: String,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Ciment Portland CEM II 32.5R 50kg")
    )]
    pub product_name: String,
    #[cfg_attr(feature = "openapi", schema(example = 2000))]
    pub quantity_millis: i64,
    #[cfg_attr(feature = "openapi", schema(example = 465_000))]
    pub unit_price_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 1800))]
    pub vat_rate_bps: i16,
    #[cfg_attr(feature = "openapi", schema(example = 500))]
    pub discount_bps: i16,
    #[cfg_attr(feature = "openapi", schema(example = 883_500))]
    pub line_total_centimes: i64,
    /// Alerte visible uniquement pour Admin/Gestionnaire si prix net < CUMP (`RG-11`).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = false))]
    pub below_cump_warning: Option<bool>,
    pub allocations: Vec<BatchAllocationDto>,
}

/// Reçu d'une vente comptoir créée (`201 Created`, ou `200 OK` sur rejeu idempotent).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SaleDto {
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8700-000000000001")
    )]
    pub id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "VNT-2026-0151"))]
    pub receipt_number: String,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub warehouse_id: Uuid,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8000-000000000003")
    )]
    pub seller_id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "cash"))]
    pub payment_method: String,
    #[cfg_attr(feature = "openapi", schema(example = "completed"))]
    pub status: String,
    #[cfg_attr(feature = "openapi", schema(example = 930_000))]
    pub subtotal_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 46_500))]
    pub discount_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 134_771))]
    pub vat_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 883_500))]
    pub total_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-14T11:20:00Z"))]
    pub sold_at: DateTime<Utc>,
    pub lines: Vec<SaleLineDto>,
}

// =============================================================================
// 2. Sorties casse / vol (`POST /api/v1/stock/outputs`) & Ajustements (`POST /api/v1/stock/adjustments`)
// =============================================================================

/// Requête de sortie exceptionnelle pour casse ou vol (`POST /api/v1/stock/outputs`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct RecordStockOutputRequest {
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8400-000000000001")
    )]
    pub product_id: Uuid,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub warehouse_id: Uuid,
    /// Lot ciblé (optionnel ; si absent sur périssable, allocation FEFO incluant lots périmés).
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub batch_id: Option<Uuid>,
    /// Type de sortie (`breakage` ou `theft`).
    #[cfg_attr(feature = "openapi", schema(example = "breakage"))]
    pub output_type: String,
    /// Quantité positive à déstocker en millièmes (`1000` = 1 unité).
    #[cfg_attr(feature = "openapi", schema(example = 2000))]
    pub quantity_millis: i64,
    /// Catégorie/motif obligatoire (`>= 2` car., ex. `casse_manutention`, `perime`).
    #[cfg_attr(feature = "openapi", schema(example = "casse_manutention"))]
    pub reason: String,
    /// Commentaire détaillé obligatoire (`>= 5` car. — `RG-17`).
    #[cfg_attr(
        feature = "openapi",
        schema(example = "2 sacs déchirés lors du déchargement au magasin")
    )]
    pub comment: String,
}

/// Requête d'ajustement manuel de stock (`POST /api/v1/stock/adjustments`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct RecordStockAdjustmentRequest {
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8400-000000000001")
    )]
    pub product_id: Uuid,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub warehouse_id: Uuid,
    /// Lot existant ciblé (optionnel).
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub batch_id: Option<Uuid>,
    /// Numéro de lot (requis pour un ajustement positif sur un produit périssable sans `batch_id`).
    #[cfg_attr(feature = "openapi", schema(example = "LOT-2026-ADJ1"))]
    pub batch_number: Option<String>,
    /// Date de péremption (requise avec `batch_number` pour un produit périssable).
    #[cfg_attr(feature = "openapi", schema(example = "2027-06-30"))]
    pub expiry_date: Option<NaiveDate>,
    /// Variation signée non nulle en millièmes (`+5000` = +5 unités, `-2000` = -2 unités).
    #[cfg_attr(feature = "openapi", schema(example = -1000))]
    pub quantity_delta_millis: i64,
    /// Motif obligatoire (`>= 5` car. — `RG-17`).
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Correction suite contrôle physique rayon ciment")
    )]
    pub reason: String,
}

/// Réponse d'une sortie casse/vol ou d'un ajustement manuel (mouvements générés + soldes).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct StockMutationResponse {
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8400-000000000001")
    )]
    pub product_id: Uuid,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub warehouse_id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "breakage"))]
    pub movement_type: String,
    #[cfg_attr(feature = "openapi", schema(example = -2000))]
    pub total_signed_quantity_millis: i64,
    #[cfg_attr(feature = "openapi", schema(example = 43000))]
    pub warehouse_balance_after_millis: i64,
    #[cfg_attr(feature = "openapi", schema(example = "ok"))]
    pub stock_status: String,
    pub movements: Vec<StockMovementDto>,
}

// =============================================================================
// 3. Consultation des niveaux (`GET /api/v1/stock/levels`) & mouvements (`GET /api/v1/stock/movements`)
// =============================================================================

/// Détail d'un lot dans un niveau de stock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct StockBatchLevelDto {
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8600-000000000001")
    )]
    pub batch_id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "LOT-2026-PEINT01"))]
    pub batch_number: String,
    #[cfg_attr(feature = "openapi", schema(example = "2027-06-30"))]
    pub expiry_date: Option<NaiveDate>,
    #[cfg_attr(feature = "openapi", schema(example = false))]
    pub is_expired: bool,
    #[cfg_attr(feature = "openapi", schema(example = 15000))]
    pub quantity_millis: i64,
}

/// Niveau de stock agrégé d'un produit dans un dépôt (`GET /api/v1/stock/levels`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct StockLevelDto {
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8400-000000000001")
    )]
    pub product_id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "SUNU-01-001"))]
    pub product_sku: String,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Ciment Portland CEM II 32.5R 50kg")
    )]
    pub product_name: String,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8200-000000000001")
    )]
    pub category_id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "bag"))]
    pub unit: String,
    #[cfg_attr(feature = "openapi", schema(example = false))]
    pub is_perishable: bool,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub warehouse_id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "MAG-BOUCOTTE"))]
    pub warehouse_code: String,
    #[cfg_attr(feature = "openapi", schema(example = "Magasin Principal Boucotte"))]
    pub warehouse_name: String,
    /// Stock total (y compris éventuels lots périmés en attente de destruction).
    #[cfg_attr(feature = "openapi", schema(example = 45000))]
    pub total_quantity_millis: i64,
    /// Stock vendable non périmé.
    #[cfg_attr(feature = "openapi", schema(example = 45000))]
    pub available_valid_quantity_millis: i64,
    /// Quantité périmée (exclue des ventes FEFO).
    #[cfg_attr(feature = "openapi", schema(example = 0))]
    pub expired_quantity_millis: i64,
    #[cfg_attr(feature = "openapi", schema(example = 10000))]
    pub min_stock_threshold_millis: i64,
    /// Statut canonique P6 (`ok`, `low`, `out_of_stock`).
    #[cfg_attr(feature = "openapi", schema(example = "ok"))]
    pub stock_status: String,
    #[cfg_attr(feature = "openapi", schema(example = 465_000))]
    pub sale_price_centimes: i64,
    /// CUMP en centimes — **omis pour le rôle `Seller`** (`RG-23`).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = 410_000))]
    pub avg_purchase_price_centimes: Option<i64>,
    /// Valeur du stock au CUMP en centimes — **omis pour le rôle `Seller`**.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = 18_450_000))]
    pub stock_value_centimes: Option<i64>,
    pub batches: Vec<StockBatchLevelDto>,
}

/// Liste des niveaux de stock par produit × dépôt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct StockLevelListResponse {
    pub items: Vec<StockLevelDto>,
    #[cfg_attr(feature = "openapi", schema(example = 1))]
    pub total: usize,
}

/// Écriture du grand livre immuable des mouvements (`GET /api/v1/stock/movements`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct StockMovementDto {
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8750-000000000001")
    )]
    pub id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "sale"))]
    pub movement_type: String,
    #[cfg_attr(feature = "openapi", schema(example = -2000))]
    pub signed_quantity_millis: i64,
    #[cfg_attr(feature = "openapi", schema(example = 43000))]
    pub balance_after_millis: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = 410_000))]
    pub unit_cost_centimes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = 465_000))]
    pub unit_price_centimes: Option<i64>,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8400-000000000001")
    )]
    pub product_id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "SUNU-01-001"))]
    pub product_sku: String,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Ciment Portland CEM II 32.5R 50kg")
    )]
    pub product_name: String,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub warehouse_id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "MAG-BOUCOTTE"))]
    pub warehouse_code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub batch_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub batch_number: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub expiry_date: Option<NaiveDate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = "Vente comptoir VNT-2026-0151"))]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = "sale"))]
    pub reference_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8700-000000000001")
    )]
    pub reference_id: Option<Uuid>,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8000-000000000003")
    )]
    pub user_id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-14T11:20:00Z"))]
    pub occurred_at: DateTime<Utc>,
}

/// Page paginée par curseur keyset des mouvements de stock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct StockMovementListResponse {
    pub items: Vec<StockMovementDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = "ZXhhbXBsZV9tdnRfY3Vyc29y"))]
    pub next_cursor: Option<String>,
    #[cfg_attr(feature = "openapi", schema(example = true))]
    pub has_more: bool,
    #[cfg_attr(feature = "openapi", schema(example = 25))]
    pub limit: i64,
}

// =============================================================================
// 4. Transferts inter-dépôts (`POST/GET /api/v1/transfers`)
// =============================================================================

/// Ligne demandée lors de la création d'un transfert inter-dépôts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TransferLineInput {
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8400-000000000001")
    )]
    pub product_id: Uuid,
    /// Lot spécifique optionnel ; si absent sur un produit périssable, allocation FEFO automatique.
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub batch_id: Option<Uuid>,
    #[cfg_attr(feature = "openapi", schema(example = 5000))]
    pub quantity_millis: i64,
}

/// Requête de création d'un transfert (`POST /api/v1/transfers`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CreateTransferRequest {
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8100-000000000002")
    )]
    pub source_warehouse_id: Uuid,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub destination_warehouse_id: Uuid,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Réapprovisionnement comptoir Boucotte depuis Entrepôt Tilène")
    )]
    pub notes: Option<String>,
    pub lines: Vec<TransferLineInput>,
}

/// Requête de réception d'un transfert (`POST /api/v1/transfers/{id}/receive`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ReceiveTransferRequest {
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Colis réceptionné au complet au magasin Boucotte")
    )]
    pub notes: Option<String>,
}

/// Requête d'annulation d'un transfert en transit (`POST /api/v1/transfers/{id}/cancel`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CancelTransferRequest {
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Erreur de destination lors de la préparation")
    )]
    pub reason: String,
}

/// Ligne persistée d'un transfert (conserve `batch_id` et sa date de péremption).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TransferLineDto {
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8910-000000000001")
    )]
    pub id: Uuid,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8400-000000000001")
    )]
    pub product_id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "SUNU-01-001"))]
    pub product_sku: String,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Ciment Portland CEM II 32.5R 50kg")
    )]
    pub product_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub batch_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub batch_number: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub expiry_date: Option<NaiveDate>,
    #[cfg_attr(feature = "openapi", schema(example = 5000))]
    pub quantity_millis: i64,
}

/// Représentation complète d'un transfert inter-dépôts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TransferDto {
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8900-000000000002")
    )]
    pub id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "TRF-2026-0002"))]
    pub reference: String,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8100-000000000002")
    )]
    pub source_warehouse_id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "ENT-TILENE"))]
    pub source_warehouse_code: String,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub destination_warehouse_id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "MAG-BOUCOTTE"))]
    pub destination_warehouse_code: String,
    #[cfg_attr(feature = "openapi", schema(example = "in_transit"))]
    pub status: String,
    #[cfg_attr(feature = "openapi", schema(example = 1))]
    pub version: i64,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8000-000000000002")
    )]
    pub requested_by: Uuid,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub received_by: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub cancelled_by: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = "Réapprovisionnement Boucotte"))]
    pub notes: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub cancellation_reason: Option<String>,
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-14T09:00:00Z"))]
    pub shipped_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub received_at: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub cancelled_at: Option<DateTime<Utc>>,
    pub lines: Vec<TransferLineDto>,
}

/// Liste des transferts inter-dépôts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TransferListResponse {
    pub items: Vec<TransferDto>,
    #[cfg_attr(feature = "openapi", schema(example = 1))]
    pub total: usize,
}

// =============================================================================
// 5. Inventaires physiques (`POST/PUT/GET /api/v1/inventories`)
// =============================================================================

/// Requête d'ouverture d'une session d'inventaire (`POST /api/v1/inventories`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CreateInventorySessionRequest {
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub warehouse_id: Uuid,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Inventaire mensuel décembre 2026 — Boucotte")
    )]
    pub notes: Option<String>,
}

/// Ligne de comptage physique soumise sur `PUT /api/v1/inventories/{id}/counts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct InventoryCountLineInput {
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8400-000000000001")
    )]
    pub product_id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub batch_id: Option<Uuid>,
    /// Requis uniquement si ajout d'un lot périssable absent en base.
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub batch_number: Option<String>,
    /// Requis avec `batch_number` pour un produit périssable.
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub expiry_date: Option<NaiveDate>,
    /// Quantité physiquement comptée en millièmes (`>= 0`).
    #[cfg_attr(feature = "openapi", schema(example = 18000))]
    pub counted_quantity_millis: i64,
    #[cfg_attr(feature = "openapi", schema(example = "Écart compté rayon maçonnerie"))]
    pub reason: Option<String>,
}

/// Requête d'enregistrement des comptages (`PUT /api/v1/inventories/{id}/counts`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct RecordInventoryCountsRequest {
    pub lines: Vec<InventoryCountLineInput>,
}

/// Requête de validation d'une session d'inventaire (`POST /api/v1/inventories/{id}/validate`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ValidateInventoryRequest {
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Comptages vérifiés et validés par le gestionnaire")
    )]
    pub notes: Option<String>,
}

/// Requête d'annulation d'une session d'inventaire (`POST /api/v1/inventories/{id}/cancel`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CancelInventoryRequest {
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Session ouverte sur le mauvais dépôt")
    )]
    pub reason: String,
}

/// Ligne détaillée d'une session d'inventaire avec écart valorisé au CUMP.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct InventoryCountLineDto {
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8950-000000000001")
    )]
    pub id: Uuid,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8400-000000000001")
    )]
    pub product_id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "SUNU-01-001"))]
    pub product_sku: String,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Ciment Portland CEM II 32.5R 50kg")
    )]
    pub product_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub batch_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub batch_number: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub expiry_date: Option<NaiveDate>,
    #[cfg_attr(feature = "openapi", schema(example = 20000))]
    pub theoretical_quantity_millis: i64,
    #[cfg_attr(feature = "openapi", schema(example = 18000))]
    pub counted_quantity_millis: i64,
    #[cfg_attr(feature = "openapi", schema(example = -2000))]
    pub variance_quantity_millis: i64,
    #[cfg_attr(feature = "openapi", schema(example = 410_000))]
    pub unit_cost_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = -820_000))]
    pub variance_value_centimes: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = "2 sacs endommagés"))]
    pub reason: Option<String>,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8000-000000000002")
    )]
    pub counted_by: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-14T10:00:00Z"))]
    pub counted_at: DateTime<Utc>,
}

/// Détail complet d'une session d'inventaire (`GET /api/v1/inventories/{id}` — écarts valorisés).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct InventorySessionDto {
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8940-000000000001")
    )]
    pub id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "INV-2026-0001"))]
    pub reference: String,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub warehouse_id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "MAG-BOUCOTTE"))]
    pub warehouse_code: String,
    #[cfg_attr(feature = "openapi", schema(example = "Magasin Principal Boucotte"))]
    pub warehouse_name: String,
    #[cfg_attr(feature = "openapi", schema(example = "open"))]
    pub status: String,
    #[cfg_attr(feature = "openapi", schema(example = 1))]
    pub version: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Inventaire mensuel décembre 2026")
    )]
    pub notes: Option<String>,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8000-000000000002")
    )]
    pub opened_by: Uuid,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub validated_by: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub cancelled_by: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub cancellation_reason: Option<String>,
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-14T09:00:00Z"))]
    pub opened_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub validated_at: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub cancelled_at: Option<DateTime<Utc>>,
    /// Somme algébrique de tous les écarts valorisés au CUMP en centimes FCFA.
    #[cfg_attr(feature = "openapi", schema(example = -820_000))]
    pub total_variance_value_centimes: i64,
    pub lines: Vec<InventoryCountLineDto>,
}

/// Paramètres de requête de `GET /api/v1/stock/levels`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::IntoParams))]
#[cfg_attr(feature = "openapi", into_params(parameter_in = Query))]
pub struct StockLevelsQueryParams {
    /// Filtre par produit spécifique.
    #[cfg_attr(
        feature = "openapi",
        param(example = "01930000-0000-7000-8400-000000000001")
    )]
    pub product_id: Option<Uuid>,
    /// Filtre par dépôt (pour un Vendeur, doit appartenir à ses dépôts affectés sous peine de `403`).
    #[cfg_attr(
        feature = "openapi",
        param(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub warehouse_id: Option<Uuid>,
    /// Filtre par famille ou sous-famille (inclut automatiquement les sous-catégories).
    #[cfg_attr(
        feature = "openapi",
        param(example = "01930000-0000-7000-8200-000000000001")
    )]
    pub category_id: Option<Uuid>,
    /// Filtre par statut canonique de stock (`ok`, `low`, `out_of_stock`).
    #[cfg_attr(feature = "openapi", param(example = "low"))]
    pub status: Option<String>,
}

/// Paramètres de requête de `GET /api/v1/stock/movements`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::IntoParams))]
#[cfg_attr(feature = "openapi", into_params(parameter_in = Query))]
pub struct StockMovementsQueryParams {
    /// Filtre par type de mouvement (`reception`, `sale`, `breakage`, `theft`, `adjustment`, `transfer_in`, `transfer_out`, `customer_return`).
    #[cfg_attr(feature = "openapi", param(example = "sale"))]
    pub movement_type: Option<String>,
    /// Filtre par produit.
    #[cfg_attr(
        feature = "openapi",
        param(example = "01930000-0000-7000-8400-000000000001")
    )]
    pub product_id: Option<Uuid>,
    /// Filtre par dépôt.
    #[cfg_attr(
        feature = "openapi",
        param(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub warehouse_id: Option<Uuid>,
    /// Filtre par utilisateur acteur.
    #[cfg_attr(
        feature = "openapi",
        param(example = "01930000-0000-7000-8000-000000000003")
    )]
    pub user_id: Option<Uuid>,
    /// Borne inférieure UTC sur `occurred_at` (ISO 8601).
    #[cfg_attr(feature = "openapi", param(example = "2026-12-01T00:00:00Z"))]
    pub from: Option<DateTime<Utc>>,
    /// Borne supérieure UTC sur `occurred_at` (ISO 8601).
    #[cfg_attr(feature = "openapi", param(example = "2026-12-14T23:59:59Z"))]
    pub to: Option<DateTime<Utc>>,
    /// Taille de page (`1..=100`, défaut `25`).
    #[cfg_attr(feature = "openapi", param(example = 25))]
    pub limit: Option<u32>,
    /// Curseur keyset opaque issu de `next_cursor`.
    #[cfg_attr(feature = "openapi", param(example = "ZXhhbXBsZV9tdnRfY3Vyc29y"))]
    pub cursor: Option<String>,
}

/// Paramètres de requête de `GET /api/v1/transfers`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::IntoParams))]
#[cfg_attr(feature = "openapi", into_params(parameter_in = Query))]
pub struct TransfersQueryParams {
    /// Filtre par statut (`in_transit`, `received`, `cancelled`).
    #[cfg_attr(feature = "openapi", param(example = "in_transit"))]
    pub status: Option<String>,
    /// Filtre par dépôt (source ou destination).
    #[cfg_attr(
        feature = "openapi",
        param(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub warehouse_id: Option<Uuid>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stock_level_dto_omits_cump_and_value_when_none() -> Result<(), serde_json::Error> {
        let dto = StockLevelDto {
            product_id: Uuid::nil(),
            product_sku: "SUNU-01-001".to_owned(),
            product_name: "Ciment".to_owned(),
            category_id: Uuid::nil(),
            unit: "bag".to_owned(),
            is_perishable: false,
            warehouse_id: Uuid::nil(),
            warehouse_code: "MAG-BOUCOTTE".to_owned(),
            warehouse_name: "Magasin Boucotte".to_owned(),
            total_quantity_millis: 10_000,
            available_valid_quantity_millis: 10_000,
            expired_quantity_millis: 0,
            min_stock_threshold_millis: 5_000,
            stock_status: "ok".to_owned(),
            sale_price_centimes: 465_000,
            avg_purchase_price_centimes: None,
            stock_value_centimes: None,
            batches: vec![],
        };
        let json = serde_json::to_string(&dto)?;
        assert!(!json.contains("avg_purchase_price_centimes"));
        assert!(!json.contains("stock_value_centimes"));
        Ok(())
    }
}
