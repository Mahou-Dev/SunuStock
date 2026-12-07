//! Handlers HTTP Axum pour le module **Analytique, Tableaux de bord & Prévisions**
//! (`/api/v1/analytics/*`).
//!
//! Tous les endpoints supportent le filtrage par dépôt et l'export CSV en streaming
//! (`?format=csv`, `Content-Type: text/csv; charset=utf-8`, `Cache-Control: no-store`),
//! à l'exception de `/summary` (JSON strict). Le rôle **Vendeur** obtient `403 Forbidden`
//! sur les endpoints stratégiques et tous les exports CSV (`ReportsExport`), et `200 OK`
//! strictement cloisonné sur `/summary` et `/sales` (`OwnSalesSummaryRead`).

use crate::AppState;
use crate::error::ApiError;
use crate::extractors::{PermAnalyticsDashboardRead, PermOwnSalesSummaryRead, RequirePermission};
use axum::Json;
use axum::body::Body;
use axum::extract::{Query, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use chrono::{NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use sunustock_application::{
    AppError, DormantProductsParams, MarginAnalyticsParams, ReorderForecastParams,
    SalesAnalyticsParams, StockValueParams, SummaryAnalyticsParams, TopProductsParams,
    TrendsAnalyticsParams,
};
use sunustock_shared::{
    AnalyticsSummaryResponse, DormantProductsResponse, MarginAnalyticsResponse, ProblemDetails,
    ReorderForecastResponse, SalesAnalyticsResponse, SalesTrendsResponse, StockValueResponse,
    TopProductsResponse,
};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
use utoipa::IntoParams;
use uuid::Uuid;

// =============================================================================
// Paramètres Query & Formatage Réponses (JSON / CSV streaming)
// =============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutputFormat {
    Json,
    Csv,
}

fn parse_format(raw: Option<&str>) -> Result<OutputFormat, ApiError> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(OutputFormat::Json),
        Some(val) if val.eq_ignore_ascii_case("json") => Ok(OutputFormat::Json),
        Some(val) if val.eq_ignore_ascii_case("csv") => Ok(OutputFormat::Csv),
        Some(other) => Err(ApiError::from(AppError::Validation {
            field: "format",
            message: format!("format invalide '{other}' (attendu 'json' ou 'csv')"),
        })),
    }
}

fn json_with_cache<T: Serialize>(body: &T, cache_control: &'static str) -> Response {
    let mut resp = (StatusCode::OK, Json(body)).into_response();
    let headers = resp.headers_mut();
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(cache_control),
    );
    headers.insert(header::VARY, HeaderValue::from_static("Authorization"));
    resp
}

fn stream_csv_response(prefix: &str, rows: Vec<String>) -> Response {
    let (tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(4);
    tokio::spawn(async move {
        for chunk in rows.chunks(256) {
            let total_len: usize = chunk.iter().map(String::len).sum();
            let mut buf = String::with_capacity(total_len);
            for line in chunk {
                buf.push_str(line);
            }
            if tx.send(Ok(Bytes::from(buf))).await.is_err() {
                return;
            }
        }
    });

    let disposition = format!(
        "attachment; filename=\"sunustock-{prefix}-{}.csv\"",
        Utc::now().format("%Y%m%dT%H%M%SZ")
    );
    let mut resp = (StatusCode::OK, Body::from_stream(ReceiverStream::new(rx))).into_response();
    let headers = resp.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/csv; charset=utf-8"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(header::VARY, HeaderValue::from_static("Authorization"));
    if let Ok(val) = HeaderValue::from_str(&disposition) {
        headers.insert(header::CONTENT_DISPOSITION, val);
    }
    resp
}

/// Paramètres de `GET /api/v1/analytics/stock-value`.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct StockValueQueryParams {
    /// Filtre optionnel sur un dépôt unique (UUID).
    pub warehouse_id: Option<Uuid>,
    /// Format de réponse (`json` par défaut, ou `csv` streaming).
    #[param(example = "json")]
    pub format: Option<String>,
}

