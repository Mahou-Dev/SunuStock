//! Contrats DTO partagés du sous-domaine **Analytique, Tableaux de bord & Prévisions**
//! (`/api/v1/analytics/*`).

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

// =============================================================================
// Valeur du stock en temps réel (AN6)
// =============================================================================

/// Valeur du stock agrégée pour un dépôt donné.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct StockValueWarehouseDto {
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub warehouse_id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "MAG-BOUCOTTE"))]
    pub warehouse_code: String,
    #[cfg_attr(feature = "openapi", schema(example = "Magasin Principal Boucotte"))]
    pub warehouse_name: String,
    /// Stock vendable valorisé au CUMP HT (hors lots périmés `expiry_date < aujourd'hui Dakar`).
    #[cfg_attr(feature = "openapi", schema(example = 18_450_000))]
    pub sellable_stock_value_centimes: i64,
    /// Lots périmés valorisés au CUMP HT (distinct du calcul de seuil d'alerte P10).
    #[cfg_attr(feature = "openapi", schema(example = 0))]
    pub expired_stock_value_centimes: i64,
    /// Stock physique total valorisé au CUMP HT (`== SUM(stock_levels.quantity * CUMP)`).
    #[cfg_attr(feature = "openapi", schema(example = 18_450_000))]
    pub total_physical_stock_value_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 45000))]
    pub sellable_quantity_millis: i64,
    #[cfg_attr(feature = "openapi", schema(example = 0))]
    pub expired_quantity_millis: i64,
    #[cfg_attr(feature = "openapi", schema(example = 45000))]
    pub total_physical_quantity_millis: i64,
    #[cfg_attr(feature = "openapi", schema(example = 12))]
    pub product_count: i64,
}

/// Valeur du stock agrégée pour une catégorie donnée.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct StockValueCategoryDto {
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8200-000000000001")
    )]
    pub category_id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "Ciments & Mortiers"))]
    pub category_name: String,
    #[cfg_attr(feature = "openapi", schema(example = 18_450_000))]
    pub sellable_stock_value_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 0))]
    pub expired_stock_value_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 18_450_000))]
    pub total_physical_stock_value_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 45000))]
    pub total_physical_quantity_millis: i64,
    #[cfg_attr(feature = "openapi", schema(example = 4))]
    pub product_count: i64,
}

/// Valorisation du stock en temps réel au CUMP (`GET /api/v1/analytics/stock-value`).
///
/// Expose explicitement les trois grandeurs (amendement `AN6`) pour éviter toute confusion
/// entre la valorisation **vendable** (lots périmés exclus) et le seuil d'alerte de stock bas
/// du sous-domaine P10 (basé sur la quantité physique totale `total_physical_quantity_millis`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct StockValueResponse {
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-14"))]
    pub as_of_dakar_date: NaiveDate,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub warehouse_id: Option<Uuid>,
    #[cfg_attr(feature = "openapi", schema(example = 18_450_000))]
    pub sellable_stock_value_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 0))]
    pub expired_stock_value_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 18_450_000))]
    pub total_physical_stock_value_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 45000))]
    pub sellable_quantity_millis: i64,
    #[cfg_attr(feature = "openapi", schema(example = 0))]
    pub expired_quantity_millis: i64,
    #[cfg_attr(feature = "openapi", schema(example = 45000))]
    pub total_physical_quantity_millis: i64,
    #[cfg_attr(feature = "openapi", schema(example = 3))]
    pub low_stock_products_count: i64,
    #[cfg_attr(feature = "openapi", schema(example = 1))]
    pub out_of_stock_products_count: i64,
    pub by_warehouse: Vec<StockValueWarehouseDto>,
    pub by_category: Vec<StockValueCategoryDto>,
}

// =============================================================================
// Top produits vendus
// =============================================================================

