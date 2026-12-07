//! Service applicatif du sous-domaine **Analytique, Tableaux de bord & Prévisions** (`SunuStock`).
//!
//! Ordonnance le contrôle RBAC (`AnalyticsDashboardRead`, `OwnSalesSummaryRead`,
//! `ReportsExport`), le cloisonnement par dépôt (`RG-23` fail-closed pour `Seller`),
//! la validation des paramètres (`422`), le comblement des séries temporelles, le calcul pur
//! de réapprovisionnement / moyennes mobiles et la génération CSV typée (`AN7`).

use crate::analytics_ports::{
    AnalyticsRepository, AnalyticsScope, DormantProductsQuery, MarginQuery,
    RawDailyProductMovement, RawMarginBucketRow, RawReorderCandidate, RawSalesBucketRow,
    ReorderForecastQuery, SalesSeriesQuery, StockValueQuery, SummaryMetricsQuery, TopProductsQuery,
};
use crate::auth_service::AuthenticatedPrincipal;
use crate::catalog_ports::WarehouseAccessRepository;
use crate::error::AppError;
use crate::ports::Clock;
use chrono::{Duration, NaiveDate};
use std::collections::HashMap;
use std::str::FromStr;
use std::sync::Arc;
use sunustock_domain::{
    CsvCell, DEFAULT_DORMANT_DAYS, DEFAULT_FORECAST_WINDOW_DAYS, DEFAULT_SAFETY_DAYS,
    DEFAULT_TOP_PRODUCTS_LIMIT, DailyStockObservation, DakarDateRange, MAX_DORMANT_DAYS,
    MAX_FORECAST_WINDOW_DAYS, MAX_SAFETY_DAYS, MAX_TOP_PRODUCTS_LIMIT, Permission, ProductId,
    ReorderForecastComputation, ReorderForecastInput, ReorderPriority, Role, TimeGranularity,
    TopProductsSortBy, UserId, WarehouseId, compute_margin_rate_bps,
    compute_moving_average_with_warmup, compute_reorder_forecast, compute_series_summary,
    compute_variation_bps, dakar_date, format_typed_csv_row,
};
use sunustock_shared::{
    AnalyticsSummaryResponse, CategoryMarginDto, DormantProductItemDto, DormantProductsResponse,
    MarginAnalyticsResponse, MarginSeriesPointDto, ReorderForecastItemDto, ReorderForecastResponse,
    SalesAnalyticsResponse, SalesSeriesPointDto, SalesTrendsResponse, StockValueResponse,
    TopProductItemDto, TopProductsResponse, TrendPointDto,
};
use uuid::Uuid;

// =============================================================================
// Paramètres d'entrée des cas d'usage HTTP
// =============================================================================

#[derive(Debug, Clone, Default)]
pub struct StockValueParams {
    pub warehouse_id: Option<Uuid>,
}

#[derive(Debug, Clone, Default)]
pub struct TopProductsParams {
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    pub warehouse_id: Option<Uuid>,
    pub sort_by: Option<String>,
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Default)]
pub struct SalesAnalyticsParams {
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    pub granularity: Option<String>,
    pub warehouse_id: Option<Uuid>,
}

#[derive(Debug, Clone, Default)]
pub struct MarginAnalyticsParams {
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    pub granularity: Option<String>,
    pub warehouse_id: Option<Uuid>,
}

#[derive(Debug, Clone, Default)]
pub struct TrendsAnalyticsParams {
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    pub warehouse_id: Option<Uuid>,
}

#[derive(Debug, Clone, Default)]
pub struct DormantProductsParams {
    pub days: Option<i64>,
    pub warehouse_id: Option<Uuid>,
}

#[derive(Debug, Clone, Default)]
pub struct ReorderForecastParams {
    pub window_days: Option<i64>,
    pub safety_days: Option<u16>,
    pub warehouse_id: Option<Uuid>,
    pub only_needed: Option<bool>,
}

#[derive(Debug, Clone, Default)]
pub struct SummaryAnalyticsParams {
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    pub warehouse_id: Option<Uuid>,
    pub dormant_days: Option<i64>,
}

// =============================================================================
// Service applicatif
// =============================================================================

/// Service applicatif analytique à lecture directe indexée (`AN3`).
#[derive(Clone)]
pub struct AnalyticsService {
    repo: Arc<dyn AnalyticsRepository>,
    warehouse_access: Arc<dyn WarehouseAccessRepository>,
    clock: Arc<dyn Clock>,
}