/// Paramètres de `GET /api/v1/analytics/top-products`.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct TopProductsQueryParams {
    /// Date de début incluse (`YYYY-MM-DD`, fuseau `Africa/Dakar`). Défaut : `to - 29 jours`.
    pub from: Option<NaiveDate>,
    /// Date de fin incluse (`YYYY-MM-DD`, fuseau `Africa/Dakar`). Défaut : aujourd'hui.
    pub to: Option<NaiveDate>,
    /// Filtre optionnel par dépôt (UUID).
    pub warehouse_id: Option<Uuid>,
    /// Critère de classement (`revenue` par défaut, ou `quantity`).
    #[param(example = "revenue")]
    pub sort_by: Option<String>,
    /// Nombre d'éléments (`1..=50`, défaut `10`).
    #[param(example = 10)]
    pub limit: Option<usize>,
    /// Format de réponse (`json` ou `csv`).
    #[param(example = "json")]
    pub format: Option<String>,
}

/// Paramètres de `GET /api/v1/analytics/sales`.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SalesQueryParams {
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    /// Granularité temporelle (`daily` par défaut, ou `monthly`).
    #[param(example = "daily")]
    pub granularity: Option<String>,
    pub warehouse_id: Option<Uuid>,
    #[param(example = "json")]
    pub format: Option<String>,
}

/// Paramètres de `GET /api/v1/analytics/margin`.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct MarginQueryParams {
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    /// Granularité temporelle (`daily` par défaut, ou `monthly`).
    #[param(example = "daily")]
    pub granularity: Option<String>,
    pub warehouse_id: Option<Uuid>,
    #[param(example = "json")]
    pub format: Option<String>,
}

/// Paramètres de `GET /api/v1/analytics/trends`.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct TrendsQueryParams {
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    pub warehouse_id: Option<Uuid>,
    #[param(example = "json")]
    pub format: Option<String>,
}

/// Paramètres de `GET /api/v1/analytics/dormant-products`.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct DormantQueryParams {
    /// Nombre de jours sans vente (`1..=365`, défaut `30`).
    #[param(example = 30)]
    pub days: Option<i64>,
    pub warehouse_id: Option<Uuid>,
    #[param(example = "json")]
    pub format: Option<String>,
}

/// Paramètres de `GET /api/v1/analytics/reorder-forecast`.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ReorderForecastQueryParams {
    /// Fenêtre de calcul `CMD` en jours (`1..=180`, défaut `30`).
    #[param(example = 30)]
    pub window_days: Option<i64>,
    /// Stock de sécurité en jours (`0..=90`, défaut `7`).
    #[param(example = 7)]
    pub safety_days: Option<u16>,
    pub warehouse_id: Option<Uuid>,
    /// Ne retourner que les produits avec quantité suggérée > 0 (défaut `true`).
    pub only_needed: Option<bool>,
    #[param(example = "json")]
    pub format: Option<String>,
}

/// Paramètres de `GET /api/v1/analytics/summary`.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SummaryQueryParams {
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    pub warehouse_id: Option<Uuid>,
    /// Seuil d'inactivité (en jours) pour le compteur de produits dormants (défaut `30`).
    pub dormant_days: Option<i64>,
}

// =============================================================================
// Handlers HTTP Axum (8 routes /api/v1/analytics/*)
// =============================================================================

/// Valeur du stock en temps réel au CUMP (`GET /api/v1/analytics/stock-value`).
#[utoipa::path(
    get,
    path = "/api/v1/analytics/stock-value",
    tag = "analytics",
    security(("bearer_auth" = [])),
    params(StockValueQueryParams),
    responses(
        (status = 200, description = "Valorisation vendable, périmée et physique totale au CUMP", body = StockValueResponse),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Accès réservé Admin / Gestionnaire", body = ProblemDetails),
        (status = 422, description = "Paramètre invalide", body = ProblemDetails)
    )
)]
pub async fn stock_value_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermAnalyticsDashboardRead>,
    Query(query): Query<StockValueQueryParams>,
) -> Result<Response, ApiError> {
    let format = parse_format(query.format.as_deref())?;
    let params = StockValueParams {
        warehouse_id: query.warehouse_id,
    };
    match format {
        OutputFormat::Json => {
            let res = state.analytics().get_stock_value(&actor, &params).await?;
            Ok(json_with_cache(&res, "no-store"))
        }
        OutputFormat::Csv => {
            let rows = state
                .analytics()
                .export_stock_value_csv(&actor, &params)
                .await?;
            Ok(stream_csv_response("stock-value", rows))
        }
    }
}

