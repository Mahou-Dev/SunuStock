//! Ports hexagonaux du sous-domaine **Analytique, Tableaux de bord & Prévisions** (`SunuStock`).

use crate::error::AppError;
use chrono::{DateTime, NaiveDate, Utc};
use sunustock_domain::{
    BoxFuture, CategoryId, DakarDateRange, LeadTimeSource, ProductId, TimeGranularity,
    TopProductsSortBy, UserId, WarehouseId,
};
use sunustock_shared::{StockValueCategoryDto, StockValueWarehouseDto};
use uuid::Uuid;

// =============================================================================
// Requêtes typées vers la couche Infrastructure
// =============================================================================

/// Périmètre effectif (dépôts et vendeur éventuel) après résolution RBAC `RG-23`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnalyticsScope {
    /// `None` => tous les dépôts actifs (Admin / `StockManager` sans filtre dépôt).
    /// `Some(vec![])` => fail-closed (aucun dépôt autorisé).
    pub allowed_warehouses: Option<Vec<WarehouseId>>,
    /// `Some(user_id)` lorsque l'appelant est `Seller` (`OwnSalesSummaryRead`).
    pub seller_id: Option<UserId>,
}

/// Requête de valorisation du stock au CUMP (`GET /api/v1/analytics/stock-value`).
#[derive(Debug, Clone)]
pub struct StockValueQuery {
    pub as_of_dakar_date: NaiveDate,
    pub allowed_warehouses: Option<Vec<WarehouseId>>,
}

/// Requête Top N produits vendus (`GET /api/v1/analytics/top-products`).
#[derive(Debug, Clone)]
pub struct TopProductsQuery {
    pub range: DakarDateRange,
    pub previous_range: DakarDateRange,
    pub allowed_warehouses: Option<Vec<WarehouseId>>,
    pub sort_by: TopProductsSortBy,
    pub limit: usize,
}

/// Requête de série temporelle CA (`GET /api/v1/analytics/sales` & `trends`).
#[derive(Debug, Clone)]
pub struct SalesSeriesQuery {
    pub scope: AnalyticsScope,
    pub range: DakarDateRange,
    pub granularity: TimeGranularity,
    /// Jours de préchauffage antérieurs à `range.from()` (29 j pour `MA30` sur `/trends`).
    pub warmup_days: i64,
}

/// Requête d'analyse de marge HT (`GET /api/v1/analytics/margin`).
#[derive(Debug, Clone)]
pub struct MarginQuery {
    pub allowed_warehouses: Option<Vec<WarehouseId>>,
    pub range: DakarDateRange,
    pub granularity: TimeGranularity,
}

/// Requête produits dormants sans rotation (`GET /api/v1/analytics/dormant-products`).
#[derive(Debug, Clone)]
pub struct DormantProductsQuery {
    pub as_of_utc: DateTime<Utc>,
    pub as_of_dakar_date: NaiveDate,
    pub threshold_days: i64,
    pub allowed_warehouses: Option<Vec<WarehouseId>>,
}

/// Requête brute pour les prévisions de réapprovisionnement (`GET /api/v1/analytics/reorder-forecast`).
#[derive(Debug, Clone)]
pub struct ReorderForecastQuery {
    pub window_range: DakarDateRange,
    pub allowed_warehouses: Option<Vec<WarehouseId>>,
}

/// Requête des compteurs de synthèse dashboard (`GET /api/v1/analytics/summary`).
#[derive(Debug, Clone)]
pub struct SummaryMetricsQuery {
    pub as_of_dakar_date: NaiveDate,
    pub today_range: DakarDateRange,
    pub range: DakarDateRange,
    pub previous_range: DakarDateRange,
    pub scope: AnalyticsScope,
    pub dormant_cutoff_utc: DateTime<Utc>,
}

// =============================================================================
// Projections brutes retournées par PostgreSQL
// =============================================================================

/// Projection agrégée de valorisation du stock temps réel.
#[derive(Debug, Clone, Default)]
pub struct RawStockValueProjection {
    pub by_warehouse: Vec<StockValueWarehouseDto>,
    pub by_category: Vec<StockValueCategoryDto>,
    pub low_stock_products_count: i64,
    pub out_of_stock_products_count: i64,
}

/// Ligne brute d'un produit vendu avec comparaison période précédente.
#[derive(Debug, Clone)]
pub struct RawTopProductRow {
    pub product_id: ProductId,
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
}

/// Seau journalier ou mensuel brut de chiffre d'affaires (retours déjà déduits à `occurred_at`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawSalesBucketRow {
    pub bucket_date: NaiveDate,
    pub gross_sales_ttc_centimes: i64,
    pub returns_deducted_ttc_centimes: i64,
    pub revenue_ttc_centimes: i64,
    pub revenue_ht_centimes: i64,
    pub vat_centimes: i64,
    pub sale_count: i64,
    pub return_count: i64,
}

/// Seau temporel brut de marge brute HT.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawMarginBucketRow {
    pub bucket_date: NaiveDate,
    pub revenue_ttc_centimes: i64,
    pub revenue_ht_centimes: i64,
    pub vat_centimes: i64,
    pub cogs_ht_centimes: i64,
    pub margin_ht_centimes: i64,
    pub lines_without_cost_snapshot: i64,
}