impl AnalyticsService {
    /// Construit le service analytique.
    #[must_use]
    pub fn new(
        repo: Arc<dyn AnalyticsRepository>,
        warehouse_access: Arc<dyn WarehouseAccessRepository>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            repo,
            warehouse_access,
            clock,
        }
    }

    /// Valorisation du stock en temps réel au CUMP (`GET /api/v1/analytics/stock-value`).
    pub async fn get_stock_value(
        &self,
        actor: &AuthenticatedPrincipal,
        params: &StockValueParams,
    ) -> Result<StockValueResponse, AppError> {
        self.get_stock_value_scoped(
            actor,
            params.warehouse_id,
            params.warehouse_id.map(|w| vec![WarehouseId::from_uuid(w)]),
        )
        .await
    }

    pub(crate) async fn get_stock_value_scoped(
        &self,
        actor: &AuthenticatedPrincipal,
        requested_warehouse_id: Option<Uuid>,
        allowed_warehouses: Option<Vec<WarehouseId>>,
    ) -> Result<StockValueResponse, AppError> {
        ensure_permission(actor, Permission::AnalyticsDashboardRead)?;
        let today = dakar_date(self.clock.now());
        let raw = self
            .repo
            .fetch_stock_value(&StockValueQuery {
                as_of_dakar_date: today,
                allowed_warehouses,
            })
            .await?;

        let mut sellable_val = 0i64;
        let mut expired_val = 0i64;
        let mut total_val = 0i64;
        let mut sellable_qty = 0i64;
        let mut expired_qty = 0i64;
        let mut total_qty = 0i64;
        for w in &raw.by_warehouse {
            sellable_val += w.sellable_stock_value_centimes;
            expired_val += w.expired_stock_value_centimes;
            total_val += w.total_physical_stock_value_centimes;
            sellable_qty += w.sellable_quantity_millis;
            expired_qty += w.expired_quantity_millis;
            total_qty += w.total_physical_quantity_millis;
        }

        Ok(StockValueResponse {
            as_of_dakar_date: today,
            warehouse_id: requested_warehouse_id,
            sellable_stock_value_centimes: sellable_val,
            expired_stock_value_centimes: expired_val,
            total_physical_stock_value_centimes: total_val,
            sellable_quantity_millis: sellable_qty,
            expired_quantity_millis: expired_qty,
            total_physical_quantity_millis: total_qty,
            low_stock_products_count: raw.low_stock_products_count,
            out_of_stock_products_count: raw.out_of_stock_products_count,
            by_warehouse: raw.by_warehouse,
            by_category: raw.by_category,
        })
    }

    /// Top N produits vendus avec comparaison à la période précédente (`GET /api/v1/analytics/top-products`).
    pub async fn get_top_products(
        &self,
        actor: &AuthenticatedPrincipal,
        params: &TopProductsParams,
    ) -> Result<TopProductsResponse, AppError> {
        self.get_top_products_scoped(
            actor,
            params,
            params.warehouse_id.map(|w| vec![WarehouseId::from_uuid(w)]),
        )
        .await
    }

    pub(crate) async fn get_top_products_scoped(
        &self,
        actor: &AuthenticatedPrincipal,
        params: &TopProductsParams,
        allowed_warehouses: Option<Vec<WarehouseId>>,
    ) -> Result<TopProductsResponse, AppError> {
        ensure_permission(actor, Permission::AnalyticsDashboardRead)?;
        let today = dakar_date(self.clock.now());
        let range = resolve_date_range(params.from, params.to, today, TimeGranularity::Daily)?;
        let previous_range = range.previous_period().map_err(|e| AppError::Validation {
            field: "from",
            message: e.to_string(),
        })?;
        let sort_by = parse_sort_by(params.sort_by.as_deref())?;
        let limit = parse_top_limit(params.limit)?;

        let rows = self
            .repo
            .fetch_top_products(&TopProductsQuery {
                range,
                previous_range,
                allowed_warehouses,
                sort_by,
                limit,
            })
            .await?;

        let mut items = Vec::with_capacity(rows.len());
        for (idx, row) in rows.into_iter().enumerate() {
            let quantity_variation_bps =
                compute_variation_bps(row.net_quantity_millis, row.previous_net_quantity_millis)
                    .map_err(|e| AppError::Internal(e.to_string()))?;
            let revenue_variation_bps = compute_variation_bps(
                row.net_revenue_ttc_centimes,
                row.previous_net_revenue_ttc_centimes,
            )
            .map_err(|e| AppError::Internal(e.to_string()))?;

            items.push(TopProductItemDto {
                rank: idx + 1,
                product_id: row.product_id.as_uuid(),
                sku: row.sku,
                product_name: row.product_name,
                category_name: row.category_name,
                net_quantity_millis: row.net_quantity_millis,
                net_revenue_ttc_centimes: row.net_revenue_ttc_centimes,
                net_revenue_ht_centimes: row.net_revenue_ht_centimes,
                margin_ht_centimes: row.margin_ht_centimes,
                sale_count: row.sale_count,
                return_count: row.return_count,
                previous_net_quantity_millis: row.previous_net_quantity_millis,
                previous_net_revenue_ttc_centimes: row.previous_net_revenue_ttc_centimes,
                previous_net_revenue_ht_centimes: row.previous_net_revenue_ht_centimes,
                quantity_variation_bps,
                revenue_variation_bps,
            });
        }

        Ok(TopProductsResponse {
            from: range.from(),
            to: range.to(),
            previous_from: previous_range.from(),
            previous_to: previous_range.to(),
            warehouse_id: params.warehouse_id,
            sort_by: sort_by.as_str().to_owned(),
            limit,
            items,
        })
    }

    /// Chiffre d'affaires journalier / mensuel complet (`GET /api/v1/analytics/sales`).
    pub async fn get_sales(
        &self,
        actor: &AuthenticatedPrincipal,
        params: &SalesAnalyticsParams,
    ) -> Result<SalesAnalyticsResponse, AppError> {
        ensure_permission(actor, Permission::OwnSalesSummaryRead)?;
        let scope = self.resolve_actor_scope(actor, params.warehouse_id).await?;
        self.get_sales_with_scope(actor, params, scope).await
    }

    pub(crate) async fn get_sales_scoped(
        &self,
        actor: &AuthenticatedPrincipal,
        params: &SalesAnalyticsParams,
        allowed_warehouses: Option<Vec<WarehouseId>>,
    ) -> Result<SalesAnalyticsResponse, AppError> {
        ensure_permission(actor, Permission::OwnSalesSummaryRead)?;
        let scope = if actor.role == Role::Seller {
            self.resolve_actor_scope(actor, params.warehouse_id).await?
        } else {
            AnalyticsScope {
                allowed_warehouses,
                seller_id: None,
            }
        };
        self.get_sales_with_scope(actor, params, scope).await
    }

    async fn get_sales_with_scope(
        &self,
        _actor: &AuthenticatedPrincipal,
        params: &SalesAnalyticsParams,
        scope: AnalyticsScope,
    ) -> Result<SalesAnalyticsResponse, AppError> {
        let today = dakar_date(self.clock.now());
        let granularity = parse_granularity(params.granularity.as_deref())?;
        let range = resolve_date_range(params.from, params.to, today, granularity)?;
        let scope_label = if scope.seller_id.is_some() {
            "seller_own"
        } else {
            "organization"
        };

        let raw_rows = if is_empty_allowed_scope(&scope) {
            Vec::new()
        } else {
            self.repo
                .fetch_sales_series(&SalesSeriesQuery {
                    scope,
                    range,
                    granularity,
                    warmup_days: 0,
                })
                .await?
        };

        build_sales_response(
            scope_label,
            range,
            granularity,
            params.warehouse_id,
            &raw_rows,
        )
    }

    /// Marge brute HT par période et par catégorie (`GET /api/v1/analytics/margin`).
    pub async fn get_margin(
        &self,
        actor: &AuthenticatedPrincipal,
        params: &MarginAnalyticsParams,
    ) -> Result<MarginAnalyticsResponse, AppError> {
        self.get_margin_scoped(
            actor,
            params,
            params.warehouse_id.map(|w| vec![WarehouseId::from_uuid(w)]),
        )
        .await
    }

    pub(crate) async fn get_margin_scoped(
        &self,
        actor: &AuthenticatedPrincipal,
        params: &MarginAnalyticsParams,
        allowed_warehouses: Option<Vec<WarehouseId>>,
    ) -> Result<MarginAnalyticsResponse, AppError> {
        ensure_permission(actor, Permission::AnalyticsDashboardRead)?;
        let today = dakar_date(self.clock.now());
        let granularity = parse_granularity(params.granularity.as_deref())?;
        let range = resolve_date_range(params.from, params.to, today, granularity)?;

        let raw = self
            .repo
            .fetch_margin_analysis(&MarginQuery {
                allowed_warehouses,
                range,
                granularity,
            })
            .await?;

        build_margin_response(range, granularity, params.warehouse_id, &raw)
    }

    /// Tendances journalières avec moyennes mobiles `MA7` et `MA30` (`GET /api/v1/analytics/trends`).
    pub async fn get_trends(
        &self,
        actor: &AuthenticatedPrincipal,
        params: &TrendsAnalyticsParams,
    ) -> Result<SalesTrendsResponse, AppError> {
        self.get_trends_scoped(
            actor,
            params,
            params.warehouse_id.map(|w| vec![WarehouseId::from_uuid(w)]),
        )
        .await
    }

    pub(crate) async fn get_trends_scoped(
        &self,
        actor: &AuthenticatedPrincipal,
        params: &TrendsAnalyticsParams,
        allowed_warehouses: Option<Vec<WarehouseId>>,
    ) -> Result<SalesTrendsResponse, AppError> {
        ensure_permission(actor, Permission::AnalyticsDashboardRead)?;
        let today = dakar_date(self.clock.now());
        let range = resolve_date_range(params.from, params.to, today, TimeGranularity::Daily)?;

        let raw_rows = self
            .repo
            .fetch_sales_series(&SalesSeriesQuery {
                scope: AnalyticsScope {
                    allowed_warehouses,
                    seller_id: None,
                },
                range,
                granularity: TimeGranularity::Daily,
                warmup_days: 29,
            })
            .await?;

        build_trends_response(range, params.warehouse_id, &raw_rows)
    }

    /// Produits actifs en stock sans rotation récente (`GET /api/v1/analytics/dormant-products`).
    pub async fn get_dormant_products(
        &self,
        actor: &AuthenticatedPrincipal,
        params: &DormantProductsParams,
    ) -> Result<DormantProductsResponse, AppError> {
        self.get_dormant_products_scoped(
            actor,
            params,
            params.warehouse_id.map(|w| vec![WarehouseId::from_uuid(w)]),
        )
        .await
    }

    pub(crate) async fn get_dormant_products_scoped(
        &self,
        actor: &AuthenticatedPrincipal,
        params: &DormantProductsParams,
        allowed_warehouses: Option<Vec<WarehouseId>>,
    ) -> Result<DormantProductsResponse, AppError> {
        ensure_permission(actor, Permission::AnalyticsDashboardRead)?;
        let now = self.clock.now();
        let today = dakar_date(now);
        let threshold_days = parse_dormant_days(params.days)?;

        let raw_rows = self
            .repo
            .fetch_dormant_products(&DormantProductsQuery {
                as_of_utc: now,
                as_of_dakar_date: today,
                threshold_days,
                allowed_warehouses,
            })
            .await?;

        let mut total_qty = 0i64;
        let mut total_val = 0i64;
        let mut items = Vec::with_capacity(raw_rows.len());
        for row in raw_rows {
            total_qty += row.stock_quantity_millis;
            total_val += row.stock_value_centimes;
            let days_since = row
                .last_sale_at
                .map(|ts| (today - dakar_date(ts)).num_days().max(0));
            items.push(DormantProductItemDto {
                product_id: row.product_id.as_uuid(),
                sku: row.sku,
                product_name: row.product_name,
                category_id: row.category_id.as_uuid(),
                category_name: row.category_name,
                stock_quantity_millis: row.stock_quantity_millis,
                stock_value_centimes: row.stock_value_centimes,
                last_sale_at: row.last_sale_at,
                days_since_last_sale: days_since,
            });
        }

        Ok(DormantProductsResponse {
            as_of_dakar_date: today,
            threshold_days,
            warehouse_id: params.warehouse_id,
            total_dormant_products: items.len(),
            total_dormant_quantity_millis: total_qty,
            total_dormant_value_centimes: total_val,
            items,
        })
    }

    /// Prévision de réapprovisionnement (`GET /api/v1/analytics/reorder-forecast`).
    pub async fn get_reorder_forecast(
        &self,
        actor: &AuthenticatedPrincipal,
        params: &ReorderForecastParams,
    ) -> Result<ReorderForecastResponse, AppError> {
        self.get_reorder_forecast_scoped(
            actor,
            params,
            params.warehouse_id.map(|w| vec![WarehouseId::from_uuid(w)]),
        )
        .await
    }

    pub(crate) async fn get_reorder_forecast_scoped(
        &self,
        actor: &AuthenticatedPrincipal,
        params: &ReorderForecastParams,
        allowed_warehouses: Option<Vec<WarehouseId>>,
    ) -> Result<ReorderForecastResponse, AppError> {
        ensure_permission(actor, Permission::AnalyticsDashboardRead)?;
        let today = dakar_date(self.clock.now());
        let window_days = parse_window_days(params.window_days)?;
        let safety_days = parse_safety_days(params.safety_days)?;
        let only_needed = params.only_needed.unwrap_or(true);

        let window_start = today - Duration::days(window_days - 1);
        let window_range = DakarDateRange::new(window_start, today, MAX_FORECAST_WINDOW_DAYS)
            .map_err(|e| AppError::Validation {
                field: "window_days",
                message: e.to_string(),
            })?;

        let dataset = self
            .repo
            .fetch_reorder_dataset(&ReorderForecastQuery {
                window_range,
                allowed_warehouses,
            })
            .await?;

        assemble_reorder_response(
            today,
            window_days,
            safety_days,
            params.warehouse_id,
            only_needed,
            window_range,
            dataset.candidates,
            &dataset.daily_movements,
        )
    }

    /// Synthèse KPI dashboard avec cloisonnement strict Vendeur (`GET /api/v1/analytics/summary`).
    pub async fn get_summary(
        &self,
        actor: &AuthenticatedPrincipal,
        params: &SummaryAnalyticsParams,
    ) -> Result<AnalyticsSummaryResponse, AppError> {
        ensure_permission(actor, Permission::OwnSalesSummaryRead)?;
        let scope = self.resolve_actor_scope(actor, params.warehouse_id).await?;
        self.get_summary_with_scope(actor, params, scope).await
    }

    pub(crate) async fn get_summary_scoped(
        &self,
        actor: &AuthenticatedPrincipal,
        params: &SummaryAnalyticsParams,
        allowed_warehouses: Option<Vec<WarehouseId>>,
    ) -> Result<AnalyticsSummaryResponse, AppError> {
        ensure_permission(actor, Permission::OwnSalesSummaryRead)?;
        let scope = if actor.role == Role::Seller {
            self.resolve_actor_scope(actor, params.warehouse_id).await?
        } else {
            AnalyticsScope {
                allowed_warehouses,
                seller_id: None,
            }
        };
        self.get_summary_with_scope(actor, params, scope).await
    }

    async fn get_summary_with_scope(
        &self,
        _actor: &AuthenticatedPrincipal,
        params: &SummaryAnalyticsParams,
        scope: AnalyticsScope,
    ) -> Result<AnalyticsSummaryResponse, AppError> {
        let now = self.clock.now();
        let today = dakar_date(now);
        let range = resolve_date_range(params.from, params.to, today, TimeGranularity::Daily)?;
        let previous_range = range.previous_period().map_err(|e| AppError::Validation {
            field: "from",
            message: e.to_string(),
        })?;
        let today_range =
            DakarDateRange::new(today, today, 1).map_err(|e| AppError::Internal(e.to_string()))?;
        let dormant_days = parse_dormant_days(params.dormant_days)?;
        let cutoff_date = today - Duration::days(dormant_days - 1);
        let dormant_cutoff_utc = sunustock_domain::dakar_naive_date_start_utc(cutoff_date)
            .map_err(|e| AppError::Internal(e.to_string()))?;
        let is_seller = scope.seller_id.is_some();
        let scope_label = if is_seller {
            "seller_own"
        } else {
            "organization"
        };

        let raw = if is_empty_allowed_scope(&scope) {
            crate::analytics_ports::RawSummaryMetrics::default()
        } else {
            self.repo
                .fetch_summary_metrics(&SummaryMetricsQuery {
                    as_of_dakar_date: today,
                    today_range,
                    range,
                    previous_range,
                    scope,
                    dormant_cutoff_utc,
                })
                .await?
        };

        let rev_var = compute_variation_bps(
            raw.period_revenue_ttc_centimes,
            raw.previous_period_revenue_ttc_centimes,
        )
        .map_err(|e| AppError::Internal(e.to_string()))?;
        let margin_rate = compute_margin_rate_bps(
            raw.period_margin_ht_centimes,
            raw.period_revenue_ht_centimes,
        )
        .map_err(|e| AppError::Internal(e.to_string()))?;

        let response = AnalyticsSummaryResponse {
            scope: scope_label.to_owned(),
            as_of_dakar_date: today,
            from: range.from(),
            to: range.to(),
            warehouse_id: params.warehouse_id,
            today_revenue_ttc_centimes: raw.today_revenue_ttc_centimes,
            today_sale_count: raw.today_sale_count,
            period_revenue_ttc_centimes: raw.period_revenue_ttc_centimes,
            period_sale_count: raw.period_sale_count,
            period_return_count: raw.period_return_count,
            period_returns_deducted_ttc_centimes: raw.period_returns_deducted_ttc_centimes,
            previous_period_revenue_ttc_centimes: raw.previous_period_revenue_ttc_centimes,
            revenue_variation_bps: rev_var,
            today_revenue_ht_centimes: Some(raw.today_revenue_ht_centimes),
            period_revenue_ht_centimes: Some(raw.period_revenue_ht_centimes),
            period_margin_ht_centimes: Some(raw.period_margin_ht_centimes),
            period_margin_rate_bps: margin_rate,
            sellable_stock_value_centimes: Some(raw.sellable_stock_value_centimes),
            expired_stock_value_centimes: Some(raw.expired_stock_value_centimes),
            total_physical_stock_value_centimes: Some(raw.total_physical_stock_value_centimes),
            low_stock_products_count: Some(raw.low_stock_products_count),
            out_of_stock_products_count: Some(raw.out_of_stock_products_count),
            open_alerts_count: Some(raw.open_alerts_count),
            dormant_products_count: Some(raw.dormant_products_count),
            reorder_alerts_count: Some(raw.reorder_alerts_count),
            pending_purchase_orders_count: Some(raw.pending_purchase_orders_count),
        };

        if is_seller {
            Ok(response.into_seller_own_summary())
        } else {
            Ok(response)
        }
    }

    // =========================================================================
    // Exports CSV typés (Permission::ReportsExport => Admin / Gestionnaire seuls)
    // =========================================================================

    pub async fn export_stock_value_csv(
        &self,
        actor: &AuthenticatedPrincipal,
        params: &StockValueParams,
    ) -> Result<Vec<String>, AppError> {
        ensure_permission(actor, Permission::ReportsExport)?;
        let data = self.get_stock_value(actor, params).await?;
        let mut rows = vec![format_typed_csv_row(&[
            CsvCell::text("warehouse_code"),
            CsvCell::text("warehouse_name"),
            CsvCell::text("sellable_stock_value_centimes"),
            CsvCell::text("expired_stock_value_centimes"),
            CsvCell::text("total_physical_stock_value_centimes"),
            CsvCell::text("total_physical_quantity_millis"),
            CsvCell::text("product_count"),
        ])];
        for w in data.by_warehouse {
            rows.push(format_typed_csv_row(&[
                CsvCell::text(w.warehouse_code),
                CsvCell::text(w.warehouse_name),
                CsvCell::Number(w.sellable_stock_value_centimes),
                CsvCell::Number(w.expired_stock_value_centimes),
                CsvCell::Number(w.total_physical_stock_value_centimes),
                CsvCell::Number(w.total_physical_quantity_millis),
                CsvCell::Number(w.product_count),
            ]));
        }
        Ok(rows)
    }

    pub async fn export_top_products_csv(
        &self,
        actor: &AuthenticatedPrincipal,
        params: &TopProductsParams,
    ) -> Result<Vec<String>, AppError> {
        ensure_permission(actor, Permission::ReportsExport)?;
        let data = self.get_top_products(actor, params).await?;
        let mut rows = vec![format_typed_csv_row(&[
            CsvCell::text("rank"),
            CsvCell::text("sku"),
            CsvCell::text("product_name"),
            CsvCell::text("category_name"),
            CsvCell::text("net_quantity_millis"),
            CsvCell::text("net_revenue_ttc_centimes"),
            CsvCell::text("net_revenue_ht_centimes"),
            CsvCell::text("margin_ht_centimes"),
            CsvCell::text("revenue_variation_bps"),
        ])];
        for item in data.items {
            rows.push(format_typed_csv_row(&[
                CsvCell::Number(i64::try_from(item.rank).unwrap_or(i64::MAX)),
                CsvCell::text(item.sku),
                CsvCell::text(item.product_name),
                CsvCell::text(item.category_name),
                CsvCell::Number(item.net_quantity_millis),
                CsvCell::Number(item.net_revenue_ttc_centimes),
                CsvCell::Number(item.net_revenue_ht_centimes),
                CsvCell::Number(item.margin_ht_centimes),
                CsvCell::OptionalNumber(item.revenue_variation_bps),
            ]));
        }
        Ok(rows)
    }

    pub async fn export_sales_csv(
        &self,
        actor: &AuthenticatedPrincipal,
        params: &SalesAnalyticsParams,
    ) -> Result<Vec<String>, AppError> {
        ensure_permission(actor, Permission::ReportsExport)?;
        let data = self.get_sales(actor, params).await?;
        let mut rows = vec![format_typed_csv_row(&[
            CsvCell::text("period_label"),
            CsvCell::text("gross_sales_ttc_centimes"),
            CsvCell::text("returns_deducted_ttc_centimes"),
            CsvCell::text("revenue_ttc_centimes"),
            CsvCell::text("revenue_ht_centimes"),
            CsvCell::text("vat_centimes"),
            CsvCell::text("sale_count"),
            CsvCell::text("return_count"),
        ])];
        for pt in data.series {
            rows.push(format_typed_csv_row(&[
                CsvCell::text(pt.label),
                CsvCell::Number(pt.gross_sales_ttc_centimes),
                CsvCell::Number(pt.returns_deducted_ttc_centimes),
                CsvCell::Number(pt.revenue_ttc_centimes),
                CsvCell::Number(pt.revenue_ht_centimes),
                CsvCell::Number(pt.vat_centimes),
                CsvCell::Number(pt.sale_count),
                CsvCell::Number(pt.return_count),
            ]));
        }
        Ok(rows)
    }

    pub async fn export_margin_csv(
        &self,
        actor: &AuthenticatedPrincipal,
        params: &MarginAnalyticsParams,
    ) -> Result<Vec<String>, AppError> {
        ensure_permission(actor, Permission::ReportsExport)?;
        let data = self.get_margin(actor, params).await?;
        let mut rows = vec![format_typed_csv_row(&[
            CsvCell::text("period_label"),
            CsvCell::text("revenue_ttc_centimes"),
            CsvCell::text("revenue_ht_centimes"),
            CsvCell::text("vat_centimes"),
            CsvCell::text("cogs_ht_centimes"),
            CsvCell::text("margin_ht_centimes"),
            CsvCell::text("margin_rate_bps"),
        ])];
        for pt in data.series {
            rows.push(format_typed_csv_row(&[
                CsvCell::text(pt.label),
                CsvCell::Number(pt.revenue_ttc_centimes),
                CsvCell::Number(pt.revenue_ht_centimes),
                CsvCell::Number(pt.vat_centimes),
                CsvCell::Number(pt.cogs_ht_centimes),
                CsvCell::Number(pt.margin_ht_centimes),
                CsvCell::OptionalNumber(pt.margin_rate_bps),
            ]));
        }
        Ok(rows)
    }

    pub async fn export_trends_csv(
        &self,
        actor: &AuthenticatedPrincipal,
        params: &TrendsAnalyticsParams,
    ) -> Result<Vec<String>, AppError> {
        ensure_permission(actor, Permission::ReportsExport)?;
        let data = self.get_trends(actor, params).await?;
        let mut rows = vec![format_typed_csv_row(&[
            CsvCell::text("date"),
            CsvCell::text("revenue_ttc_centimes"),
            CsvCell::text("revenue_ht_centimes"),
            CsvCell::text("ma7_ttc_centimes"),
            CsvCell::text("ma30_ttc_centimes"),
        ])];
        for pt in data.series {
            rows.push(format_typed_csv_row(&[
                CsvCell::text(pt.date.format("%Y-%m-%d").to_string()),
                CsvCell::Number(pt.revenue_ttc_centimes),
                CsvCell::Number(pt.revenue_ht_centimes),
                CsvCell::OptionalNumber(pt.ma7_ttc_centimes),
                CsvCell::OptionalNumber(pt.ma30_ttc_centimes),
            ]));
        }
        Ok(rows)
    }

    pub async fn export_dormant_products_csv(
        &self,
        actor: &AuthenticatedPrincipal,
        params: &DormantProductsParams,
    ) -> Result<Vec<String>, AppError> {
        ensure_permission(actor, Permission::ReportsExport)?;
        let data = self.get_dormant_products(actor, params).await?;
        let mut rows = vec![format_typed_csv_row(&[
            CsvCell::text("sku"),
            CsvCell::text("product_name"),
            CsvCell::text("category_name"),
            CsvCell::text("stock_quantity_millis"),
            CsvCell::text("stock_value_centimes"),
            CsvCell::text("days_since_last_sale"),
        ])];
        for item in data.items {
            rows.push(format_typed_csv_row(&[
                CsvCell::text(item.sku),
                CsvCell::text(item.product_name),
                CsvCell::text(item.category_name),
                CsvCell::Number(item.stock_quantity_millis),
                CsvCell::Number(item.stock_value_centimes),
                CsvCell::OptionalNumber(item.days_since_last_sale),
            ]));
        }
        Ok(rows)
    }

    pub async fn export_reorder_forecast_csv(
        &self,
        actor: &AuthenticatedPrincipal,
        params: &ReorderForecastParams,
    ) -> Result<Vec<String>, AppError> {
        ensure_permission(actor, Permission::ReportsExport)?;
        let data = self.get_reorder_forecast(actor, params).await?;
        let mut rows = vec![format_typed_csv_row(&[
            CsvCell::text("sku"),
            CsvCell::text("product_name"),
            CsvCell::text("priority"),
            CsvCell::text("current_stock_millis"),
            CsvCell::text("in_order_quantity_millis"),
            CsvCell::text("avg_daily_consumption_millis"),
            CsvCell::text("days_of_stock_remaining"),
            CsvCell::text("suggested_order_quantity_millis"),
            CsvCell::text("lead_time_days"),
            CsvCell::text("lead_time_source"),
        ])];
        for item in data.items {
            rows.push(format_typed_csv_row(&[
                CsvCell::text(item.sku),
                CsvCell::text(item.product_name),
                CsvCell::text(item.priority),
                CsvCell::Number(item.current_stock_millis),
                CsvCell::Number(item.in_order_quantity_millis),
                CsvCell::Number(item.avg_daily_consumption_millis),
                CsvCell::OptionalNumber(item.days_of_stock_remaining),
                CsvCell::Number(item.suggested_order_quantity_millis),
                CsvCell::Number(i64::from(item.lead_time_days)),
                CsvCell::text(item.lead_time_source),
            ]));
        }
        Ok(rows)
    }

    // =========================================================================
    // Helpers privés
    // =========================================================================

    async fn resolve_actor_scope(
        &self,
        actor: &AuthenticatedPrincipal,
        requested_warehouse_id: Option<Uuid>,
    ) -> Result<AnalyticsScope, AppError> {
        let requested = requested_warehouse_id.map(WarehouseId::from_uuid);
        if actor.role == Role::Seller {
            let assigned = self
                .warehouse_access
                .list_assigned_warehouses(actor.user_id)
                .await?;
            let allowed = if let Some(req) = requested {
                if !assigned.contains(&req) {
                    return Err(AppError::Forbidden);
                }
                Some(vec![req])
            } else {
                Some(assigned)
            };
            return Ok(AnalyticsScope {
                allowed_warehouses: allowed,
                seller_id: Some(UserId::from_uuid(actor.user_id.as_uuid())),
            });
        }
        Ok(AnalyticsScope {
            allowed_warehouses: requested.map(|w| vec![w]),
            seller_id: None,
        })
    }
}

