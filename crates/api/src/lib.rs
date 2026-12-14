//! Adaptateur HTTP entrant (`Axum`), sécurité RBAC, rate-limiting et contrat `OpenAPI` (`utoipa`) de `SunuStock`.

pub mod alert_handlers;
pub mod analytics_handlers;
pub mod audit_handlers;
pub mod catalog_handlers;
pub mod error;
pub mod extractors;
pub mod frontend;
pub mod handlers;
pub mod openapi;
pub mod payment_handlers;
pub mod purchasing_handlers;
pub mod report_handlers;
pub mod routes;
pub mod stock_handlers;
pub mod tls_server;

pub use error::ApiError;
pub use extractors::{
    AdminOnly, ApiJson, ApiMultipart, ApiPath, ApiQuery, AuthUser, ClientContext, ManagerOrAdmin,
    OptionalApiJson, PermAlertBannerRead, PermAlertManage, PermAnalyticsDashboardRead,
    PermAuditLogRead, PermCatalogArchive, PermCatalogRead, PermCatalogWrite,
    PermNotificationsManage, PermOwnSalesSummaryRead, PermPurchaseOrderRead,
    PermPurchaseOrderReceive, PermPurchaseOrderWrite, PermReportsExport, PermSaleCreate,
    PermStockLossAndAdjustment, PermStockMovementsRead, PermStockRead, PermStockTransfer,
    PermSupplierPaymentManage, PermSupplierPaymentRead, PermSupplierRead, PermSupplierWrite,
    PermUsersManage, PermissionRequirement, RequirePermission, RequireRole, RoleRequirement,
};
pub use openapi::{ApiDoc, build_openapi_spec};
pub use routes::{RouteAccess, RouteDescriptor, registered_routes};
pub use tls_server::serve_tls;

use axum::body::Body;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderName, HeaderValue, Method, Request, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
use std::path::PathBuf;
use std::time::Duration;
use sunustock_application::{
    AlertService, AnalyticsService, AppError, AuditService, AuthService, CatalogService,
    HealthService, PurchasingService, ReportService, StockService, SupplierPaymentService,
};
use sunustock_infrastructure::AppConfig;
use sunustock_shared::{HealthResponse, ReadinessResponse};
use tower_governor::errors::GovernorError;
use tower_governor::key_extractor::KeyExtractor;
use tower_http::cors::CorsLayer;
use tower_http::request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer};
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::trace::TraceLayer;
use utoipa_swagger_ui::SwaggerUi;

/// Nom du service exposé sur les endpoints de santé et dans `OpenAPI`.
pub const SERVICE_NAME: &str = "sunustock-api";

/// Version issue de `Cargo.toml`.
pub const SERVICE_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Paramètres HTTP de sécurité injectés dans le routeur Axum.
#[derive(Debug, Clone)]
pub struct SecurityHttpConfig {
    /// Origines CORS explicitement autorisées.
    pub cors_allowed_origins: Vec<String>,
    /// Cadence de recharge du rate-limiter `/api/v1/auth/*` (secondes par jeton ou requêtes/sec).
    pub auth_rate_limit_per_second: u64,
    /// Rafale maximale autorisée par IP sur `/api/v1/auth/*`.
    pub auth_rate_limit_burst: u32,
    /// Durée du cookie refresh token en secondes.
    pub refresh_ttl_seconds: u64,
    /// Active l'attribut `Secure` sur le cookie `HttpOnly` (vrai en production).
    pub secure_cookies: bool,
    /// Active `/swagger-ui` et `/api-docs/openapi.json` (`true` en dev/test, `false` par défaut en prod).
    pub openapi_enabled: bool,
    /// URL serveur optionnelle ajoutée à la section `servers` d'`OpenAPI`.
    pub openapi_server_url: Option<String>,
    /// Répertoire du bundle frontend statique servi en mono-origine (`FRONTEND_DIST_DIR`).
    pub frontend_dist_dir: Option<PathBuf>,
}

impl SecurityHttpConfig {
    /// Dérive la configuration HTTP de sécurité depuis `AppConfig`.
    #[must_use]
    pub fn from_app_config(config: &AppConfig) -> Self {
        Self {
            cors_allowed_origins: config.cors_allowed_origins.clone(),
            auth_rate_limit_per_second: config.auth_rate_limit_per_second,
            auth_rate_limit_burst: config.auth_rate_limit_burst,
            refresh_ttl_seconds: config.jwt_refresh_ttl_seconds,
            secure_cookies: config.cookie_secure,
            openapi_enabled: config.openapi_enabled,
            openapi_server_url: config.openapi_server_url.clone(),
            frontend_dist_dir: config.frontend_dist_dir.clone(),
        }
    }
}