/// Ligne du classement des meilleurs produits vendus.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TopProductItemDto {
    #[cfg_attr(feature = "openapi", schema(example = 1))]
    pub rank: usize,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8400-000000000001")
    )]
    pub product_id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "SUNU-01-001"))]
    pub sku: String,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Ciment Portland CEM II 32.5R 50kg")
    )]
    pub product_name: String,
    #[cfg_attr(feature = "openapi", schema(example = "Ciments & Mortiers"))]
    pub category_name: String,
    #[cfg_attr(feature = "openapi", schema(example = 120_000))]
    pub net_quantity_millis: i64,
    #[cfg_attr(feature = "openapi", schema(example = 55_800_000))]
    pub net_revenue_ttc_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 47_288_136))]
    pub net_revenue_ht_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 8_088_136))]
    pub margin_ht_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 18))]
    pub sale_count: i64,
    #[cfg_attr(feature = "openapi", schema(example = 0))]
    pub return_count: i64,
    #[cfg_attr(feature = "openapi", schema(example = 95_000))]
    pub previous_net_quantity_millis: i64,
    #[cfg_attr(feature = "openapi", schema(example = 44_175_000))]
    pub previous_net_revenue_ttc_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 37_436_441))]
    pub previous_net_revenue_ht_centimes: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = 2632))]
    pub quantity_variation_bps: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = 2632))]
    pub revenue_variation_bps: Option<i64>,
}

/// Top N produits vendus (`GET /api/v1/analytics/top-products`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TopProductsResponse {
    #[cfg_attr(feature = "openapi", schema(example = "2026-11-15"))]
    pub from: NaiveDate,
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-14"))]
    pub to: NaiveDate,
    #[cfg_attr(feature = "openapi", schema(example = "2026-10-16"))]
    pub previous_from: NaiveDate,
    #[cfg_attr(feature = "openapi", schema(example = "2026-11-14"))]
    pub previous_to: NaiveDate,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub warehouse_id: Option<Uuid>,
    #[cfg_attr(feature = "openapi", schema(example = "revenue"))]
    pub sort_by: String,
    #[cfg_attr(feature = "openapi", schema(example = 10))]
    pub limit: usize,
    pub items: Vec<TopProductItemDto>,
}

// =============================================================================
// Série temporelle de chiffre d'affaires (complète avec zéros)
// =============================================================================

/// Point journalier ou mensuel du chiffre d'affaires (`Africa/Dakar`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SalesSeriesPointDto {
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-14"))]
    pub period_date: NaiveDate,
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-14"))]
    pub label: String,
    #[cfg_attr(feature = "openapi", schema(example = 18_500_000))]
    pub gross_sales_ttc_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 0))]
    pub returns_deducted_ttc_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 18_500_000))]
    pub revenue_ttc_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 15_677_966))]
    pub revenue_ht_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 2_822_034))]
    pub vat_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 9))]
    pub sale_count: i64,
    #[cfg_attr(feature = "openapi", schema(example = 0))]
    pub return_count: i64,
}

/// Chiffre d'affaires journalier / mensuel (`GET /api/v1/analytics/sales`).
///
/// Pour le rôle **Vendeur** (`OwnSalesSummaryRead`, amendement `AN5`), `scope` vaut
/// `"seller_own"` et seules ses propres ventes validées sur ses dépôts autorisés
/// sont agrégées, sans aucune donnée de marge, de CUMP, de stock ni de commande fournisseur.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SalesAnalyticsResponse {
    #[cfg_attr(feature = "openapi", schema(example = "global"))]
    pub scope: String,
    #[cfg_attr(feature = "openapi", schema(example = "2026-11-15"))]
    pub from: NaiveDate,
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-14"))]
    pub to: NaiveDate,
    #[cfg_attr(feature = "openapi", schema(example = "daily"))]
    pub granularity: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub warehouse_id: Option<Uuid>,
    #[cfg_attr(feature = "openapi", schema(example = 485_000_000))]
    pub gross_sales_ttc_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 5_000_000))]
    pub returns_deducted_ttc_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 480_000_000))]
    pub total_revenue_ttc_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 406_779_661))]
    pub total_revenue_ht_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 73_220_339))]
    pub total_vat_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 142))]
    pub sale_count: i64,
    #[cfg_attr(feature = "openapi", schema(example = 2))]
    pub return_count: i64,
    #[cfg_attr(feature = "openapi", schema(example = 16_000_000))]
    pub mean_bucket_revenue_ttc_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 14_500_000))]
    pub median_bucket_revenue_ttc_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 29_800_000))]
    pub max_bucket_revenue_ttc_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 0))]
    pub min_bucket_revenue_ttc_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 27))]
    pub active_buckets: usize,
    #[cfg_attr(feature = "openapi", schema(example = 30))]
    pub total_buckets: usize,
    pub series: Vec<SalesSeriesPointDto>,
}