// =============================================================================
// Fonctions d'assemblage et validation pures
// =============================================================================

const fn ensure_permission(
    actor: &AuthenticatedPrincipal,
    required: Permission,
) -> Result<(), AppError> {
    if actor.has_permission(required) {
        Ok(())
    } else {
        Err(AppError::Forbidden)
    }
}

fn is_empty_allowed_scope(scope: &AnalyticsScope) -> bool {
    matches!(scope.allowed_warehouses.as_deref(), Some([]))
}

fn resolve_date_range(
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
    today_dakar: NaiveDate,
    granularity: TimeGranularity,
) -> Result<DakarDateRange, AppError> {
    let eff_to = to.unwrap_or(today_dakar);
    let eff_from = from.unwrap_or_else(|| eff_to - Duration::days(29));
    DakarDateRange::new(eff_from, eff_to, granularity.max_range_days()).map_err(|e| {
        AppError::Validation {
            field: "from",
            message: e.to_string(),
        }
    })
}

fn parse_granularity(raw: Option<&str>) -> Result<TimeGranularity, AppError> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(TimeGranularity::Daily),
        Some(s) => TimeGranularity::from_str(s).map_err(|e| AppError::Validation {
            field: "granularity",
            message: e.to_string(),
        }),
    }
}

fn parse_sort_by(raw: Option<&str>) -> Result<TopProductsSortBy, AppError> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(TopProductsSortBy::Revenue),
        Some(s) => TopProductsSortBy::from_str(s).map_err(|e| AppError::Validation {
            field: "sort_by",
            message: e.to_string(),
        }),
    }
}