impl Default for SecurityHttpConfig {
    fn default() -> Self {
        Self {
            cors_allowed_origins: vec!["http://localhost:8081".to_owned()],
            auth_rate_limit_per_second: 2,
            auth_rate_limit_burst: 10,
            refresh_ttl_seconds: 604_800,
            secure_cookies: false,
            openapi_enabled: true,
            openapi_server_url: None,
            frontend_dist_dir: None,
        }
    }
}

/// État applicatif partagé par tous les handlers Axum.
#[derive(Clone)]
pub struct AppState {
    health: HealthService,
    auth: AuthService,
    catalog: CatalogService,
    purchasing: PurchasingService,
    stock: StockService,
    audit: AuditService,
    alerts: AlertService,
    analytics: AnalyticsService,
    reports: Option<ReportService>,
    payments: Option<SupplierPaymentService>,
    webhook_rate_limit_per_second: u64,
    webhook_rate_limit_burst: u32,
    security: SecurityHttpConfig,
}

impl AppState {
    /// Construit l'état HTTP complet.
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub const fn new(
        health: HealthService,
        auth: AuthService,
        catalog: CatalogService,
        purchasing: PurchasingService,
        stock: StockService,
        audit: AuditService,
        alerts: AlertService,
        analytics: AnalyticsService,
        security: SecurityHttpConfig,
    ) -> Self {
        Self {
            health,
            auth,
            catalog,
            purchasing,
            stock,
            audit,
            alerts,
            analytics,
            reports: None,
            payments: None,
            webhook_rate_limit_per_second: 10,
            webhook_rate_limit_burst: 30,
            security,
        }
    }

    /// Attache le service de génération de rapports PDF et Excel (`.xlsx`).
    #[must_use]
    pub fn with_reports(mut self, reports: ReportService) -> Self {
        self.reports = Some(reports);
        self
    }

    /// Attache le service de règlements fournisseurs Wave (`EP-06`).
    #[must_use]
    pub fn with_payments(mut self, payments: SupplierPaymentService) -> Self {
        self.payments = Some(payments);
        self
    }

    /// Personnalise le rate-limiter dédié à `POST /api/v1/webhooks/wave`.
    #[must_use]
    pub const fn with_webhook_rate_limit(mut self, per_second: u64, burst: u32) -> Self {
        self.webhook_rate_limit_per_second = if per_second == 0 { 1 } else { per_second };
        self.webhook_rate_limit_burst = if burst == 0 { 1 } else { burst };
        self
    }

    /// Accès au service d'authentification et de gestion utilisateurs.
    #[must_use]
    pub const fn auth(&self) -> &AuthService {
        &self.auth
    }

    /// Accès au service métier Catalogue (catégories, produits, photos).
    #[must_use]
    pub const fn catalog(&self) -> &CatalogService {
        &self.catalog
    }

    /// Accès au service métier Approvisionnement (fournisseurs, bons de commande, réceptions).
    #[must_use]
    pub const fn purchasing(&self) -> &PurchasingService {
        &self.purchasing
    }

    /// Accès au service métier Stock, Ventes, Transferts et Inventaires.
    #[must_use]
    pub const fn stock(&self) -> &StockService {
        &self.stock
    }

    /// Accès au service d'audit, de vérification d'intégrité et d'export CSV.
    #[must_use]
    pub const fn audit(&self) -> &AuditService {
        &self.audit
    }

    /// Accès au service d'alertes, règles de seuils/péremption et file de notifications.
    #[must_use]
    pub const fn alerts(&self) -> &AlertService {
        &self.alerts
    }

    /// Accès au service analytique, tableaux de bord et prévisions de réapprovisionnement.
    #[must_use]
    pub const fn analytics(&self) -> &AnalyticsService {
        &self.analytics
    }

    /// Accès au service d'exports PDF et Excel (`.xlsx`).
    pub fn reports(&self) -> Result<&ReportService, ApiError> {
        self.reports.as_ref().ok_or_else(|| {
            ApiError::from(AppError::Internal(
                "service de génération de rapports non configuré".to_owned(),
            ))
        })
    }

    /// Accès au service de règlements fournisseurs Wave (`EP-06`).
    pub fn payments(&self) -> Result<&SupplierPaymentService, ApiError> {
        self.payments.as_ref().ok_or_else(|| {
            ApiError::from(AppError::Internal(
                "service de paiements fournisseurs non configuré".to_owned(),
            ))
        })
    }