// =============================================================================
// Marge brute HT (AN4)
// =============================================================================

/// Point temporel de marge brute HT.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct MarginSeriesPointDto {
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-14"))]
    pub period_date: NaiveDate,
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-14"))]
    pub label: String,
    #[cfg_attr(feature = "openapi", schema(example = 18_500_000))]
    pub revenue_ttc_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 15_677_966))]
    pub revenue_ht_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 2_822_034))]
    pub vat_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 12_900_000))]
    pub cogs_ht_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 2_777_966))]
    pub margin_ht_centimes: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = 1772))]
    pub margin_rate_bps: Option<i64>,
    #[cfg_attr(feature = "openapi", schema(example = 0))]
    pub lines_without_cost_snapshot: i64,
}

/// Marge brute HT agrégée par catégorie de produit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CategoryMarginDto {
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8200-000000000001")
    )]
    pub category_id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "Ciments & Mortiers"))]
    pub category_name: String,
    #[cfg_attr(feature = "openapi", schema(example = 55_800_000))]
    pub revenue_ttc_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 47_288_136))]
    pub revenue_ht_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 39_200_000))]
    pub cogs_ht_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 8_088_136))]
    pub margin_ht_centimes: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = 1710))]
    pub margin_rate_bps: Option<i64>,
}

/// Analyse de la marge brute HT (`GET /api/v1/analytics/margin`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct MarginAnalyticsResponse {
    #[cfg_attr(feature = "openapi", schema(example = "2026-11-15"))]
    pub from: NaiveDate,
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-14"))]
    pub to: NaiveDate,
    #[cfg_attr(feature = "openapi", schema(example = "daily"))]
    pub granularity: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub warehouse_id: Option<Uuid>,
    #[cfg_attr(feature = "openapi", schema(example = 480_000_000))]
    pub total_revenue_ttc_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 406_779_661))]
    pub total_revenue_ht_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 73_220_339))]
    pub total_vat_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 324_779_661))]
    pub total_cogs_ht_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 82_000_000))]
    pub total_margin_ht_centimes: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = 2016))]
    pub margin_rate_bps: Option<i64>,
    #[cfg_attr(feature = "openapi", schema(example = 0))]
    pub lines_without_cost_snapshot: i64,
    pub series: Vec<MarginSeriesPointDto>,
    pub by_category: Vec<CategoryMarginDto>,
}

// =============================================================================
// Tendances & Moyennes mobiles MA7 / MA30
// =============================================================================

/// Point journalier avec moyennes mobiles `MA7` et `MA30`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TrendPointDto {
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-14"))]
    pub date: NaiveDate,
    #[cfg_attr(feature = "openapi", schema(example = 18_500_000))]
    pub revenue_ttc_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 15_677_966))]
    pub revenue_ht_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 9))]
    pub sale_count: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = 16_420_000))]
    pub ma7_ttc_centimes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = 15_900_000))]
    pub ma30_ttc_centimes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = 13_915_254))]
    pub ma7_ht_centimes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = 13_474_576))]
    pub ma30_ht_centimes: Option<i64>,
}