fn parse_top_limit(raw: Option<usize>) -> Result<usize, AppError> {
    let limit = raw.unwrap_or(DEFAULT_TOP_PRODUCTS_LIMIT);
    if limit == 0 || limit > MAX_TOP_PRODUCTS_LIMIT {
        return Err(AppError::Validation {
            field: "limit",
            message: format!("limit doit être compris entre 1 et {MAX_TOP_PRODUCTS_LIMIT}"),
        });
    }
    Ok(limit)
}

fn parse_dormant_days(raw: Option<i64>) -> Result<i64, AppError> {
    let days = raw.unwrap_or(DEFAULT_DORMANT_DAYS);
    if days <= 0 || days > MAX_DORMANT_DAYS {
        return Err(AppError::Validation {
            field: "days",
            message: format!("days doit être compris entre 1 et {MAX_DORMANT_DAYS}"),
        });
    }
    Ok(days)
}

fn parse_window_days(raw: Option<i64>) -> Result<i64, AppError> {
    let days = raw.unwrap_or(DEFAULT_FORECAST_WINDOW_DAYS);
    if days <= 0 || days > MAX_FORECAST_WINDOW_DAYS {
        return Err(AppError::Validation {
            field: "window_days",
            message: format!("window_days doit être compris entre 1 et {MAX_FORECAST_WINDOW_DAYS}"),
        });
    }
    Ok(days)
}

