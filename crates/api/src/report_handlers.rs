//! Handlers HTTP Axum pour les **Exports PDF & Excel (`.xlsx`)** (`SunuStock` — P12).
//!
//! Tous les endpoints :
//! - exigent `Permission::ReportsExport` (`Seller` rejeté `403 Forbidden`) ;
//! - appliquent un cloisonnement dépôt **fail-closed** sur `user_warehouses` pour le `StockManager` ;
//! - retournent des en-têtes binaires sécurisés (`Content-Disposition` sanitisé côté serveur,
//!   `Cache-Control: no-store`, `Vary: Authorization`) ;
//! - diffusent la charge utile par blocs de 64 Kio (`Body::from_stream`).

use crate::AppState;
use crate::error::ApiError;
use crate::extractors::{ApiPath, ApiQuery, ClientContext, PermReportsExport, RequirePermission};
use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use sunustock_application::RenderedReport;
use sunustock_domain::PurchaseOrderId;
use sunustock_shared::{
    AnalyticsReportQueryDto, InventoryReportQueryDto, ProblemDetails, ProductsReportQueryDto,
    PurchaseOrdersReportQueryDto, StockMovementsReportQueryDto,
};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
use uuid::Uuid;

/// Taille d'un segment de streaming HTTP pour les réponses PDF / `.xlsx` (64 Kio).
const REPORT_STREAM_CHUNK_BYTES: usize = 64 * 1024;

/// Content-Type normalisé Excel 2007+ (`.xlsx`).
const XLSX_MIME: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";

fn stream_report_response(rendered: RenderedReport) -> Response {
    let RenderedReport {
        bytes,
        content_type,
        filename,
        row_count: _,
        total_centimes: _,
    } = rendered;

    let (tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(4);
    let payload = Bytes::from(bytes);
    tokio::spawn(async move {
        let mut offset = 0usize;
        while offset < payload.len() {
            let end = (offset + REPORT_STREAM_CHUNK_BYTES).min(payload.len());
            if tx.send(Ok(payload.slice(offset..end))).await.is_err() {
                return;
            }
            offset = end;
        }
    });

    let mut response = (StatusCode::OK, Body::from_stream(ReceiverStream::new(rx))).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(header::VARY, HeaderValue::from_static("Authorization"));

    let disposition_value = format!("attachment; filename=\"{filename}\"");
    if let Ok(header_val) = HeaderValue::from_str(&disposition_value) {
        headers.insert(header::CONTENT_DISPOSITION, header_val);
    }

    response
}

/// Exporte l'état d'inventaire valorisé au CUMP au format **PDF** (`GET /api/v1/reports/inventory.pdf`).
#[utoipa::path(
    get,
    path = "/api/v1/reports/inventory.pdf",
    tag = "reports",
    security(("bearer_auth" = [])),
    params(InventoryReportQueryDto),
    responses(
        (status = 200, description = "Document PDF A4 valorisé au CUMP courant avec sous-totaux dépôt/catégorie", content_type = "application/pdf", body = Vec<u8>),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Accès interdit (rôle Vendeur ou dépôt non affecté)", body = ProblemDetails),
        (status = 422, description = "Date d'arrêté future ou plafond PDF (2 000 lignes) dépassé", body = ProblemDetails),
        (status = 503, description = "Capacité de génération saturée (avec Retry-After)", body = ProblemDetails)
    )
)]
pub async fn export_inventory_pdf_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermReportsExport>,
    ClientContext(ctx): ClientContext,
    ApiQuery(query): ApiQuery<InventoryReportQueryDto>,
) -> Result<Response, ApiError> {
    let rendered = state
        .reports()?
        .export_inventory_pdf(&actor, &ctx, &query)
        .await?;
    Ok(stream_report_response(rendered))
}