/// Tendances des ventes avec `MA7` et `MA30` (`GET /api/v1/analytics/trends`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SalesTrendsResponse {
    #[cfg_attr(feature = "openapi", schema(example = "2026-11-15"))]
    pub from: NaiveDate,
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-14"))]
    pub to: NaiveDate,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub warehouse_id: Option<Uuid>,
    #[cfg_attr(feature = "openapi", schema(example = 480_000_000))]
    pub total_revenue_ttc_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 406_779_661))]
    pub total_revenue_ht_centimes: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = 16_420_000))]
    pub latest_ma7_ttc_centimes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = 15_900_000))]
    pub latest_ma30_ttc_centimes: Option<i64>,
    pub series: Vec<TrendPointDto>,
}

// =============================================================================
// Produits dormants / sans rotation
// =============================================================================

/// Produit actif ayant du stock mais aucune vente récente sur la fenêtre choisie.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct DormantProductItemDto {
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8400-000000000045")
    )]
    pub product_id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "SUNU-09-005"))]
    pub sku: String,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Peinture acrylique blanche 15L")
    )]
    pub product_name: String,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8200-000000000004")
    )]
    pub category_id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "Peintures & Enduits"))]
    pub category_name: String,
    #[cfg_attr(feature = "openapi", schema(example = 14000))]
    pub stock_quantity_millis: i64,
    #[cfg_attr(feature = "openapi", schema(example = 25_900_000))]
    pub stock_value_centimes: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = "2026-10-20T16:10:00Z"))]
    pub last_sale_at: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = 55))]
    pub days_since_last_sale: Option<i64>,
}

/// Liste des produits dormants (`GET /api/v1/analytics/dormant-products`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct DormantProductsResponse {
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-14"))]
    pub as_of_dakar_date: NaiveDate,
    #[cfg_attr(feature = "openapi", schema(example = 30))]
    pub threshold_days: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub warehouse_id: Option<Uuid>,
    #[cfg_attr(feature = "openapi", schema(example = 1))]
    pub total_dormant_products: usize,
    #[cfg_attr(feature = "openapi", schema(example = 14000))]
    pub total_dormant_quantity_millis: i64,
    #[cfg_attr(feature = "openapi", schema(example = 25_900_000))]
    pub total_dormant_value_centimes: i64,
    pub items: Vec<DormantProductItemDto>,
}

// =============================================================================
// Prévision de réapprovisionnement (AN1 + amendement 9)
// =============================================================================