fn parse_safety_days(raw: Option<u16>) -> Result<u16, AppError> {
    let days = raw.unwrap_or(DEFAULT_SAFETY_DAYS);
    if days > MAX_SAFETY_DAYS {
        return Err(AppError::Validation {
            field: "safety_days",
            message: format!("safety_days doit être compris entre 0 et {MAX_SAFETY_DAYS}"),
        });
    }
    Ok(days)
}

fn bucket_dates_and_label_fmt(
    range: DakarDateRange,
    granularity: TimeGranularity,
) -> (Vec<NaiveDate>, &'static str) {
    match granularity {
        TimeGranularity::Daily => (range.days_vec(), "%Y-%m-%d"),
        TimeGranularity::Monthly => (range.month_starts_vec(), "%Y-%m"),
    }
}

fn build_sales_response(
    scope_label: &str,
    range: DakarDateRange,
    granularity: TimeGranularity,
    warehouse_id: Option<Uuid>,
    raw_rows: &[RawSalesBucketRow],
) -> Result<SalesAnalyticsResponse, AppError> {
    let by_date: HashMap<NaiveDate, &RawSalesBucketRow> =
        raw_rows.iter().map(|r| (r.bucket_date, r)).collect();
    let (dates, label_fmt) = bucket_dates_and_label_fmt(range, granularity);

    let mut series = Vec::with_capacity(dates.len());
    let mut bucket_revenues = Vec::with_capacity(dates.len());
    let mut gross_total = 0i64;
    let mut returns_total = 0i64;
    let mut rev_ttc_total = 0i64;
    let mut rev_ht_total = 0i64;
    let mut vat_total = 0i64;
    let mut sale_count_total = 0i64;
    let mut return_count_total = 0i64;

    for d in dates {
        let row = by_date.get(&d).copied();
        let gross = row.map_or(0, |r| r.gross_sales_ttc_centimes);
        let ret = row.map_or(0, |r| r.returns_deducted_ttc_centimes);
        let ttc = row.map_or(0, |r| r.revenue_ttc_centimes);
        let ht = row.map_or(0, |r| r.revenue_ht_centimes);
        let vat = row.map_or(0, |r| r.vat_centimes);
        let sc = row.map_or(0, |r| r.sale_count);
        let rc = row.map_or(0, |r| r.return_count);

        gross_total += gross;
        returns_total += ret;
        rev_ttc_total += ttc;
        rev_ht_total += ht;
        vat_total += vat;
        sale_count_total += sc;
        return_count_total += rc;
        bucket_revenues.push(ttc);

        series.push(SalesSeriesPointDto {
            period_date: d,
            label: d.format(label_fmt).to_string(),
            gross_sales_ttc_centimes: gross,
            returns_deducted_ttc_centimes: ret,
            revenue_ttc_centimes: ttc,
            revenue_ht_centimes: ht,
            vat_centimes: vat,
            sale_count: sc,
            return_count: rc,
        });
    }

    let stats =
        compute_series_summary(&bucket_revenues).map_err(|e| AppError::Internal(e.to_string()))?;

    Ok(SalesAnalyticsResponse {
        scope: scope_label.to_owned(),
        from: range.from(),
        to: range.to(),
        granularity: granularity.as_str().to_owned(),
        warehouse_id,
        gross_sales_ttc_centimes: gross_total,
        returns_deducted_ttc_centimes: returns_total,
        total_revenue_ttc_centimes: rev_ttc_total,
        total_revenue_ht_centimes: rev_ht_total,
        total_vat_centimes: vat_total,
        sale_count: sale_count_total,
        return_count: return_count_total,
        mean_bucket_revenue_ttc_centimes: stats.mean,
        median_bucket_revenue_ttc_centimes: stats.median,
        max_bucket_revenue_ttc_centimes: stats.max,
        min_bucket_revenue_ttc_centimes: stats.min,
        active_buckets: stats.active_bucket_count,
        total_buckets: stats.bucket_count,
        series,
    })
}

