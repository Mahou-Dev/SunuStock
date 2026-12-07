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
    pub warehouse_id: Uuid,
    pub warehouse_code: String,
    pub warehouse_name: String,
    /// Stock vendable valorisé au CUMP HT (hors lots périmés `expiry_date < aujourd'hui Dakar`).
    pub sellable_stock_value_centimes: i64,
    /// Lots périmés valorisés au CUMP HT (distinct du calcul de seuil d'alerte P10).
    pub expired_stock_value_centimes: i64,
    /// Stock physique total valorisé au CUMP HT (`== SUM(stock_levels.quantity * CUMP)`).
    pub total_physical_stock_value_centimes: i64,
    pub sellable_quantity_millis: i64,
    pub expired_quantity_millis: i64,
    pub total_physical_quantity_millis: i64,
    pub product_count: i64,
}

/// Valeur du stock agrégée pour une catégorie donnée.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct StockValueCategoryDto {
    pub category_id: Uuid,
    pub category_name: String,
    pub sellable_stock_value_centimes: i64,
    pub expired_stock_value_centimes: i64,
    pub total_physical_stock_value_centimes: i64,
    pub total_physical_quantity_millis: i64,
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
    pub as_of_dakar_date: NaiveDate,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warehouse_id: Option<Uuid>,
    pub sellable_stock_value_centimes: i64,
    pub expired_stock_value_centimes: i64,
    pub total_physical_stock_value_centimes: i64,
    pub sellable_quantity_millis: i64,
    pub expired_quantity_millis: i64,
    pub total_physical_quantity_millis: i64,
    pub low_stock_products_count: i64,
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
    pub rank: usize,
    pub product_id: Uuid,
    pub sku: String,
    pub product_name: String,
    pub category_name: String,
    pub net_quantity_millis: i64,
    pub net_revenue_ttc_centimes: i64,
    pub net_revenue_ht_centimes: i64,
    pub margin_ht_centimes: i64,
    pub sale_count: i64,
    pub return_count: i64,
    pub previous_net_quantity_millis: i64,
    pub previous_net_revenue_ttc_centimes: i64,
    pub previous_net_revenue_ht_centimes: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quantity_variation_bps: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revenue_variation_bps: Option<i64>,
}

/// Top N produits vendus (`GET /api/v1/analytics/top-products`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TopProductsResponse {
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub previous_from: NaiveDate,
    pub previous_to: NaiveDate,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warehouse_id: Option<Uuid>,
    pub sort_by: String,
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
    pub period_date: NaiveDate,
    pub label: String,
    pub gross_sales_ttc_centimes: i64,
    pub returns_deducted_ttc_centimes: i64,
    pub revenue_ttc_centimes: i64,
    pub revenue_ht_centimes: i64,
    pub vat_centimes: i64,
    pub sale_count: i64,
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
    pub scope: String,
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub granularity: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warehouse_id: Option<Uuid>,
    pub gross_sales_ttc_centimes: i64,
    pub returns_deducted_ttc_centimes: i64,
    pub total_revenue_ttc_centimes: i64,
    pub total_revenue_ht_centimes: i64,
    pub total_vat_centimes: i64,
    pub sale_count: i64,
    pub return_count: i64,
    pub mean_bucket_revenue_ttc_centimes: i64,
    pub median_bucket_revenue_ttc_centimes: i64,
    pub max_bucket_revenue_ttc_centimes: i64,
    pub min_bucket_revenue_ttc_centimes: i64,
    pub active_buckets: usize,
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
    pub period_date: NaiveDate,
    pub label: String,
    pub revenue_ttc_centimes: i64,
    pub revenue_ht_centimes: i64,
    pub vat_centimes: i64,
    pub cogs_ht_centimes: i64,
    pub margin_ht_centimes: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub margin_rate_bps: Option<i64>,
    pub lines_without_cost_snapshot: i64,
}

/// Marge brute HT agrégée par catégorie de produit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CategoryMarginDto {
    pub category_id: Uuid,
    pub category_name: String,
    pub revenue_ttc_centimes: i64,
    pub revenue_ht_centimes: i64,
    pub cogs_ht_centimes: i64,
    pub margin_ht_centimes: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub margin_rate_bps: Option<i64>,
}