/// Exporte l'état d'inventaire valorisé au CUMP au format **Excel (`.xlsx`)** (`GET /api/v1/reports/inventory.xlsx`).
#[utoipa::path(
    get,
    path = "/api/v1/reports/inventory.xlsx",
    tag = "reports",
    security(("bearer_auth" = [])),
    params(InventoryReportQueryDto),
    responses(
        (status = 200, description = "Classeur Excel multi-onglets (Détail, Synthèse, Métadonnées)", content_type = XLSX_MIME, body = Vec<u8>),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Accès interdit (rôle Vendeur ou dépôt non affecté)", body = ProblemDetails),
        (status = 422, description = "Date d'arrêté future ou plafond XLSX (10 000 lignes) dépassé", body = ProblemDetails),
        (status = 503, description = "Capacité de génération saturée (avec Retry-After)", body = ProblemDetails)
    )
)]
pub async fn export_inventory_xlsx_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermReportsExport>,
    ClientContext(ctx): ClientContext,
    ApiQuery(query): ApiQuery<InventoryReportQueryDto>,
) -> Result<Response, ApiError> {
    let rendered = state
        .reports()?
        .export_inventory_xlsx(&actor, &ctx, &query)
        .await?;
    Ok(stream_report_response(rendered))
}

/// Exporte la fiche officielle d'un bon de commande au format **PDF** (`GET /api/v1/purchase-orders/{id}/pdf`).
#[utoipa::path(
    get,
    path = "/api/v1/purchase-orders/{id}/pdf",
    tag = "reports",
    security(("bearer_auth" = [])),
    params(("id" = Uuid, Path, description = "Identifiant UUID du bon de commande")),
    responses(
        (status = 200, description = "Bon de commande PDF avec filigrane BROUILLON/ANNULÉ éventuel et pagination Page i / N", content_type = "application/pdf", body = Vec<u8>),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Accès interdit (rôle Vendeur ou dépôt du bon hors périmètre)", body = ProblemDetails),
        (status = 404, description = "Bon de commande introuvable", body = ProblemDetails),
        (status = 422, description = "Plafond de lignes PDF dépassé", body = ProblemDetails),
        (status = 503, description = "Capacité de génération saturée (avec Retry-After)", body = ProblemDetails)
    )
)]
pub async fn export_purchase_order_pdf_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermReportsExport>,
    ClientContext(ctx): ClientContext,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Response, ApiError> {
    let rendered = state
        .reports()?
        .export_purchase_order_pdf(&actor, &ctx, PurchaseOrderId::from_uuid(id))
        .await?;
    Ok(stream_report_response(rendered))
}

/// Exporte le catalogue produits avec stock et valorisation CUMP en **`.xlsx`** (`GET /api/v1/reports/products.xlsx`).
#[utoipa::path(
    get,
    path = "/api/v1/reports/products.xlsx",
    tag = "reports",
    security(("bearer_auth" = [])),
    params(ProductsReportQueryDto),
    responses(
        (status = 200, description = "Classeur Excel du catalogue produits (constant_memory)", content_type = XLSX_MIME, body = Vec<u8>),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Accès interdit (rôle Vendeur ou dépôt hors périmètre)", body = ProblemDetails),
        (status = 422, description = "Plafond de 10 000 lignes dépassé ou paramètre invalide", body = ProblemDetails),
        (status = 503, description = "Capacité de génération saturée (avec Retry-After)", body = ProblemDetails)
    )
)]
pub async fn export_products_xlsx_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermReportsExport>,
    ClientContext(ctx): ClientContext,
    ApiQuery(query): ApiQuery<ProductsReportQueryDto>,
) -> Result<Response, ApiError> {
    let rendered = state
        .reports()?
        .export_products_xlsx(&actor, &ctx, &query)
        .await?;
    Ok(stream_report_response(rendered))
}