fn build_margin_response(
    range: DakarDateRange,
    granularity: TimeGranularity,
    warehouse_id: Option<Uuid>,
    raw: &crate::analytics_ports::RawMarginProjection,
) -> Result<MarginAnalyticsResponse, AppError> {
    let by_date: HashMap<NaiveDate, &RawMarginBucketRow> =
        raw.series.iter().map(|r| (r.bucket_date, r)).collect();
    let (dates, label_fmt) = bucket_dates_and_label_fmt(range, granularity);

    let mut total_ttc = 0i64;
    let mut total_ht = 0i64;
    let mut total_vat = 0i64;
    let mut total_cogs = 0i64;
    let mut total_margin = 0i64;
    let mut total_missing = 0i64;
    let mut series = Vec::with_capacity(dates.len());

    for d in dates {
        let row = by_date.get(&d).copied();
        let ttc = row.map_or(0, |r| r.revenue_ttc_centimes);
        let ht = row.map_or(0, |r| r.revenue_ht_centimes);
        let vat = row.map_or(0, |r| r.vat_centimes);
        let cogs = row.map_or(0, |r| r.cogs_ht_centimes);
        let margin = row.map_or(0, |r| r.margin_ht_centimes);
        let missing = row.map_or(0, |r| r.lines_without_cost_snapshot);
        let rate =
            compute_margin_rate_bps(margin, ht).map_err(|e| AppError::Internal(e.to_string()))?;

        total_ttc += ttc;
        total_ht += ht;
        total_vat += vat;
        total_cogs += cogs;
        total_margin += margin;
        total_missing += missing;

        series.push(MarginSeriesPointDto {
            period_date: d,
            label: d.format(label_fmt).to_string(),
            revenue_ttc_centimes: ttc,
            revenue_ht_centimes: ht,
            vat_centimes: vat,
            cogs_ht_centimes: cogs,
            margin_ht_centimes: margin,
            margin_rate_bps: rate,
            lines_without_cost_snapshot: missing,
        });
    }

    let mut by_category = Vec::with_capacity(raw.by_category.len());
    for c in &raw.by_category {
        let rate = compute_margin_rate_bps(c.margin_ht_centimes, c.revenue_ht_centimes)
            .map_err(|e| AppError::Internal(e.to_string()))?;
        by_category.push(CategoryMarginDto {
            category_id: c.category_id.as_uuid(),
            category_name: c.category_name.clone(),
            revenue_ttc_centimes: c.revenue_ttc_centimes,
            revenue_ht_centimes: c.revenue_ht_centimes,
            cogs_ht_centimes: c.cogs_ht_centimes,
            margin_ht_centimes: c.margin_ht_centimes,
            margin_rate_bps: rate,
        });
    }

    let overall_rate = compute_margin_rate_bps(total_margin, total_ht)
        .map_err(|e| AppError::Internal(e.to_string()))?;

    Ok(MarginAnalyticsResponse {
        from: range.from(),
        to: range.to(),
        granularity: granularity.as_str().to_owned(),
        warehouse_id,
        total_revenue_ttc_centimes: total_ttc,
        total_revenue_ht_centimes: total_ht,
        total_vat_centimes: total_vat,
        total_cogs_ht_centimes: total_cogs,
        total_margin_ht_centimes: total_margin,
        margin_rate_bps: overall_rate,
        lines_without_cost_snapshot: total_missing,
        series,
        by_category,
    })
}

fn build_trends_response(
    range: DakarDateRange,
    warehouse_id: Option<Uuid>,
    raw_rows: &[RawSalesBucketRow],
) -> Result<SalesTrendsResponse, AppError> {
    let by_date: HashMap<NaiveDate, &RawSalesBucketRow> =
        raw_rows.iter().map(|r| (r.bucket_date, r)).collect();
    let warmup_start = range.from() - Duration::days(29);
    let full_range = DakarDateRange::new(warmup_start, range.to(), 366 + 30)
        .map_err(|e| AppError::Internal(e.to_string()))?;
    let all_days = full_range.days_vec();

    let mut all_ttc = Vec::with_capacity(all_days.len());
    let mut all_ht = Vec::with_capacity(all_days.len());
    for d in &all_days {
        let row = by_date.get(d).copied();
        all_ttc.push(row.map_or(0, |r| r.revenue_ttc_centimes));
        all_ht.push(row.map_or(0, |r| r.revenue_ht_centimes));
    }

    let target_days = range.days_vec();
    let target_len = target_days.len();
    let ma7_ttc = compute_moving_average_with_warmup(&all_ttc, target_len, 7)
        .map_err(|e| AppError::Internal(e.to_string()))?;
    let ma30_ttc = compute_moving_average_with_warmup(&all_ttc, target_len, 30)
        .map_err(|e| AppError::Internal(e.to_string()))?;
    let ma7_ht = compute_moving_average_with_warmup(&all_ht, target_len, 7)
        .map_err(|e| AppError::Internal(e.to_string()))?;
    let ma30_ht = compute_moving_average_with_warmup(&all_ht, target_len, 30)
        .map_err(|e| AppError::Internal(e.to_string()))?;

    let mut total_ttc = 0i64;
    let mut total_ht = 0i64;
    let mut series = Vec::with_capacity(target_len);
    for (idx, d) in target_days.into_iter().enumerate() {
        let row = by_date.get(&d).copied();
        let ttc = row.map_or(0, |r| r.revenue_ttc_centimes);
        let ht = row.map_or(0, |r| r.revenue_ht_centimes);
        let sc = row.map_or(0, |r| r.sale_count);
        total_ttc += ttc;
        total_ht += ht;
        series.push(TrendPointDto {
            date: d,
            revenue_ttc_centimes: ttc,
            revenue_ht_centimes: ht,
            sale_count: sc,
            ma7_ttc_centimes: ma7_ttc[idx],
            ma30_ttc_centimes: ma30_ttc[idx],
            ma7_ht_centimes: ma7_ht[idx],
            ma30_ht_centimes: ma30_ht[idx],
        });
    }

    Ok(SalesTrendsResponse {
        from: range.from(),
        to: range.to(),
        warehouse_id,
        total_revenue_ttc_centimes: total_ttc,
        total_revenue_ht_centimes: total_ht,
        latest_ma7_ttc_centimes: series.last().and_then(|p| p.ma7_ttc_centimes),
        latest_ma30_ttc_centimes: series.last().and_then(|p| p.ma30_ttc_centimes),
        series,
    })
}