/// Analyse de la marge brute HT (`GET /api/v1/analytics/margin`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct MarginAnalyticsResponse {
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub granularity: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warehouse_id: Option<Uuid>,
    pub total_revenue_ttc_centimes: i64,
    pub total_revenue_ht_centimes: i64,
    pub total_vat_centimes: i64,
    pub total_cogs_ht_centimes: i64,
    pub total_margin_ht_centimes: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub margin_rate_bps: Option<i64>,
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
    pub date: NaiveDate,
    pub revenue_ttc_centimes: i64,
    pub revenue_ht_centimes: i64,
    pub sale_count: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ma7_ttc_centimes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ma30_ttc_centimes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ma7_ht_centimes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ma30_ht_centimes: Option<i64>,
}

/// Tendances des ventes avec `MA7` et `MA30` (`GET /api/v1/analytics/trends`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SalesTrendsResponse {
    pub from: NaiveDate,
    pub to: NaiveDate,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warehouse_id: Option<Uuid>,
    pub total_revenue_ttc_centimes: i64,
    pub total_revenue_ht_centimes: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest_ma7_ttc_centimes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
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
    pub product_id: Uuid,
    pub sku: String,
    pub product_name: String,
    pub category_id: Uuid,
    pub category_name: String,
    pub stock_quantity_millis: i64,
    pub stock_value_centimes: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_sale_at: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub days_since_last_sale: Option<i64>,
}

/// Liste des produits dormants (`GET /api/v1/analytics/dormant-products`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct DormantProductsResponse {
    pub as_of_dakar_date: NaiveDate,
    pub threshold_days: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warehouse_id: Option<Uuid>,
    pub total_dormant_products: usize,
    pub total_dormant_quantity_millis: i64,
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
    pub product_id: Uuid,
    pub sku: String,
    pub product_name: String,
    pub category_name: String,
    pub allow_fractional: bool,
    pub current_stock_millis: i64,
    pub min_stock_threshold_millis: i64,
    pub in_order_quantity_millis: i64,
    pub projected_stock_millis: i64,
    pub active_days: usize,
    pub excluded_stockout_days: usize,
    pub avg_daily_consumption_millis: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub days_of_stock_remaining: Option<i64>,
    pub target_stock_millis: i64,
    pub suggested_order_quantity_millis: i64,
    pub priority: String,
    pub lead_time_days: i16,
    pub lead_time_source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_supplier_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_supplier_name: Option<String>,
    pub suggested_unit_cost_centimes: i64,
    /// Route frontend/API de pré-remplissage manuel d'un brouillon de BC (aucune création auto).
    pub prefill_purchase_order_endpoint: String,
}

/// Prévisions de réapprovisionnement (`GET /api/v1/analytics/reorder-forecast`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ReorderForecastResponse {
    pub as_of_dakar_date: NaiveDate,
    pub window_days: i64,
    pub safety_days: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warehouse_id: Option<Uuid>,
    pub only_needed: bool,
    pub total_items: usize,
    pub critical_count: usize,
    pub high_count: usize,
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
    pub scope: String,
    pub as_of_dakar_date: NaiveDate,
    pub from: NaiveDate,
    pub to: NaiveDate,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warehouse_id: Option<Uuid>,
    pub today_revenue_ttc_centimes: i64,
    pub today_sale_count: i64,
    pub period_revenue_ttc_centimes: i64,
    pub period_sale_count: i64,
    pub period_return_count: i64,
    pub period_returns_deducted_ttc_centimes: i64,
    pub previous_period_revenue_ttc_centimes: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revenue_variation_bps: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub today_revenue_ht_centimes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub period_revenue_ht_centimes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub period_margin_ht_centimes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub period_margin_rate_bps: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sellable_stock_value_centimes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expired_stock_value_centimes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_physical_stock_value_centimes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub low_stock_products_count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub out_of_stock_products_count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open_alerts_count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dormant_products_count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reorder_alerts_count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_purchase_orders_count: Option<i64>,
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