/// Exporte le journal des mouvements de stock sur une période bornée en **`.xlsx`** (`GET /api/v1/reports/stock-movements.xlsx`).
#[utoipa::path(
    get,
    path = "/api/v1/reports/stock-movements.xlsx",
    tag = "reports",
    security(("bearer_auth" = [])),
    params(StockMovementsReportQueryDto),
    responses(
        (status = 200, description = "Classeur Excel du journal des mouvements (from/to obligatoires, max 366 jours et 10 000 lignes)", content_type = XLSX_MIME, body = Vec<u8>),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Accès interdit (rôle Vendeur ou dépôt hors périmètre)", body = ProblemDetails),
        (status = 422, description = "Période absente/invalide (> 366 jours), type inconnu ou plafond dépassé", body = ProblemDetails),
        (status = 503, description = "Capacité de génération saturée (avec Retry-After)", body = ProblemDetails)
    )
)]
pub async fn export_stock_movements_xlsx_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermReportsExport>,
    ClientContext(ctx): ClientContext,
    ApiQuery(query): ApiQuery<StockMovementsReportQueryDto>,
) -> Result<Response, ApiError> {
    let rendered = state
        .reports()?
        .export_stock_movements_xlsx(&actor, &ctx, &query)
        .await?;
    Ok(stream_report_response(rendered))
}

/// Exporte le registre des bons de commande en **`.xlsx`** (`GET /api/v1/reports/purchase-orders.xlsx`).
#[utoipa::path(
    get,
    path = "/api/v1/reports/purchase-orders.xlsx",
    tag = "reports",
    security(("bearer_auth" = [])),
    params(PurchaseOrdersReportQueryDto),
    responses(
        (status = 200, description = "Classeur Excel des bons de commande fournisseurs", content_type = XLSX_MIME, body = Vec<u8>),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Accès interdit (rôle Vendeur ou dépôt hors périmètre)", body = ProblemDetails),
        (status = 422, description = "Filtres invalides ou plafond de 10 000 lignes dépassé", body = ProblemDetails),
        (status = 503, description = "Capacité de génération saturée (avec Retry-After)", body = ProblemDetails)
    )
)]
pub async fn export_purchase_orders_xlsx_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermReportsExport>,
    ClientContext(ctx): ClientContext,
    ApiQuery(query): ApiQuery<PurchaseOrdersReportQueryDto>,
) -> Result<Response, ApiError> {
    let rendered = state
        .reports()?
        .export_purchase_orders_xlsx(&actor, &ctx, &query)
        .await?;
    Ok(stream_report_response(rendered))
}

/// Exporte le classeur multi-onglets des indicateurs analytiques P11 en **`.xlsx`** (`GET /api/v1/reports/analytics.xlsx`).
#[utoipa::path(
    get,
    path = "/api/v1/reports/analytics.xlsx",
    tag = "reports",
    security(("bearer_auth" = [])),
    params(AnalyticsReportQueryDto),
    responses(
        (status = 200, description = "Classeur Excel 8 onglets (Synthèse, Ventes, Marge HT, Top Produits, Tendances, Dormants, Réapprovisionnement, Métadonnées)", content_type = XLSX_MIME, body = Vec<u8>),
        (status = 401, description = "Non authentifié", body = ProblemDetails),
        (status = 403, description = "Accès interdit (rôle Vendeur ou dépôt hors périmètre)", body = ProblemDetails),
        (status = 422, description = "Période ou paramètres invalides", body = ProblemDetails),
        (status = 503, description = "Capacité de génération saturée (avec Retry-After)", body = ProblemDetails)
    )
)]
pub async fn export_analytics_xlsx_handler(
    State(state): State<AppState>,
    RequirePermission(actor, _): RequirePermission<PermReportsExport>,
    ClientContext(ctx): ClientContext,
    ApiQuery(query): ApiQuery<AnalyticsReportQueryDto>,
) -> Result<Response, ApiError> {
    let rendered = state
        .reports()?
        .export_analytics_xlsx(&actor, &ctx, &query)
        .await?;
    Ok(stream_report_response(rendered))
}