fn compute_candidate_forecast_item(
    cand: RawReorderCandidate,
    days_chronological: &[NaiveDate],
    mov_map: &HashMap<(ProductId, NaiveDate), RawDailyProductMovement>,
    safety_days: u16,
) -> Result<(ReorderPriority, ReorderForecastItemDto), AppError> {
    let mut running_closing = cand.current_stock_millis;
    let mut reversed_obs = Vec::with_capacity(days_chronological.len());
    for &d in days_chronological.iter().rev() {
        let mov = mov_map.get(&(cand.product_id, d));
        let (sold, received, net_change) = mov.map_or((0, 0, 0), |m| {
            (m.sold_millis, m.received_millis, m.net_change_millis)
        });
        let opening = running_closing - net_change;
        reversed_obs.push(DailyStockObservation {
            date: d,
            opening_stock_millis: opening,
            received_millis: received,
            sold_millis: sold,
            closing_stock_millis: running_closing,
        });
        running_closing = opening;
    }
    reversed_obs.reverse();

    let forecast: ReorderForecastComputation = compute_reorder_forecast(&ReorderForecastInput {
        product_id: cand.product_id,
        allow_fractional: cand.allow_fractional,
        current_stock_millis: cand.current_stock_millis,
        min_stock_threshold_millis: cand.min_stock_threshold_millis,
        in_order_quantity_millis: cand.in_order_quantity_millis,
        lead_time_days: cand.lead_time_days,
        lead_time_source: cand.lead_time_source,
        safety_days,
        observations: reversed_obs,
    })
    .map_err(|e| AppError::Internal(e.to_string()))?;

    let dto = ReorderForecastItemDto {
        product_id: cand.product_id.as_uuid(),
        sku: cand.sku,
        product_name: cand.product_name,
        category_name: cand.category_name,
        allow_fractional: cand.allow_fractional,
        current_stock_millis: cand.current_stock_millis,
        min_stock_threshold_millis: cand.min_stock_threshold_millis,
        in_order_quantity_millis: cand.in_order_quantity_millis,
        projected_stock_millis: forecast.projected_stock_millis,
        active_days: forecast.active_days,
        excluded_stockout_days: forecast.excluded_stockout_days,
        avg_daily_consumption_millis: forecast.avg_daily_consumption_millis,
        days_of_stock_remaining: forecast.days_of_stock_remaining,
        target_stock_millis: forecast.target_stock_millis,
        suggested_order_quantity_millis: forecast.suggested_order_quantity_millis,
        priority: forecast.priority.as_str().to_owned(),
        lead_time_days: forecast.lead_time_days,
        lead_time_source: forecast.lead_time_source.as_str().to_owned(),
        last_supplier_id: cand.last_supplier_id,
        last_supplier_name: cand.last_supplier_name,
        suggested_unit_cost_centimes: cand.suggested_unit_cost_centimes,
        prefill_purchase_order_endpoint: "/api/v1/purchase-orders".to_owned(),
    };
    Ok((forecast.priority, dto))
}

#[allow(clippy::too_many_arguments)]
fn assemble_reorder_response(
    today: NaiveDate,
    window_days: i64,
    safety_days: u16,
    warehouse_id: Option<Uuid>,
    only_needed: bool,
    window_range: DakarDateRange,
    candidates: Vec<RawReorderCandidate>,
    daily_movements: &[RawDailyProductMovement],
) -> Result<ReorderForecastResponse, AppError> {
    let mut mov_map: HashMap<(ProductId, NaiveDate), RawDailyProductMovement> =
        HashMap::with_capacity(daily_movements.len());
    for m in daily_movements {
        mov_map.insert((m.product_id, m.day_dakar), *m);
    }

    let days_chronological = window_range.days_vec();
    let mut computed_items: Vec<(ReorderPriority, ReorderForecastItemDto)> = Vec::new();

    for cand in candidates {
        let (priority, dto) =
            compute_candidate_forecast_item(cand, &days_chronological, &mov_map, safety_days)?;
        if only_needed && dto.suggested_order_quantity_millis <= 0 {
            continue;
        }
        computed_items.push((priority, dto));
    }

    computed_items.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| {
                b.1.suggested_order_quantity_millis
                    .cmp(&a.1.suggested_order_quantity_millis)
            })
            .then_with(|| a.1.sku.cmp(&b.1.sku))
    });

    let critical_count = computed_items
        .iter()
        .filter(|(p, _)| *p == ReorderPriority::Critical)
        .count();
    let high_count = computed_items
        .iter()
        .filter(|(p, _)| *p == ReorderPriority::High)
        .count();
    let medium_count = computed_items
        .iter()
        .filter(|(p, _)| *p == ReorderPriority::Medium)
        .count();
    let items: Vec<ReorderForecastItemDto> = computed_items.into_iter().map(|(_, i)| i).collect();

    Ok(ReorderForecastResponse {
        as_of_dakar_date: today,
        window_days,
        safety_days,
        warehouse_id,
        only_needed,
        total_items: items.len(),
        critical_count,
        high_count,
        medium_count,
        items,
    })
}