/// Top N des produits vendus (`GET /api/v1/analytics/top-products`).
#[utoipa::path(
    get,
    path = "/api/v1/analytics/top-products",
    tag = "analytics",
    security(("bearer_auth" = [])),
    params(TopProductsQueryParams),
    responses(
        (status = 200, description = "Top produits par CA ou quantité avec comparaison N-1", body = TopProductsResponse),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Accès réservé Admin / Gestionnaire", body = ProblemDetails),
        (status = 422, description = "Période, tri ou limite invalide", body = ProblemDetails)
    )
)]
pub async fn top_products_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermAnalyticsDashboardRead>,
    Query(query): Query<TopProductsQueryParams>,
) -> Result<Response, ApiError> {
    let format = parse_format(query.format.as_deref())?;
    let params = TopProductsParams {
        from: query.from,
        to: query.to,
        warehouse_id: query.warehouse_id,
        sort_by: query.sort_by,
        limit: query.limit,
    };
    match format {
        OutputFormat::Json => {
            let res = state.analytics().get_top_products(&actor, &params).await?;
            Ok(json_with_cache(&res, "private, max-age=30"))
        }
        OutputFormat::Csv => {
            let rows = state
                .analytics()
                .export_top_products_csv(&actor, &params)
                .await?;
            Ok(stream_csv_response("top-products", rows))
        }
    }
}

/// Chiffre d'affaires journalier et mensuel (`GET /api/v1/analytics/sales`).
#[utoipa::path(
    get,
    path = "/api/v1/analytics/sales",
    tag = "analytics",
    security(("bearer_auth" = [])),
    params(SalesQueryParams),
    responses(
        (status = 200, description = "Séries complètes (avec zéros), total, moyenne, médiane ; cloisonné au Vendeur le cas échéant", body = SalesAnalyticsResponse),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Dépôt non autorisé ou export CSV interdit au Vendeur", body = ProblemDetails),
        (status = 422, description = "Période ou granularité invalide", body = ProblemDetails)
    )
)]
pub async fn sales_analytics_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermOwnSalesSummaryRead>,
    Query(query): Query<SalesQueryParams>,
) -> Result<Response, ApiError> {
    let format = parse_format(query.format.as_deref())?;
    let params = SalesAnalyticsParams {
        from: query.from,
        to: query.to,
        granularity: query.granularity,
        warehouse_id: query.warehouse_id,
    };
    match format {
        OutputFormat::Json => {
            let res = state.analytics().get_sales(&actor, &params).await?;
            Ok(json_with_cache(&res, "private, max-age=30"))
        }
        OutputFormat::Csv => {
            let rows = state.analytics().export_sales_csv(&actor, &params).await?;
            Ok(stream_csv_response("sales", rows))
        }
    }
}

/// Marge brute HT par période et par catégorie (`GET /api/v1/analytics/margin`).
#[utoipa::path(
    get,
    path = "/api/v1/analytics/margin",
    tag = "analytics",
    security(("bearer_auth" = [])),
    params(MarginQueryParams),
    responses(
        (status = 200, description = "Marge brute HT (CA HT - COGS HT) arrondie par ligne puis sommée", body = MarginAnalyticsResponse),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Accès réservé Admin / Gestionnaire", body = ProblemDetails),
        (status = 422, description = "Période ou granularité invalide", body = ProblemDetails)
    )
)]
pub async fn margin_analytics_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermAnalyticsDashboardRead>,
    Query(query): Query<MarginQueryParams>,
) -> Result<Response, ApiError> {
    let format = parse_format(query.format.as_deref())?;
    let params = MarginAnalyticsParams {
        from: query.from,
        to: query.to,
        granularity: query.granularity,
        warehouse_id: query.warehouse_id,
    };
    match format {
        OutputFormat::Json => {
            let res = state.analytics().get_margin(&actor, &params).await?;
            Ok(json_with_cache(&res, "private, max-age=30"))
        }
        OutputFormat::Csv => {
            let rows = state.analytics().export_margin_csv(&actor, &params).await?;
            Ok(stream_csv_response("margin", rows))
        }
    }
}

/// Tendances des ventes avec moyennes mobiles `MA7` / `MA30` (`GET /api/v1/analytics/trends`).
#[utoipa::path(
    get,
    path = "/api/v1/analytics/trends",
    tag = "analytics",
    security(("bearer_auth" = [])),
    params(TrendsQueryParams),
    responses(
        (status = 200, description = "Série journalière avec MA7 et MA30 préchauffées sur J-29", body = SalesTrendsResponse),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Accès réservé Admin / Gestionnaire", body = ProblemDetails),
        (status = 422, description = "Période invalide", body = ProblemDetails)
    )
)]
pub async fn trends_analytics_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermAnalyticsDashboardRead>,
    Query(query): Query<TrendsQueryParams>,
) -> Result<Response, ApiError> {
    let format = parse_format(query.format.as_deref())?;
    let params = TrendsAnalyticsParams {
        from: query.from,
        to: query.to,
        warehouse_id: query.warehouse_id,
    };
    match format {
        OutputFormat::Json => {
            let res = state.analytics().get_trends(&actor, &params).await?;
            Ok(json_with_cache(&res, "private, max-age=30"))
        }
        OutputFormat::Csv => {
            let rows = state.analytics().export_trends_csv(&actor, &params).await?;
            Ok(stream_csv_response("trends", rows))
        }
    }
}

