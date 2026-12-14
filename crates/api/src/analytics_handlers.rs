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
use crate::extractors::{
    ApiQuery, PermAnalyticsDashboardRead, PermOwnSalesSummaryRead, RequirePermission,
};
use axum::Json;
use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use chrono::Utc;
use serde::Serialize;
use sunustock_application::{
    AppError, DormantProductsParams, MarginAnalyticsParams, ReorderForecastParams,
    SalesAnalyticsParams, StockValueParams, SummaryAnalyticsParams, TopProductsParams,
    TrendsAnalyticsParams,
};
use sunustock_shared::{
    AnalyticsSummaryResponse, DormantProductsResponse, DormantQueryParams, MarginAnalyticsResponse,
    MarginQueryParams, ProblemDetails, ReorderForecastQueryParams, ReorderForecastResponse,
    SalesAnalyticsResponse, SalesQueryParams, SalesTrendsResponse, StockValueQueryParams,
    StockValueResponse, SummaryQueryParams, TopProductsQueryParams, TopProductsResponse,
    TrendsQueryParams,
};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;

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

// =============================================================================
// Handlers HTTP Axum (8 routes /api/v1/analytics/*)
// =============================================================================

/// Valeur du stock en temps réel au CUMP (`GET /api/v1/analytics/stock-value`).
#[utoipa::path(
    get,
    path = "/api/v1/analytics/stock-value",
    tag = "Analytique",
    summary = "Valorisation temps réel du stock au CUMP",
    description = "Calcule en base la valeur vendable (hors lots périmés), périmée et physique totale au CUMP courant. Supporte `?format=csv`. Exige `analytics.dashboard_read` (`Admin`, `StockManager`).",
    security(("bearer_auth" = [])),
    params(StockValueQueryParams),
    responses(
        (
            status = 200,
            description = "Valorisation vendable, périmée et physique totale au CUMP (JSON ou CSV selon `?format=csv`)",
            content(
                (StockValueResponse = "application/json"),
                (String = "text/csv; charset=utf-8")
            ),
            headers(("Cache-Control" = String, description = "`private, max-age=30` (JSON) ou `no-store` (CSV)"))
        ),
        (status = 400, description = "Paramètres de requête invalides", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Accès réservé Admin / Gestionnaire", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Paramètre invalide", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn stock_value_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermAnalyticsDashboardRead>,
    ApiQuery(query): ApiQuery<StockValueQueryParams>,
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
    tag = "Analytique",
    summary = "Classement des produits les plus vendus",
    description = "Top produits par CA ou quantité sur la période avec comparaison à la période N-1 (retours clients déduits à leur date). Supporte `?format=csv`. Exige `analytics.dashboard_read`.",
    security(("bearer_auth" = [])),
    params(TopProductsQueryParams),
    responses(
        (
            status = 200,
            description = "Top produits par CA ou quantité avec comparaison N-1 (JSON ou CSV selon `?format=csv`)",
            content(
                (TopProductsResponse = "application/json"),
                (String = "text/csv; charset=utf-8")
            ),
            headers(("Cache-Control" = String, description = "`private, max-age=30` (JSON) ou `no-store` (CSV)"))
        ),
        (status = 400, description = "Paramètres de requête invalides", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Accès réservé Admin / Gestionnaire", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Période, tri ou limite invalide", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn top_products_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermAnalyticsDashboardRead>,
    ApiQuery(query): ApiQuery<TopProductsQueryParams>,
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
    tag = "Analytique",
    summary = "Séries temporelles de chiffre d'affaires",
    description = "Séries continues (`day` | `week` | `month` en `Africa/Dakar`) incluant les jours à 0. Le rôle `Seller` est cloisonné à ses dépôts sans coûts ni export CSV. Exige `analytics.own_sales_read`.",
    security(("bearer_auth" = [])),
    params(SalesQueryParams),
    responses(
        (
            status = 200,
            description = "Séries complètes (avec zéros), total, moyenne, médiane (JSON ou CSV selon `?format=csv`)",
            content(
                (SalesAnalyticsResponse = "application/json"),
                (String = "text/csv; charset=utf-8")
            ),
            headers(("Cache-Control" = String, description = "`no-store`"))
        ),
        (status = 400, description = "Paramètres de requête invalides", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Dépôt non autorisé ou export CSV interdit au Vendeur", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Période ou granularité invalide", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn sales_analytics_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermOwnSalesSummaryRead>,
    ApiQuery(query): ApiQuery<SalesQueryParams>,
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
    tag = "Analytique",
    summary = "Marge brute HT estimée par période et catégorie",
    description = "Calcule la marge brute HT (`CA HT - COGS HT` au CUMP courant/historique, arrondie par ligne puis sommée). Supporte `?format=csv`. Exige `analytics.dashboard_read` (`Admin`, `StockManager`).",
    security(("bearer_auth" = [])),
    params(MarginQueryParams),
    responses(
        (
            status = 200,
            description = "Marge brute HT (JSON ou CSV selon `?format=csv`)",
            content(
                (MarginAnalyticsResponse = "application/json"),
                (String = "text/csv; charset=utf-8")
            ),
            headers(("Cache-Control" = String, description = "`private, max-age=30` (JSON) ou `no-store` (CSV)"))
        ),
        (status = 400, description = "Paramètres de requête invalides", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Accès réservé Admin / Gestionnaire", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Période ou granularité invalide", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn margin_analytics_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermAnalyticsDashboardRead>,
    ApiQuery(query): ApiQuery<MarginQueryParams>,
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
    tag = "Analytique",
    summary = "Tendances CA/quantités et moyennes mobiles MA7/MA30",
    description = "Série journalière des ventes avec moyennes mobiles 7 et 30 jours préchauffées sur J-29. Supporte `?format=csv`. Exige `analytics.dashboard_read`.",
    security(("bearer_auth" = [])),
    params(TrendsQueryParams),
    responses(
        (
            status = 200,
            description = "Série journalière avec MA7 et MA30 (JSON ou CSV selon `?format=csv`)",
            content(
                (SalesTrendsResponse = "application/json"),
                (String = "text/csv; charset=utf-8")
            ),
            headers(("Cache-Control" = String, description = "`private, max-age=30` (JSON) ou `no-store` (CSV)"))
        ),
        (status = 400, description = "Paramètres de requête invalides", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Accès réservé Admin / Gestionnaire", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Période invalide", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn trends_analytics_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermAnalyticsDashboardRead>,
    ApiQuery(query): ApiQuery<TrendsQueryParams>,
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
    tag = "Analytique",
    summary = "Produits dormants et valeur immobilisée au CUMP",
    description = "Détecte les produits actifs en stock sans aucune vente ni sortie sur les `days` derniers jours. Supporte `?format=csv`. Exige `analytics.dashboard_read`.",
    security(("bearer_auth" = [])),
    params(DormantQueryParams),
    responses(
        (
            status = 200,
            description = "Produits actifs en stock sans sortie sur les N derniers jours (JSON ou CSV selon `?format=csv`)",
            content(
                (DormantProductsResponse = "application/json"),
                (String = "text/csv; charset=utf-8")
            ),
            headers(("Cache-Control" = String, description = "`private, max-age=30` (JSON) ou `no-store` (CSV)"))
        ),
        (status = 400, description = "Paramètres de requête invalides", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Accès réservé Admin / Gestionnaire", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Seuil de jours invalide", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn dormant_products_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermAnalyticsDashboardRead>,
    ApiQuery(query): ApiQuery<DormantQueryParams>,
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
    tag = "Analytique",
    summary = "Prévision de réapprovisionnement et quantités suggérées",
    description = "Calcule la consommation moyenne journalière (hors jours de rupture complète), la couverture en jours, la date de rupture estimée et la quantité suggérée après déduction des BC en cours (`lead_time_source`). Supporte `?format=csv`. Exige `analytics.dashboard_read`.",
    security(("bearer_auth" = [])),
    params(ReorderForecastQueryParams),
    responses(
        (
            status = 200,
            description = "Prévisions de réapprovisionnement priorisées (JSON ou CSV selon `?format=csv`)",
            content(
                (ReorderForecastResponse = "application/json"),
                (String = "text/csv; charset=utf-8")
            ),
            headers(("Cache-Control" = String, description = "`private, max-age=30` (JSON) ou `no-store` (CSV)"))
        ),
        (status = 400, description = "Paramètres de requête invalides", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Accès réservé Admin / Gestionnaire", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Fenêtre ou stock de sécurité invalide", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn reorder_forecast_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermAnalyticsDashboardRead>,
    ApiQuery(query): ApiQuery<ReorderForecastQueryParams>,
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
    tag = "Analytique",
    summary = "Synthèse KPI du jour et de la période",
    description = "Retourne les ventes du jour, alertes ouvertes, BC en cours et lots proches de péremption. Le rôle `Seller` ne reçoit que ses propres ventes sans coûts ni valeur stock. Exige `analytics.own_sales_read`.",
    security(("bearer_auth" = [])),
    params(SummaryQueryParams),
    responses(
        (
            status = 200,
            description = "KPI synthétiques",
            body = AnalyticsSummaryResponse,
            headers(("Cache-Control" = String, description = "`no-store`"))
        ),
        (status = 400, description = "Paramètres de requête invalides", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 401, description = "Non authentifié", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 403, description = "Accès interdit au dépôt demandé", body = ProblemDetails, content_type = "application/problem+json"),
        (status = 422, description = "Paramètre invalide", body = ProblemDetails, content_type = "application/problem+json")
    )
)]
pub async fn analytics_summary_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermOwnSalesSummaryRead>,
    ApiQuery(query): ApiQuery<SummaryQueryParams>,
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