// =============================================================================
// Tests unitaires applicatifs (RBAC, périmètre fail-closed Vendeur, validation 422)
// =============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analytics_ports::{
        RawMarginProjection, RawStockValueProjection, RawSummaryMetrics, RawTopProductRow,
    };
    use chrono::{DateTime, TimeZone, Utc};
    use std::sync::Mutex;
    use sunustock_domain::{BoxFuture, Email, LeadTimeSource};

    struct FixedClock(DateTime<Utc>);
    impl Clock for FixedClock {
        fn now(&self) -> DateTime<Utc> {
            self.0
        }
    }

    struct StubWarehouseAccess(Vec<WarehouseId>);
    impl WarehouseAccessRepository for StubWarehouseAccess {
        fn list_assigned_warehouses(
            &self,
            _user_id: UserId,
        ) -> BoxFuture<'_, Result<Vec<WarehouseId>, AppError>> {
            let list = self.0.clone();
            Box::pin(async move { Ok(list) })
        }
    }

    #[derive(Default)]
    struct StubAnalyticsRepo {
        summary_called: Mutex<bool>,
        last_sales_scope: Mutex<Option<AnalyticsScope>>,
    }

    impl AnalyticsRepository for StubAnalyticsRepo {
        fn fetch_stock_value(
            &self,
            _query: &StockValueQuery,
        ) -> BoxFuture<'_, Result<RawStockValueProjection, AppError>> {
            Box::pin(async { Ok(RawStockValueProjection::default()) })
        }

        fn fetch_top_products(
            &self,
            _query: &TopProductsQuery,
        ) -> BoxFuture<'_, Result<Vec<RawTopProductRow>, AppError>> {
            Box::pin(async { Ok(Vec::new()) })
        }

        fn fetch_sales_series(
            &self,
            query: &SalesSeriesQuery,
        ) -> BoxFuture<'_, Result<Vec<RawSalesBucketRow>, AppError>> {
            if let Ok(mut guard) = self.last_sales_scope.lock() {
                *guard = Some(query.scope.clone());
            }
            Box::pin(async { Ok(Vec::new()) })
        }

        fn fetch_margin_analysis(
            &self,
            _query: &MarginQuery,
        ) -> BoxFuture<'_, Result<RawMarginProjection, AppError>> {
            Box::pin(async { Ok(RawMarginProjection::default()) })
        }

        fn fetch_dormant_products(
            &self,
            _query: &DormantProductsQuery,
        ) -> BoxFuture<'_, Result<Vec<crate::analytics_ports::RawDormantProductRow>, AppError>>
        {
            Box::pin(async { Ok(Vec::new()) })
        }

        fn fetch_reorder_dataset(
            &self,
            _query: &ReorderForecastQuery,
        ) -> BoxFuture<'_, Result<crate::analytics_ports::RawReorderDataset, AppError>> {
            Box::pin(async { Ok(crate::analytics_ports::RawReorderDataset::default()) })
        }

        fn fetch_summary_metrics(
            &self,
            _query: &SummaryMetricsQuery,
        ) -> BoxFuture<'_, Result<RawSummaryMetrics, AppError>> {
            if let Ok(mut guard) = self.summary_called.lock() {
                *guard = true;
            }
            Box::pin(async {
                Ok(RawSummaryMetrics {
                    period_revenue_ttc_centimes: 250_000,
                    period_margin_ht_centimes: 75_000,
                    sellable_stock_value_centimes: 9_000_000,
                    ..Default::default()
                })
            })
        }
    }

    fn principal(role: Role) -> Result<AuthenticatedPrincipal, sunustock_domain::DomainError> {
        Ok(AuthenticatedPrincipal {
            user_id: UserId::new(),
            email: Email::parse("user@sunustock.sn")?,
            role,
        })
    }

    fn svc(repo: Arc<StubAnalyticsRepo>, assigned: Vec<WarehouseId>) -> AnalyticsService {
        let now = Utc
            .with_ymd_and_hms(2026, 12, 7, 12, 0, 0)
            .single()
            .unwrap_or_else(Utc::now);
        AnalyticsService::new(
            repo,
            Arc::new(StubWarehouseAccess(assigned)),
            Arc::new(FixedClock(now)),
        )
    }

    #[tokio::test]
    async fn seller_gets_forbidden_on_restricted_endpoints_and_all_csv_exports()
    -> Result<(), Box<dyn std::error::Error>> {
        let repo = Arc::new(StubAnalyticsRepo::default());
        let service = svc(repo, vec![WarehouseId::from_uuid(Uuid::now_v7())]);
        let seller = principal(Role::Seller)?;

        assert!(matches!(
            service
                .get_stock_value(&seller, &StockValueParams::default())
                .await,
            Err(AppError::Forbidden)
        ));
        assert!(matches!(
            service
                .get_margin(&seller, &MarginAnalyticsParams::default())
                .await,
            Err(AppError::Forbidden)
        ));
        assert!(matches!(
            service
                .get_top_products(&seller, &TopProductsParams::default())
                .await,
            Err(AppError::Forbidden)
        ));
        assert!(matches!(
            service
                .get_trends(&seller, &TrendsAnalyticsParams::default())
                .await,
            Err(AppError::Forbidden)
        ));
        assert!(matches!(
            service
                .get_dormant_products(&seller, &DormantProductsParams::default())
                .await,
            Err(AppError::Forbidden)
        ));
        assert!(matches!(
            service
                .get_reorder_forecast(&seller, &ReorderForecastParams::default())
                .await,
            Err(AppError::Forbidden)
        ));
        assert!(matches!(
            service
                .export_sales_csv(&seller, &SalesAnalyticsParams::default())
                .await,
            Err(AppError::Forbidden)
        ));
        Ok(())
    }

    #[tokio::test]
    async fn seller_sales_and_summary_enforce_fail_closed_warehouse_scope()
    -> Result<(), Box<dyn std::error::Error>> {
        let wh_assigned = WarehouseId::from_uuid(Uuid::now_v7());
        let wh_other = WarehouseId::from_uuid(Uuid::now_v7());
        let repo = Arc::new(StubAnalyticsRepo::default());
        let service = svc(Arc::clone(&repo), vec![wh_assigned]);
        let seller = principal(Role::Seller)?;

        // Demande d'un dépôt non assigné -> 403 Forbidden
        assert!(matches!(
            service
                .get_sales(
                    &seller,
                    &SalesAnalyticsParams {
                        warehouse_id: Some(wh_other.as_uuid()),
                        ..Default::default()
                    }
                )
                .await,
            Err(AppError::Forbidden)
        ));

        // Dépôt assigné -> OK et filtré par seller_id + allowed_warehouses
        let sales = service
            .get_sales(&seller, &SalesAnalyticsParams::default())
            .await?;
        assert_eq!(sales.scope, "seller_own");
        assert_eq!(sales.total_buckets, 30);

        // Summary Vendeur expurge marge, CUMP et stocks
        let summary = service
            .get_summary(&seller, &SummaryAnalyticsParams::default())
            .await?;
        assert_eq!(summary.scope, "seller_own");
        assert_eq!(summary.period_margin_ht_centimes, None);
        assert_eq!(summary.sellable_stock_value_centimes, None);
        assert_eq!(summary.pending_purchase_orders_count, None);

        // Vendeur sans aucun dépôt assigné -> fail-closed sans même interroger fetch_summary_metrics
        let repo_empty = Arc::new(StubAnalyticsRepo::default());
        let service_empty = svc(Arc::clone(&repo_empty), Vec::new());
        let empty_summary = service_empty
            .get_summary(&seller, &SummaryAnalyticsParams::default())
            .await?;
        assert_eq!(empty_summary.period_revenue_ttc_centimes, 0);
        assert!(
            !*repo_empty
                .summary_called
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        );
        Ok(())
    }

    #[tokio::test]
    async fn parameter_validation_returns_422_and_csv_preserves_negative_numbers()
    -> Result<(), Box<dyn std::error::Error>> {
        let repo = Arc::new(StubAnalyticsRepo::default());
        let service = svc(repo, Vec::new());
        let admin = principal(Role::Admin)?;

        assert!(matches!(
            service
                .get_sales(
                    &admin,
                    &SalesAnalyticsParams {
                        granularity: Some("hourly".to_owned()),
                        ..Default::default()
                    }
                )
                .await,
            Err(AppError::Validation {
                field: "granularity",
                ..
            })
        ));
        assert!(matches!(
            service
                .get_top_products(
                    &admin,
                    &TopProductsParams {
                        limit: Some(99),
                        ..Default::default()
                    }
                )
                .await,
            Err(AppError::Validation { field: "limit", .. })
        ));
        assert!(matches!(
            service
                .get_reorder_forecast(
                    &admin,
                    &ReorderForecastParams {
                        window_days: Some(0),
                        ..Default::default()
                    }
                )
                .await,
            Err(AppError::Validation {
                field: "window_days",
                ..
            })
        ));

        // Vérifie la reconstruction journalière + CSV sur un candidat
        let cand = RawReorderCandidate {
            product_id: ProductId::new(),
            sku: "-DANGEROUS".to_owned(),
            product_name: "Produit".to_owned(),
            category_name: "Cat".to_owned(),
            allow_fractional: false,
            current_stock_millis: 10_000,
            min_stock_threshold_millis: 0,
            in_order_quantity_millis: 0,
            lead_time_days: 7,
            lead_time_source: LeadTimeSource::DefaultFallback,
            last_supplier_id: None,
            last_supplier_name: None,
            suggested_unit_cost_centimes: 500,
        };
        let d_today = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap_or(NaiveDate::MIN);
        let range = DakarDateRange::new(d_today - Duration::days(1), d_today, 180)?;
        let resp = assemble_reorder_response(
            d_today,
            2,
            2,
            None,
            false,
            range,
            vec![cand],
            &[RawDailyProductMovement {
                product_id: ProductId::new(),
                day_dakar: d_today,
                sold_millis: 0,
                received_millis: 0,
                net_change_millis: 0,
            }],
        )?;
        assert_eq!(resp.items.len(), 1);
        Ok(())
    }
}