    /// Durée de vie du refresh token en secondes.
    #[must_use]
    pub const fn refresh_ttl_seconds(&self) -> u64 {
        self.security.refresh_ttl_seconds
    }

    /// Indique si les cookies doivent porter l'attribut `Secure`.
    #[must_use]
    pub const fn secure_cookies(&self) -> bool {
        self.security.secure_cookies
    }

    /// Origines CORS explicitement autorisées par la configuration HTTP.
    #[must_use]
    pub fn cors_allowed_origins(&self) -> &[String] {
        &self.security.cors_allowed_origins
    }
}

/// Extracteur d'IP client pour `tower_governor` (compatible TCP réel, reverse-proxy et `oneshot`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ClientIpKeyExtractor;

impl KeyExtractor for ClientIpKeyExtractor {
    type Key = IpAddr;

    fn extract<T>(&self, req: &Request<T>) -> Result<Self::Key, GovernorError> {
        if let Some(xff) = req
            .headers()
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok())
            && let Some(first) = xff.split(',').next().map(str::trim)
            && let Ok(ip) = first.parse::<IpAddr>()
        {
            return Ok(ip);
        }

        if let Some(real_ip) = req
            .headers()
            .get("x-real-ip")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            && let Ok(ip) = real_ip.parse::<IpAddr>()
        {
            return Ok(ip);
        }

        if let Some(ConnectInfo(addr)) = req.extensions().get::<ConnectInfo<SocketAddr>>() {
            return Ok(addr.ip());
        }

        Ok(IpAddr::V4(Ipv4Addr::LOCALHOST))
    }
}

fn build_cors_layer(allowed_origins: &[String]) -> CorsLayer {
    let origins: Vec<HeaderValue> = allowed_origins
        .iter()
        .filter_map(|origin| HeaderValue::from_str(origin).ok())
        .collect();

    CorsLayer::new()
        .allow_origin(origins)
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PATCH,
            Method::PUT,
            Method::DELETE,
            Method::OPTIONS,
        ])
        .allow_headers([
            header::AUTHORIZATION,
            header::CONTENT_TYPE,
            header::ACCEPT,
            HeaderName::from_static("idempotency-key"),
            HeaderName::from_static("x-requested-with"),
        ])
        .expose_headers([
            header::RETRY_AFTER,
            header::ETAG,
            header::CONTENT_DISPOSITION,
            HeaderName::from_static("x-request-id"),
        ])
        .allow_credentials(true)
}

#[allow(clippy::unused_async)]
async fn not_found_fallback() -> ApiError {
    ApiError::not_found("Route introuvable.")
}

#[allow(clippy::unused_async)]
async fn method_not_allowed_fallback() -> ApiError {
    ApiError::method_not_allowed()
}

pub(crate) fn with_problem_fallbacks(router: Router<AppState>) -> Router<AppState> {
    router
        .fallback(not_found_fallback)
        .method_not_allowed_fallback(method_not_allowed_fallback)
}

pub(crate) fn rate_limit_error_response(err: &GovernorError) -> axum::response::Response {
    let wait = match err {
        GovernorError::TooManyRequests { wait_time, .. } => {
            u32::try_from((*wait_time).max(1)).unwrap_or(60)
        }
        GovernorError::UnableToExtractKey | GovernorError::Other { .. } => 1,
    };
    ApiError::too_many_requests_with_retry_after(wait).into_response()
}

async fn apply_csp_header(openapi_enabled: bool, req: Request<Body>, next: Next) -> Response {
    let is_swagger = openapi_enabled && frontend::is_swagger_ui_path(req.uri().path());
    let mut response = next.run(req).await;
    let csp = if is_swagger {
        frontend::SWAGGER_UI_CSP_HEADER
    } else {
        frontend::STRICT_CSP_HEADER
    };
    response.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(csp),
    );
    response
}