/// Suggestion de réapprovisionnement calculée par produit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ReorderForecastItemDto {
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8400-000000000001")
    )]
    pub product_id: Uuid,
    #[cfg_attr(feature = "openapi", schema(example = "SUNU-01-001"))]
    pub sku: String,
    #[cfg_attr(
        feature = "openapi",
        schema(example = "Ciment Portland CEM II 32.5R 50kg")
    )]
    pub product_name: String,
    #[cfg_attr(feature = "openapi", schema(example = "Ciments & Mortiers"))]
    pub category_name: String,
    #[cfg_attr(feature = "openapi", schema(example = false))]
    pub allow_fractional: bool,
    #[cfg_attr(feature = "openapi", schema(example = 8000))]
    pub current_stock_millis: i64,
    #[cfg_attr(feature = "openapi", schema(example = 10000))]
    pub min_stock_threshold_millis: i64,
    #[cfg_attr(feature = "openapi", schema(example = 0))]
    pub in_order_quantity_millis: i64,
    #[cfg_attr(feature = "openapi", schema(example = 8000))]
    pub projected_stock_millis: i64,
    #[cfg_attr(feature = "openapi", schema(example = 28))]
    pub active_days: usize,
    #[cfg_attr(feature = "openapi", schema(example = 2))]
    pub excluded_stockout_days: usize,
    #[cfg_attr(feature = "openapi", schema(example = 4000))]
    pub avg_daily_consumption_millis: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = 2))]
    pub days_of_stock_remaining: Option<i64>,
    #[cfg_attr(feature = "openapi", schema(example = 48000))]
    pub target_stock_millis: i64,
    #[cfg_attr(feature = "openapi", schema(example = 40000))]
    pub suggested_order_quantity_millis: i64,
    #[cfg_attr(feature = "openapi", schema(example = "critical"))]
    pub priority: String,
    #[cfg_attr(feature = "openapi", schema(example = 5))]
    pub lead_time_days: i16,
    #[cfg_attr(feature = "openapi", schema(example = "supplier_default"))]
    pub lead_time_source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "openapi",
        schema(example = "01930000-0000-7000-8300-000000000001")
    )]
    pub last_supplier_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = "Cimenterie Exemple Sénégal SA"))]
    pub last_supplier_name: Option<String>,
    #[cfg_attr(feature = "openapi", schema(example = 410_000))]
    pub suggested_unit_cost_centimes: i64,
    /// Route frontend/API de pré-remplissage manuel d'un brouillon de BC (aucune création auto).
    #[cfg_attr(
        feature = "openapi",
        schema(
            example = "/api/v1/purchase-orders?prefill_product_id=01930000-0000-7000-8400-000000000001"
        )
    )]
    pub prefill_purchase_order_endpoint: String,
}

/// Prévisions de réapprovisionnement (`GET /api/v1/analytics/reorder-forecast`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ReorderForecastResponse {
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-14"))]
    pub as_of_dakar_date: NaiveDate,
    #[cfg_attr(feature = "openapi", schema(example = 30))]
    pub window_days: i64,
    #[cfg_attr(feature = "openapi", schema(example = 7))]
    pub safety_days: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub warehouse_id: Option<Uuid>,
    #[cfg_attr(feature = "openapi", schema(example = true))]
    pub only_needed: bool,
    #[cfg_attr(feature = "openapi", schema(example = 1))]
    pub total_items: usize,
    #[cfg_attr(feature = "openapi", schema(example = 1))]
    pub critical_count: usize,
    #[cfg_attr(feature = "openapi", schema(example = 0))]
    pub high_count: usize,
    #[cfg_attr(feature = "openapi", schema(example = 0))]
    pub medium_count: usize,
    pub items: Vec<ReorderForecastItemDto>,
}

// =============================================================================
// Tableau de bord résumé KPI (AN5 : filtrage RBAC strict Vendeur vs Admin/Gestionnaire)
// =============================================================================

/// Vue synthétique du tableau de bord (`GET /api/v1/analytics/summary`).
///
/// Pour le rôle **Vendeur** (`OwnSalesSummaryRead`), seuls les indicateurs de ses propres
/// ventes sur ses dépôts autorisés sont présents (`scope = "seller_own"`) ; tous les champs
/// sensibles (marge, CUMP, valeur de stock, alertes de rupture, commandes fournisseur) restent
/// strictement absents du JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AnalyticsSummaryResponse {
    #[cfg_attr(feature = "openapi", schema(example = "global"))]
    pub scope: String,
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-14"))]
    pub as_of_dakar_date: NaiveDate,
    #[cfg_attr(feature = "openapi", schema(example = "2026-11-15"))]
    pub from: NaiveDate,
    #[cfg_attr(feature = "openapi", schema(example = "2026-12-14"))]
    pub to: NaiveDate,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = json!(null)))]
    pub warehouse_id: Option<Uuid>,
    #[cfg_attr(feature = "openapi", schema(example = 18_500_000))]
    pub today_revenue_ttc_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 9))]
    pub today_sale_count: i64,
    #[cfg_attr(feature = "openapi", schema(example = 480_000_000))]
    pub period_revenue_ttc_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 142))]
    pub period_sale_count: i64,
    #[cfg_attr(feature = "openapi", schema(example = 2))]
    pub period_return_count: i64,
    #[cfg_attr(feature = "openapi", schema(example = 5_000_000))]
    pub period_returns_deducted_ttc_centimes: i64,
    #[cfg_attr(feature = "openapi", schema(example = 420_000_000))]
    pub previous_period_revenue_ttc_centimes: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = 1429))]
    pub revenue_variation_bps: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = 15_677_966))]
    pub today_revenue_ht_centimes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = 406_779_661))]
    pub period_revenue_ht_centimes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = 82_000_000))]
    pub period_margin_ht_centimes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = 2016))]
    pub period_margin_rate_bps: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = 18_450_000))]
    pub sellable_stock_value_centimes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = 0))]
    pub expired_stock_value_centimes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = 18_450_000))]
    pub total_physical_stock_value_centimes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = 3))]
    pub low_stock_products_count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = 1))]
    pub out_of_stock_products_count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = 4))]
    pub open_alerts_count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = 2))]
    pub dormant_products_count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = 3))]
    pub reorder_alerts_count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(example = 2))]
    pub pending_purchase_orders_count: Option<i64>,
}