/// Produits dormants / sans rotation (`GET /api/v1/analytics/dormant-products`).
#[utoipa::path(
    get,
    path = "/api/v1/analytics/dormant-products",
    tag = "analytics",
    security(("bearer_auth" = [])),
    params(DormantQueryParams),
    responses(
        (status = 200, description = "Produits actifs en stock sans vente sur les N derniers jours", body = DormantProductsResponse),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Accès réservé Admin / Gestionnaire", body = ProblemDetails),
        (status = 422, description = "Seuil de jours invalide", body = ProblemDetails)
    )
)]
pub async fn dormant_products_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermAnalyticsDashboardRead>,
    Query(query): Query<DormantQueryParams>,
) -> Result<Response, ApiError> {
    let format = parse_format(query.format.as_deref())?;
    let params = DormantProductsParams {
        days: query.days,
        warehouse_id: query.warehouse_id,
    };
    match format {
        OutputFormat::Json => {
            let res = state
                .analytics()
                .get_dormant_products(&actor, &params)
                .await?;
            Ok(json_with_cache(&res, "private, max-age=30"))
        }
        OutputFormat::Csv => {
            let rows = state
                .analytics()
                .export_dormant_products_csv(&actor, &params)
                .await?;
            Ok(stream_csv_response("dormant-products", rows))
        }
    }
}

/// Prévisions de réapprovisionnement (`GET /api/v1/analytics/reorder-forecast`).
#[utoipa::path(
    get,
    path = "/api/v1/analytics/reorder-forecast",
    tag = "analytics",
    security(("bearer_auth" = [])),
    params(ReorderForecastQueryParams),
    responses(
        (status = 200, description = "CMD hors ruptures complètes, couverture, commandes en cours déduites et suggestion", body = ReorderForecastResponse),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Accès réservé Admin / Gestionnaire", body = ProblemDetails),
        (status = 422, description = "Fenêtre ou stock de sécurité invalide", body = ProblemDetails)
    )
)]
pub async fn reorder_forecast_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermAnalyticsDashboardRead>,
    Query(query): Query<ReorderForecastQueryParams>,
) -> Result<Response, ApiError> {
    let format = parse_format(query.format.as_deref())?;
    let params = ReorderForecastParams {
        window_days: query.window_days,
        safety_days: query.safety_days,
        warehouse_id: query.warehouse_id,
        only_needed: query.only_needed,
    };
    match format {
        OutputFormat::Json => {
            let res = state
                .analytics()
                .get_reorder_forecast(&actor, &params)
                .await?;
            Ok(json_with_cache(&res, "private, max-age=30"))
        }
        OutputFormat::Csv => {
            let rows = state
                .analytics()
                .export_reorder_forecast_csv(&actor, &params)
                .await?;
            Ok(stream_csv_response("reorder-forecast", rows))
        }
    }
}

/// Synthèse KPI du tableau de bord (`GET /api/v1/analytics/summary`).
#[utoipa::path(
    get,
    path = "/api/v1/analytics/summary",
    tag = "analytics",
    security(("bearer_auth" = [])),
    params(SummaryQueryParams),
    responses(
        (status = 200, description = "KPI synthétiques (vue Vendeur restreinte à ses propres ventes sans coûts/stock)", body = AnalyticsSummaryResponse),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Accès interdit au dépôt demandé", body = ProblemDetails),
        (status = 422, description = "Paramètre invalide", body = ProblemDetails)
    )
)]
pub async fn analytics_summary_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermOwnSalesSummaryRead>,
    Query(query): Query<SummaryQueryParams>,
) -> Result<Response, ApiError> {
    let params = SummaryAnalyticsParams {
        from: query.from,
        to: query.to,
        warehouse_id: query.warehouse_id,
        dormant_days: query.dormant_days,
    };
    let res = state.analytics().get_summary(&actor, &params).await?;
    Ok(json_with_cache(&res, "no-store"))
}