/// Construit le routeur Axum complet avec auth/RBAC, rate-limiting `/auth/*`, CORS strict,
/// en-têtes de sécurité, service optionnel du frontend statique et `/swagger-ui`.
pub fn build_router(state: AppState) -> Router {
    let request_id_header = HeaderName::from_static("x-request-id");
    let cors_layer = build_cors_layer(&state.security.cors_allowed_origins);
    let openapi_enabled = state.security.openapi_enabled;
    let frontend_dist_dir = state.security.frontend_dist_dir.clone();

    let (mut api_router, _routes) = routes::build_api_routes(
        state.security.auth_rate_limit_per_second,
        state.security.auth_rate_limit_burst,
        state.webhook_rate_limit_per_second,
        state.webhook_rate_limit_burst,
    );

    if openapi_enabled {
        let swagger_ui = SwaggerUi::new("/swagger-ui")
            .url(
                "/api-docs/openapi.json",
                build_openapi_spec(state.security.openapi_server_url.as_deref()),
            )
            .config(utoipa_swagger_ui::Config::default().persist_authorization(true));
        api_router = api_router.merge(swagger_ui);
    }

    let router = if let Some(dist_dir) = frontend_dist_dir {
        api_router
            .fallback(move |req| frontend::serve_frontend_fallback(dist_dir.clone(), req))
            .method_not_allowed_fallback(method_not_allowed_fallback)
    } else {
        with_problem_fallbacks(api_router)
    };

    router
        .with_state(state)
        .layer(middleware::from_fn(move |req, next| {
            apply_csp_header(openapi_enabled, req, next)
        }))
        .layer(SetResponseHeaderLayer::overriding(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::X_FRAME_OPTIONS,
            HeaderValue::from_static("DENY"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::REFERRER_POLICY,
            HeaderValue::from_static("strict-origin-when-cross-origin"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            HeaderName::from_static("permissions-policy"),
            HeaderValue::from_static("camera=(self), microphone=(), geolocation=()"),
        ))
        .layer(PropagateRequestIdLayer::new(request_id_header.clone()))
        .layer(SetRequestIdLayer::new(request_id_header, MakeRequestUuid))
        .layer(TraceLayer::new_for_http())
        .layer(cors_layer)
}

/// Sonde de vivacité (`GET /health`).
#[utoipa::path(
    get,
    path = "/health",
    tag = "Administration",
    summary = "Sonde de vivacité",
    description = "Vérifie que le processus HTTP répond (sans accès base de données). Route publique.",
    security(()),
    responses(
        (status = 200, description = "Service opérationnel", body = HealthResponse)
    )
)]
#[allow(clippy::unused_async)]
pub(crate) async fn health_handler(State(state): State<AppState>) -> Json<HealthResponse> {
    Json(state.health.liveness())
}

/// Sonde de disponibilité (`GET /ready`) vérifiant les dépendances critiques (PostgreSQL).
#[utoipa::path(
    get,
    path = "/ready",
    tag = "Administration",
    summary = "Sonde de disponibilité",
    description = "Vérifie l'état des dépendances critiques (`PostgreSQL`). Route publique.",
    security(()),
    responses(
        (status = 200, description = "Service prêt à recevoir du trafic", body = ReadinessResponse),
        (status = 503, description = "Dépendance critique indisponible", body = ReadinessResponse)
    )
)]
pub(crate) async fn ready_handler(
    State(state): State<AppState>,
) -> (StatusCode, Json<ReadinessResponse>) {
    let report = state.health.readiness().await;
    let status = if report.is_ready() {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    (status, Json(report))
}

/// Exécute une sonde HTTP légère sur `127.0.0.1:<port>/health` pour le `HEALTHCHECK` Docker
/// sans nécessiter `curl` ni shell dans l'image distroless.
pub fn run_healthcheck(port: u16) -> Result<(), String> {
    let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port);
    let timeout = Duration::from_secs(2);

    let mut stream = TcpStream::connect_timeout(&addr, timeout)
        .map_err(|err| format!("connexion échouée vers {addr}: {err}"))?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));

    let request =
        format!("GET /health HTTP/1.1\r\nHost: localhost:{port}\r\nConnection: close\r\n\r\n");
    stream
        .write_all(request.as_bytes())
        .map_err(|err| format!("envoi requête échoué: {err}"))?;

    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .map_err(|err| format!("lecture réponse échouée: {err}"))?;

    if is_http_200(&response) {
        Ok(())
    } else {
        let first_line = response.lines().next().unwrap_or("<vide>");
        Err(format!("statut HTTP inattendu: {first_line}"))
    }
}

/// Vérifie qu'une réponse HTTP brute commence par un statut `200`.
#[must_use]
pub fn is_http_200(raw_response: &str) -> bool {
    raw_response
        .lines()
        .next()
        .is_some_and(|line| line.starts_with("HTTP/1.1 200") || line.starts_with("HTTP/1.0 200"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_http_200_status_lines() {
        assert!(is_http_200(
            "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}"
        ));
        assert!(is_http_200("HTTP/1.0 200 OK\r\n"));
        assert!(!is_http_200("HTTP/1.1 503 Service Unavailable\r\n"));
        assert!(!is_http_200(""));
    }
}