// =============================================================================
// Paramètres Query des endpoints analytiques (/api/v1/analytics/*)
// =============================================================================

/// Paramètres de `GET /api/v1/analytics/stock-value`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::IntoParams))]
#[cfg_attr(feature = "openapi", into_params(parameter_in = Query))]
pub struct StockValueQueryParams {
    /// Filtre optionnel sur un dépôt unique (UUID).
    #[cfg_attr(
        feature = "openapi",
        param(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub warehouse_id: Option<Uuid>,
    /// Format de réponse (`json` par défaut, ou `csv` streaming).
    #[cfg_attr(feature = "openapi", param(example = "json"))]
    pub format: Option<String>,
}

/// Paramètres de `GET /api/v1/analytics/top-products`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::IntoParams))]
#[cfg_attr(feature = "openapi", into_params(parameter_in = Query))]
pub struct TopProductsQueryParams {
    /// Date de début incluse (`YYYY-MM-DD`, fuseau `Africa/Dakar`). Défaut : `to - 29 jours`.
    #[cfg_attr(feature = "openapi", param(example = "2026-11-15"))]
    pub from: Option<NaiveDate>,
    /// Date de fin incluse (`YYYY-MM-DD`, fuseau `Africa/Dakar`). Défaut : aujourd'hui.
    #[cfg_attr(feature = "openapi", param(example = "2026-12-14"))]
    pub to: Option<NaiveDate>,
    /// Filtre optionnel par dépôt (UUID).
    #[cfg_attr(
        feature = "openapi",
        param(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub warehouse_id: Option<Uuid>,
    /// Critère de classement (`revenue` par défaut, ou `quantity`).
    #[cfg_attr(feature = "openapi", param(example = "revenue"))]
    pub sort_by: Option<String>,
    /// Nombre d'éléments (`1..=50`, défaut `10`).
    #[cfg_attr(feature = "openapi", param(example = 10))]
    pub limit: Option<usize>,
    /// Format de réponse (`json` ou `csv`).
    #[cfg_attr(feature = "openapi", param(example = "json"))]
    pub format: Option<String>,
}

/// Paramètres de `GET /api/v1/analytics/sales`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::IntoParams))]
#[cfg_attr(feature = "openapi", into_params(parameter_in = Query))]
pub struct SalesQueryParams {
    #[cfg_attr(feature = "openapi", param(example = "2026-11-15"))]
    pub from: Option<NaiveDate>,
    #[cfg_attr(feature = "openapi", param(example = "2026-12-14"))]
    pub to: Option<NaiveDate>,
    /// Granularité temporelle (`daily` par défaut, ou `monthly`).
    #[cfg_attr(feature = "openapi", param(example = "daily"))]
    pub granularity: Option<String>,
    #[cfg_attr(
        feature = "openapi",
        param(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub warehouse_id: Option<Uuid>,
    #[cfg_attr(feature = "openapi", param(example = "json"))]
    pub format: Option<String>,
}

/// Paramètres de `GET /api/v1/analytics/margin`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::IntoParams))]
#[cfg_attr(feature = "openapi", into_params(parameter_in = Query))]
pub struct MarginQueryParams {
    #[cfg_attr(feature = "openapi", param(example = "2026-11-15"))]
    pub from: Option<NaiveDate>,
    #[cfg_attr(feature = "openapi", param(example = "2026-12-14"))]
    pub to: Option<NaiveDate>,
    /// Granularité temporelle (`daily` par défaut, ou `monthly`).
    #[cfg_attr(feature = "openapi", param(example = "daily"))]
    pub granularity: Option<String>,
    #[cfg_attr(
        feature = "openapi",
        param(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub warehouse_id: Option<Uuid>,
    #[cfg_attr(feature = "openapi", param(example = "json"))]
    pub format: Option<String>,
}

/// Paramètres de `GET /api/v1/analytics/trends`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::IntoParams))]
#[cfg_attr(feature = "openapi", into_params(parameter_in = Query))]
pub struct TrendsQueryParams {
    #[cfg_attr(feature = "openapi", param(example = "2026-11-15"))]
    pub from: Option<NaiveDate>,
    #[cfg_attr(feature = "openapi", param(example = "2026-12-14"))]
    pub to: Option<NaiveDate>,
    #[cfg_attr(
        feature = "openapi",
        param(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub warehouse_id: Option<Uuid>,
    #[cfg_attr(feature = "openapi", param(example = "json"))]
    pub format: Option<String>,
}

/// Paramètres de `GET /api/v1/analytics/dormant-products`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::IntoParams))]
#[cfg_attr(feature = "openapi", into_params(parameter_in = Query))]
pub struct DormantQueryParams {
    /// Nombre de jours sans vente (`1..=365`, défaut `30`).
    #[cfg_attr(feature = "openapi", param(example = 30))]
    pub days: Option<i64>,
    #[cfg_attr(
        feature = "openapi",
        param(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub warehouse_id: Option<Uuid>,
    #[cfg_attr(feature = "openapi", param(example = "json"))]
    pub format: Option<String>,
}

/// Paramètres de `GET /api/v1/analytics/reorder-forecast`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::IntoParams))]
#[cfg_attr(feature = "openapi", into_params(parameter_in = Query))]
pub struct ReorderForecastQueryParams {
    /// Fenêtre de calcul `CMD` en jours (`1..=180`, défaut `30`).
    #[cfg_attr(feature = "openapi", param(example = 30))]
    pub window_days: Option<i64>,
    /// Stock de sécurité en jours (`0..=90`, défaut `7`).
    #[cfg_attr(feature = "openapi", param(example = 7))]
    pub safety_days: Option<u16>,
    #[cfg_attr(
        feature = "openapi",
        param(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub warehouse_id: Option<Uuid>,
    /// Ne retourner que les produits avec quantité suggérée > 0 (défaut `true`).
    #[cfg_attr(feature = "openapi", param(example = true))]
    pub only_needed: Option<bool>,
    #[cfg_attr(feature = "openapi", param(example = "json"))]
    pub format: Option<String>,
}

/// Paramètres de `GET /api/v1/analytics/summary`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::IntoParams))]
#[cfg_attr(feature = "openapi", into_params(parameter_in = Query))]
pub struct SummaryQueryParams {
    #[cfg_attr(feature = "openapi", param(example = "2026-11-15"))]
    pub from: Option<NaiveDate>,
    #[cfg_attr(feature = "openapi", param(example = "2026-12-14"))]
    pub to: Option<NaiveDate>,
    #[cfg_attr(
        feature = "openapi",
        param(example = "01930000-0000-7000-8100-000000000001")
    )]
    pub warehouse_id: Option<Uuid>,
    /// Seuil d'inactivité (en jours) pour le compteur de produits dormants (défaut `30`).
    #[cfg_attr(feature = "openapi", param(example = 30))]
    pub dormant_days: Option<i64>,
}

impl AnalyticsSummaryResponse {
    /// Expurge tous les champs de coût, marge, stock et commande fournisseur pour la vue **Vendeur**.
    #[must_use]
    pub fn into_seller_own_summary(self) -> Self {
        Self {
            scope: self.scope,
            as_of_dakar_date: self.as_of_dakar_date,
            from: self.from,
            to: self.to,
            warehouse_id: self.warehouse_id,
            today_revenue_ttc_centimes: self.today_revenue_ttc_centimes,
            today_sale_count: self.today_sale_count,
            period_revenue_ttc_centimes: self.period_revenue_ttc_centimes,
            period_sale_count: self.period_sale_count,
            period_return_count: self.period_return_count,
            period_returns_deducted_ttc_centimes: self.period_returns_deducted_ttc_centimes,
            previous_period_revenue_ttc_centimes: self.previous_period_revenue_ttc_centimes,
            revenue_variation_bps: self.revenue_variation_bps,
            today_revenue_ht_centimes: None,
            period_revenue_ht_centimes: None,
            period_margin_ht_centimes: None,
            period_margin_rate_bps: None,
            sellable_stock_value_centimes: None,
            expired_stock_value_centimes: None,
            total_physical_stock_value_centimes: None,
            low_stock_products_count: None,
            out_of_stock_products_count: None,
            open_alerts_count: None,
            dormant_products_count: None,
            reorder_alerts_count: None,
            pending_purchase_orders_count: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seller_summary_redaction_strips_all_cost_stock_and_po_fields() {
        let full = AnalyticsSummaryResponse {
            scope: "seller_own".to_owned(),
            as_of_dakar_date: NaiveDate::from_ymd_opt(2026, 12, 7).unwrap_or(NaiveDate::MIN),
            from: NaiveDate::from_ymd_opt(2026, 11, 8).unwrap_or(NaiveDate::MIN),
            to: NaiveDate::from_ymd_opt(2026, 12, 7).unwrap_or(NaiveDate::MIN),
            warehouse_id: None,
            today_revenue_ttc_centimes: 50_000,
            today_sale_count: 2,
            period_revenue_ttc_centimes: 500_000,
            period_sale_count: 15,
            period_return_count: 1,
            period_returns_deducted_ttc_centimes: 10_000,
            previous_period_revenue_ttc_centimes: 400_000,
            revenue_variation_bps: Some(2_500),
            today_revenue_ht_centimes: Some(42_373),
            period_revenue_ht_centimes: Some(423_729),
            period_margin_ht_centimes: Some(120_000),
            period_margin_rate_bps: Some(2_832),
            sellable_stock_value_centimes: Some(9_000_000),
            expired_stock_value_centimes: Some(100_000),
            total_physical_stock_value_centimes: Some(9_100_000),
            low_stock_products_count: Some(3),
            out_of_stock_products_count: Some(1),
            open_alerts_count: Some(4),
            dormant_products_count: Some(10),
            reorder_alerts_count: Some(5),
            pending_purchase_orders_count: Some(2),
        };

        let seller_view = full.into_seller_own_summary();
        let json = serde_json::to_string(&seller_view).unwrap_or_default();
        assert!(!json.contains("margin"));
        assert!(!json.contains("stock_value"));
        assert!(!json.contains("purchase_orders"));
        assert!(!json.contains("dormant"));
        assert!(!json.contains("reorder"));
        assert!(!json.contains("open_alerts"));
        assert!(json.contains("\"scope\":\"seller_own\""));
        assert!(json.contains("\"period_revenue_ttc_centimes\":500000"));
    }
}