/// Agrégat de marge brute HT par catégorie.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawCategoryMarginRow {
    pub category_id: CategoryId,
    pub category_name: String,
    pub revenue_ttc_centimes: i64,
    pub revenue_ht_centimes: i64,
    pub cogs_ht_centimes: i64,
    pub margin_ht_centimes: i64,
}

/// Projection complète d'analyse de marge HT.
#[derive(Debug, Clone, Default)]
pub struct RawMarginProjection {
    pub series: Vec<RawMarginBucketRow>,
    pub by_category: Vec<RawCategoryMarginRow>,
}

/// Produit actif en stock sans vente depuis le seuil demandé.
#[derive(Debug, Clone)]
pub struct RawDormantProductRow {
    pub product_id: ProductId,
    pub sku: String,
    pub product_name: String,
    pub category_id: CategoryId,
    pub category_name: String,
    pub stock_quantity_millis: i64,
    pub stock_value_centimes: i64,
    pub last_sale_at: Option<DateTime<Utc>>,
}

/// Candidat produit à la prévision de réapprovisionnement.
#[derive(Debug, Clone)]
pub struct RawReorderCandidate {
    pub product_id: ProductId,
    pub sku: String,
    pub product_name: String,
    pub category_name: String,
    pub allow_fractional: bool,
    pub current_stock_millis: i64,
    pub min_stock_threshold_millis: i64,
    pub in_order_quantity_millis: i64,
    pub lead_time_days: i16,
    pub lead_time_source: LeadTimeSource,
    pub last_supplier_id: Option<Uuid>,
    pub last_supplier_name: Option<String>,
    pub suggested_unit_cost_centimes: i64,
}

/// Agrégat journalier de mouvements pour un `(product_id, day_dakar)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawDailyProductMovement {
    pub product_id: ProductId,
    pub day_dakar: NaiveDate,
    pub sold_millis: i64,
    pub received_millis: i64,
    pub net_change_millis: i64,
}

/// Données brutes chargées pour la prévision de réapprovisionnement.
#[derive(Debug, Clone, Default)]
pub struct RawReorderDataset {
    pub candidates: Vec<RawReorderCandidate>,
    pub daily_movements: Vec<RawDailyProductMovement>,
}

/// Synthèse brute des KPI dashboard.
#[derive(Debug, Clone, Default)]
pub struct RawSummaryMetrics {
    pub today_revenue_ttc_centimes: i64,
    pub today_revenue_ht_centimes: i64,
    pub today_sale_count: i64,
    pub period_revenue_ttc_centimes: i64,
    pub period_revenue_ht_centimes: i64,
    pub period_margin_ht_centimes: i64,
    pub period_sale_count: i64,
    pub period_return_count: i64,
    pub period_returns_deducted_ttc_centimes: i64,
    pub previous_period_revenue_ttc_centimes: i64,
    pub sellable_stock_value_centimes: i64,
    pub expired_stock_value_centimes: i64,
    pub total_physical_stock_value_centimes: i64,
    pub low_stock_products_count: i64,
    pub out_of_stock_products_count: i64,
    pub open_alerts_count: i64,
    pub dormant_products_count: i64,
    pub reorder_alerts_count: i64,
    pub pending_purchase_orders_count: i64,
}

// =============================================================================
// Port hexagonal `AnalyticsRepository`
// =============================================================================

/// Port de lecture analytique directe sur PostgreSQL (source unique par défaut — `AN3`).
pub trait AnalyticsRepository: Send + Sync {
    /// Calcule la valorisation du stock temps réel au CUMP (vendable vs périmé vs physique).
    fn fetch_stock_value(
        &self,
        query: &StockValueQuery,
    ) -> BoxFuture<'_, Result<RawStockValueProjection, AppError>>;

    /// Retourne le Top N des produits vendus sur `[from, to]` et la période précédente.
    fn fetch_top_products(
        &self,
        query: &TopProductsQuery,
    ) -> BoxFuture<'_, Result<Vec<RawTopProductRow>, AppError>>;

    /// Retourne les seaux journaliers ou mensuels non vides de CA (avec préchauffage éventuel).
    fn fetch_sales_series(
        &self,
        query: &SalesSeriesQuery,
    ) -> BoxFuture<'_, Result<Vec<RawSalesBucketRow>, AppError>>;

    /// Retourne les seaux et agrégats par catégorie de marge brute HT.
    fn fetch_margin_analysis(
        &self,
        query: &MarginQuery,
    ) -> BoxFuture<'_, Result<RawMarginProjection, AppError>>;

    /// Retourne les produits actifs en stock sans vente sur la fenêtre choisie.
    fn fetch_dormant_products(
        &self,
        query: &DormantProductsQuery,
    ) -> BoxFuture<'_, Result<Vec<RawDormantProductRow>, AppError>>;

    /// Charge les candidats actifs et leurs mouvements journaliers pour prévision `CMD` + réappro.
    fn fetch_reorder_dataset(
        &self,
        query: &ReorderForecastQuery,
    ) -> BoxFuture<'_, Result<RawReorderDataset, AppError>>;

    /// Retourne les compteurs et totaux consolidés pour `/api/v1/analytics/summary`.
    fn fetch_summary_metrics(
        &self,
        query: &SummaryMetricsQuery,
    ) -> BoxFuture<'_, Result<RawSummaryMetrics, AppError>>;
}
